//! A stroke's lag, told in a line of the log as it ends, so that a log someone shares says how
//! far the paint trailed the pen, stroke by stroke: the brush and its size; from each sample's
//! arrival to the frame that showed it shown (median, 95th percentile and the most); the frames
//! drawn meanwhile (how many, the median and the slowest, each from taking its input to its being
//! shown); the most samples waiting at once for a frame to take them, and the samples a frame
//! showed; and the time the stroke's stamps took to make on the processor, against the time its
//! frames waited for the GPU.
//!
//! Only counts are kept as the input comes, under a lock of the session's own held for a few
//! additions (nothing is logged for a sample: see the test of its cost). A sample's arrival is when
//! the platform handed it to the session, kept with it while it waits for the canvas; a frame
//! shows the samples the stroke took in before it took its input (under the canvas's lock), and
//! is shown once presented (on the tablets) or drawn (where the caller presents). Percentiles are
//! nearest-rank over a stroke's first [`KEPT_MOST`] delays and frames; counts and maxima go on
//! past that. Samples taken in after the stroke's last frame (its lift's) have no frame and are
//! left out.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// The most delays and frame times a stroke keeps for its percentiles (a 240 Hz pen's 4.5
/// minutes).
pub(crate) const KEPT_MOST: usize = 1 << 16;

/// The most arrivals kept waiting for a frame (should frames stop while a stroke goes on).
const WAITING_MOST: usize = 1 << 16;

/// Times kept for percentiles: the first [`KEPT_MOST`], with how many and the most of all.
#[derive(Default)]
struct Times {
    kept: Vec<f32>,
    count: u64,
    most: f32,
}

impl Times {
    fn add(&mut self, ms: f32) {
        if self.kept.len() < KEPT_MOST {
            self.kept.push(ms);
        }
        self.count = self.count.saturating_add(1);
        self.most = self.most.max(ms);
    }

    /// The median and the 95th percentile, nearest-rank.
    fn median_and_p95(&self) -> (f32, f32) {
        let mut sorted = self.kept.clone();
        sorted.sort_unstable_by(f32::total_cmp);
        (nearest_rank(&sorted, 0.5), nearest_rank(&sorted, 0.95))
    }
}

/// The nearest-rank `p` (0..1) percentile of `sorted`; 0 for none.
pub(crate) fn nearest_rank(sorted: &[f32], p: f32) -> f32 {
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    let rank = ((p * n as f32).ceil() as usize).clamp(1, n);
    sorted.get(rank - 1).copied().unwrap_or(0.0)
}

/// `x` ms for the log: to a tenth under 10, whole from there.
fn ms(x: f32) -> String {
    if x.abs() < 10.0 { format!("{x:.1}") } else { format!("{x:.0}") }
}

fn ms_of(d: Duration) -> f32 {
    d.as_secs_f32() * 1000.0
}

/// The lag of the stroke being drawn (see the module's doc). Nothing is counted between strokes.
#[derive(Default)]
pub(crate) struct StrokeLag {
    on: bool,
    /// What it paints with, as [`crate::log_notes::BrushNote`] says it.
    brush: String,
    began: Option<Instant>,
    samples: u64,
    /// When each sample not yet shown arrived, oldest first; of them, how many the stroke has
    /// taken in, and how many the frame being drawn shows.
    waiting: VecDeque<Instant>,
    taken: usize,
    gathered: usize,
    /// When the frame being drawn took its input, if one is being drawn during the stroke.
    frame_began: Option<Instant>,
    delays: Times,
    frames: Times,
    shown: u64,
    waiting_most: usize,
    stamps: Duration,
    gpu: Duration,
}

impl StrokeLag {
    /// A stroke began at `at` with `brush`, its first `samples` taken in.
    pub(crate) fn began(&mut self, brush: String, samples: usize, at: Instant) {
        *self = StrokeLag { on: true, brush, began: Some(at), ..StrokeLag::default() };
        self.arrived(samples, at);
        self.taken(samples);
    }

