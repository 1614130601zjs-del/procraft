//! When frames begin where the screen queues them.
//!
//! Some screens only show frames in the order they were handed over, one each refresh: those
//! not yet shown wait in a queue, and asking for the next picture to draw into waits while the
//! queue is full. Frames begun faster than the screen shows them fill it, and then every frame
//! shows two or three refreshes after it was drawn, with input taken before the wait for its
//! picture older still. So on such a screen:
//!
//! - frames begin a little slower than it refreshes, so the queue stays empty and a frame shows
//!   at the refresh after it is handed over (now and then a refresh passes without a new one);
//! - a frame asks for its picture first and takes its input after, the loop turning once in
//!   between for what came while it waited;
//! - after a frame that took long, or one handed over close behind another, the next waits
//!   until the screen has shown them;
//! - where pictures keep being waited for, the screen refreshes slower than the system says:
//!   its period is then taken from the waits.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How many times the screen's period lies between the beginnings of two frames: just over
/// one, by more than a refresh rate is reported wrong (a 59.94 Hz screen as 60 Hz: a
/// thousandth).
const SLOWER: f64 = 1.005;
/// A picture got this long after it was asked for was waited for.
const WAITED: Duration = Duration::from_millis(1);
/// So many pictures waited for one after another show the screen's period: the time between
/// the first and the last got, over the frames between.
const WAITS_RUN: u32 = 10;
/// The period the waits showed is taken once it is this many times the time between frames.
const SEEN_SLOWER: f64 = 1.002;
/// It is at most this many times the reported one, and taken at most this many times while the
/// reported one stays (a screen that is slow to hand out pictures whatever the pace is not
/// slowed for again and again).
const SEEN_MOST: f64 = 4.0;
const ADAPTED_MOST: u8 = 3;
/// The frame after a slow one handed over this share of the time between frames before its
/// turn, or more, came close behind the slow one: both may wait for one refresh.
const CLOSE: f64 = 0.05;
/// How many frames' drawing times are kept, for the quickest.
const DRAWS_KEPT: usize = 4;

/// When the frames of a screen that queues them begin: see the module.
#[derive(Debug, Default)]
pub struct FramePace {
    /// The screen's period as reported, as the waits showed it (if longer), and how many times
    /// they have.
    reported: Duration,
    seen: Option<Duration>,
    adapted: u8,
    /// When the frame being made began (its picture asked for), got its picture and took its
    /// input.
    began: Option<Instant>,
    got: Option<Instant>,
    drew: Option<Instant>,
    /// The soonest the next frame may begin.
    due: Option<Instant>,
    /// After a slow frame: when the frame after it is handed over at the soonest, for the screen
    /// to have shown the slow one.
    turn: Option<Instant>,
    /// How long the last frames took from their input to being handed over.
    draws: VecDeque<Duration>,
    /// The pictures waited for one after another: how many, and when the first was got.
    run: Option<(u32, Instant)>,
    /// The waits just showed the screen's period: the frame being made is the last before a
    /// refresh is left out.
    drain: bool,
}

impl FramePace {
    /// The soonest the next frame may begin (none: at once).
    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// The screen's period as the waits for its pictures showed it, where they showed it longer
    /// than reported.
    pub fn seen(&self) -> Option<Duration> {
        self.seen
    }

    /// The screen's period in use.
    fn period(&self) -> Duration {
        self.seen.unwrap_or(self.reported)
    }

    /// The least time between two frames' beginnings.
    fn gap(&self) -> Duration {
        self.period().mul_f64(SLOWER)
    }

    /// A frame begins at `now`, on a screen whose period the system reports as `period`: its
    /// picture is asked for next.
    pub fn begins(&mut self, now: Instant, period: Duration) {
        if period != self.reported {
            *self = Self { reported: period, draws: std::mem::take(&mut self.draws), ..Self::default() };
        }
        (self.began, self.got, self.drew) = (Some(now), None, None);
        self.due = Some(now + self.gap());
    }

    /// The picture was got at `now`. True if it was waited for: the loop then turns once, for
    /// the input that came meanwhile, before the frame takes its input.
    pub fn got(&mut self, now: Instant) -> bool {
        let Some(began) = self.began else { return false };
        self.got = Some(now);
        if now.saturating_duration_since(began) < WAITED {
            self.run = None;
            return false;
        }
        let (n, first) = self.run.map_or((1, now), |(n, first)| (n + 1, first));
        self.run = Some((n, first));
        if n >= WAITS_RUN {
            self.run = None;
            // (each was got as the screen refreshed)
            let seen = now.saturating_duration_since(first).div_f64(f64::from(n - 1));
            if self.adapted < ADAPTED_MOST && seen >= self.gap().mul_f64(SEEN_SLOWER) {
                self.seen = Some(seen.min(self.reported.mul_f64(SEEN_MOST)));
                self.adapted += 1;
                self.drain = true;
            }
        }
        true
    }

