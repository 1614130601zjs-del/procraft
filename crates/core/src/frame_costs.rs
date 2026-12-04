//! What took a slow frame's time besides its own drawing, told at the end of its line in the log:
//! the filters its renders ran (an adjustment, a plugin's filter, liquify, a filter layer: see
//! procraft-gpu's `filter_times`), and the plugins' calls that ran while it was drawn (a hook, a
//! plugin's code starting).
//!
//! The calls are kept in a ring of [`CALLS_KEPT`] as they end: those under [`CALL_LEAST`] are
//! passed by unkept, and what a call was is copied only when it is kept (see the test of its cost).
//! Up to [`NAMED_MOST`] filters and kinds of call are named, the slowest first; the rest are
//! counted with their time.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// The most plugin calls kept.
pub(crate) const CALLS_KEPT: usize = 64;
/// A plugin call this quick is not kept.
pub(crate) const CALL_LEAST: Duration = Duration::from_millis(1);
/// The most filters, and kinds of call, a line names.
const NAMED_MOST: usize = 5;

/// A plugin's call: when it ended, how long it took, the plugin and what it was.
struct Call {
    ended: Instant,
    took: Duration,
    id: String,
    what: String,
}

#[cfg(not(test))]
static CALLS: std::sync::Mutex<VecDeque<Call>> = std::sync::Mutex::new(VecDeque::new());

// (in the tests, each thread's own: another test's plugins never reach a test's line)
#[cfg(test)]
thread_local! {
    #[allow(clippy::missing_const_for_thread_local)]
    static CALLS: std::cell::RefCell<VecDeque<Call>> = const { std::cell::RefCell::new(VecDeque::new()) };
}

fn with_calls<T>(f: impl FnOnce(&mut VecDeque<Call>) -> T) -> T {
    #[cfg(not(test))]
    {
        f(&mut CALLS.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }
    #[cfg(test)]
    {
        CALLS.with(|calls| f(&mut calls.borrow_mut()))
    }
}

/// Plugin `id`'s `what` (a hook, its code starting) took `took`, ending now.
pub(crate) fn plugin_called(id: &str, what: &str, took: Duration) {
    if took < CALL_LEAST {
        return;
    }
    let call = Call { ended: Instant::now(), took, id: id.to_owned(), what: what.to_owned() };
    with_calls(|calls| {
        if calls.len() >= CALLS_KEPT {
            calls.pop_front();
        }
        calls.push_back(call);
    });
}

/// `x` ms for the log: to a tenth under 10, whole from there.
fn ms(d: Duration) -> String {
    let x = d.as_secs_f32() * 1000.0;
    if x < 10.0 { format!("{x:.1}") } else { format!("{x:.0}") }
}

/// `items` (a name, a time, how many) named slowest first, up to [`NAMED_MOST`], the rest counted.
fn named(mut items: Vec<(String, Duration, u32)>, each: &str) -> String {
    items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut said: Vec<String> =
        items
            .iter()
            .take(NAMED_MOST)
            .map(|(name, took, n)| {
                if *n > 1 {
                    format!("{name} {} ms ({n} {each})", ms(*took))
                } else {
                    format!("{name} {} ms", ms(*took))
                }
            })
            .collect();
    let rest = items.get(NAMED_MOST..).unwrap_or_default();
    if !rest.is_empty() {
        let took = rest.iter().map(|(_, t, _)| *t).sum::<Duration>();
        said.push(format!("and {} more ({} ms)", rest.len(), ms(took)));
    }
    said.join(", ")
}

/// `times` gathered by name: the time of each in all, and how many times it ran.
fn gathered<'a>(times: impl Iterator<Item = (String, Duration)> + 'a) -> Vec<(String, Duration, u32)> {
    let mut by: Vec<(String, Duration, u32)> = Vec::new();
    for (name, took) in times {
        match by.iter_mut().find(|(n, _, _)| *n == name) {
            Some((_, t, n)) => {
                *t = t.saturating_add(took);
                *n = n.saturating_add(1);
            }
            None => by.push((name, took, 1)),
        }
    }
    by
}

/// What a slow frame's line says of the filters its renders ran (`times`, see
/// `procraft_gpu::take_filter_times`): `; filters run: adjustment Blur 45 ms, ...`; nothing for
/// none.
pub(crate) fn filters_said(times: &[(String, Duration)]) -> String {
    if times.is_empty() {
        return String::new();
    }
    format!("; filters run: {}", named(gathered(times.iter().cloned()), "runs"))
}

