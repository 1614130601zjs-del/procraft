//! Strokes that came out oddly, told in the log on every platform, as the input reached the shared
//! touches: a run of pen strokes of one sample (dots, where a tablet's driver loses its packets);
//! a pen's stroke ended by something other than its lift (the system calling the touches off, a
//! palm taken back, a lift that never came: a press with no lift); a mouse pressed in the middle
//! of a pen's stroke; and a pen's pressure stuck at 0 or at 1 all through a stroke.
//!
//! Each stroke is summed up as its input comes (a count and the least and most pressure: nothing
//! is logged for a sample), and what was odd is counted; a line says it as the first odd stroke
//! ends, then at most once each [`TELL_EVERY`], for all since, so a run of them can't fill the log.

use std::sync::{Mutex, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use crate::{PenSample, PointerKind};

/// The least time between two lines.
pub(crate) const TELL_EVERY: Duration = Duration::from_secs(60);

/// A pen's stroke this short (samples), and going no farther than [`DOT_REACH`] window pixels, is
/// a dot; this many dots in a row is odd.
const DOT_SAMPLES: u32 = 2;
const DOT_REACH: f32 = 1.5;
const DOTS_ODD: u32 = 3;

/// A pen's stroke of at least this many samples, its pressure at 0 (or 1) all through, has it
/// stuck there.
const STUCK_SAMPLES: u32 = 8;

/// How a stroke ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    Lift,
    /// The system called the touches off.
    CalledOff,
    /// The system took the pointer back (a palm).
    TakenBack,
    /// Its lift never came: the pointer was gone at the next input, or another press began.
    LiftLost,
}

impl End {
    pub(crate) fn said(self) -> &'static str {
        match self {
            End::Lift => "lifted",
            End::CalledOff => "called off by the system",
            End::TakenBack => "taken back by the system (a palm)",
            End::LiftLost => "its lift never came",
        }
    }
}

/// The stroke being watched.
#[derive(Clone, Copy, Debug)]
struct Watched {
    id: u64,
    kind: PointerKind,
    samples: u32,
    least: f32,
    most: f32,
    from: (f32, f32),
    /// The farthest it has gone from where it began, window pixels.
    reach: f32,
}

impl Watched {
    fn take(&mut self, samples: &[PenSample]) {
        for s in samples {
            self.samples = self.samples.saturating_add(1);
            self.least = self.least.min(s.pressure);
            self.most = self.most.max(s.pressure);
            let reach = (s.x - self.from.0).hypot(s.y - self.from.1);
            if reach > self.reach {
                self.reach = reach;
            }
        }
    }

    fn pen(&self) -> bool {
        matches!(self.kind, PointerKind::Stylus | PointerKind::StylusEraser)
    }
}

/// What was odd since the last line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Odd {
    /// Pen strokes ended, and pen strokes of one sample in a row of at least [`DOTS_ODD`], and the
    /// longest such row.
    pub(crate) strokes: u32,
    pub(crate) dots: u32,
    pub(crate) longest_dots: u32,
    /// Strokes ended other than by a lift: called off, taken back, the lift lost.
    pub(crate) called_off: u32,
    pub(crate) taken_back: u32,
    pub(crate) lift_lost: u32,
    /// A mouse pressed during a pen's stroke; a finger landing on the screen during one (a hand,
    /// usually: told, not odd by itself).
    pub(crate) mouse_in_pen: u32,
    pub(crate) finger_in_pen: u32,
    /// Pen strokes with their pressure at 0, or at 1, all through.
    pub(crate) stuck_at_0: u32,
    pub(crate) stuck_at_1: u32,
}

impl Odd {
    fn any(&self) -> bool {
        self.dots
            + self.called_off
            + self.taken_back
            + self.lift_lost
            + self.mouse_in_pen
            + self.stuck_at_0
            + self.stuck_at_1
            > 0
    }
}

/// The strokes watched (see the module's notes).
pub(crate) struct StrokeWatch {
    watched: Option<Watched>,
    odd: Odd,
    /// Dots in a row, so far.
    dots_in_row: u32,
    told: Option<Instant>,
}