    /// No stroke is watched (one that began draws nothing of its own).
    pub(crate) fn off(&mut self) {
        *self = StrokeLag::default();
    }

    /// `n` samples for the stroke arrived at `at`.
    pub(crate) fn arrived(&mut self, n: usize, at: Instant) {
        if !self.on {
            return;
        }
        self.samples = self.samples.saturating_add(n as u64);
        let room = WAITING_MOST.saturating_sub(self.waiting.len());
        self.waiting.extend(std::iter::repeat_n(at, n.min(room)));
    }

    /// The stroke took in its next `n` samples.
    pub(crate) fn taken(&mut self, n: usize) {
        if self.on {
            self.taken = self.taken.saturating_add(n).min(self.waiting.len());
        }
    }

    /// `n` samples waited for the canvas, taken together.
    pub(crate) fn queued(&mut self, n: usize) {
        self.waiting_most = self.waiting_most.max(n);
    }

    /// Making stamps took `took` on the processor.
    pub(crate) fn stamped(&mut self, took: Duration) {
        if self.on {
            self.stamps = self.stamps.saturating_add(took);
        }
    }

    /// A frame took its input at `now`: it shows the samples the stroke has taken in.
    pub(crate) fn gathered(&mut self, now: Instant) {
        if self.on {
            self.gathered = self.taken;
            self.frame_began = Some(now);
        }
    }

    /// The frame was shown at `now`, having waited `gpu` for the GPU.
    pub(crate) fn shown(&mut self, now: Instant, gpu: Duration) {
        let Some(began) = self.frame_began.take().filter(|_| self.on) else { return };
        for _ in 0..self.gathered {
            let Some(at) = self.waiting.pop_front() else { break };
            self.delays.add(ms_of(now.saturating_duration_since(at)));
            self.shown = self.shown.saturating_add(1);
        }
        self.taken = self.taken.saturating_sub(self.gathered);
        self.gathered = 0;
        self.frames.add(ms_of(now.saturating_duration_since(began)));
        self.gpu = self.gpu.saturating_add(gpu);
    }

    /// The stroke ended at `now`: the line to log, if one was watched; nothing is watched after.
    pub(crate) fn ended(&mut self, now: Instant) -> Option<String> {
        if !self.on {
            return None;
        }
        let line = self.said(now);
        self.off();
        Some(line)
    }

    fn said(&self, now: Instant) -> String {
        let took = self.began.map_or(0.0, |b| now.saturating_duration_since(b).as_secs_f32());
        let mut line = format!("stroke with {}: {} samples in {took:.2} s", self.brush, self.samples);
        if self.delays.count == 0 {
            line.push_str("; pen to paint: no sample shown while it was laid");
        } else {
            let (median, p95) = self.delays.median_and_p95();
            line.push_str(&format!(
                "; pen to paint {} ms median, {} ms p95, {} ms at most",
                ms(median),
                ms(p95),
                ms(self.delays.most)
            ));
        }
        let frames = self.frames.count;
        if frames == 0 {
            line.push_str(&format!(
                "; no frame drawn while it was laid; at most {} samples waiting at once; stamps made in {} ms on \
                 the processor, {} ms waiting for the GPU",
                self.waiting_most,
                ms(ms_of(self.stamps)),
                ms(ms_of(self.gpu))
            ));
            return line;
        }
        let (median, _) = self.frames.median_and_p95();
        let each = |d: Duration| ms(ms_of(d) / frames as f32);
        line.push_str(&format!(
            "; {frames} frames, {} ms median, {} ms slowest; at most {} samples waiting at once, {} a frame; stamps \
             made in {} ms a frame on the processor, frames waiting {} ms for the GPU",
            ms(median),
            ms(self.frames.most),
            self.waiting_most,
            ms(self.shown as f32 / frames as f32),
            each(self.stamps),
            each(self.gpu)
        ));
        line
    }
}

/// Logs a stroke's line (the tests read the last told on their thread).
pub(crate) fn tell(line: String) {
    log::info!(target: "strokes", "{line}");
    #[cfg(test)]
    TOLD.with(|told| *told.borrow_mut() = Some(line));
}

