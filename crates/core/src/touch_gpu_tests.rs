//! The touches send the GPU nothing from the app's own thread: what they do to the canvas is queued
//! and laid by the frames, on the render thread. A touch that kept a snapped shape laid a heavy
//! brush's stroke whole on the app's thread (some seconds of the GPU's work, sent piece by piece),
//! and a phone's Vulkan driver crashed recording the barriers of one of those pieces.

use std::time::{Duration, Instant};

use procraft_gpu::work_sent_here;

use crate::quickshape_tests::Hand;
use crate::tests::{READY, run_loop, session, settled};
use crate::{CanvasSession, PenSample, PointerKind, TouchCommand, TouchMove};

/// The app's own thread: each call made through it is looked at for whether it sent the GPU
/// anything (see [`work_sent_here`]).
#[derive(Default)]
struct AppThread {
    /// The calls that sent something, and how much.
    sent: Vec<(String, u64)>,
    calls: usize,
    /// The longest call, and which.
    longest: (Duration, String),
    /// The longest waits on the canvas within a call: how long, in which call, and where.
    waits: Vec<(Duration, String, String)>,
}

impl AppThread {
    fn call<T>(&mut self, name: &str, call: impl FnOnce() -> T) -> T {
        let (before, began) = (work_sent_here(), Instant::now());
        crate::held::take_longest_wait();
        let out = call();
        let sent = work_sent_here().wrapping_sub(before);
        if let Some((waited, at)) = crate::held::take_longest_wait() {
            self.waits.push((waited, name.to_owned(), crate::held::place(at)));
            self.waits.sort_by_key(|w| std::cmp::Reverse(w.0));
            self.waits.truncate(6);
        }
        if began.elapsed() > self.longest.0 {
            self.longest = (began.elapsed(), name.to_owned());
        }
        self.calls += 1;
        if sent > 0 {
            self.sent.push((name.to_owned(), sent));
        }
        out
    }

    /// A tick at `at` (ms), and those the app is then asked for while input is kept for later (the
    /// canvas held by a frame), until all is taken: what the touches asked of the app.
    fn tick(&mut self, s: &CanvasSession, name: &str, at: f64) -> Vec<TouchCommand> {
        let mut out = self.call(name, || s.touch_tick(at));
        while let Some(due) = s.kept_input_due() {
            std::thread::sleep(Duration::from_millis(2));
            out.extend(self.call(name, || s.touch_tick(due.max(at))));
        }
        out
    }
}

fn pen(x: f32, y: f32, time_ms: f64) -> Vec<PenSample> {
    vec![PenSample { x, y, pressure: 0.7, tilt: 0.0, orientation: 0.0, time_ms, roll: 0.0 }]
}

