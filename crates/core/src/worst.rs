//! The worst moments of the run so far, told together when the app goes to the background, closes
//! or crashes, or its log is shared: the [`KEPT`] slowest canvas frames and waits of the app's
//! thread (its input held up), each with when it was (the log's time, to find its own line) and
//! what the app was doing (the brush, the canvas, the zoom, the filters run, the device's heat).
//! A long session's log then says at its end what was worst, however far back.
//!
//! Only moments of at least [`WORTH`] are looked at, and what the app was doing is worked out
//! only for one that makes the [`KEPT`] slowest (see the test of its cost). A summary is told only
//! when a moment came since the last.

use std::time::Duration;

/// How many moments are kept.
pub(crate) const KEPT: usize = 5;
/// A frame or a wait this long or longer is a moment.
pub(crate) const WORTH: Duration = Duration::from_millis(50);

/// A moment: how long, what it was, when (ms after the log began) and what the app was doing.
struct Moment {
    ms: u64,
    what: &'static str,
    at: u64,
    doing: String,
}

/// The worst moments so far, the slowest first, and whether one came since the last told.
pub(crate) struct Worst {
    kept: Vec<Moment>,
    new: bool,
}

impl Worst {
    pub(crate) const fn new() -> Worst {
        Worst { kept: Vec::new(), new: false }
    }

    /// A moment `ms` long of `what` at `at` (ms after the log began); `doing` worked out only if it
    /// is kept. Whether it was.
    pub(crate) fn offer(&mut self, ms: u64, what: &'static str, at: u64, doing: impl FnOnce() -> String) -> bool {
        if self.kept.len() >= KEPT && self.kept.last().is_some_and(|least| ms <= least.ms) {
            return false;
        }
        if self.kept.len() >= KEPT {
            self.kept.pop();
        }
        let place = self.kept.iter().position(|m| m.ms < ms).unwrap_or(self.kept.len());
        self.kept.insert(place, Moment { ms, what, at, doing: doing() });
        self.new = true;
        true
    }

    /// The summary to log (`why`: as what happens), if a moment came since the last told.
    pub(crate) fn told(&mut self, why: &str) -> Option<String> {
        if !self.new || self.kept.is_empty() {
            return None;
        }
        self.new = false;
        let mut said = format!("the {} slowest moments so far this run, the slowest first ({why}):", self.kept.len());
        for m in &self.kept {
            said.push_str(&format!("\n    {} ms, {} at [{} ms]{}", m.ms, m.what, m.at, m.doing));
        }
        Some(said)
    }
}

#[cfg(not(test))]
static WORST: std::sync::Mutex<Worst> = std::sync::Mutex::new(Worst::new());

// (in the tests, each thread's own: another test's slow frames never reach a test's summary)
#[cfg(test)]
thread_local! {
    #[allow(clippy::missing_const_for_thread_local)]
    static WORST: std::cell::RefCell<Worst> = const { std::cell::RefCell::new(Worst::new()) };
}

/// `f` with the moments, if they are free now (never waits: a crash may have stopped a thread
/// holding them).
fn with_worst<T>(f: impl FnOnce(&mut Worst) -> T) -> Option<T> {
    #[cfg(not(test))]
    {
        match WORST.try_lock() {
            Ok(mut w) => Some(f(&mut w)),
            Err(std::sync::TryLockError::Poisoned(p)) => Some(f(&mut p.into_inner())),
            Err(std::sync::TryLockError::WouldBlock) => None,
        }
    }
    #[cfg(test)]
    {
        WORST.with(|w| Some(f(&mut w.borrow_mut())))
    }
}

/// A canvas frame or a wait (`what`) took `took`: kept if it is among the slowest, with what the
/// app was doing (`doing`, begun `; `).
pub(crate) fn offer(took: Duration, what: &'static str, doing: impl FnOnce() -> String) {
    if took < WORTH {
        return;
    }
    let ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
    let at = crate::app_log::log_ms();
    with_worst(|w| w.offer(ms, what, at, doing));
}

