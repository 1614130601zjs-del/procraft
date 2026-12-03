//! The side bar's Undo and Redo while held: let go sooner than [`BUTTON_HOLD`] a press was a tap,
//! done once as it is let go; held that long the button does it again every [`BUTTON_EVERY`]
//! until let go, and letting go then does nothing more.

/// How long a press is held before the button repeats, seconds.
pub const BUTTON_HOLD: f64 = 0.2;
/// How often it repeats from then, seconds (the first one this long after [`BUTTON_HOLD`]).
pub const BUTTON_EVERY: f64 = 0.05;

/// How many times a button still held after `held` seconds has repeated so far.
#[uniffi::export]
pub fn button_repeats(held: f64) -> u32 {
    if held.is_nan() || held < BUTTON_HOLD {
        return 0;
    }
    // (a hair over, so a repeat due exactly then isn't lost to rounding)
    ((held - BUTTON_HOLD) / BUTTON_EVERY + 1e-6).floor() as u32
}

/// Whether a press let go after `held` seconds was a tap: done once, as it is let go.
#[uniffi::export]
pub fn button_tapped(held: f64) -> bool {
    held.is_nan() || held < BUTTON_HOLD
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_let_go_soon_is_a_tap_and_held_it_repeats_every_twentieth_of_a_second() {
        // a tap: done once as it is let go, nothing while held
        assert!(button_tapped(0.0) && button_tapped(0.15) && button_tapped(0.199));
        assert_eq!(button_repeats(0.199), 0);
        // held: nothing more as it is let go, and the first repeat 0.25 s after the press
        assert!(!button_tapped(0.2) && !button_tapped(3.0));
        assert_eq!(button_repeats(0.2), 0);
        assert_eq!(button_repeats(0.249), 0);
        assert_eq!(button_repeats(0.25), 1);
        assert_eq!(button_repeats(0.3), 2);
        // a second held: 16 steps (20 a second after the hold)
        assert_eq!(button_repeats(1.0), 16);
        assert_eq!(button_repeats(2.2), 40);
        // nonsense times never repeat
        assert_eq!(button_repeats(f64::NAN), 0);
        assert_eq!(button_repeats(-1.0), 0);
        assert!(button_tapped(f64::NAN));
    }
}