/// Picks the stock brush `name` for painting, at `size`; false if there is none so named.
fn use_brush(s: &CanvasSession, name: &str, size: f32) -> bool {
    let at = {
        let st = s.shared.lock();
        st.library.iter().enumerate().find_map(|(set, entry)| {
            let at = entry.brushes.iter().position(|b| b.name == name)?;
            Some((set as u32, at as u32))
        })
    };
    let Some((set, index)) = at else { return false };
    if !s.select_brush(set, index) {
        return false;
    }
    // its big pictures made (off this thread), as they would be by the time a hand draws (made
    // aside, once their making has begun)
    if crate::big_pictures::ASIDE.with(std::cell::Cell::get) {
        let asked = Instant::now();
        while crate::big_pictures::big_pictures_left() == 0 && asked.elapsed() < Duration::from_secs(1) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    crate::big_pictures::wait_for_big_pictures(Duration::from_secs(60));
    s.set_brush_size(size);
    true
}

/// What the app's thread does in a while of drawing through the touches, starting at `t` (ms): a
/// pen stroke; a loop held until it snaps, dragged out by the pen still holding it and let go;
/// (`edit`) the shape edited, a handle of it dragged and a tap elsewhere keeping it; a new pen
/// stroke, which keeps the shape if it is still open; a two-finger pinch; the ticks between.
/// `frame` stands for the render thread meanwhile. When it ended (ms).
fn draw_through_touches(
    s: &CanvasSession,
    app: &mut AppThread,
    frame: &mut dyn FnMut(&CanvasSession),
    t: f64,
    edit: bool,
) -> f64 {
    let mut out: Vec<TouchCommand> = Vec::new();
    // a pen stroke
    out.extend(app.call("touch_down (pen)", || s.touch_down(1, PointerKind::Stylus, pen(200.0, 200.0, t))));
    for i in 1..=30 {
        let (x, ms) = (200.0 + i as f32 * 12.0, t + f64::from(i) * 8.0);
        out.extend(app.call("touch_moves (pen)", || {
            s.touch_moves(vec![TouchMove { id: 1, samples: pen(x, 200.0 + (x / 40.0).sin() * 30.0, ms) }])
        }));
        if i % 4 == 0 {
            frame(s);
        }
    }
    out.extend(app.call("touch_up (pen)", || s.touch_up(1, pen(560.0, 200.0, t + 250.0))));
    frame(s);
    // a loop held until it snaps, through the touches as the app hands them over
    let t = t + 400.0;
    let mut hand = Hand::small(1.04);
    hand.centre = (500.0, 550.0);
    hand.rx = 220.0;
    hand.ry = 160.0;
    let samples: Vec<PenSample> =
        hand.samples(700.0).into_iter().map(|p| PenSample { time_ms: p.time_ms + t, ..p }).collect();
    let Some(first) = samples.first().copied() else { return t };
    out.extend(app.call("touch_down (pen, loop)", || s.touch_down(1, PointerKind::Stylus, vec![first])));
    for (i, chunk) in samples[1..].chunks(4).enumerate() {
        out.extend(app.call("touch_move (pen, loop)", || s.touch_move(1, chunk.to_vec())));
        if i % 4 == 0 {
            frame(s);
        }
    }
    let last = *samples.last().unwrap_or(&first);
    let snapped = app.tick(s, "touch_tick (the hold)", last.time_ms + 700.0);
    let snapped_ok = snapped.contains(&TouchCommand::ShapeSnapped);
    if !snapped_ok {
        let (deadline, kept) = (s.touch_deadline(), s.kept_input_due());
        let st = s.shared.lock();
        let tail: Vec<_> = out.iter().rev().take(4).collect();
        panic!(
            "the loop never snapped at {} (zoom {:?}): a stroke {}, a shape {}, {} of {} drawn, pen input waiting {}, \
             the touches' deadline {deadline:?}, input kept {kept:?}; asked {snapped:?} by the tick, {tail:?} last",
            last.time_ms + 700.0,
            st.view.map(|v| v.zoom()),
            st.stroke.is_some(),
            st.shape.is_some(),
            st.drawn.len(),
            samples.len(),
            s.shared.input_waiting(),
        );
    }
    out.extend(snapped);
    frame(s);
    let mut t = last.time_ms + 720.0;
    if snapped_ok {
        // dragged out by the pen still holding it, frames between
        for k in 1..=12 {
            let at = (last.x + k as f32 * 6.0, last.y + k as f32 * 4.0);
            out.extend(app.call("touch_move (pen, holding the shape)", || {
                s.touch_move(1, pen(at.0, at.1, t + f64::from(k) * 8.0))
            }));
            frame(s);
        }
        t += 120.0;
        out.extend(
            app.call("touch_up (pen, letting the shape go)", || s.touch_up(1, pen(last.x + 72.0, last.y + 48.0, t))),
        );
        frame(s);
        // the app's Edit Shape: a handle dragged by the pen, then a tap elsewhere keeps the shape
        if edit {
            s.set_shape_editing(true);
            if let Some(info) = app.call("quickshape_info", || s.quickshape_info())
                && let (Some(&hx), Some(&hy)) = (info.handles.first(), info.handles.get(1))
            {
                out.extend(app.call("touch_down (pen, on a handle)", || {
                    s.touch_down(2, PointerKind::Stylus, pen(hx, hy, t + 100.0))
                }));
                for k in 1..=10 {
                    out.extend(app.call("touch_move (pen, the handle)", || {
                        s.touch_move(2, pen(hx + k as f32 * 5.0, hy, t + 100.0 + f64::from(k) * 10.0))
                    }));
                    frame(s);
                }
                out.extend(app.call("touch_up (pen, the handle)", || s.touch_up(2, pen(hx + 50.0, hy, t + 220.0))));
                frame(s);
                t += 240.0;
            }
            out.extend(app.call("touch_down (pen, a tap keeping the shape)", || {
                s.touch_down(2, PointerKind::Stylus, pen(80.0, 80.0, t + 100.0))
            }));
            out.extend(
                app.call("touch_up (pen, a tap keeping the shape)", || s.touch_up(2, pen(80.0, 80.0, t + 140.0))),
            );
            frame(s);
            t += 160.0;
        }
    }
    // a new pen stroke elsewhere keeps the shape (if still open), and draws on
    let t = t + 300.0;
    out.extend(
        app.call("touch_down (pen, keeping the shape)", || s.touch_down(3, PointerKind::Stylus, pen(150.0, 900.0, t))),
    );
    for i in 1..=20 {
        let (x, ms) = (150.0 + i as f32 * 15.0, t + f64::from(i) * 8.0);
        out.extend(app.call("touch_move (pen, after the shape)", || s.touch_move(3, pen(x, 900.0, ms))));
        if i % 5 == 0 {
            frame(s);
        }
    }
    out.extend(app.call("touch_up (pen, after the shape)", || s.touch_up(3, pen(450.0, 900.0, t + 170.0))));
    frame(s);
    // two fingers pinch the view larger (and with `edit`, smaller again)
    let t = t + 400.0;
    let (from, to) = if edit { (220.0, 100.0) } else { (100.0, 220.0) };
    out.extend(app.call("touch_down (fingers)", || s.touch_down(4, PointerKind::Finger, pen(500.0 - from, 500.0, t))));
    out.extend(
        app.call("touch_down (fingers)", || s.touch_down(5, PointerKind::Finger, pen(500.0 + from, 500.0, t + 4.0))),
    );
    for i in 1..=20 {
        let (spread, ms) = (from + (to - from) * i as f32 / 20.0, t + 4.0 + f64::from(i) * 8.0);
        out.extend(app.call("touch_moves (fingers)", || {
            s.touch_moves(vec![
                TouchMove { id: 4, samples: pen(500.0 - spread, 500.0, ms) },
                TouchMove { id: 5, samples: pen(500.0 + spread, 500.0, ms) },
            ])
        }));
        if i % 5 == 0 {
            frame(s);
        }
    }
    out.extend(app.call("touch_up (fingers)", || s.touch_up(5, pen(500.0 + to, 500.0, t + 180.0))));
    out.extend(app.call("touch_up (fingers)", || s.touch_up(4, pen(500.0 - to, 500.0, t + 184.0))));
    let t = t + 200.0;
    if let Some(due) = app.call("touch_deadline", || s.touch_deadline()) {
        out.extend(app.tick(s, "touch_tick", due.max(t)));
    }
    frame(s);
    t + 100.0
}

/// A pen's drag through the touches (pointer `id`) from (`x`, `y`) `dx` across and `dy` down in
/// `steps` moves, from `t` (ms), frames between; named `what` among the app's calls. When it
/// ended (ms).
fn drag(
    s: &CanvasSession,
    app: &mut AppThread,
    frame: &mut dyn FnMut(&CanvasSession),
    what: &str,
    (id, kind): (u64, PointerKind),
    (x, y, dx, dy): (f32, f32, f32, f32),
    (t, steps): (f64, u32),
) -> f64 {
    app.call(&format!("touch_down ({what})"), || s.touch_down(id, kind, pen(x, y, t)));
    for k in 1..=steps {
        let f = k as f32 / steps as f32;
        let at = (x + dx * f, y + dy * f + (f * 9.0).sin() * 12.0);
        app.call(&format!("touch_move ({what})"), || s.touch_move(id, pen(at.0, at.1, t + f64::from(k) * 8.0)));
        if k % 4 == 0 {
            frame(s);
        }
    }
    let end = t + f64::from(steps + 1) * 8.0;
    app.call(&format!("touch_up ({what})"), || s.touch_up(id, pen(x + dx, y + dy, end)));
    frame(s);
    end + 100.0
}

/// The other tools' touches, from `t` (ms), as the app's thread takes them, with what the app
/// calls to open and close each: a smudge's and an eraser's strokes; a freehand selection drawn
/// and the tool closed; the layer transformed, its box dragged, and kept; Liquify pushed about
/// and kept; the layer cleared; Continue filling's tap; a pen's stroke before each of the last three
/// opens, its end still being laid. `frame` stands for the render thread. When it ended (ms).
fn other_tools_through_touches(
    s: &CanvasSession,
    app: &mut AppThread,
    frame: &mut dyn FnMut(&CanvasSession),
    t: f64,
) -> f64 {
    use crate::touch::{Fill, SelectKind, SelectTouch, TransformTouch};
    let pen_at = (1, PointerKind::Stylus);
    let mut t = t;
    for (tool, name) in [(crate::ToolKind::Smudge, "smudge"), (crate::ToolKind::Erase, "eraser")] {
        app.call("set_tool", || s.set_tool(tool));
        t = drag(s, app, frame, name, pen_at, (200.0, 400.0, 500.0, 60.0), (t, 30));
    }
    app.call("set_tool", || s.set_tool(crate::ToolKind::Paint));
    // a freehand selection, the tool closed
    let how = SelectTouch { kind: SelectKind::Freehand, join: crate::SelectionJoin::Add, threshold: 0.3 };
    app.call("set_touch_selecting", || s.set_touch_selecting(Some(how)));
    t = drag(s, app, frame, "selection", pen_at, (150.0, 150.0, 600.0, 500.0), (t, 30));
    app.call("set_touch_selecting (closed)", || s.set_touch_selecting(None));
    app.call("select_none", || s.select_none());
    frame(s);
    // the layer transformed (a stroke just drawn, its end still being laid): its box dragged from
    // its middle, and kept
    t = drag(s, app, frame, "pen", pen_at, (200.0, 700.0, 500.0, -80.0), (t, 30));
    if let Some(shown) = app.call("transform_begin", || s.transform_begin()) {
        app.call("set_touch_transforming", || s.set_touch_transforming(Some(TransformTouch { advanced_mesh: false })));
        let corners = shown.corners.as_chunks::<2>().0;
        let n = corners.len().max(1) as f32;
        let (cx, cy) = corners.iter().fold((0.0, 0.0), |(x, y), [a, b]| (x + a / n, y + b / n));
        t = drag(s, app, frame, "transform", (2, PointerKind::Finger), (cx, cy, 60.0, 40.0), (t, 20));
        app.call("transform_end", || s.transform_end(true));
        app.call("set_touch_transforming (closed)", || s.set_touch_transforming(None));
    }
    frame(s);
    // Liquify (a stroke just drawn) pushed about by the pen, and kept
    t = drag(s, app, frame, "pen", pen_at, (200.0, 800.0, 500.0, -80.0), (t, 30));
    if app.call("adjustment_start (Liquify)", || s.adjustment_start(crate::Adjustment::Liquify)) {
        t = drag(s, app, frame, "liquify", pen_at, (300.0, 300.0, 300.0, 200.0), (t, 30));
        app.call("adjustment_end (Liquify)", || s.adjustment_end(true));
    }
    frame(s);
    // the layer cleared, a stroke just drawn
    t = drag(s, app, frame, "pen", pen_at, (200.0, 850.0, 500.0, -80.0), (t, 30));
    app.call("clear_layer", || s.clear_layer());
    frame(s);
    // Continue filling's tap
    let fill = Fill { r: 0.9, g: 0.5, b: 0.1, threshold: 0.3 };
    app.call("set_touch_filling", || s.set_touch_filling(Some(fill)));
    app.call("touch_down (fill)", || s.touch_down(3, PointerKind::Finger, pen(80.0, 900.0, t)));
    app.call("touch_up (fill)", || s.touch_up(3, pen(80.0, 900.0, t + 40.0)));
    app.call("set_touch_filling (closed)", || s.set_touch_filling(None));
    frame(s);
    t + 200.0
}

/// Big pictures made aside as the app makes them, off its thread, while this is held (tests make
/// them at once where they are wanted, so that their strokes come out the same each time).
struct MadeAside;

impl MadeAside {
    fn on() -> MadeAside {
        crate::big_pictures::ASIDE.with(|a| a.set(true));
        MadeAside
    }
}

impl Drop for MadeAside {
    fn drop(&mut self) {
        crate::big_pictures::wait_for_big_pictures(Duration::from_secs(120));
        crate::big_pictures::ASIDE.with(|a| a.set(false));
    }
}

/// The canvas the touches draw on, the tablets' way with their input, shown in a 1024 window.
fn tablet() -> Option<std::sync::Arc<CanvasSession>> {
    let s = session(1024, 1024)?;
    s.shared.set_touch_mail_on(true);
    s.set_display_scale(2.0);
    Some(s)
}

/// No call the touches take from the app's thread sends the GPU anything: not a pen's stroke, nor
/// a loop held until it snaps, dragged and let go, nor a handle of it dragged, nor the tap or the
/// new stroke that keeps it (which laid all of a heavy brush's shape at once there before, and
/// crashed a phone's Vulkan driver), nor a pinch, for a plain brush and heavy ones, big (their big pictures)
/// or not. The frames (drawn on this thread between the calls, as the render thread would) lay
/// it all, with no GPU errors. Printed: the calls that sent something.
#[test]
fn the_touches_send_the_gpu_nothing_from_the_apps_thread() {
    let mut app = AppThread::default();
    let mut drawn = 0usize;
    let mut made = Vec::new();
    for (brush, size) in [("", 0.3), ("Quicksilver", 1.0), ("Gouache", 1.0), ("Wet Acrylic", 0.5)] {
        let Some(s) = tablet() else { return };
        if !brush.is_empty() && !use_brush(&s, brush, size) {
            println!("no {brush}: left out");
            continue;
        }
        let (view, _target) = {
            let st = s.shared.lock();
            let Some(gpu) = st.gpu.as_ref() else { return };
            let target = gpu.device.create_texture(&procraft_gpu::wgpu::TextureDescriptor {
                label: Some("window"),
                size: procraft_gpu::wgpu::Extent3d { width: 1024, height: 1024, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: procraft_gpu::wgpu::TextureDimension::D2,
                format: procraft_gpu::wgpu::TextureFormat::Rgba8Unorm,
                usage: procraft_gpu::wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            (target.create_view(&Default::default()), target)
        };
        let started = Instant::now();
        let mut frame = |s: &CanvasSession| {
            let mut st = s.shared.lock();
            s.shared.take_queued_input(&mut st);
            st.draw_frame(
                &view,
                procraft_gpu::wgpu::TextureFormat::Rgba8Unorm,
                (1024, 1024),
                procraft_engine::profile::Profile::Srgb,
                started,
            );
            drawn += 1;
        };
        let before = app.sent.len();
        let t = draw_through_touches(&s, &mut app, &mut frame, 1000.0, false);
        draw_through_touches(&s, &mut app, &mut frame, t, true);
        // the frames lay what is left
        for _ in 0..2000 {
            let more = {
                let st = s.shared.lock();
                st.needs_frame || s.shared.touch_input_kept() || st.canvas.as_ref().is_some_and(|c| c.busy())
            };
            if !more {
                break;
            }
            frame(&s);
        }
        let st = s.shared.lock();
        let gpu = st.gpu.as_ref().unwrap();
        gpu.flush();
        assert_eq!(gpu.errors(), 0, "{brush}: GPU errors");
        assert!(st.shape.is_none(), "{brush}: the shape still open");
        // the pens' strokes made, the shapes among them, twice over
        made.push((brush, st.info.strokes, st.canvas.as_ref().map_or(0, |c| c.steps_made())));
        let sent: Vec<_> = app.sent[before..].iter().map(|(n, k)| format!("{n} ({k})")).collect();
        // (a big brush's strokes read its big pictures: put on the GPU by the frames)
        let held = st.canvas.as_ref().map(|c| c.full_images_held());
        println!(
            "{brush:>12} at {size}: {} of the app's calls sent the GPU something: {sent:?}; shapes and grains at their \
             own size held {held:?}",
            sent.len()
        );
    }
    println!("{} calls, {drawn} frames; strokes and steps made: {made:?}", app.calls);
    for (brush, strokes, steps) in &made {
        assert!(*strokes >= 6 && *steps >= 6, "{brush}: {strokes} strokes, {steps} steps");
    }
    assert!(app.sent.is_empty(), "the app's thread sent the GPU work: {:?}", app.sent);
}

/// The app's thread drawing through the touches (strokes, loops snapped and dragged, handles
/// dragged, new strokes keeping the shapes, pinches) for rounds on end as the render loop draws
/// its frames on a thread of its own, the tablets' way: the GPU sees no errors and isn't lost,
/// every shape is kept, and the app's thread sends it nothing. For a heavy brush, big. Run on
/// OpenGL too (`WGPU_BACKEND=gl`). Printed: the rounds, the frames drawn, and the app's longest
/// call.
#[test]
fn quickshapes_kept_by_new_touches_as_the_render_loop_draws_give_the_gpu_no_errors() {
    let rounds: usize = std::env::var("TOUCH_GPU_ROUNDS").ok().and_then(|r| r.parse().ok()).unwrap_or(6);
    // (the brushes' big pictures made as the app makes them)
    let _aside = MadeAside::on();
    for (brush, size) in [("", 0.3), ("Quicksilver", 1.0)] {
        let Some(s) = tablet() else { return };
        if !brush.is_empty() && !use_brush(&s, brush, size) {
            println!("no {brush}: left out");
            continue;
        }
        let backend = s.shared.lock().gpu.as_ref().map(|g| format!("{:?}", g.adapter.get_info().backend));
        let running = run_loop(&s, READY);
        let mut app = AppThread::default();
        let started = Instant::now();
        let mut t = 1000.0;
        for round in 0..rounds {
            // (the render loop draws the frames: here the app's thread only lets time go by)
            let mut frame = |_: &CanvasSession| std::thread::sleep(Duration::from_millis(4));
            t = draw_through_touches(&s, &mut app, &mut frame, t, round % 2 == 1);
            // the input kept while a frame held the canvas, taken by the ticks the app is asked for
            app.tick(&s, "touch_tick (kept input)", t);
        }
        settled(&s);
        let frames = s.activity().frames;
        drop(running);
        let st = s.shared.lock();
        let gpu = st.gpu.as_ref().unwrap();
        gpu.flush();
        println!(
            "{brush:>12} on {backend:?}: {rounds} rounds, {} calls in {:.1} s, {frames} frames, the longest call \
             {:.0} ms ({}); sent from the app's thread: {:?}",
            app.calls,
            started.elapsed().as_secs_f64(),
            app.longest.0.as_secs_f64() * 1000.0,
            app.longest.1,
            app.sent
        );
        let waits: Vec<String> = app
            .waits
            .iter()
            .map(|(d, call, at)| format!("{:.0} ms in {call} at {at}", d.as_secs_f64() * 1000.0))
            .collect();
        println!("{brush:>12}: the app's longest waits on the canvas: {waits:?}");
        assert_eq!(gpu.errors(), 0, "{brush}: GPU errors");
        assert!(!gpu.is_lost(), "{brush}: the GPU lost");
        assert!(st.shape.is_none(), "{brush}: a shape still open");
        assert!(st.info.strokes >= 3 * rounds as u64, "{brush}: {} strokes", st.info.strokes);
        assert!(app.sent.is_empty(), "{brush}: the app's thread sent the GPU work: {:?}", app.sent);
    }
}

/// The canvas as it is once the render loop has laid everything: its composite.
fn laid_picture(s: &CanvasSession) -> Vec<u8> {
    settled(s);
    let mut guard = s.shared.lock();
    let st = &mut *guard;
    let (Some(canvas), Some(gpu)) = (st.canvas.as_mut(), st.gpu.as_ref()) else { return Vec::new() };
    canvas.render_finished(gpu, &mut st.doc);
    canvas.read_composite(gpu).unwrap_or_default()
}

/// A canvas laying strokes as a slow GPU does: a little of their paint at each frame (as fast as
/// `rate` says, work a millisecond), so a heavy brush's stroke takes many frames after the pen lifts.
fn slow_gpu(s: &CanvasSession, rate: f64) {
    let mut st = s.shared.lock();
    if let Some(canvas) = st.canvas.as_mut() {
        canvas.set_dry_paced(true, Some(rate));
        canvas.set_in_place_rate(Some(rate));
        // (a stroke laid again as it ends: a piece of its work a frame)
        canvas.set_relay_at_once(Duration::ZERO);
    }
}

/// An undo as the frames (on a thread of their own) still lay a heavy brush's stroke a share at a
/// time, and a redo after it, are queued behind that work: the app's thread sends the GPU nothing
/// and waits on no laying, the history reads at once as it will be, and once the frames have laid
/// it all the canvas is as with the undo (and redo) made after they had, pixel for pixel. Before,
/// each laid the rest of the stroke at once on the app's thread: a heavy brush's stroke held it for
/// seconds, and a phone's Vulkan driver crashed under such work. Printed: how long the calls took.
#[test]
fn an_undo_as_the_frames_still_lay_a_heavy_stroke_waits_behind_it() {
    // the picture once all is laid after a heavy stroke and an undo (and a redo), made as the
    // frames still lay the stroke (`early`) or after; the undo's and redo's calls, and whether the
    // frames were laying as the undo came
    let run = |early: bool, redo: bool| -> Option<(Vec<u8>, AppThread, bool)> {
        let s = tablet()?;
        if !use_brush(&s, "Quicksilver", 1.0) {
            return None;
        }
        // (the least each frame lays, a stamp of the stroke's at a time)
        slow_gpu(&s, 1.0);
        if let Some(canvas) = s.shared.lock().canvas.as_mut() {
            canvas.set_stamps_at_once(1);
        }
        let running = run_loop(&s, READY);
        let mut touches = AppThread::default();
        let mut frame = |_: &CanvasSession| std::thread::sleep(Duration::from_millis(4));
        let pen_at = (1, PointerKind::Stylus);
        drag(&s, &mut touches, &mut frame, "pen", pen_at, (150.0, 300.0, 700.0, 400.0), (1000.0, 40));
        touches.tick(&s, "touch_tick (kept input)", 2000.0);
        if !early {
            settled(&s);
        }
        let laying = s.shared.lock().paced_work_waiting();
        let unshown = |s: &CanvasSession| s.shared.lock().canvas.as_ref().map_or(0, |c| c.laid_unshown());
        let before = unshown(&s);
        let mut app = AppThread::default();
        app.call("undo", || s.undo());
        let info = s.info();
        assert!(info.can_redo && !info.can_undo, "after the undo: {info:?}");
        if redo {
            app.call("redo", || s.redo());
            let info = s.info();
            assert!(info.can_undo && !info.can_redo, "after the redo: {info:?}");
        }
        settled(&s);
        if early {
            assert_eq!(unshown(&s), before, "a render that showed nothing laid the stroke at once");
        }
        let picture = laid_picture(&s);
        drop(running);
        let gpu = s.shared.lock().gpu.clone()?;
        gpu.flush();
        assert_eq!(gpu.errors(), 0, "GPU errors");
        Some((picture, app, laying))
    };
    // the most two pictures' channels differ by, and how many differ
    let differ = |a: &[u8], b: &[u8]| {
        a.iter().zip(b).fold((0u8, 0usize), |(most, n), (x, y)| (most.max(x.abs_diff(*y)), n + usize::from(x != y)))
    };
    for redo in [false, true] {
        let (Some((early, app, laying)), Some((late, _, _))) = (run(true, redo), run(false, redo)) else { return };
        // (the stroke laid after the frames again: how far apart two such come out)
        let Some((again, _, _)) = run(false, redo) else { return };
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let what = if redo { "undo and redo" } else { "undo" };
        let (apart, twice) = (differ(&early, &late), differ(&late, &again));
        println!(
            "{what} as the frames still lay the stroke ({laying}): the longest call {:.1} ms ({}); sent {:?}; \
             against after the frames {} channels apart by {} at most (made after them twice: {} by {})",
            ms(app.longest.0),
            app.longest.1,
            app.sent,
            apart.1,
            apart.0,
            twice.1,
            twice.0
        );
        assert!(laying, "the frames had laid the stroke before the {what} came: no test of it");
        assert!(app.sent.is_empty(), "the app's thread sent the GPU work: {:?}", app.sent);
        assert!(app.longest.0 < Duration::from_millis(100), "{} took {:?}", app.longest.1, app.longest.0);
        // pixel for pixel, but for a level in a few places: this brush's stroke laid at a crawl came
        // out so against it laid at once, once, under the other tests' load (a stroke undone, or left
        // out, would be a stroke's worth apart)
        assert!(!early.is_empty() && early.len() == late.len(), "{what}: no picture");
        assert!(
            apart.0 <= 1 && apart.1 <= early.len() / 1000,
            "{what}: laid otherwise than after the frames: {apart:?}"
        );
    }
}

/// The other tools as the app's thread takes their touches (a smudge's and an eraser's strokes, a
/// freehand selection, a transform's drag, Liquify, Continue filling's tap), each opened and
/// closed as the app does, while the render loop draws its frames on a thread of their own, a
/// heavy brush's stroke still being laid as each opens: the touches send the GPU nothing, no render
/// that shows nothing lays a stroke at once (the app's calls that run the canvas's work wait for the
/// frames to lay it first), and the GPU sees no errors. Printed: which of the app's calls sent the
/// GPU something, and the longest.
#[test]
fn the_other_tools_touches_as_the_render_loop_draws() {
    let _aside = MadeAside::on();
    let Some(s) = tablet() else { return };
    if !use_brush(&s, "Quicksilver", 0.6) {
        return;
    }
    // (strokes laid the least a frame lays: their ends still laid as the tools open)
    slow_gpu(&s, 1.0);
    let unshown = |s: &CanvasSession| s.shared.lock().canvas.as_ref().map_or(0, |c| c.laid_unshown());
    let laid_unshown = unshown(&s);
    let running = run_loop(&s, READY);
    let mut app = AppThread::default();
    let mut frame = |_: &CanvasSession| std::thread::sleep(Duration::from_millis(4));
    let t = draw_through_touches(&s, &mut app, &mut frame, 1000.0, false);
    let t = other_tools_through_touches(&s, &mut app, &mut frame, t);
    app.tick(&s, "touch_tick (kept input)", t);
    settled(&s);
    drop(running);
    let laid_unshown = unshown(&s) - laid_unshown;
    let gpu = s.shared.lock().gpu.clone().unwrap();
    gpu.flush();
    let sent: Vec<String> = app.sent.iter().map(|(n, k)| format!("{n} ({k})")).collect();
    println!(
        "{} calls, the longest {:.0} ms ({}); {laid_unshown} stamps laid by renders that showed nothing; sent \
         from the app's thread: {sent:?}",
        app.calls,
        app.longest.0.as_secs_f64() * 1000.0,
        app.longest.1
    );
    assert_eq!(gpu.errors(), 0, "GPU errors");
    assert_eq!(laid_unshown, 0, "a render that showed nothing laid a stroke's work at once");
    let touches: Vec<&(String, u64)> = app.sent.iter().filter(|(n, _)| n.starts_with("touch_")).collect();
    assert!(touches.is_empty(), "the touches sent the GPU work from the app's thread: {touches:?}");
}

/// A big brush's stroke begun after its big pictures left memory (kept in their files: let go for
/// other brushes', or as the system ran short) reads them back before it holds the canvas, and
/// draws with them as with them held: the frames go on meanwhile. Under the canvas, the reading
/// (a 2048 square picture decoded and its smaller levels made, for its shape and its grain) held
/// the frames up. Printed: how long the pen's touch took, the pictures held and read.
#[test]
fn a_big_brush_stroke_reads_its_pictures_back_before_it_holds_the_canvas() {
    let _aside = MadeAside::on();
    let dir = std::env::temp_dir().join(format!("procraft-touch-read-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    crate::big_pictures::use_folder(&dir);
    let begun = |let_go: bool| -> Option<(Duration, (usize, usize))> {
        let s = tablet()?;
        if !use_brush(&s, "Quicksilver", 1.0) {
            return None;
        }
        if let_go {
            crate::big_pictures::let_go();
        }
        let mut app = AppThread::default();
        let mut frame = |s: &CanvasSession| {
            let mut guard = s.shared.lock();
            let st = &mut *guard;
            if let (Some(canvas), Some(gpu)) = (st.canvas.as_mut(), st.gpu.as_ref()) {
                canvas.render(gpu, &mut st.doc, None);
            }
        };
        drag(&s, &mut app, &mut frame, "pen", (1, PointerKind::Stylus), (200.0, 300.0, 500.0, 300.0), (1000.0, 20));
        let held = s.shared.lock().canvas.as_ref().map(|c| c.full_images_held())?;
        let took = app.longest.0;
        Some((took, held))
    };
    let (Some((held_took, held)), Some((read_took, read))) = (begun(false), begun(true)) else { return };
    let _ = std::fs::remove_dir_all(&dir);
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!(
        "the pen's longest call: {:.1} ms with the pictures held {held:?}, {:.1} ms read back {read:?}",
        ms(held_took),
        ms(read_took)
    );
    assert!(held.0 + held.1 > 0, "the stroke read no big picture");
    assert_eq!(read, held, "drawn otherwise with its pictures read back");
}

/// QuickShape on the last stroke as the frames (on a thread of their own) still lay that heavy
/// brush's stroke a share at a time: the stroke's undo and its shape are queued behind that work,
/// the app's thread sends the GPU nothing, no render that shows nothing lays the stroke at once, and
/// once all is laid the shape kept is as with QuickShape made after the frames had laid the stroke,
/// pixel for pixel. Before, it laid the rest of the stroke at once on the app's thread.
#[test]
fn quickshape_on_the_last_stroke_as_the_frames_still_lay_it_waits_behind_it() {
    let run = |early: bool| -> Option<(Vec<u8>, AppThread, bool)> {
        let s = tablet()?;
        if !use_brush(&s, "Quicksilver", 1.0) {
            return None;
        }
        slow_gpu(&s, 1.0);
        if let Some(canvas) = s.shared.lock().canvas.as_mut() {
            canvas.set_stamps_at_once(1);
        }
        let running = run_loop(&s, READY);
        let mut touches = AppThread::default();
        let mut hand = Hand::small(1.04);
        hand.centre = (500.0, 500.0);
        hand.rx = 260.0;
        hand.ry = 180.0;
        let samples = hand.samples(0.0);
        let first = *samples.first()?;
        touches.call("touch_down", || s.touch_down(1, PointerKind::Stylus, vec![first]));
        for chunk in samples[1..].chunks(4) {
            touches.call("touch_move", || s.touch_move(1, chunk.to_vec()));
            std::thread::sleep(Duration::from_millis(2));
        }
        let last = *samples.last()?;
        touches.call("touch_up", || s.touch_up(1, vec![last]));
        touches.tick(&s, "touch_tick (kept input)", last.time_ms + 50.0);
        if !early {
            settled(&s);
        }
        let laying = s.shared.lock().paced_work_waiting();
        let unshown = |s: &CanvasSession| s.shared.lock().canvas.as_ref().map_or(0, |c| c.laid_unshown());
        let before = unshown(&s);
        let mut app = AppThread::default();
        let shape = app.call("quickshape_last", || s.quickshape_last());
        assert!(shape.is_some(), "the last stroke snapped to no shape");
        app.call("quickshape_done", || s.quickshape_done());
        settled(&s);
        if early {
            assert_eq!(unshown(&s), before, "a render that showed nothing laid the stroke at once");
        }
        let picture = laid_picture(&s);
        drop(running);
        let gpu = s.shared.lock().gpu.clone()?;
        gpu.flush();
        assert_eq!(gpu.errors(), 0, "GPU errors");
        Some((picture, app, laying))
    };
    let (Some((early, app, laying)), Some((late, _, _))) = (run(true), run(false)) else { return };
    println!(
        "QuickShape on the last stroke as the frames still lay it ({laying}): the longest call {:.1} ms ({}); sent \
         {:?}",
        app.longest.0.as_secs_f64() * 1000.0,
        app.longest.1,
        app.sent
    );
    assert!(laying, "the frames had laid the stroke before QuickShape came: no test of it");
    assert!(app.sent.is_empty(), "the app's thread sent the GPU work: {:?}", app.sent);
    assert!(!early.is_empty() && early == late, "kept otherwise than after the frames");
}

/// A transform begun as the frames (on a thread of their own) still lay a heavy brush's stroke a
/// share at a time waits for them to lay it, the canvas let go meanwhile, and only then reads the
/// layer: no render that shows nothing lays the stroke at once (before, the app's thread laid the
/// rest of it at once there, and nested its pieces' renders past the stack). Printed: the wait.
#[test]
fn a_transform_begun_as_the_frames_still_lay_a_stroke_waits_for_them() {
    let Some(s) = tablet() else { return };
    if !use_brush(&s, "Quicksilver", 1.0) {
        return;
    }
    // (a stamp a frame at the least pace, so that the frames still lay it as the transform begins;
    // once it waits, as much a frame as there is, so that the next frames lay the rest well within
    // the bound: at the GPU's own pace a debug build's frames took past it)
    slow_gpu(&s, 1.0);
    if let Some(canvas) = s.shared.lock().canvas.as_mut() {
        canvas.set_stamps_at_once(1);
    }
    let running = run_loop(&s, READY);
    let mut touches = AppThread::default();
    let mut frame = |_: &CanvasSession| std::thread::sleep(Duration::from_millis(4));
    drag(&s, &mut touches, &mut frame, "pen", (1, PointerKind::Stylus), (150.0, 300.0, 700.0, 400.0), (1000.0, 40));
    touches.tick(&s, "touch_tick (kept input)", 2000.0);
    let laying = s.shared.lock().paced_work_waiting();
    let unshown = |s: &CanvasSession| s.shared.lock().canvas.as_ref().map_or(0, |c| c.laid_unshown());
    let before = unshown(&s);
    let mut app = AppThread::default();
    let shown = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(100));
            if let Some(canvas) = s.shared.lock().canvas.as_mut() {
                canvas.set_dry_paced(true, Some(1e12));
                canvas.set_in_place_rate(Some(1e12));
                canvas.set_relay_at_once(Duration::from_secs(10));
                canvas.set_stamps_at_once(1 << 20);
            }
        });
        app.call("transform_begin", || s.transform_begin())
    });
    let laid_after = unshown(&s) - before;
    app.call("transform_end", || s.transform_end(true));
    settled(&s);
    drop(running);
    let gpu = s.shared.lock().gpu.clone().unwrap();
    gpu.flush();
    println!(
        "a transform begun as the frames still lay a stroke ({laying}): waited {:.0} ms; {laid_after} stamps laid by \
         renders that showed nothing",
        app.longest.0.as_secs_f64() * 1000.0
    );
    assert!(laying, "the frames had laid the stroke before the transform began: no test of it");
    assert!(shown.is_some(), "no transform began");
    assert_eq!(laid_after, 0, "a render that showed nothing laid the stroke at once");
    // (the frames sped up after 100 ms)
    assert!(app.longest.0 >= Duration::from_millis(90), "didn't wait for the frames: {:?}", app.longest.0);
    assert!(app.longest.0 < crate::FRAMES_LAY_MOST, "waited past the frames' bound: {:?}", app.longest.0);
    assert_eq!(gpu.errors(), 0, "GPU errors");
}

/// Thellme_14 (discord: a lasso's Color Fill sometimes couldn't be undone): the selection tool's
/// Color Fill made as the frames still lay a heavy brush's stroke a share at a time, then undone,
/// leaves the canvas, once all is laid, as the stroke alone left it (pixel for pixel, but for a
/// level in a few places), and the selection back; ten times over, each fill elsewhere.
#[test]
fn a_color_fill_made_as_the_frames_still_lay_a_heavy_stroke_is_undone_whole() {
    use crate::selection::{SelectionDisplay, SelectionJoin};
    // the picture once all is laid, after a heavy stroke and (`fills`) Color Fills made and undone
    // as the frames still lay it; and whether the frames were laying as the first came
    let run = |fills: usize| -> Option<(Vec<u8>, bool)> {
        let s = tablet()?;
        if !use_brush(&s, "Quicksilver", 1.0) {
            return None;
        }
        slow_gpu(&s, 1.0);
        if let Some(canvas) = s.shared.lock().canvas.as_mut() {
            canvas.set_stamps_at_once(1);
        }
        let running = run_loop(&s, READY);
        let mut touches = AppThread::default();
        let mut frame = |_: &CanvasSession| std::thread::sleep(Duration::from_millis(4));
        drag(&s, &mut touches, &mut frame, "pen", (1, PointerKind::Stylus), (150.0, 300.0, 700.0, 400.0), (1000.0, 40));
        touches.tick(&s, "touch_tick (kept input)", 2000.0);
        let laying = s.shared.lock().paced_work_waiting();
        s.set_color(0.0, 0.2, 1.0);
        for k in 0..fills {
            // a lasso over the stroke, shown filled while the tool is open, filled as it closes
            let (x, y) = (200.0 + 50.0 * k as f32, 250.0 + 20.0 * k as f32);
            s.set_selection_display(SelectionDisplay::ColourFill);
            s.select_polygon(
                vec![x, y, x + 300.0, y + 40.0, x + 260.0, y + 300.0, x - 20.0, y + 220.0],
                SelectionJoin::Add,
            );
            assert!(s.close_selection_tool(true), "fill {k}: made");
            s.set_selection_display(SelectionDisplay::Stripes);
            assert!(!s.has_selection(), "fill {k}: the selection ended with it");
            s.undo();
            assert!(s.has_selection(), "fill {k}: undone, the selection back");
            // (let go of as the next lasso is drawn anew)
            s.select_none();
        }
        let picture = laid_picture(&s);
        drop(running);
        let gpu = s.shared.lock().gpu.clone()?;
        gpu.flush();
        assert_eq!(gpu.errors(), 0, "GPU errors");
        Some((picture, laying))
    };
    let differ = |a: &[u8], b: &[u8]| {
        a.iter().zip(b).fold((0u8, 0usize), |(most, n), (x, y)| (most.max(x.abs_diff(*y)), n + usize::from(x != y)))
    };
    let (Some((filled, laying)), Some((alone, _))) = (run(10), run(0)) else { return };
    let apart = differ(&filled, &alone);
    println!(
        "ten Color Fills made and undone as the frames still lay the stroke ({laying}): {apart:?} apart from the stroke alone"
    );
    assert!(laying, "the frames had laid the stroke before the fills came: no test of it");
    assert!(!filled.is_empty() && filled.len() == alone.len(), "no picture");
    assert!(apart.0 <= 1 && apart.1 <= filled.len() / 1000, "the fills left something undone: {apart:?}");
}

/// A window of `s`'s to draw its frames into, as the render thread draws them, and read back.
struct Window {
    gpu: procraft_gpu::Gpu,
    target: procraft_gpu::wgpu::Texture,
    view: procraft_gpu::wgpu::TextureView,
    started: Instant,
}

/// The fast-pen tests' window side (pixels).
const SIDE: u32 = 1024;

impl Window {
    fn of(s: &CanvasSession) -> Option<Window> {
        use procraft_gpu::wgpu;
        let gpu = s.shared.lock().gpu.clone()?;
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("window"),
            size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        Some(Window { gpu, target, view, started: Instant::now() })
    }

    /// A frame as the render thread draws it, the canvas held as `st`: the pen input waiting taken,
    /// then drawn. How long taking the input took, and how many times what runs ahead of the
    /// stroke was worked out.
    fn frame_held(&self, s: &CanvasSession, st: &mut crate::State) -> (Duration, usize) {
        let reaches = crate::REACHES_HERE.with(|n| n.get());
        let t = Instant::now();
        s.shared.take_queued_input(st);
        let took = t.elapsed();
        st.draw_frame(
            &self.view,
            procraft_gpu::wgpu::TextureFormat::Rgba8Unorm,
            (SIDE, SIDE),
            procraft_engine::profile::Profile::Srgb,
            self.started,
        );
        (took, crate::REACHES_HERE.with(|n| n.get()) - reaches)
    }

    fn frame(&self, s: &CanvasSession) -> (Duration, usize) {
        let mut st = s.shared.lock();
        self.frame_held(s, &mut st)
    }

    /// What the window shows.
    fn read(&self) -> Vec<u8> {
        procraft_gpu::read_texture(&self.gpu, &self.target, SIDE, SIDE).unwrap()
    }

    /// Frames until none is owed (the stroke's paint all laid); what the window then shows.
    fn settle(&self, s: &CanvasSession) -> Vec<u8> {
        for _ in 0..400 {
            self.frame(s);
            let st = s.shared.lock();
            if !(st.needs_frame || st.canvas.as_ref().is_some_and(|c| c.busy())) {
                break;
            }
        }
        self.read()
    }
}

/// Whether `shown` has paint near window point (`x`, `y`) (within two pixels): unlike `before`.
fn painted_at(shown: &[u8], before: &[u8], (x, y): (f32, f32)) -> bool {
    let (cx, cy) = (x.round() as i64, y.round() as i64);
    (cy - 2..=cy + 2).any(|py| {
        (cx - 2..=cx + 2).any(|px| {
            let i = ((py * i64::from(SIDE) + px) * 4) as usize;
            (0..3).any(|c| shown[i + c].abs_diff(before[i + c]) >= 30)
        })
    })
}

/// What the app's thread has done so far, for the fast-pen tests: the pen samples it took into
/// strokes, the work it sent the GPU, and the times it took the canvas.
fn app_did() -> (usize, u64, usize) {
    (crate::SAMPLES_TAKEN_HERE.with(|n| n.get()), work_sent_here(), crate::held::TAKEN_HERE.with(|n| n.get()))
}

const FAST_RATE: f64 = 470.0;
const FAST_PER_FRAME: u32 = 8;
const FAST_FRAMES: u32 = 17;

/// A stroke by a pen sending 470 events a second (an S Pen's rate, a sample each, and after each
/// the platform's prediction and the app's ask for the touches' deadline, as the Android app sends
/// them), a frame drawn every 17 ms (8 events) as the render thread draws one, then lifted and
/// drawn out: with `brush` at `size` (the default with none), its input waiting for the frames
/// (`waits`) or taken on the app's thread as it comes, as before. The picture once done, and what
/// went wrong (with `waits`: an event or the lift that took the stroke's samples, sent the GPU
/// anything, took the canvas or was kept for later; a frame that didn't work out what runs ahead
/// exactly once, or left input waiting; either way: a frame that hadn't drawn the newest sample;
/// and for the default brush, whose paint lies under the pen, a frame without paint under the
/// newest sample, or samples without paint once lifted: a brush with StreamLine draws its line
/// away from where the samples fell). And what each frame showed (hashed), for the two ways to
/// be compared frame by frame. None without a GPU or the brush.
fn fast_stroke(brush: &str, size: f32, waits: bool) -> Option<(Vec<u8>, Vec<String>, Vec<u64>)> {
    use std::hash::{Hash, Hasher};
    let s = tablet()?;
    if !brush.is_empty() && !use_brush(&s, brush, size) {
        println!("no {brush}: left out");
        return None;
    }
    s.set_color(0.1, 0.1, 0.6);
    // as the render thread does once it draws
    s.shared.set_frames_take_pen(waits);
    let w = Window::of(&s)?;
    w.frame(&s);
    let before = w.read();
    // 1000 window pixels a second, across and gently down
    let at = |k: u32| {
        let t = f64::from(k) / FAST_RATE;
        (200.0 + 1000.0 * t as f32, 400.0 + 120.0 * (t as f32 * 6.0).sin())
    };
    let ms = |k: u32| 1000.0 + f64::from(k) * 1000.0 / FAST_RATE;
    let samples = |k: u32| pen(at(k).0, at(k).1, ms(k));
    let mut wrong = Vec::new();
    s.touch_down(1, PointerKind::Stylus, samples(0));
    let (mut on_app, mut short, mut reached, mut frames) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for f in 0..FAST_FRAMES {
        for e in 1..=FAST_PER_FRAME {
            let k = f * FAST_PER_FRAME + e;
            let did = app_did();
            let out = s.touch_moves(vec![TouchMove { id: 1, samples: samples(k) }]);
            s.stroke_predict([1, 2].iter().flat_map(|&j| samples(k + j)).collect());
            let _ = s.touch_deadline();
            assert!(out.contains(&TouchCommand::Cursor { x: at(k).0, y: at(k).1 }), "{brush}: event {k}: {out:?}");
            if waits && (app_did() != did || s.shared.touch_input_kept()) {
                on_app.push(k);
            }
        }
        assert!(!waits || s.shared.input_waiting(), "{brush}: frame {f}: nothing waiting for it");
        let (_, reaches) = w.frame(&s);
        assert!(!s.shared.input_waiting(), "{brush}: frame {f} left input waiting");
        if waits && reaches != 1 {
            reached.push((f, reaches));
        }
        let newest = (f + 1) * FAST_PER_FRAME;
        let frame = w.read();
        if s.shared.lock().drawn_at != ms(newest) || (brush.is_empty() && !painted_at(&frame, &before, at(newest))) {
            short.push(f);
        }
        let mut hashed = std::hash::DefaultHasher::new();
        frame.hash(&mut hashed);
        frames.push(hashed.finish());
    }
    let last = FAST_FRAMES * FAST_PER_FRAME;
    let did = app_did();
    let lifted = s.touch_up(1, samples(last + 1));
    assert!(lifted.contains(&TouchCommand::CursorGone), "{brush}: {lifted:?}");
    if waits {
        // the stroke's end waits for the next frame: the app's thread did none of it, and is told
        // only once a frame has; asked after meanwhile, a tick takes nothing
        if app_did() != did || s.shared.touch_input_kept() {
            wrong.push("the lift did the stroke's work on the app's thread".to_owned());
        }
        assert!(!lifted.contains(&TouchCommand::StrokeEnded), "{brush}: told before a frame took it: {lifted:?}");
        assert!(!s.shared.pen_waits_for_frames() && s.shared.lift_waits(), "{brush}");
        let due = s.touch_deadline().expect("a tick asked for");
        assert!((ms(last + 1)..=ms(last + 1) + 4.0).contains(&due), "{brush}: asked after at {due}");
        assert_eq!(s.touch_tick(due), Vec::new(), "{brush}: a tick before the frame");
        if app_did() != did || s.shared.touch_input_kept() {
            wrong.push("a tick asking after the lift took the canvas".to_owned());
        }
        w.frame(&s);
        let due = s.touch_deadline().expect("a tick asked for");
        assert_eq!(s.touch_tick(due), vec![TouchCommand::StrokeEnded], "{brush}: told once a frame took it");
        assert!(!s.shared.lift_untold(), "{brush}");
    } else {
        assert!(lifted.contains(&TouchCommand::StrokeEnded), "{brush}: {lifted:?}");
    }
    assert_eq!(s.shared.lock().info.strokes, 1, "{brush}: the stroke");
    assert!(s.shared.lock().stroke.is_none(), "{brush}: the stroke ended");
    let shown = w.settle(&s);
    let gaps: Vec<u32> = (0..=last).filter(|&k| brush.is_empty() && !painted_at(&shown, &before, at(k))).collect();
    w.gpu.flush();
    assert_eq!(w.gpu.errors(), 0, "{brush}: GPU errors");
    if !on_app.is_empty() {
        wrong.push(format!("events {on_app:?} did the stroke's work on the app's thread"));
    }
    if !reached.is_empty() {
        wrong.push(format!("frames worked out what runs ahead other than once: {reached:?}"));
    }
    if !short.is_empty() {
        wrong.push(format!("frames {short:?} hadn't drawn the newest sample"));
    }
    if !gaps.is_empty() {
        wrong.push(format!("no paint under samples {gaps:?} once lifted"));
    }
    Some((shown, wrong, frames))
}

/// The brushes the fast-pen tests draw with: the default, Highpoint small (a calligraphy brush
/// testers found lagging at any size, its StreamLine high) and the wet sets' heaviest (an Oils, a
/// Gouache and a Paints brush).
const FAST_BRUSHES: [(&str, f32); 5] =
    [("", 0.3), ("Highpoint", 0.15), ("Lestrade", 0.4), ("Elfin Saddle", 0.4), ("Goodwill", 0.4)];

/// #499 (a wet brush's line trailed the pen and caught up in chunks, its end coming slowly): where
/// the session's render thread draws the frames (the tablets'), a pen's 470 events a second cost
/// the app's thread only putting their samples by. No move, prediction, ask for the deadline or
/// lift takes the stroke's samples, lays a stamp, sends the GPU anything or takes the canvas at
/// all (bound: none of 136 events and the lift); each frame (every 17 ms, 8 events) takes all that
/// came, works out what runs ahead exactly once (bound: 1 a frame; it was once an event) and has
/// drawn the newest sample: it shows what the stroke taken on the app's thread as it came shows
/// by then (bound: no frame differs; the default brush's paint is under the newest sample, the
/// others' trails the pen as their StreamLine draws it); the lift's end is taken by the next
/// frame, and the app told with the tick after; and the picture once done is the one that stroke
/// made, as before (bound: no pixel differs). For each of [`FAST_BRUSHES`].
#[test]
fn a_fast_pens_events_and_lift_wait_for_the_frames_and_the_picture_is_the_same() {
    let mut failures = Vec::new();
    for (brush, size) in FAST_BRUSHES {
        let name = if brush.is_empty() { "the default brush" } else { brush };
        let Some((after, wrong, frames)) = fast_stroke(brush, size, true) else { continue };
        failures.extend(wrong.into_iter().map(|w| format!("{name}: {w}")));
        let Some((today, wrong, frames_today)) = fast_stroke(brush, size, false) else { continue };
        failures.extend(wrong.into_iter().map(|w| format!("{name} (taken as it came): {w}")));
        let differ = after.iter().zip(&today).filter(|(a, b)| a != b).count();
        let most = after.iter().zip(&today).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
        let unlike: Vec<usize> =
            (0..frames.len().max(frames_today.len())).filter(|&f| frames.get(f) != frames_today.get(f)).collect();
        println!(
            "{name:>17}: {differ} of {} bytes differ from the stroke taken as it came (by {most} at most); {} of {} \
             frames showed other than it had by then",
            after.len(),
            unlike.len(),
            frames.len()
        );
        if !unlike.is_empty() {
            failures
                .push(format!("{name}: frames {unlike:?} showed other than the stroke taken as it came had by then"));
        }
        if differ > 0 {
            failures.push(format!("{name}: {differ} bytes differ from the stroke taken as it came, by {most} at most"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// #499: with frames that hold the canvas 100 ms each (a heavy brush's on a tablet), every call
/// the app's thread makes for a pen's stroke comes back within a millisecond and never takes the
/// canvas: each move, prediction and ask for the deadline of a pen sending 470 events a second in
/// real time for a second, its lift, and the ticks that ask after the lift's end until a frame has
/// taken it (bound: `CALL_MOST`, 1 ms, each; 0 takes of the canvas). Before, each move waited up
/// to 20 ms for the canvas and was then kept for a tick, which laid its stamps on the app's thread;
/// the lift waited likewise and laid the stroke's end there. The stroke is whole once done: the
/// frames took every move's sample, once (bound: as many as were sent), and the default brush,
/// whose paint lies under the pen, left paint under each. A busy
/// machine can hold the app's thread up for longer than the bound on its own: the run is made
/// again (five at most) and the best counts. Printed: the slowest call of each kind.
#[test]
fn a_pens_calls_come_back_within_a_millisecond_while_frames_hold_the_canvas_100_ms() {
    const CALL_MOST: Duration = Duration::from_millis(1);
    const HOLD: Duration = Duration::from_millis(100);
    let mut failures = Vec::new();
    for (brush, size) in [("", 0.3), ("Highpoint", 0.15), ("Lestrade", 0.4)] {
        let name = if brush.is_empty() { "the default brush" } else { brush };
        let mut best: Option<(Duration, String)> = None;
        for _ in 0..5 {
            let Some(s) = tablet() else { return };
            if !brush.is_empty() && !use_brush(&s, brush, size) {
                println!("no {brush}: left out");
                break;
            }
            s.set_color(0.1, 0.1, 0.6);
            s.shared.set_frames_take_pen(true);
            let Some(w) = Window::of(&s) else { return };
            w.frame(&s);
            let before = w.read();
            let began = Instant::now();
            let now_ms = || 1000.0 + began.elapsed().as_secs_f64() * 1000.0;
            let at = |ms: f64| {
                let t = ((ms - 1000.0) / 1000.0) as f32;
                (150.0 + 700.0 * t, 400.0 + 120.0 * (t * 6.0).sin())
            };
            let sample = |ms: f64| pen(at(ms).0, at(ms).1, ms);
            s.touch_down(1, PointerKind::Stylus, sample(now_ms()));
            let stop = std::sync::atomic::AtomicBool::new(false);
            let mut slowest = [Duration::ZERO; 5];
            let mut took_canvas = 0usize;
            let mut sent = Vec::new();
            let mut told_after = None;
            let mut taken = 0;
            std::thread::scope(|scope| {
                // the render thread's part: each frame takes the canvas, the input waiting, draws,
                // and holds the canvas `HOLD` in all
                let frames = scope.spawn(|| {
                    while !stop.load(std::sync::atomic::Ordering::Acquire) {
                        let mut st = s.shared.lock();
                        let held = Instant::now();
                        w.frame_held(&s, &mut st);
                        std::thread::sleep(HOLD.saturating_sub(held.elapsed()));
                        drop(st);
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    // (the moves' samples this thread took into the stroke)
                    crate::SAMPLES_TAKEN_HERE.with(|n| n.get())
                });
                // (the first frame holds the canvas from here on)
                while !s.shared.state_locked() {
                    std::thread::yield_now();
                }
                let mut timed = |kind: usize, call: &mut dyn FnMut() -> Vec<TouchCommand>| {
                    let taken = crate::held::TAKEN_HERE.with(|n| n.get());
                    let t = Instant::now();
                    let out = call();
                    slowest[kind] = slowest[kind].max(t.elapsed());
                    took_canvas += crate::held::TAKEN_HERE.with(|n| n.get()) - taken;
                    out
                };
                let gap = Duration::from_secs_f64(1.0 / FAST_RATE);
                for k in 1..=FAST_RATE as u32 {
                    // (on time, as the pen's events come: spun for, as a sleep is coarse)
                    let due = began + gap * k;
                    while Instant::now() < due {
                        std::hint::spin_loop();
                    }
                    let ms = now_ms();
                    sent.push(ms);
                    let out = timed(0, &mut || s.touch_moves(vec![TouchMove { id: 1, samples: sample(ms) }]));
                    assert!(out.contains(&TouchCommand::Cursor { x: at(ms).0, y: at(ms).1 }), "{name}: {out:?}");
                    timed(1, &mut || {
                        s.stroke_predict(sample(ms + 2.0));
                        Vec::new()
                    });
                    timed(2, &mut || {
                        let _ = s.touch_deadline();
                        Vec::new()
                    });
                }
                let lifted_at = Instant::now();
                let ms = now_ms();
                sent.push(ms);
                let lifted = timed(3, &mut || s.touch_up(1, sample(ms)));
                assert!(lifted.contains(&TouchCommand::CursorGone), "{name}: {lifted:?}");
                // the ticks asked for, until one tells of the end a frame took
                while lifted_at.elapsed() < Duration::from_secs(5) {
                    let Some(due) = s.touch_deadline() else { break };
                    while now_ms() < due {
                        std::hint::spin_loop();
                    }
                    if timed(4, &mut || s.touch_tick(now_ms())).contains(&TouchCommand::StrokeEnded) {
                        told_after = Some(lifted_at.elapsed());
                        break;
                    }
                }
                stop.store(true, std::sync::atomic::Ordering::Release);
                taken = frames.join().unwrap();
            });
            assert!(!s.shared.touch_input_kept(), "{name}: input kept for later");
            assert_eq!(s.shared.lock().info.strokes, 1, "{name}: the stroke");
            let shown = w.settle(&s);
            let gaps = sent.iter().filter(|ms| brush.is_empty() && !painted_at(&shown, &before, at(**ms))).count();
            w.gpu.flush();
            assert_eq!(w.gpu.errors(), 0, "{name}: GPU errors");
            assert_eq!(gaps, 0, "{name}: samples without paint once lifted");
            // (all sent but the lift's, which ends the stroke)
            assert_eq!(taken, sent.len() - 1, "{name}: the moves' samples the frames took, of those sent");
            assert_eq!(took_canvas, 0, "{name}: the app's thread took the canvas");
            let told_after = told_after.unwrap_or_else(|| panic!("{name}: never told the stroke ended"));
            let most = slowest.iter().copied().max().unwrap_or_default();
            let said = format!(
                "{name:>17}: slowest move {:?}, prediction {:?}, deadline {:?}, lift {:?}, tick {:?}; told of the end \
                 {told_after:?} after the lift",
                slowest[0], slowest[1], slowest[2], slowest[3], slowest[4]
            );
            if best.as_ref().is_none_or(|(b, _)| most < *b) {
                best = Some((most, said));
            }
            if most < CALL_MOST {
                break;
            }
        }
        if let Some((most, said)) = best {
            println!("{said}");
            if most >= CALL_MOST {
                failures.push(format!("{name}: a call took {most:?} with the canvas held"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// What a pen costs the app's thread, and how soon its paint shows, before and after the stroke's
/// input waits for the frames (#499): for each brush of `PEN_BRUSHES` (the default, Highpoint
/// small, and the wet sets' heaviest), at each rate of `PEN_RATES` (240 and 470 samples a second,
/// one an event, each followed by the platform's prediction and the app's ask for the touches'
/// deadline, as the Android app sends them), a stroke of `PEN_SECONDS` (1) drawn in real time
/// through the touches while the render loop draws on its own thread, timed to a 60 Hz screen:
/// once taken on the app's thread as it comes ("before"), once waiting for the frames ("after").
/// Printed for each: an event's time on the app's thread (median, 95th percentile, slowest) and
/// the share of the pen's time it spent; and the delay from a sample's event to the frame that
/// first draws it (median, 95th, slowest). Run with `--ignored --nocapture --test-threads=1`.
#[test]
#[ignore]
fn pen_events_cost_and_paint_delay() {
    let env = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_owned());
    let rates: Vec<f64> = env("PEN_RATES", "240,470").split(',').filter_map(|r| r.parse().ok()).collect();
    let seconds: f64 = env("PEN_SECONDS", "1").parse().unwrap_or(1.0);
    let brushes = env("PEN_BRUSHES", "default:0.3,Highpoint:0.15,Lestrade:0.4,Elfin Saddle:0.4,Goodwill:0.4");
    let at_q = |v: &[f64], q: f64| {
        let mut v = v.to_vec();
        v.sort_by(f64::total_cmp);
        v.get(((v.len().max(1) - 1) as f64 * q).round() as usize).copied().unwrap_or(0.0)
    };
    for entry in brushes.split(',') {
        let (name, size) = entry.split_once(':').map_or((entry, 0.3), |(n, s)| (n, s.parse().unwrap_or(0.3)));
        let Some(s) = tablet() else { return };
        if name != "default" && !use_brush(&s, name, size) {
            println!("no {name}: left out");
            continue;
        }
        s.set_color(0.1, 0.1, 0.6);
        let period = Duration::from_secs_f64(1.0 / 60.0);
        let timeline = crate::pacing::Timeline { latch: Instant::now(), period, told: Instant::now() };
        let running = crate::tests::run_loop_timed(&s, READY, Some(timeline));
        settled(&s);
        for &rate in &rates {
            for (mode, waits) in [("before", false), ("after", true)] {
                s.shared.set_frames_take_pen(waits);
                let count = (rate * seconds) as u32;
                let gap = Duration::from_secs_f64(1.0 / rate);
                let at = |k: u32| {
                    let t = f64::from(k) / rate;
                    (150.0 + 700.0 * (t / seconds) as f32, 300.0 + 250.0 * (t as f32 * 5.0).sin())
                };
                let ms = |k: u32| 1000.0 + f64::from(k) * 1000.0 / rate;
                let samples = |k: u32| pen(at(k).0, at(k).1, ms(k));
                let _ = crate::frame_loop::holds::take_shown();
                let began = Instant::now();
                let mut sent = Vec::with_capacity(count as usize + 1);
                sent.push(Instant::now());
                s.touch_down(1, PointerKind::Stylus, samples(0));
                let mut events = Vec::with_capacity(count as usize);
                for k in 1..=count {
                    // (on time, as the pen's events come: spun for, as a sleep is coarse)
                    let due = began + gap * k;
                    while Instant::now() < due {
                        std::hint::spin_loop();
                    }
                    let t = Instant::now();
                    sent.push(t);
                    let _ = s.touch_moves(vec![TouchMove { id: 1, samples: samples(k) }]);
                    s.stroke_predict([1, 2].iter().flat_map(|&j| samples(k + j)).collect());
                    let _ = s.touch_deadline();
                    events.push(t.elapsed().as_secs_f64() * 1000.0);
                }
                let pen_time = began.elapsed().as_secs_f64() * 1000.0;
                // the frames go on drawing what came until they have it all, then the pen lifts
                let wait = Instant::now();
                while s.shared.input_waiting() && wait.elapsed() < Duration::from_secs(10) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                std::thread::sleep(Duration::from_millis(100));
                let shown = crate::frame_loop::holds::take_shown();
                let t = Instant::now();
                let _ = s.touch_up(1, samples(count + 1));
                let lift = t.elapsed().as_secs_f64() * 1000.0;
                settled(&s);
                // each sample's delay to the first frame drawing it
                let mut delays = Vec::new();
                let mut next = 1u32;
                for (when, newest) in &shown {
                    let reach = ((newest - 1000.0) * rate / 1000.0).round().max(0.0) as u32;
                    while next <= reach.min(count) {
                        if let Some(sent_at) = sent.get(next as usize) {
                            delays.push(when.saturating_duration_since(*sent_at).as_secs_f64() * 1000.0);
                        }
                        next += 1;
                    }
                }
                let busy: f64 = events.iter().sum();
                println!(
                    "{name:>12} {rate:>3} Hz {mode:>6}: event {:.3} ms (95th {:.3}, slowest {:.2}), the app's thread busy {:.0}%, lift {lift:.2} ms \
                     | paint {:.1} ms after its event (95th {:.1}, slowest {:.1}; {} of {count} samples shown) | {} frames",
                    at_q(&events, 0.5),
                    at_q(&events, 0.95),
                    events.iter().copied().fold(0.0, f64::max),
                    100.0 * busy / pen_time.max(1.0),
                    at_q(&delays, 0.5),
                    at_q(&delays, 0.95),
                    delays.iter().copied().fold(0.0, f64::max),
                    delays.len(),
                    shown.len(),
                );
                s.undo();
                settled(&s);
            }
        }
        s.shared.set_frames_take_pen(false);
        drop(running);
    }
}

/// Counted for the write-up, nothing bounded: the stamps the calligraphy brush testers found
/// lagging (Highpoint: its spacing 4%, its StreamLine 79%) lays for good each frame, and the
/// stamps of what runs ahead of those (from what is settled on to the pen), which are laid again
/// every frame, for a pen at 240 samples a second and a frame every 4 samples, drawn round a
/// circle at 1000 and 3000 window pixels a second at three sizes; the default brush beside it.
/// Printed for each: both counts a frame, at the middle of the frames and at the most, and the
/// stamps laid from the lift until the stroke is done.
#[test]
#[ignore = "a count for the write-up: run alone with --ignored --nocapture"]
fn highpoints_stamps_a_frame() {
    const RATE: f64 = 240.0;
    const FRAMES: u32 = 60;
    let middle_and_most = |counts: &[u64]| {
        let mut sorted = counts.to_vec();
        sorted.sort_unstable();
        (sorted.get(sorted.len() / 2).copied().unwrap_or(0), sorted.last().copied().unwrap_or(0))
    };
    for (brush, size, speed) in [
        ("Highpoint", 0.05, 1000.0),
        ("Highpoint", 0.15, 1000.0),
        ("Highpoint", 0.15, 3000.0),
        ("Highpoint", 0.5, 1000.0),
        ("Highpoint", 0.5, 3000.0),
        ("", 0.3, 1000.0),
        ("", 0.3, 3000.0),
    ] {
        let Some(s) = tablet() else { return };
        if !brush.is_empty() && !use_brush(&s, brush, size) {
            println!("no {brush}: left out");
            continue;
        }
        s.set_color(0.1, 0.1, 0.6);
        s.shared.set_frames_take_pen(true);
        let Some(w) = Window::of(&s) else { return };
        w.frame(&s);
        let (centre, radius) = (f64::from(SIDE) / 2.0, f64::from(SIDE) * 0.3);
        let at = |k: u32| {
            let turned = speed * f64::from(k) / RATE / radius;
            ((centre + radius * turned.cos()) as f32, (centre + radius * turned.sin()) as f32)
        };
        let samples = |k: u32| pen(at(k).0, at(k).1, 1000.0 + f64::from(k) * 1000.0 / RATE);
        let queued = |st: &crate::State| st.canvas.as_ref().map_or(0, |c| c.stamps_queued());
        s.touch_down(1, PointerKind::Stylus, samples(0));
        let (mut kept, mut ahead) = (Vec::new(), Vec::new());
        for f in 0..FRAMES {
            for e in 1..=4 {
                let k = f * 4 + e;
                s.touch_moves(vec![TouchMove { id: 1, samples: samples(k) }]);
                s.stroke_predict([1, 2].iter().flat_map(|&j| samples(k + j)).collect());
            }
            let mut st = s.shared.lock();
            let before = queued(&st);
            s.shared.take_queued_input(&mut st);
            let taken = queued(&st);
            st.draw_ahead();
            // (the first frames, the stroke's start still held back, left out)
            if f >= 10 {
                kept.push(taken - before);
                ahead.push(queued(&st) - taken);
            }
            w.frame_held(&s, &mut st);
        }
        let before = queued(&s.shared.lock());
        s.touch_up(1, samples(FRAMES * 4 + 1));
        w.settle(&s);
        let lift = queued(&s.shared.lock()) - before;
        let ((kept_middle, kept_most), (ahead_middle, ahead_most)) = (middle_and_most(&kept), middle_and_most(&ahead));
        println!(
            "{:>9} at size {size}, {speed} px/s: {kept_middle} stamps a frame laid for good (most {kept_most}), \
             {ahead_middle} laid again ahead of them (most {ahead_most}); {lift} from the lift on",
            if brush.is_empty() { "default" } else { brush }
        );
    }
}
