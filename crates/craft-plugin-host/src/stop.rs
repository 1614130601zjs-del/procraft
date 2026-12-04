//! Why a plugin stopped, or never ran: each stays on its card, in plain words, the same in every
//! app.

use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::runtime::{Error, ErrorKind};

/// Why a plugin stopped, or never ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stop {
    /// It ran out of its steps or its time.
    TooSlow,
    /// It trapped, or the engine or the app's code under it panicked.
    Crashed,
    /// It asked for more memory, or more tables or instances, than it may have.
    Memory,
    /// It answered something that makes no sense (a length past its memory, a number out of range).
    Nonsense,
    /// Its files don't hold up: a module that doesn't load, or lacks what it is called by.
    Damaged,
    /// What it was doing was no longer wanted (an import's Cancel): nothing wrong with it.
    Cancelled,
}

impl Stop {
    /// What its card says.
    pub fn text(self) -> &'static str {
        match self {
            Stop::TooSlow => "Switched off: it took too long.",
            Stop::Crashed => "Switched off: it crashed.",
            Stop::Memory => "Switched off: it asked for too much memory.",
            Stop::Nonsense => "Switched off: it gave an answer that makes no sense.",
            Stop::Damaged => "Can't run: its files don't hold up.",
            Stop::Cancelled => "Stopped: what it was doing was cancelled.",
        }
    }

    /// What an engine's error means for the plugin. Its imports checked before it ran, all that can
    /// keep a module from starting is the caps.
    pub fn of(error: &Error) -> Stop {
        match error.kind() {
            ErrorKind::OutOfFuel | ErrorKind::OutOfTime => Stop::TooSlow,
            ErrorKind::Cancelled => Stop::Cancelled,
            ErrorKind::Memory | ErrorKind::Instantiation => Stop::Memory,
            _ => Stop::Crashed,
        }
    }
}

/// `run`, a panic in an engine or in the app's code under it counting as a crash of the plugin.
pub fn guarded<T>(run: impl FnOnce() -> Result<T, Stop>) -> Result<T, Stop> {
    catch_unwind(AssertUnwindSafe(run)).unwrap_or(Err(Stop::Crashed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_stop_says_something_of_its_own_and_a_panic_is_a_crash() {
        let all = [Stop::TooSlow, Stop::Crashed, Stop::Memory, Stop::Nonsense, Stop::Damaged, Stop::Cancelled];
        let texts: std::collections::BTreeSet<&str> = all.iter().map(|s| s.text()).collect();
        assert_eq!(texts.len(), all.len());
        let crashed: Result<(), Stop> = guarded(|| panic!("in the app's code"));
        assert_eq!(crashed, Err(Stop::Crashed));
        assert_eq!(guarded(|| Ok::<_, Stop>(3)), Ok(3));
    }
}
