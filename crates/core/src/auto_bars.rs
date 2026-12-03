//! Automatic Full Screen (Gesture controls › Full Screen): while a stroke is laid the top bar and
//! the side bar step aside, if they cover any of the canvas on the screen; once no stroke has been
//! laid for the delay set (0.66 s at first) they come back. Bars hidden by hand are left alone.

/// What Automatic Full Screen does to the bars now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum BarsStep {
    Stay,
    Hide,
    Show,
}

/// What Automatic Full Screen does now: `on` (its switch); whether touches lay a stroke
/// (`painting`, [`crate::CanvasSession::laying_stroke`]); whether the bars show (`shown`) and,
/// hidden, whether it hid them (`hid_them`); whether they cover any of the canvas on the screen
/// (`cover`); and how long it is since a stroke was last laid (`idle`, seconds) against the
/// `delay` set (seconds). Bars it hid come back even if the switch was turned off meanwhile.
#[uniffi::export]
pub fn auto_bars_step(
    on: bool,
    painting: bool,
    shown: bool,
    hid_them: bool,
    cover: bool,
    idle: f64,
    delay: f64,
) -> BarsStep {
    if painting {
        return if on && shown && cover { BarsStep::Hide } else { BarsStep::Stay };
    }
    if !shown && hid_them && idle >= delay.max(0.0) { BarsStep::Show } else { BarsStep::Stay }
}

/// Whether the bars, at `top` (the top bar's height from the window's top) and `side` (the side
/// bar's box: left, top, right, bottom), cover any of `canvas` (the canvas's box on the window,
/// left, top, right, bottom), all in the same units.
#[uniffi::export]
pub fn bars_cover_canvas(canvas: Vec<f32>, top: f32, side: Vec<f32>) -> bool {
    let &[l, t, r, b] = canvas.as_slice() else { return false };
    let meets = |o: &[f32]| matches!(o, [ol, ot, or, ob] if l < *or && *ol < r && t < *ob && *ot < b);
    meets(&[f32::MIN, f32::MIN, f32::MAX, top]) || meets(&side)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_step_aside_while_a_stroke_is_laid_and_come_back_after_the_delay() {
        let delay = 0.66;
        // a stroke begins with the bars over the canvas: they hide
        assert_eq!(auto_bars_step(true, true, true, false, true, 0.0, delay), BarsStep::Hide);
        // switched off, or over none of the canvas: they stay
        assert_eq!(auto_bars_step(false, true, true, false, true, 0.0, delay), BarsStep::Stay);
        assert_eq!(auto_bars_step(true, true, true, false, false, 0.0, delay), BarsStep::Stay);
        // hidden, still painting: they stay hidden
        assert_eq!(auto_bars_step(true, true, false, true, true, 0.0, delay), BarsStep::Stay);
        // let go: hidden until the delay has gone, then back
        assert_eq!(auto_bars_step(true, false, false, true, true, 0.3, delay), BarsStep::Stay);
        assert_eq!(auto_bars_step(true, false, false, true, true, 0.659, delay), BarsStep::Stay);
        assert_eq!(auto_bars_step(true, false, false, true, true, 0.66, delay), BarsStep::Show);
        // switched off meanwhile: what it hid still comes back
        assert_eq!(auto_bars_step(false, false, false, true, true, 1.0, delay), BarsStep::Show);
        // hidden by hand (four fingers): left hidden
        assert_eq!(auto_bars_step(true, false, false, false, true, 5.0, delay), BarsStep::Stay);
        // a delay of none: back as soon as the stroke ends
        assert_eq!(auto_bars_step(true, false, false, true, true, 0.0, 0.0), BarsStep::Show);
    }

    #[test]
    fn the_bars_cover_the_canvas_only_where_they_overlap_it() {
        let side = vec![0.0, 200.0, 60.0, 700.0];
        // a canvas under the top bar (48 tall)
        assert!(bars_cover_canvas(vec![100.0, 20.0, 900.0, 600.0], 48.0, side.clone()));
        // one zoomed out in the middle, clear of both
        assert!(!bars_cover_canvas(vec![100.0, 60.0, 900.0, 600.0], 48.0, side.clone()));
        // one reaching under the side bar
        assert!(bars_cover_canvas(vec![40.0, 60.0, 900.0, 600.0], 48.0, side.clone()));
        // nonsense boxes cover nothing
        assert!(!bars_cover_canvas(vec![1.0, 2.0], 48.0, side));
        assert!(!bars_cover_canvas(vec![100.0, 60.0, 900.0, 600.0], 48.0, vec![]));
    }
}