impl Default for StrokeWatch {
    fn default() -> StrokeWatch {
        StrokeWatch::new()
    }
}

impl StrokeWatch {
    pub(crate) const fn new() -> StrokeWatch {
        StrokeWatch {
            watched: None,
            odd: Odd {
                strokes: 0,
                dots: 0,
                longest_dots: 0,
                called_off: 0,
                taken_back: 0,
                lift_lost: 0,
                mouse_in_pen: 0,
                finger_in_pen: 0,
                stuck_at_0: 0,
                stuck_at_1: 0,
            },
            dots_in_row: 0,
            told: None,
        }
    }

    /// Pointer `id` of `kind` went down with `samples`. A pen's or a mouse's stroke is watched (a
    /// finger's are taps and gestures as often as strokes); another landing during a pen's is
    /// counted, and one of the same kind means the last one's lift never came.
    pub(crate) fn down(&mut self, id: u64, kind: PointerKind, samples: &[PenSample]) -> Option<End> {
        let mut ended = None;
        if let Some(w) = self.watched {
            let pen = matches!(kind, PointerKind::Stylus | PointerKind::StylusEraser);
            let mouse = kind == PointerKind::Mouse;
            if w.id == id || (w.pen() && pen) || (w.kind == PointerKind::Mouse && mouse) {
                ended = self.end(End::LiftLost);
            } else {
                if w.pen() && mouse {
                    self.odd.mouse_in_pen += 1;
                } else if w.pen() && kind == PointerKind::Finger {
                    self.odd.finger_in_pen += 1;
                }
                return None;
            }
        }
        if kind == PointerKind::Finger {
            return ended;
        }
        let Some(first) = samples.first() else { return ended };
        let mut w = Watched {
            id,
            kind,
            samples: 0,
            least: f32::INFINITY,
            most: f32::NEG_INFINITY,
            from: (first.x, first.y),
            reach: 0.0,
        };
        w.take(samples);
        self.watched = Some(w);
        ended
    }

    /// Pointer `id` moved through `samples`.
    pub(crate) fn moved(&mut self, id: u64, samples: &[PenSample]) {
        if let Some(w) = self.watched.as_mut().filter(|w| w.id == id) {
            w.take(samples);
        }
    }

    /// Pointer `id` lifted with `samples`.
    pub(crate) fn up(&mut self, id: u64, samples: &[PenSample]) -> Option<End> {
        let w = self.watched.as_mut().filter(|w| w.id == id)?;
        w.take(samples);
        self.end(End::Lift)
    }

    /// The system took pointer `id` back.
    pub(crate) fn taken_back(&mut self, id: u64) -> Option<End> {
        self.watched.filter(|w| w.id == id)?;
        self.end(End::TakenBack)
    }

    /// The system called the touches off.
    pub(crate) fn called_off(&mut self) -> Option<End> {
        self.watched?;
        self.end(End::CalledOff)
    }

    /// The pointers down are `ids`: the watched one not among them lost its lift.
    pub(crate) fn pointers(&mut self, ids: &[u64]) -> Option<End> {
        self.watched.filter(|w| !ids.contains(&w.id))?;
        self.end(End::LiftLost)
    }

    /// The stroke watched ended so: counted. How it ended, and its samples, if it was a pen's or
    /// a mouse's.
    fn end(&mut self, how: End) -> Option<End> {
        let w = self.watched.take()?;
        match how {
            End::Lift => {}
            End::CalledOff => self.odd.called_off += 1,
            End::TakenBack => self.odd.taken_back += 1,
            End::LiftLost => self.odd.lift_lost += 1,
        }
        if w.pen() {
            self.odd.strokes += 1;
            let dot = w.samples <= DOT_SAMPLES && w.reach <= DOT_REACH;
            if dot && how == End::Lift {
                self.dots_in_row += 1;
                if self.dots_in_row == DOTS_ODD {
                    self.odd.dots += DOTS_ODD;
                } else if self.dots_in_row > DOTS_ODD {
                    self.odd.dots += 1;
                }
                self.odd.longest_dots = self.odd.longest_dots.max(self.dots_in_row);
            } else {
                self.dots_in_row = 0;
            }
            if w.samples >= STUCK_SAMPLES {
                if w.most <= 0.001 {
                    self.odd.stuck_at_0 += 1;
                } else if w.least >= 0.999 {
                    self.odd.stuck_at_1 += 1;
                }
            }
        }
        Some(how)
    }

