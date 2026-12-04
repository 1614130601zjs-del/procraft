//! Who holds a lock, and since when. A call that waits on one a long time (the app's own thread
//! waiting on the canvas would freeze the interface) says in the log what held it, on which thread
//! and for how long, so a log shared after a freeze names its cause.

use std::panic::Location;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A wait on a lock longer than this goes in the log, with what held it.
pub(crate) const LONG_WAIT: Duration = Duration::from_secs(1);

#[cfg(test)]
std::thread_local! {
    /// How many times this thread has taken a lock told to a [`Holder`] (the canvas's): for the
    /// tests' look at what the app's thread takes.
    pub(crate) static TAKEN_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Where a lock was last taken, on which thread, and when.
#[derive(Default)]
pub(crate) struct Holder {
    last: parking_lot::Mutex<Option<Taken>>,
}

#[derive(Clone)]
struct Taken {
    at: &'static Location<'static>,
    thread: Arc<str>,
    since: Instant,
}

impl Holder {
    /// The lock was just taken at `at`, on this thread.
    pub(crate) fn took(&self, at: &'static Location<'static>) {
        #[cfg(test)]
        TAKEN_HERE.with(|n| n.set(n.get() + 1));
        let thread = THREAD.with(Arc::clone);
        *self.last.lock() = Some(Taken { at, thread, since: Instant::now() });
    }

    /// How long ago the lock was last taken (not knowing whether it has been let go since).
    pub(crate) fn taken_ago(&self) -> Option<Duration> {
        self.last.lock().as_ref().map(|t| t.since.elapsed())
    }

    /// The thread that took the lock last (the tests put a wait on it down to that thread).
    #[cfg(test)]
    pub(crate) fn thread(&self) -> Option<Arc<str>> {
        self.last.lock().as_ref().map(|t| Arc::clone(&t.thread))
    }

    /// Who took the lock last, where and how long ago, as the log says it.
    pub(crate) fn said(&self) -> String {
        match self.last.lock().clone() {
            Some(t) => format!("taken at {} on {} {} ms before", place(t.at), t.thread, t.since.elapsed().as_millis()),
            None => "not taken yet".to_owned(),
        }
    }
}

/// `at` as the log says it: the file in the crate and the line.
pub(crate) fn place(at: &Location<'_>) -> String {
    let file = at.file().rsplit(['/', '\\']).next().unwrap_or(at.file());
    format!("{file}:{}", at.line())
}

std::thread_local! {
    /// This thread's name, read once.
    static THREAD: Arc<str> = Arc::from(thread_name());
}

#[cfg(test)]
std::thread_local! {
    /// This thread's longest wait on the canvas since it was last taken (see [`take_longest_wait`]).
    static LONGEST: std::cell::Cell<Option<(Duration, &'static Location<'static>)>> = const { std::cell::Cell::new(None) };
}

/// This thread waited `long` for the canvas at `at` (kept for the tests' look at what the app's
/// thread waits on: see [`take_longest_wait`]).
#[cfg_attr(not(test), allow(unused_variables))]
pub(crate) fn waited(at: &'static Location<'static>, long: Duration) {
    #[cfg(test)]
    LONGEST.with(|most| {
        if most.get().is_none_or(|(was, _)| long > was) {
            most.set(Some((long, at)));
        }
    });
}

/// This thread's longest wait on the canvas since this was last asked, and where it waited.
#[cfg(test)]
pub(crate) fn take_longest_wait() -> Option<(Duration, &'static Location<'static>)> {
    LONGEST.with(std::cell::Cell::take)
}

/// The calling thread's name, as the log says it: the system's name for it where there is one
/// (the app's own thread, which Rust didn't start, has no name of Rust's).
pub(crate) fn thread_name() -> String {
    #[cfg(any(target_os = "android", target_os = "linux"))]
    if let Ok(name) = std::fs::read_to_string("/proc/thread-self/comm")
        && !name.trim().is_empty()
    {
        return name.trim().to_owned();
    }
    let t = std::thread::current();
    t.name().map_or_else(|| format!("{:?}", t.id()), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_holder_says_where_and_on_which_thread_the_lock_was_taken() {
        let h = Holder::default();
        assert_eq!(h.said(), "not taken yet");
        std::thread::Builder::new()
            .name("taker".into())
            .spawn({
                let h = std::sync::Arc::new(h);
                move || {
                    h.took(Location::caller());
                    let said = h.said();
                    assert!(said.starts_with("taken at held.rs:"), "{said}");
                    assert!(said.contains(" on taker "), "{said}");
                    assert!(said.ends_with(" ms before"), "{said}");
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