/// Logs the worst moments (`why`: as what happens), if one came since they were last told.
pub(crate) fn tell(why: &str) {
    if let Some(said) = with_worst(|w| w.told(why)).flatten() {
        log::info!(target: "worst", "{said}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The slowest are kept in order, the quickest let go past five, what the app was doing worked
    /// out only for those kept; the summary is told once for each moment new since.
    #[test]
    fn the_worst_moments_are_kept_slowest_first_and_told_once() {
        let mut w = Worst::new();
        assert_eq!(w.told("as the log is shared"), None);
        let mut worked = 0;
        for (ms, at) in [(120, 1000), (812, 2000), (64, 3000), (300, 4000), (250, 5000), (90, 6000)] {
            w.offer(ms, "a canvas frame", at, || {
                worked += 1;
                format!("; frame {ms}")
            });
        }
        assert_eq!(worked, 6);
        // quicker than all five kept: not worked out
        assert!(!w.offer(70, "a canvas frame", 7000, unreachable_doing));
        assert!(w.offer(1500, "the app's thread kept from input", 8000, || {
            "; the last action noted: tool: Brush".to_owned()
        }));
        assert_eq!(
            w.told("the app went to the background").as_deref(),
            Some(
                "the 5 slowest moments so far this run, the slowest first (the app went to the background):\n    \
                 1500 ms, the app's thread kept from input at [8000 ms]; the last action noted: tool: Brush\n    \
                 812 ms, a canvas frame at [2000 ms]; frame 812\n    300 ms, a canvas frame at [4000 ms]; frame 300\n    \
                 250 ms, a canvas frame at [5000 ms]; frame 250\n    120 ms, a canvas frame at [1000 ms]; frame 120"
            )
        );
        assert_eq!(w.told("the app closed"), None, "nothing new since");
        w.offer(130, "a canvas frame", 9000, String::new);
        assert!(w.told("the app closed").is_some_and(|s| s.contains("130 ms, a canvas frame at [9000 ms]")));
    }

    fn unreachable_doing() -> String {
        panic!("worked out for a moment not kept")
    }

    /// Through the app's door: a frame under [`WORTH`] isn't looked at, a slow one is told with
    /// the log's time.
    #[test]
    fn a_slow_frame_is_offered_and_told() {
        with_worst(|w| *w = Worst::new());
        offer(Duration::from_millis(49), "a canvas frame", unreachable_doing);
        offer(Duration::from_millis(900), "a canvas frame", || "; brush \"Ink\"".to_owned());
        let said = with_worst(|w| w.told("as the log is shared")).flatten().unwrap();
        assert!(said.starts_with("the 1 slowest moments so far this run, the slowest first (as the log is shared):\n    900 ms, a canvas frame at ["), "{said}");
        assert!(said.ends_with(" ms]; brush \"Ink\""), "{said}");
        with_worst(|w| *w = Worst::new());
    }

    /// Offering a frame costs well under a microsecond (a debug build), whether it is quicker than
    /// [`WORTH`] or slower but not among the slowest.
    #[test]
    fn offering_a_frame_costs_next_to_nothing() {
        with_worst(|w| *w = Worst::new());
        for _ in 0..KEPT {
            offer(Duration::from_secs(9), "a canvas frame", String::new);
        }
        const FRAMES: u32 = 50_000;
        let mut fastest = f64::MAX;
        for _ in 0..5 {
            let began = std::time::Instant::now();
            for i in 0..FRAMES {
                let took = Duration::from_millis(if i % 2 == 0 { 8 } else { 120 });
                offer(took, "a canvas frame", String::new);
            }
            fastest = fastest.min(began.elapsed().as_secs_f64() * 1e6 / f64::from(FRAMES));
        }
        println!("offering a frame: {fastest:.3} µs");
        assert!(fastest < 1.0, "{fastest:.3} µs");
        with_worst(|w| *w = Worst::new());
    }
}
