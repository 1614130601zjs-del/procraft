//! A tablet left alone keeps cool: whatever the app was last doing, once nothing changes on screen
//! the render loop draws nothing and its thread never wakes (discord: a tablet grew hot within
//! minutes in the app alone).

use std::time::Duration;

use crate::tests::{READY, run_loop, sample, session, settled};
use crate::{Activity, CanvasSession, PointerKind};

/// What `s` did over `time` with nothing changing.
fn idle_for(s: &CanvasSession, time: Duration) -> Activity {
    let before = s.activity();
    std::thread::sleep(time);
    s.activity().since(&before)
}

/// The quietest of up to three spans of `time` with nothing changing: a frame still owed to the
/// last change (late on a busy machine) falls in the first.
fn quietest(s: &CanvasSession, time: Duration) -> Activity {
    let mut best = idle_for(s, time);
    for _ in 0..2 {
        if (best.frames, best.wakeups, best.retries) == (0, 0, 0) {
            break;
        }
        let next = idle_for(s, time);
        if next.frames + next.wakeups + next.retries < best.frames + best.wakeups + best.retries {
            best = next;
        }
    }
    best
}

/// A finger stroke across the canvas from `ms` on.
fn stroke(s: &CanvasSession, y: f32, ms: f64) {
    s.stroke_begin(PointerKind::Finger, vec![sample(30.0, y, ms)]);
    s.stroke_add((1..=20).map(|i| sample(30.0 + i as f32 * 12.0, y, ms + i as f64 * 16.0)).collect());
    s.stroke_end(vec![sample(270.0, y, ms + 340.0)]);
}

/// On a tablet (a canvas whose layers are given a budget) the history's older steps are packed off
/// the GPU after each change, by a thread of their own. The render loop doesn't draw frames of the
/// unchanged canvas while that thread works: it looks now and then, and takes each lot in without
/// a frame. (It drew them back to back, as fast as the GPU went, where the system doesn't tell the
/// refreshes, and one each refresh where it does, for as long as each lot took.) Printed: how long
/// the history was being packed, and the frames and wakeups meanwhile.
#[test]
fn packing_the_history_after_changes_draws_no_frames_while_it_waits() {
    use std::time::Instant;
    let Some(s) = session(2048, 300) else { return };
    s.set_display_scale(2.0);
    s.set_refresh_rate(60.0);
    {
        let mut st = s.shared.lock();
        let canvas = st.canvas.as_mut().unwrap();
        canvas.set_resident_budget(1 << 30);
        // (the newest two steps alone kept on the GPU: every change after packs one)
        canvas.keep_recent_history(Some(0));
    }
    let running = run_loop(&s, READY);
    settled(&s);
    let layer = s.layers()[0].id;
    // (frames, wakeups) while a lot was being packed and nothing else was drawn for, and for how long
    let (mut frames, mut wakeups, mut packed_for) = (0u64, 0u64, Duration::ZERO);
    for k in 0..8 {
        // the whole layer filled, a step whose pixels are the whole layer's (16 MB)
        s.set_color(0.1 * k as f32, 0.5, 0.9 - 0.1 * k as f32);
        assert!(s.fill_layer(layer));
        // watched for a second: what was drawn over each half millisecond that began and ended
        // with a lot being packed and no other work of the frames' under way (the fill's own frame
        // comes as its lot begins, so it falls in none)
        let began = Instant::now();
        let mut last = (Instant::now(), s.activity(), false);
        while began.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_micros(500));
            let (waiting, other) = {
                let st = s.shared.lock();
                let c = st.canvas.as_ref();
                (c.is_some_and(|c| c.packing()), c.is_some_and(|c| c.wants_frame() || c.lays_over_frames()))
            };
            let now = (Instant::now(), s.activity(), waiting && !other);
            if last.2 && now.2 {
                frames += now.1.frames - last.1.frames;
                wakeups += now.1.wakeups - last.1.wakeups;
                packed_for += now.0 - last.0;
            }
            last = now;
        }
        settled(&s);
    }
    let packed = s.shared.lock().canvas.as_ref().map_or(0, |c| c.history_packed_bytes());
    drop(running);
    let ms = packed_for.as_secs_f64() * 1000.0;
    eprintln!(
        "eight fills on a tablet: the history packed for {ms:.1} ms ({} KB packed), {frames} frames and {wakeups} wakeups meanwhile",
        packed >> 10
    );
    assert!(packed > 0, "nothing packed: no test of it");
    // none drawn for it (a frame or two of what else came may fall in it); at 60 Hz a frame each
    // refresh would be one every 16.7 ms
    assert!(frames <= 2, "{frames} frames drawn in {ms:.1} ms of packing");
}