/// What a slow frame's line says of the plugins' calls that ran (in part) between `from` and `to`:
/// `; plugin calls meanwhile: bob.sync "its StrokeKept hook" 40 ms (2 calls), ...`; nothing for
/// none.
pub(crate) fn calls_during(from: Instant, to: Instant) -> String {
    let calls = with_calls(|calls| {
        gathered(
            calls
                .iter()
                .filter(|c| c.ended >= from && c.ended.checked_sub(c.took).is_none_or(|began| began <= to))
                .map(|c| (format!("{} {:?}", c.id, c.what), c.took))
                .collect::<Vec<_>>()
                .into_iter(),
        )
    });
    if calls.is_empty() {
        return String::new();
    }
    format!("; plugin calls meanwhile: {}", named(calls, "calls"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forget() {
        with_calls(VecDeque::clear);
    }

    /// Filters are named slowest first, the same one gathered with how many times it ran, past five
    /// counted with their time; times under 10 ms show tenths.
    #[test]
    fn a_slow_frame_names_the_filters_it_ran() {
        let us = Duration::from_micros;
        assert_eq!(filters_said(&[]), "");
        let times: Vec<(String, Duration)> = [
            ("adjustment Blur", us(45_000)),
            ("filter layer bob.glow", us(6_000)),
            ("filter layer bob.glow", us(6_400)),
            ("liquify", us(800)),
            ("a", us(100)),
            ("b", us(160)),
            ("c", us(50)),
            ("d", us(70)),
        ]
        .into_iter()
        .map(|(n, t)| (n.to_owned(), t))
        .collect();
        assert_eq!(
            filters_said(&times),
            "; filters run: adjustment Blur 45 ms, filter layer bob.glow 12 ms (2 runs), liquify 0.8 ms, b 0.2 ms, \
             a 0.1 ms, and 2 more (0.1 ms)"
        );
    }

    /// The calls that overlap the frame are named (what each was quoted), gathered by plugin and
    /// what; calls before the frame, after it, or too quick to keep are not; the ring stays bounded.
    #[test]
    fn a_slow_frame_names_the_plugin_calls_meanwhile() {
        forget();
        let before = Instant::now();
        plugin_called("bob.sync", "its StrokeKept hook", Duration::from_millis(40));
        plugin_called("jane.timer", "starting its code", Duration::from_millis(30));
        plugin_called("jane.timer", "starting its code", Duration::from_millis(2));
        plugin_called("quick.one", "its Tick hook", Duration::from_micros(900));
        let after = Instant::now();
        assert_eq!(
            calls_during(before, after),
            "; plugin calls meanwhile: bob.sync \"its StrokeKept hook\" 40 ms, jane.timer \"starting its code\" 32 ms \
             (2 calls)"
        );
        // a frame after them all: none
        let later = after + Duration::from_secs(1);
        assert_eq!(calls_during(later, later + Duration::from_millis(5)), "");
        for i in 0..CALLS_KEPT * 2 {
            plugin_called("many", &format!("call {i}"), Duration::from_millis(2));
        }
        assert_eq!(with_calls(|c| c.len()), CALLS_KEPT);
        forget();
    }

    /// A call passed by costs well under a microsecond, one kept well under ten (a debug build).
    #[test]
    fn noting_a_plugin_call_costs_next_to_nothing() {
        forget();
        const CALLS: u32 = 20_000;
        let time = |took: Duration| {
            let mut fastest = f64::MAX;
            for _ in 0..5 {
                let began = Instant::now();
                for _ in 0..CALLS {
                    plugin_called("bob.sync", "its StrokeKept hook", took);
                }
                fastest = fastest.min(began.elapsed().as_secs_f64() * 1e6 / f64::from(CALLS));
            }
            fastest
        };
        let passed = time(Duration::from_micros(10));
        let kept = time(Duration::from_millis(3));
        println!("a plugin call noted: {passed:.3} µs passed by, {kept:.3} µs kept");
        assert!(passed < 1.0, "{passed:.3} µs");
        assert!(kept < 10.0, "{kept:.3} µs");
        forget();
    }
}