    /// The line to log at `now`, if anything odd waits to be told and none was told in the last
    /// [`TELL_EVERY`] (or `now_anyway`: the log is being shared, the app going away); what it
    /// counted starts again.
    pub(crate) fn told(&mut self, now: Instant, now_anyway: bool) -> Option<String> {
        if !self.odd.any() {
            return None;
        }
        let due = now_anyway || self.told.is_none_or(|t| now.saturating_duration_since(t) >= TELL_EVERY);
        if !due {
            return None;
        }
        let since = self.told.map(|t| now.saturating_duration_since(t));
        self.told = Some(now);
        Some(odd_line(&std::mem::take(&mut self.odd), since))
    }

    #[cfg(test)]
    pub(crate) fn odd(&self) -> Odd {
        self.odd
    }
}

/// What the log says of `odd`, counted over `since` (none: since the app started).
pub(crate) fn odd_line(odd: &Odd, since: Option<Duration>) -> String {
    let over = since.map_or_else(|| "so far".to_owned(), |d| format!("in the last {} s", d.as_secs()));
    let mut parts = Vec::new();
    if odd.dots > 0 {
        parts.push(format!("{} were dots of one sample in a row (the longest row {})", odd.dots, odd.longest_dots));
    }
    let cut = odd.called_off + odd.taken_back + odd.lift_lost;
    if cut > 0 {
        parts.push(format!(
            "{cut} ended without a lift ({} called off by the system, {} taken back as a palm, {} whose lift never came)",
            odd.called_off, odd.taken_back, odd.lift_lost
        ));
    }
    if odd.mouse_in_pen > 0 {
        parts.push(format!("{} had a mouse pressed during them", odd.mouse_in_pen));
    }
    if odd.stuck_at_0 + odd.stuck_at_1 > 0 {
        parts.push(format!("{} had their pressure stuck at 0 and {} at 1 all through", odd.stuck_at_0, odd.stuck_at_1));
    }
    if odd.finger_in_pen > 0 {
        parts.push(format!("{} had a finger land during them", odd.finger_in_pen));
    }
    format!("odd strokes {over}, of {} pen strokes: {}", odd.strokes, parts.join("; "))
}

/// The strokes of the app's canvases, watched.
static WATCH: Mutex<StrokeWatch> = Mutex::new(StrokeWatch::new());

/// Watches `input` as the shared touches take it; logs a line if one is due, and notes a stroke
/// ended other than by a lift in the actions trail.
pub(crate) fn see(input: &crate::touch::mail::Input) {
    use crate::touch::mail::Input;
    let mut watch = WATCH.lock().unwrap_or_else(PoisonError::into_inner);
    let ended = match input {
        Input::Down(id, kind, samples) => watch.down(*id, *kind, samples),
        Input::Moves(moves) => {
            for m in moves {
                watch.moved(m.id, &m.samples);
            }
            None
        }
        Input::Move(id, samples) => {
            watch.moved(*id, samples);
            None
        }
        Input::Up(id, samples) => watch.up(*id, samples),
        Input::CancelOne(id) => watch.taken_back(*id),
        Input::Cancel => watch.called_off(),
        Input::Pointers(ids) => watch.pointers(ids),
        Input::Tick(_) | Input::Told(_) => return,
    };
    let Some(how) = ended else { return };
    let line = watch.told(Instant::now(), false);
    drop(watch);
    if how != End::Lift {
        crate::trail::note_named(crate::trail::Act::StrokeCut, crate::trail::Name::of(how.said()), [0; 3]);
    }
    if let Some(line) = line {
        log::info!(target: "strokes", "{line}");
    }
}