/// Each state the app is left in once the hand comes off the screen, a second alone at a 120 Hz
/// screen: no frame drawn, no wakeup (a frame or a wakeup each refresh would be 120 of each). The
/// states: a stroke just drawn and laid, undone, redone; the time-lapse recording; the selection
/// tool's Color Fill showing; a transform's box; an adjustment open (Gaussian Blur, then Liquify);
/// the drawing guide on; Animation Assist on with its onion skins.
#[test]
fn whatever_the_app_was_doing_once_nothing_changes_it_draws_nothing_and_sleeps() {
    let Some(s) = session(300, 300) else { return };
    s.set_display_scale(2.0);
    s.set_refresh_rate(120.0);
    let running = run_loop(&s, READY);
    settled(&s);
    let second = Duration::from_secs(1);
    let mut seen: Vec<(&str, Activity)> = Vec::new();
    let mut look = |what: &'static str, s: &CanvasSession| {
        settled(s);
        seen.push((what, quietest(s, second)));
    };
    s.set_color(0.1, 0.2, 0.8);
    s.set_brush_size(0.3);
    stroke(&s, 120.0, 0.0);
    look("a stroke drawn", &s);
    s.undo();
    look("the stroke undone", &s);
    s.redo();
    look("the stroke redone", &s);
    let dir = std::env::temp_dir().join(format!("procraft-idle-lapse-{}", std::process::id()));
    let lapse = crate::TimeLapse::new(dir.to_string_lossy().into_owned());
    stroke(&s, 200.0, 1000.0);
    // (as the app records each stroke as it ends)
    s.record_time_lapse(std::sync::Arc::clone(&lapse));
    look("a stroke recorded by the time-lapse", &s);
    // the selection tool open with Color Fill on, a shape selected and shown filled
    s.select_shape(false, 40.0, 40.0, 160.0, 160.0, crate::SelectionJoin::Add);
    s.set_selection_display(crate::selection::SelectionDisplay::ColourFill);
    look("Color Fill showing", &s);
    assert!(s.close_selection_tool(true), "the fill made");
    s.set_selection_display(crate::selection::SelectionDisplay::Stripes);
    look("Color Fill made", &s);
    assert!(s.transform_begin().is_some(), "a transform opened");
    look("a transform open", &s);
    s.transform_end(true);
    look("the transform ended", &s);
    assert!(s.adjustment_start(crate::adjust_menu::Adjustment::GaussianBlur), "Gaussian Blur opened");
    look("Gaussian Blur open", &s);
    s.adjustment_end(false);
    assert!(s.adjustment_start(crate::adjust_menu::Adjustment::Liquify), "Liquify opened");
    look("Liquify open", &s);
    s.adjustment_end(false);
    s.set_guide_on(true);
    look("the drawing guide on", &s);
    s.set_guide_on(false);
    s.set_animation_assist(true);
    stroke(&s, 260.0, 2000.0);
    look("Animation Assist on", &s);
    drop(running);
    let _ = std::fs::remove_dir_all(&dir);
    for (what, a) in &seen {
        eprintln!("a second alone after {what}: {a:?}");
    }
    let busy: Vec<_> = seen.iter().filter(|(_, a)| (a.frames, a.wakeups, a.retries) != (0, 0, 0)).collect();
    assert!(busy.is_empty(), "drawn or woken with nothing changing: {busy:?}");
}