    /// The frame takes its input at `now`.
    pub fn draws(&mut self, now: Instant) {
        self.drew = Some(now);
    }

    /// The frame was handed to the screen at `now`: when the next may begin follows.
    pub fn handed(&mut self, now: Instant) {
        let (Some(began), Some(drew)) = (self.began.take(), self.drew.take()) else { return };
        let gap = self.gap();
        let drawing = now.saturating_duration_since(drew);
        let quickest = self.draws.iter().min().copied();
        if self.draws.len() >= DRAWS_KEPT {
            self.draws.pop_front();
        }
        self.draws.push_back(drawing);
        let turn = self.turn.take();
        self.due = Some(if let Some(got) = self.got.filter(|_| std::mem::take(&mut self.drain)) {
            // the screen's period just seen: it shows what it holds before the next frame comes
            // (the picture was got as it refreshed)
            got + self.period() * 2
        } else if let Some(turn) = turn.filter(|&turn| now + gap.mul_f64(CLOSE) < turn) {
            // close behind a slow frame (drawn quicker than the frames before it were): the
            // next comes when a frame after this one's turn would be handed over
            (turn + gap).checked_sub(drawing).unwrap_or(turn)
        } else if now > began + gap {
            // a slow frame, or its picture waited for: the next is handed over a period after
            // this one, if drawn as quickly as the quickest before
            self.turn = Some(now + gap);
            (now + gap).checked_sub(quickest.unwrap_or_default()).unwrap_or(now)
        } else {
            began + gap
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A screen that shows the frames handed to it in turn, one each refresh, keeping `images`
    /// pictures: the one it shows, those waiting to be shown and the one being drawn. Times
    /// in milliseconds.
    struct Screen {
        period: f64,
        images: usize,
        refresh: f64,
        /// When each frame waiting took its input, and which frame it is.
        waiting: VecDeque<(f64, usize)>,
        /// Each frame shown: when, how old its input was by then, and which frame it is.
        shown: Vec<(f64, f64, usize)>,
    }

    impl Screen {
        fn new(hertz: f64, images: usize, phase: f64) -> Self {
            let period = 1000.0 / hertz;
            Self { period, images, refresh: phase * period, waiting: VecDeque::new(), shown: Vec::new() }
        }

        fn run_to(&mut self, t: f64) {
            while self.refresh <= t {
                if let Some((taken, n)) = self.waiting.pop_front() {
                    self.shown.push((self.refresh, self.refresh - taken, n));
                }
                self.refresh += self.period;
            }
        }

        /// A picture asked for at `t`: when it is handed out.
        fn picture(&mut self, t: f64) -> f64 {
            self.run_to(t);
            let mut t = t;
            while self.waiting.len() + 2 > self.images {
                t = self.refresh;
                self.run_to(t);
            }
            t
        }

        fn hand_over(&mut self, t: f64, taken: f64, n: usize) {
            self.run_to(t);
            self.waiting.push_back((taken, n));
        }

        /// The oldest input shown from `from` to `to`.
        fn worst(&self, from: f64, to: f64) -> f64 {
            self.shown.iter().filter(|(at, ..)| (from..to).contains(at)).map(|&(_, age, _)| age).fold(0.0, f64::max)
        }
    }

    const TURN: f64 = 0.05;

    /// Frames made as fast as [`FramePace`] lets them for `seconds`, on a screen reported to
    /// refresh `reported` times a second; frame `n` takes `draw(n)` ms from its input to being
    /// handed over.
    fn paced(screen: &mut Screen, reported: f64, seconds: f64, draw: impl Fn(usize) -> f64) {
        let start = Instant::now();
        let at = |ms: f64| start + Duration::from_secs_f64(ms / 1000.0);
        let period = Duration::from_secs_f64(1.0 / reported);
        let mut pace = FramePace::default();
        let (mut t, mut n) = (0.0_f64, 0);
        while t < seconds * 1000.0 {
            if let Some(due) = pace.due() {
                t = t.max(due.saturating_duration_since(start).as_secs_f64() * 1000.0);
            }
            pace.begins(at(t), period);
            t = screen.picture(t);
            if pace.got(at(t)) {
                t += TURN;
            }
            pace.draws(at(t));
            let taken = t;
            t += draw(n);
            screen.hand_over(t, taken, n);
            pace.handed(at(t));
            n += 1;
        }
        screen.run_to(t + 200.0);
    }

    /// The same as frames were made before: the input taken, then the picture asked for, and
    /// frames beginning nine tenths of the reported period apart.
    fn as_before(screen: &mut Screen, reported: f64, seconds: f64, draw: impl Fn(usize) -> f64) {
        let gap = 0.9 * 1000.0 / reported;
        let (mut t, mut n) = (0.0_f64, 0);
        while t < seconds * 1000.0 {
            let (began, taken) = (t, t);
            t = screen.picture(t);
            t += draw(n);
            screen.hand_over(t, taken, n);
            t = t.max(began + gap);
            n += 1;
        }
        screen.run_to(t + 200.0);
    }

    /// On a screen that queues frames (two or three pictures, 60 Hz, wherever its refreshes
    /// fall against the first frame), twelve seconds of frames that take 4 ms to draw: the input
    /// a frame shows is never older than a refresh and the drawing time, and the last four
    /// seconds' oldest is within a millisecond of the first four's (nothing builds up; the
    /// frames slide past the refreshes once in a little over three seconds). Made as before (the
    /// input taken before the picture, frames nine tenths of a refresh apart) the same frames
    /// show input two refreshes old and more on three pictures. Printed: the oldest input shown
    /// each way.
    #[test]
    fn a_queueing_screen_shows_input_no_older_than_a_refresh_and_the_drawing() {
        let (hertz, draw) = (60.0, 4.0);
        let period = 1000.0 / hertz;
        for images in [2, 3] {
            let (mut worst, mut worst_before): (f64, f64) = (0.0, f64::MAX);
            for phase in [0.0, 0.1, 0.3, 0.5, 0.75, 0.95] {
                let mut screen = Screen::new(hertz, images, phase);
                paced(&mut screen, hertz, 12.0, |_| draw);
                let (first, last) = (screen.worst(0.0, 4000.0), screen.worst(8000.0, 12_000.0));
                assert!(screen.shown.len() > 710, "{images} {phase}: {} frames shown", screen.shown.len());
                let all = screen.worst(0.0, 12_000.0);
                assert!(
                    all <= period + draw + 0.2,
                    "{images} pictures, phase {phase}: input {all:.1} ms old was shown"
                );
                assert!(last <= first + 1.0, "{images} pictures, phase {phase}: {first:.1} ms, then {last:.1} ms");
                worst = worst.max(all);
                let mut screen = Screen::new(hertz, images, phase);
                as_before(&mut screen, hertz, 12.0, |_| draw);
                worst_before = worst_before.min(screen.worst(8000.0, 12_000.0));
            }
            println!(
                "{images} pictures at 60 Hz, 4 ms frames: the oldest input shown {worst:.1} ms (as before: \
                 {worst_before:.1} ms at the least)"
            );
            if images == 3 {
                assert!(worst_before > 2.0 * period + draw, "as before: {worst_before:.1} ms");
            } else {
                assert!(worst_before > period + draw + 5.0, "as before: {worst_before:.1} ms");
            }
        }
    }

    /// The same holds where the screen's rate is not quite what the system says (59.94 Hz
    /// reported as 60, 60 as 59.94, 143.86 as 144), and where frames' drawing times vary (3 to
    /// 5 ms, by the frame): input no older than a refresh, the longest drawing and half a
    /// millisecond.
    #[test]
    fn a_screen_a_little_off_its_reported_rate_shows_input_as_fresh() {
        let draw = |n: usize| 3.0 + f64::from((n as u32).wrapping_mul(2_654_435_761) >> 16 & 0xff) / 127.5;
        for (real, reported) in [(59.94, 60.0), (60.0, 59.94), (143.86, 144.0), (60.0, 60.0)] {
            for images in [2, 3] {
                for phase in [0.0, 0.4, 0.8] {
                    let mut screen = Screen::new(real, images, phase);
                    paced(&mut screen, reported, 20.0, draw);
                    let worst = screen.worst(0.0, 20_000.0);
                    let most = 1000.0 / real + 5.0 + 0.5;
                    assert!(
                        worst <= most,
                        "{real} Hz reported as {reported}, {images} pictures, phase {phase}: input {worst:.1} ms old \
                         was shown (at most {most:.1})"
                    );
                    // (nearly every refresh has a new frame: one in two hundred may pass without)
                    let refreshes = 20.0 * real;
                    assert!(screen.shown.len() as f64 > refreshes * 0.98, "{} of {refreshes}", screen.shown.len());
                }
            }
        }
    }

    /// Frames that take long now and then (40 ms every 50th, and 30 ms five times running
    /// every 200th) leave nothing waiting behind them. Of the frames drawn at the usual pace
    /// (4 ms), each shows input no older than a refresh and its drawing; but the one right after
    /// a run of slow ones, begun at once as they were, may come close behind the last of them
    /// and show a refresh later: the frames after it wait for the screen to have shown both.
    #[test]
    fn a_slow_frame_leaves_none_waiting_behind_it() {
        let draw = |n: usize| {
            if n % 50 == 49 {
                40.0
            } else if n % 200 >= 195 {
                30.0
            } else {
                4.0
            }
        };
        let period = 1000.0 / 60.0;
        for images in [2, 3] {
            for phase in [0.0, 0.25, 0.5, 0.75] {
                let mut screen = Screen::new(60.0, images, phase);
                paced(&mut screen, 60.0, 20.0, draw);
                let (mut late, mut after_slow) = (Vec::new(), 0.0_f64);
                for &(_, age, n) in screen.shown.iter().filter(|&&(_, _, n)| draw(n) == 4.0) {
                    if (1..=5).all(|k| n >= k && draw(n - k) > 4.0) {
                        after_slow = after_slow.max(age);
                    } else if age > period + 4.0 + 0.2 {
                        late.push((n, age));
                    }
                }
                assert!(screen.shown.len() > 1000, "{images} {phase}: {} frames shown", screen.shown.len());
                assert!(
                    late.is_empty(),
                    "{images} pictures, phase {phase}: frames at the usual pace showed input older than a refresh and \
                     their drawing: {late:.1?}"
                );
                assert!(after_slow <= 2.0 * period + 4.0 + 0.2, "{images} pictures, phase {phase}: {after_slow:.1} ms");
            }
        }
    }

    /// A screen slower than the system says (50 Hz reported as 60, 30 as 60, one whose rate
    /// isn't known taken as 60 that shows 48, and 59 as 60): within four seconds the frames
    /// follow the screen's own period, and from then on the input shown is no older than one of
    /// its refreshes and the drawing. Printed: the oldest input shown in the first four seconds
    /// and after.
    #[test]
    fn a_screen_slower_than_reported_is_followed_at_its_own_pace() {
        for (real, reported) in [(50.0, 60.0), (30.0, 60.0), (48.0, 60.0), (59.0, 60.0)] {
            for images in [2, 3] {
                let mut screen = Screen::new(real, images, 0.3);
                paced(&mut screen, reported, 12.0, |_| 4.0);
                let (first, after) = (screen.worst(0.0, 4000.0), screen.worst(4000.0, 12_000.0));
                println!(
                    "{real} Hz reported as {reported}, {images} pictures: the oldest input shown {first:.1} ms in \
                     the first four seconds, {after:.1} ms after"
                );
                assert!(after <= 1000.0 / real + 4.0 + 0.5, "{real} as {reported}, {images} pictures: {after:.1} ms");
                assert!(screen.shown.len() as f64 > 12.0 * real * 0.97, "{} frames shown", screen.shown.len());
            }
        }
    }

    /// A screen that takes two milliseconds to hand out every picture, however the frames are
    /// paced, is not taken for a slow one: the frames keep within a hundredth of the pace the
    /// reported rate gives.
    #[test]
    fn pictures_that_are_always_slow_to_come_do_not_slow_the_frames() {
        let start = Instant::now();
        let at = |ms: f64| start + Duration::from_secs_f64(ms / 1000.0);
        let period = Duration::from_secs_f64(1.0 / 60.0);
        let mut pace = FramePace::default();
        let (mut t, mut frames) = (0.0_f64, 0);
        while t < 10_000.0 {
            if let Some(due) = pace.due() {
                t = t.max(due.saturating_duration_since(start).as_secs_f64() * 1000.0);
            }
            pace.begins(at(t), period);
            // (a little more or less each time)
            t += 2.0 + ((frames * 31) % 7) as f64 * 0.05;
            assert!(pace.got(at(t)));
            pace.draws(at(t));
            t += 4.0;
            pace.handed(at(t));
            frames += 1;
        }
        let most = 10_000.0 / (1000.0 / 60.0 * SLOWER);
        assert!(f64::from(frames) > most * 0.99, "{frames} frames in ten seconds, of {most:.0}");
    }
}