#[cfg(test)]
thread_local! {
    pub(crate) static TOLD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// A scripted stroke of three frames: each sample's delay runs from its arrival to the frame
    /// that showed it, samples arriving while a frame is drawn wait for the next, the lift's
    /// samples have no frame, and nothing is counted before the stroke or after it.
    #[test]
    fn a_stroke_s_lag_is_told_from_its_samples_and_frames() {
        let t0 = Instant::now();
        let mut lag = StrokeLag::default();
        // a frame before the stroke counts nothing
        lag.gathered(t0);
        lag.shown(after(t0, 1), Duration::ZERO);
        lag.arrived(3, t0);
        assert!(lag.ended(t0).is_none());
        lag.began(r#""6B Pencil" (paint) 24 px"#.to_owned(), 1, t0);
        lag.arrived(2, after(t0, 2));
        lag.queued(2);
        lag.taken(2);
        lag.stamped(Duration::from_millis(3));
        // frame 1 takes the 3 samples at 4 ms; 4 more arrive while it is drawn
        lag.gathered(after(t0, 4));
        lag.arrived(4, after(t0, 6));
        lag.shown(after(t0, 10), Duration::from_millis(2));
        lag.queued(4);
        lag.taken(4);
        lag.stamped(Duration::from_millis(3));
        // frame 2 at 12 ms shows them by 20 ms
        lag.gathered(after(t0, 12));
        lag.shown(after(t0, 20), Duration::ZERO);
        // frame 3 has nothing new
        lag.gathered(after(t0, 21));
        lag.shown(after(t0, 24), Duration::from_millis(1));
        // the lift's 2 samples, taken in as the stroke ends: no frame shows them
        lag.arrived(2, after(t0, 25));
        lag.taken(2);
        let line = lag.ended(after(t0, 30)).unwrap();
        assert_eq!(
            line,
            "stroke with \"6B Pencil\" (paint) 24 px: 9 samples in 0.03 s; pen to paint 14 ms median, 14 ms p95, \
             14 ms at most; 3 frames, 6.0 ms median, 8.0 ms slowest; at most 4 samples waiting at once, 2.3 a \
             frame; stamps made in 2.0 ms a frame on the processor, frames waiting 1.0 ms for the GPU"
        );
        // forgotten: the next frame and the next end say nothing
        lag.gathered(after(t0, 31));
        lag.shown(after(t0, 32), Duration::ZERO);
        assert!(lag.ended(after(t0, 33)).is_none());
    }

    /// A stroke no frame showed says so, with the totals.
    #[test]
    fn a_stroke_no_frame_showed_says_so() {
        let t0 = Instant::now();
        let mut lag = StrokeLag::default();
        lag.began("\"Ink\" (erase) 5.0 px".to_owned(), 2, t0);
        lag.queued(7);
        lag.stamped(Duration::from_micros(1500));
        assert_eq!(
            lag.ended(after(t0, 500)).unwrap(),
            "stroke with \"Ink\" (erase) 5.0 px: 2 samples in 0.50 s; pen to paint: no sample shown while it was \
             laid; no frame drawn while it was laid; at most 7 samples waiting at once; stamps made in 1.5 ms on the \
             processor, 0.0 ms waiting for the GPU"
        );
    }

    /// A pen stroke whose samples wait for the frames, as on the tablets, says its lag as it ends:
    /// its brush, its frames, the most samples a frame took at once and the samples a frame showed,
    /// and a worst delay no longer than the test took.
    #[test]
    fn a_pen_stroke_s_line_tells_its_lag() {
        use crate::tests::sample;
        let Some(s) = crate::tests::session(256, 256) else { return };
        let view = crate::tests::window_view(&s, 256);
        let draw = || {
            let format = procraft_gpu::wgpu::TextureFormat::Rgba8Unorm;
            s.draw(&view, format, (256, 256), procraft_engine::profile::Profile::Srgb, Instant::now());
        };
        s.shared.set_frames_take_pen(true);
        let t0 = Instant::now();
        s.stroke_begin(crate::PointerKind::Stylus, vec![sample(10.0, 10.0, 0.0)]);
        for i in 1..=24 {
            s.stroke_add(vec![sample(10.0 + i as f32 * 4.0, 20.0, f64::from(i))]);
            if i % 8 == 0 {
                draw();
            }
        }
        s.stroke_end(vec![sample(110.0, 20.0, 25.0)]);
        let took = t0.elapsed();
        let line = TOLD.with(|told| told.borrow_mut().take()).unwrap();
        println!("{line}");
        assert!(line.starts_with("stroke with \""), "{line}");
        assert!(line.contains(" px"), "{line}");
        assert!(line.contains(": 26 samples in "), "{line}");
        assert!(line.contains("; 3 frames, "), "{line}");
        assert!(line.contains("; at most 8 samples waiting at once, 8.3 a frame; "), "{line}");
        let most: f32 = line
            .split("ms p95, ")
            .nth(1)
            .and_then(|rest| rest.split(" ms at most").next())
            .and_then(|ms| ms.parse().ok())
            .unwrap();
        assert!(most <= took.as_secs_f32() * 1000.0 + 0.1, "{most} ms of {took:?}");
    }

    #[test]
    fn percentiles_are_nearest_rank() {
        let sorted: Vec<f32> = (1..=20).map(|i| i as f32).collect();
        assert_eq!(nearest_rank(&sorted, 0.5), 10.0);
        assert_eq!(nearest_rank(&sorted, 0.95), 19.0);
        assert_eq!(nearest_rank(&sorted[..1], 0.95), 1.0);
        assert_eq!(nearest_rank(&[], 0.5), 0.0);
    }

    /// Watching a stroke costs well under a microsecond a sample, through the lock as the session
    /// takes it, with a clock read either side of each sample's stamps and a frame every fourth
    /// sample; the fastest of five strokes counts (a busy spell slows one, not all). Working out
    /// the line of a stroke as long as is kept takes well under 100 ms.
    #[test]
    fn watching_a_stroke_costs_well_under_a_microsecond_a_sample() {
        const SAMPLES: usize = 40_000;
        let lag = parking_lot::Mutex::new(StrokeLag::default());
        let mut fastest = f64::MAX;
        for _ in 0..5 {
            let began = Instant::now();
            lag.lock().began("\"Pen\" (paint) 12 px".to_owned(), 1, began);
            for i in 0..SAMPLES {
                lag.lock().arrived(1, Instant::now());
                let stamping = Instant::now();
                let mut l = lag.lock();
                l.taken(1);
                l.stamped(stamping.elapsed());
                if i % 4 == 0 {
                    l.queued(4);
                    l.gathered(Instant::now());
                    drop(l);
                    lag.lock().shown(Instant::now(), Duration::ZERO);
                }
            }
            let each = began.elapsed().as_secs_f64() * 1e6 / SAMPLES as f64;
            fastest = fastest.min(each);
            let _ = lag.lock().ended(Instant::now());
        }
        println!("watching a stroke: {fastest:.3} µs a sample (the fastest of 5 strokes)");
        assert!(fastest < 1.0, "{fastest:.3} µs a sample");
        // the longest stroke kept, worked out
        let t0 = Instant::now();
        let mut l = StrokeLag::default();
        l.began("\"Pen\" (paint) 12 px".to_owned(), 0, t0);
        for i in 0..KEPT_MOST {
            l.arrived(1, t0);
            l.taken(1);
            l.gathered(t0);
            l.shown(t0 + Duration::from_micros(i as u64 % 977), Duration::ZERO);
        }
        let working = Instant::now();
        let line = l.ended(Instant::now()).unwrap();
        let took = working.elapsed();
        println!("the line of a {KEPT_MOST}-sample stroke worked out in {took:?}");
        assert!(took < Duration::from_millis(100), "{took:?}");
        assert!(line.contains(&format!("{KEPT_MOST} frames")), "{line}");
    }
}