/// Logs what odd strokes wait to be told, now; never waits for the watch (see
/// [`crate::trail::write_unwritten`]).
pub(crate) fn tell_now() {
    let mut watch = match WATCH.try_lock() {
        Ok(w) => w,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    let line = watch.told(Instant::now(), true);
    drop(watch);
    if let Some(line) = line {
        log::info!(target: "strokes", "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: f32, pressure: f32) -> PenSample {
        PenSample { x, y: 10.0, pressure, tilt: 0.0, orientation: 0.0, time_ms: 0.0, roll: 0.0 }
    }

    /// A pen's stroke: down, `moves` samples along x, up.
    fn stroke(w: &mut StrokeWatch, id: u64, moves: usize, pressure: f32) -> Option<End> {
        w.down(id, PointerKind::Stylus, &[s(0.0, pressure)]);
        for i in 0..moves {
            w.moved(id, &[s(i as f32 * 3.0, pressure)]);
        }
        w.up(id, &[s(moves as f32 * 3.0, pressure)])
    }

    /// A pen tapped once or twice is nothing odd; three dots of one sample in a row (a tablet's
    /// driver losing its packets) are, and the row is counted as it goes on.
    #[test]
    fn a_row_of_one_sample_dots_is_odd() {
        let mut w = StrokeWatch::new();
        let dot = |w: &mut StrokeWatch, id| {
            w.down(id, PointerKind::Stylus, &[s(5.0, 0.4)]);
            w.up(id, &[s(5.5, 0.4)])
        };
        assert_eq!(dot(&mut w, 1), Some(End::Lift));
        dot(&mut w, 2);
        assert_eq!(w.odd().dots, 0, "two taps");
        stroke(&mut w, 3, 20, 0.5);
        dot(&mut w, 4);
        dot(&mut w, 5);
        assert_eq!(w.odd().dots, 0, "the stroke between began the row again");
        dot(&mut w, 6);
        assert_eq!((w.odd().dots, w.odd().longest_dots), (3, 3));
        for id in 7..12 {
            dot(&mut w, id);
        }
        assert_eq!((w.odd().dots, w.odd().longest_dots, w.odd().strokes), (8, 8, 11));
        let line = w.told(Instant::now(), false).unwrap();
        assert!(line.contains("of 11 pen strokes: 8 were dots of one sample in a row (the longest row 8)"), "{line}");
    }

    /// A stroke ended by the system, by a palm taken back, or with its lift lost (the pointer gone,
    /// or the next press come first) is counted by how.
    #[test]
    fn strokes_ended_without_a_lift_are_counted_by_how() {
        let mut w = StrokeWatch::new();
        w.down(1, PointerKind::Stylus, &[s(0.0, 0.5)]);
        w.moved(1, &[s(4.0, 0.5)]);
        assert_eq!(w.called_off(), Some(End::CalledOff));
        w.down(2, PointerKind::Stylus, &[s(0.0, 0.5)]);
        assert_eq!(w.taken_back(9), None, "another pointer");
        assert_eq!(w.taken_back(2), Some(End::TakenBack));
        w.down(3, PointerKind::Stylus, &[s(0.0, 0.5)]);
        assert_eq!(w.pointers(&[3]), None, "still down");
        assert_eq!(w.pointers(&[]), Some(End::LiftLost));
        // a press with no lift: the next press comes
        w.down(4, PointerKind::Mouse, &[s(0.0, 1.0)]);
        assert_eq!(w.down(5, PointerKind::Mouse, &[s(0.0, 1.0)]), Some(End::LiftLost));
        assert_eq!(w.up(5, &[s(1.0, 1.0)]), Some(End::Lift));
        let odd = w.odd();
        assert_eq!((odd.called_off, odd.taken_back, odd.lift_lost, odd.strokes), (1, 1, 2, 3));
        let line = w.told(Instant::now(), false).unwrap();
        assert!(
            line.contains(
                "4 ended without a lift (1 called off by the system, 1 taken back as a palm, 2 whose lift never came)"
            ),
            "{line}"
        );
    }

    /// A mouse pressed during a pen's stroke is odd; a finger landing then (a hand resting) is
    /// told with it but isn't odd by itself; a finger's own touches aren't watched.
    #[test]
    fn a_mouse_in_a_pen_stroke_is_odd_and_a_finger_is_told() {
        let mut w = StrokeWatch::new();
        w.down(1, PointerKind::Stylus, &[s(0.0, 0.5)]);
        assert_eq!(w.down(2, PointerKind::Finger, &[s(50.0, 1.0)]), None);
        assert!(w.told(Instant::now(), false).is_none(), "a hand isn't odd");
        assert_eq!(w.down(3, PointerKind::Mouse, &[s(60.0, 1.0)]), None);
        w.moved(1, &[s(9.0, 0.5)]);
        assert_eq!(w.up(1, &[s(10.0, 0.5)]), Some(End::Lift));
        assert_eq!((w.odd().mouse_in_pen, w.odd().finger_in_pen), (1, 1));
        let line = w.told(Instant::now(), false).unwrap();
        assert!(line.contains("1 had a mouse pressed during them") && line.contains("1 had a finger land"), "{line}");
        // a finger's own stroke and lift: nothing watched, nothing counted
        assert_eq!(w.down(4, PointerKind::Finger, &[s(0.0, 1.0)]), None);
        assert_eq!(w.up(4, &[s(30.0, 1.0)]), None);
        assert_eq!(w.odd(), Odd::default());
    }

    /// A pen's pressure at 0, or at 1, all through a stroke long enough to tell is odd; a short
    /// one, or one whose pressure moves, isn't.
    #[test]
    fn a_pressure_stuck_at_0_or_1_is_odd() {
        let mut w = StrokeWatch::new();
        stroke(&mut w, 1, 3, 0.0);
        stroke(&mut w, 2, 20, 0.6);
        assert!(!w.odd().any());
        stroke(&mut w, 3, 20, 0.0);
        stroke(&mut w, 4, 20, 1.0);
        stroke(&mut w, 5, 20, 1.0);
        assert_eq!((w.odd().stuck_at_0, w.odd().stuck_at_1), (1, 2));
        let line = w.told(Instant::now(), false).unwrap();
        assert!(line.contains("1 had their pressure stuck at 0 and 2 at 1 all through"), "{line}");
    }

    /// The first odd stroke is told at once; after it, at most once each [`TELL_EVERY`], for all
    /// since: a thousand odd strokes in a minute make one line. Told now when the log is shared.
    #[test]
    fn odd_strokes_are_told_at_most_once_a_minute() {
        let mut w = StrokeWatch::new();
        let t0 = Instant::now();
        let mut lines = Vec::new();
        for i in 0..1000u64 {
            w.down(i, PointerKind::Stylus, &[s(0.0, 0.5)]);
            w.called_off();
            let now = t0 + Duration::from_millis(i * 50);
            lines.extend(w.told(now, false));
        }
        // 50 s: the first at once, the rest held
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("1 ended without a lift"), "{}", lines[0]);
        assert!(w.told(t0 + Duration::from_secs(55), false).is_none());
        let next = w.told(t0 + Duration::from_secs(61), false).unwrap();
        assert!(next.starts_with("odd strokes in the last 61 s, of 999 pen strokes: 999 ended"), "{next}");
        // nothing new: nothing said, even when asked now
        assert!(w.told(t0 + Duration::from_secs(200), true).is_none());
        w.down(5000, PointerKind::Stylus, &[s(0.0, 0.5)]);
        w.called_off();
        assert!(w.told(t0 + Duration::from_secs(62), false).is_none(), "within the minute");
        assert!(w.told(t0 + Duration::from_secs(62), true).is_some(), "the log shared: now");
    }

    /// Watching costs a few comparisons a sample, nothing logged: a long stroke's samples go
    /// through in well under a microsecond each.
    #[test]
    fn watching_a_sample_costs_next_to_nothing() {
        let mut w = StrokeWatch::new();
        let samples: Vec<PenSample> = (0..4).map(|i| s(i as f32, 0.5)).collect();
        const N: u32 = 250_000;
        w.down(1, PointerKind::Stylus, &samples);
        let t = Instant::now();
        for _ in 0..N {
            w.moved(1, &samples);
        }
        let each = t.elapsed() / (N * 4);
        eprintln!("a sample watched in {each:?}");
        assert!(each < Duration::from_nanos(200), "{each:?}");
    }
}
