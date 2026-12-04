//! The filters this thread's renders ran (an adjustment, a plugin's filter, liquify, a filter
//! layer composited) and the time each took on the processor, for a slow frame's line in the log:
//! the frame takes them once drawn (see [`take_filter_times`]). The time is what setting the
//! filter's work up took here; the GPU's own time at it shows in the frame's wait for the GPU.
//!
//! Kept per thread (a frame's renders run on the thread that draws it), at most [`MOST`], the
//! quickest let go first; recording one costs a clock read either side and a push (see the test
//! of its cost).

use std::cell::RefCell;
use std::time::{Duration, Instant};

/// The most filter runs kept between two frames.
pub const MOST: usize = 64;

thread_local! {
    #[allow(clippy::missing_const_for_thread_local)]
    static TIMES: RefCell<Vec<(String, Duration)>> = const { RefCell::new(Vec::new()) };
}

/// Filter `name` ran, taking `took`.
pub(crate) fn record(name: impl FnOnce() -> String, took: Duration) {
    TIMES.with(|times| {
        let mut times = times.borrow_mut();
        if times.len() >= MOST {
            let quickest = times.iter().enumerate().min_by_key(|(_, (_, t))| *t).map(|(i, (_, t))| (i, *t));
            match quickest {
                Some((i, t)) if t < took => {
                    times.swap_remove(i);
                }
                _ => return,
            }
        }
        times.push((name(), took));
    });
}

/// Runs `f`, recording it as filter `name`.
pub(crate) fn timed<T>(name: impl FnOnce() -> String, f: impl FnOnce() -> T) -> T {
    let began = Instant::now();
    let out = f();
    record(name, began.elapsed());
    out
}

/// The filters this thread's renders ran since the last call, and the time each took.
pub fn take_filter_times() -> Vec<(String, Duration)> {
    TIMES.with(|times| std::mem::take(&mut *times.borrow_mut()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is recorded is taken once; past [`MOST`] the quickest go first.
    #[test]
    fn filter_runs_are_kept_to_the_slowest_and_taken_once() {
        let _ = take_filter_times();
        let n = timed(|| "Gaussian blur".to_owned(), || 7);
        assert_eq!(n, 7);
        let taken = take_filter_times();
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].0, "Gaussian blur");
        assert!(take_filter_times().is_empty());
        for i in 0..MOST + 10 {
            record(|| format!("f{i}"), Duration::from_micros(i as u64));
        }
        let kept = take_filter_times();
        assert_eq!(kept.len(), MOST);
        assert!(kept.iter().all(|(_, t)| *t >= Duration::from_micros(10)), "the quickest let go");
        // (a quicker one than all kept is not)
        for i in 0..MOST {
            record(|| format!("g{i}"), Duration::from_millis(5));
        }
        record(|| "quick".to_owned(), Duration::from_micros(1));
        assert!(!take_filter_times().iter().any(|(n, _)| n == "quick"));
    }

    /// Timing a filter's run costs well under 2 µs (a debug build), name and all.
    #[test]
    fn timing_a_filter_costs_next_to_nothing() {
        const RUNS: u32 = 20_000;
        let mut fastest = f64::MAX;
        for _ in 0..5 {
            let began = Instant::now();
            for i in 0..RUNS {
                timed(|| "Gaussian blur".to_owned(), || i);
                if i % 16 == 0 {
                    let _ = take_filter_times();
                }
            }
            fastest = fastest.min(began.elapsed().as_secs_f64() * 1e6 / f64::from(RUNS));
        }
        println!("timing a filter's run: {fastest:.3} µs");
        assert!(fastest < 2.0, "{fastest:.3} µs");
    }
}
