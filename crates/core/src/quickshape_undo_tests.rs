//! QuickShape through undo, redo and saving, as a hand meets it (Discord, v0.0.8): a rough square
//! drawn with a pencil and held snaps to a quadrilateral, its corners are dragged, it is kept, more
//! strokes go on; then every step is undone and redone, the artwork saved at each. A line snapped,
//! edited and kept as the last thing done goes back to the stroke it was made of, then to nothing.

use procraft_engine::geom::Vec2;
use procraft_gpu::wgpu;

use crate::tests::session;
use crate::{CanvasSession, PenSample, PointerKind, QuickShapeKind, TouchCommand};

/// The canvas's (and window's) side: the canvas fills the window, a canvas pixel to a window pixel.
const SIDE: u32 = 1024;

fn pen(x: f32, y: f32, time_ms: f64) -> Vec<PenSample> {
    vec![PenSample { x, y, pressure: 0.6, tilt: 0.0, orientation: 0.0, time_ms, roll: 0.0 }]
}

/// The rough square a hand draws round (212, 212) to (812, 812): down the left side, along the
/// bottom (bowing out below it by up to 34 pixels), up the right (bowing out by up to 30), back
/// along the top past where it began; the pen's points about 6 pixels apart.
fn rough_square() -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    let mut side = |from: (f32, f32), to: (f32, f32), bow: f32, wobble: f32| {
        let n = ((to.0 - from.0).hypot(to.1 - from.1) / 6.0).ceil().max(1.0) as usize;
        // the outward side's normal (the square goes round anticlockwise on the screen)
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let len = dx.hypot(dy).max(1e-3);
        let normal = (dy / len, -dx / len);
        for i in 0..n {
            let f = i as f32 / n as f32;
            let out_by = bow * (f * std::f32::consts::PI).sin() + wobble * (f * 23.0).sin();
            out.push((from.0 + dx * f + normal.0 * out_by, from.1 + dy * f + normal.1 * out_by));
        }
    };
    side((216.0, 204.0), (208.0, 816.0), 6.0, 3.0);
    side((208.0, 816.0), (816.0, 812.0), 34.0, 4.0);
    side((816.0, 812.0), (810.0, 214.0), 30.0, 3.0);
    side((810.0, 214.0), (250.0, 208.0), 8.0, 3.0);
    out
}

/// A slightly wavy line a hand draws from (180, 120) to (840, 150), bowing up by 26 pixels.
fn rough_line() -> Vec<(f32, f32)> {
    (0..=110)
        .map(|i| {
            let f = i as f32 / 110.0;
            (180.0 + 660.0 * f, 120.0 + 30.0 * f - 26.0 * (f * std::f32::consts::PI).sin())
        })
        .collect()
}

/// The canvas drawn to a window as the render thread draws it, the touches' input taken first.
struct Window {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    started: std::time::Instant,
    frames: usize,
}

impl Window {
    fn new(s: &CanvasSession) -> Window {
        let gpu = s.shared.lock().gpu.clone().unwrap();
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("window"),
            size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        Window { texture, view, started: std::time::Instant::now(), frames: 0 }
    }

    fn frame(&mut self, s: &CanvasSession) {
        let mut st = s.shared.lock();
        s.shared.take_queued_input(&mut st);
        st.draw_frame(
            &self.view,
            wgpu::TextureFormat::Rgba8Unorm,
            (SIDE, SIDE),
            procraft_engine::profile::Profile::Srgb,
            self.started,
        );
        self.frames += 1;
    }

    /// Frames drawn until nothing more is asked of them (3000 at most).
    fn settle(&mut self, s: &CanvasSession) {
        for _ in 0..3000 {
            let more = {
                let st = s.shared.lock();
                st.needs_frame
                    || s.shared.touch_input_kept()
                    || st.canvas.as_deref().is_some_and(procraft_gpu::Canvas::busy)
                    || st.shape.as_ref().is_some_and(|e| e.moves_behind() > 0)
            };
            if !more {
                return;
            }
            self.frame(s);
        }
    }

    /// What the window shows (RGBA8, rows top to bottom).
    fn shown(&self, s: &CanvasSession) -> Vec<u8> {
        let gpu = s.shared.lock().gpu.clone().unwrap();
        procraft_gpu::read_texture(&gpu, &self.texture, SIDE, SIDE).unwrap()
    }
}

/// A stroke drawn by the pen (pointer `id`) through the touches along `points` from `t` (ms), 8 ms
/// a point, four points a move and a frame after every fourth move; lifted unless `hold`, which
/// holds it still until it snaps (and then lifts it). When it ended (ms), and what the touches asked.
fn draw(
    s: &CanvasSession,
    w: &mut Window,
    id: u64,
    points: &[(f32, f32)],
    t: f64,
    hold: bool,
) -> (f64, Vec<TouchCommand>) {
    let mut asked = Vec::new();
    let Some(&(x0, y0)) = points.first() else { return (t, asked) };
    asked.extend(s.touch_down(id, PointerKind::Stylus, pen(x0, y0, t)));
    let mut at = t;
    for (k, chunk) in points[1..].chunks(4).enumerate() {
        let samples: Vec<PenSample> = chunk
            .iter()
            .map(|&(x, y)| {
                at += 8.0;
                pen(x, y, at)[0]
            })
            .collect();
        asked.extend(s.touch_move(id, samples));
        if k % 4 == 3 {
            w.frame(s);
        }
    }
    let &(xn, yn) = points.last().unwrap();
    if hold {
        // held still: a few samples where it stopped, then the wait runs out
        for _ in 0..4 {
            at += 8.0;
            asked.extend(s.touch_move(id, pen(xn, yn, at)));
        }
        w.frame(s);
        at += 700.0;
        asked.extend(s.touch_tick(at));
        w.frame(s);
    }
    at += 8.0;
    asked.extend(s.touch_up(id, pen(xn, yn, at)));
    w.frame(s);
    (at + 100.0, asked)
}

/// A tap of the pen at (`x`, `y`) at `t` (ms): it ends a shape's editing, keeping it.
fn tap(s: &CanvasSession, w: &mut Window, x: f32, y: f32, t: f64) -> f64 {
    s.touch_down(7, PointerKind::Stylus, pen(x, y, t));
    s.touch_up(7, pen(x, y, t + 40.0));
    w.frame(s);
    t + 200.0
}

/// Handle `index` of the edited shape dragged by the pen by (`dx`, `dy`) in 10 moves from `t` (ms),
/// a frame after each.
fn drag_handle(s: &CanvasSession, w: &mut Window, index: usize, (dx, dy): (f32, f32), t: f64) -> f64 {
    let info = s.quickshape_info().expect("a shape edited");
    let (hx, hy) = (info.handles[2 * index], info.handles[2 * index + 1]);
    s.touch_down(8, PointerKind::Stylus, pen(hx, hy, t));
    for k in 1..=10 {
        let f = k as f32 / 10.0;
        s.touch_move(8, pen(hx + dx * f, hy + dy * f, t + f64::from(k) * 16.0));
        w.frame(s);
    }
    s.touch_up(8, pen(hx + dx, hy + dy, t + 180.0));
    w.frame(s);
    t + 300.0
}

/// The open shape's outline (canvas pixels), as its stroke is drawn along it.
fn outline(s: &CanvasSession) -> Vec<Vec2> {
    s.shared.lock().shape.as_ref().map(|e| e.samples().iter().map(|p| p.pos).collect()).unwrap_or_default()
}

/// The current layer's pixels (premultiplied RGBA8); a stroke or shape still open is kept first.
fn layer(s: &CanvasSession) -> Vec<u8> {
    let mut st = s.shared.lock();
    let id = st.doc.current();
    st.layer_pixels(id).unwrap()
}

/// Where paint may be: within `reach` pixels of any of `paths`' points (canvas pixels, each a
/// pixel or two apart).
fn reach_mask(paths: &[&[Vec2]], reach: f32) -> Vec<bool> {
    let mut mask = vec![false; (SIDE * SIDE) as usize];
    let r = reach.ceil() as i32;
    for path in paths {
        // (points filled in between, so that none is more than a pixel from the next)
        for pair in path.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let n = a.distance(b).ceil().max(1.0) as usize;
            for i in 0..=n {
                let p = a + (b - a) * (i as f32 / n as f32);
                let (cx, cy) = (p.x.round() as i32, p.y.round() as i32);
                for y in (cy - r).max(0)..=(cy + r).min(SIDE as i32 - 1) {
                    for x in (cx - r).max(0)..=(cx + r).min(SIDE as i32 - 1) {
                        if ((x - cx) * (x - cx) + (y - cy) * (y - cy)) as f32 <= reach * reach {
                            mask[(y as u32 * SIDE + x as u32) as usize] = true;
                        }
                    }
                }
            }
        }
    }
    mask
}

/// The pixels of `now` changed from `before` (a channel off by more than 3), and of those, how many
/// lie outside `allowed`; the most a channel is off.
fn changed_outside(now: &[u8], before: &[u8], allowed: Option<&[bool]>) -> (usize, usize, u8) {
    let (mut changed, mut outside, mut most) = (0, 0, 0u8);
    for (i, (a, b)) in now.chunks(4).zip(before.chunks(4)).enumerate() {
        let off = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        most = most.max(off);
        if off > 3 {
            changed += 1;
            if allowed.is_none_or(|m| !m[i]) {
                outside += 1;
            }
        }
    }
    (changed, outside, most)
}

/// The pixels of a window's picture that show paint (a channel darker than 200 on the white
/// background) outside `allowed`.
fn shown_outside(shown: &[u8], allowed: &[bool]) -> usize {
    shown.chunks(4).zip(allowed).filter(|(p, ok)| !**ok && p.iter().take(3).any(|&c| c < 200)).count()
}

/// What went wrong in a story, each said once.
#[derive(Default)]
struct Wrong(Vec<String>);

impl Wrong {
    fn check(&mut self, ok: bool, what: impl FnOnce() -> String) {
        if !ok {
            let said = what();
            println!("  wrong: {said}");
            self.0.push(said);
        }
    }
}

/// The artwork saved into `dir`, as the app saves it: what went wrong if it wasn't.
fn save(s: &CanvasSession, dir: &std::path::Path, when: &str, wrong: &mut Wrong) {
    let saved = s.save(dir.to_string_lossy().into_owned());
    wrong.check(saved.is_ok(), || format!("{when}: the save failed ({:?})", saved.err()));
    wrong.check(s.edits_saved() == Some(s.edits()), || format!("{when}: the save left changes unsaved"));
}

/// The Discord story (v0.0.8) with the stock brush `brush` at `size`, on a canvas laying its paint
/// at the pace `rate` sets (work a millisecond: two million is a tablet's, two hundred thousand a
/// slow one's; none, the PC's own): a rough square drawn and held snaps to a quadrilateral; two of
/// its corners are dragged; a tap keeps it; a cross and a second square are drawn. Every step is
/// undone and redone. Then a line drawn and held snaps, an end of it is dragged, the app's Done
/// keeps it, and it is undone back to the line as it snapped (its edits one step), to the stroke it
/// was made of and to nothing, then redone; and a second line kept by a tap away from it, which
/// paints nothing and is no step of its own, is undone back to its stroke and to nothing, then
/// redone. Looked at throughout: no paint of the stroke a shape was made of shown or left where the
/// shape doesn't go, at every frame from the snap on and in the layer; after each undo and redo,
/// the layer as it was at that step; the artwork saved at each step and the last save opened again
/// as it was; no GPU error and the device kept. What went wrong; none if there is no GPU.
fn quadrilateral_story(brush: &str, size: f32, rate: Option<f64>) -> Option<Vec<String>> {
    let s = session(SIDE, SIDE)?;
    s.shared.set_touch_mail_on(true);
    s.set_display_scale(2.0);
    let at = {
        let st = s.shared.lock();
        st.library.iter().enumerate().find_map(|(set, entry)| {
            let at = entry.brushes.iter().position(|b| b.name == brush)?;
            Some((set as u32, at as u32))
        })
    };
    let (set, index) = at.unwrap_or_else(|| panic!("no {brush} in the library"));
    assert!(s.select_brush(set, index));
    crate::big_pictures::wait_for_big_pictures(std::time::Duration::from_secs(60));
    s.set_brush_size(size);
    s.set_color(0.05, 0.05, 0.1);
    let (gpu, diameter) = {
        let mut guard = s.shared.lock();
        let st = &mut *guard;
        if let Some(rate) = rate {
            let canvas = st.canvas.as_mut()?;
            canvas.set_in_place_rate(Some(rate));
            canvas.set_dry_paced(true, Some(rate));
        }
        let (tool, current) = (st.tool, st.doc.current());
        let diameter = st.stroke_brush(tool, current).2 * st.brush_scale();
        (st.gpu.clone()?, diameter)
    };
    // paint reaches this far from where its stamps go (the brush's half-width, grain and edge
    // and the streamline's lag on the hand's strokes besides)
    let reach = diameter * 0.6 + 4.0;
    let hand_reach = reach + 6.0;
    let pace = rate.map_or_else(String::new, |r| format!(" at {r:.0} work a ms"));
    println!("{brush}{pace}: {diameter:.1} pixels across");
    let dir = std::env::temp_dir().join(format!(
        "procraft-quad-{}-{}-{}",
        brush.replace(' ', "-"),
        rate.map_or(0, |r| r as u64),
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let mut wrong = Wrong::default();
    let mut w = Window::new(&s);
    w.frame(&s);
    let empty = layer(&s);
    save(&s, &dir, "the canvas new", &mut wrong);

    // the rough square drawn and held: it snaps
    let (t, asked) = draw(&s, &mut w, 1, &rough_square(), 1000.0, true);
    assert!(asked.contains(&TouchCommand::ShapeSnapped), "{brush}: the square didn't snap ({asked:?})");
    let info = s.quickshape_info().expect("the shape open after the lift");
    println!("  snapped to {:?} ({:?})", info.kind, info.choices);
    s.set_shape_editing(true);
    // (the autosave's look while it is edited: nothing is saved, nothing is kept)
    let idle = s.save_if_idle(dir.to_string_lossy().into_owned());
    wrong.check(matches!(idle, Ok(false)), || format!("the autosave while the shape is edited: {idle:?}"));
    // shown as it is laid, frame by frame: never the square as drawn where the shape doesn't go
    let (mut shown_most, mut shown_frames, mut frames) = (0, 0, 0);
    for _ in 0..3000 {
        let allowed = reach_mask(&[&outline(&s)], reach);
        let off = shown_outside(&w.shown(&s), &allowed);
        shown_most = shown_most.max(off);
        shown_frames += usize::from(off > 0);
        let more = {
            let st = s.shared.lock();
            st.needs_frame || st.canvas.as_deref().is_some_and(procraft_gpu::Canvas::busy)
        };
        if !more {
            break;
        }
        w.frame(&s);
        frames += 1;
    }
    println!("  laid {frames} frames after the lift");
    wrong.check(shown_most == 0, || {
        format!(
            "snapped: up to {shown_most} pixels of the square as drawn shown off the shape, in {shown_frames} frames"
        )
    });

    // two corners dragged by the pen, then a tap away from it keeps it
    let mut t = drag_handle(&s, &mut w, 0, (-30.0, -24.0), t);
    w.settle(&s);
    t = drag_handle(&s, &mut w, 2, (26.0, 30.0), t);
    w.settle(&s);
    let shape = outline(&s);
    let allowed = reach_mask(&[&shape], reach);
    let shown = shown_outside(&w.shown(&s), &allowed);
    wrong.check(shown == 0, || format!("edited: {shown} pixels shown off the shape"));
    t = tap(&s, &mut w, 60.0, 980.0, t);
    w.settle(&s);
    wrong.check(s.quickshape_info().is_none(), || "the tap didn't keep the shape".to_owned());
    let kept = layer(&s);
    let (_, off, _) = changed_outside(&kept, &empty, Some(&allowed));
    wrong.check(off == 0, || format!("kept: {off} pixels painted off the shape (the square as drawn left behind)"));
    save(&s, &dir, "the shape kept", &mut wrong);

    // a cross and a second square drawn after it
    let mut steps = vec![("the canvas new", empty.clone()), ("the shape kept", kept)];
    let cross_a: Vec<(f32, f32)> =
        (0..=60).map(|i| (300.0 + 7.0 * i as f32, 512.0 + (i as f32 * 0.2).sin() * 4.0)).collect();
    let cross_b: Vec<(f32, f32)> =
        (0..=60).map(|i| (512.0 + (i as f32 * 0.2).sin() * 4.0, 300.0 + 7.0 * i as f32)).collect();
    let inner: Vec<(f32, f32)> = (0..=200)
        .map(|i| {
            let a = i as f32 / 200.0 * std::f32::consts::TAU;
            let r = 140.0 / a.cos().abs().max(a.sin().abs()) + 6.0 * (a * 9.0).sin();
            (512.0 + r * a.cos(), 512.0 + r * a.sin())
        })
        .collect();
    for (name, points) in
        [("the cross's first stroke", &cross_a), ("its second", &cross_b), ("the second square", &inner)]
    {
        let (end, _) = draw(&s, &mut w, 1, points, t, false);
        t = end;
        w.settle(&s);
        steps.push((name, layer(&s)));
        save(&s, &dir, name, &mut wrong);
    }

    // every step undone, then redone: the layer as it was at each, saved each time
    for k in (0..steps.len() - 1).rev() {
        let said = s.undo();
        w.settle(&s);
        let (name, expected) = &steps[k];
        let now = layer(&s);
        let (changed, _, most) = changed_outside(&now, expected, None);
        wrong.check(changed == 0, || {
            format!("undone back to {name} ({said:?}): {changed} pixels unlike it then (a channel off by up to {most})")
        });
        save(&s, &dir, &format!("undone back to {name}"), &mut wrong);
    }
    let more = s.undo();
    w.settle(&s);
    let (changed, _, _) = changed_outside(&layer(&s), &empty, None);
    wrong.check(changed == 0, || format!("an undo past the first step ({more:?}) changed {changed} pixels"));
    for (name, expected) in &steps[1..] {
        let said = s.redo();
        w.settle(&s);
        let now = layer(&s);
        let (changed, _, most) = changed_outside(&now, expected, None);
        wrong.check(changed == 0, || {
            format!("redone to {name} ({said:?}): {changed} pixels unlike it then (a channel off by up to {most})")
        });
        save(&s, &dir, &format!("redone to {name}"), &mut wrong);
    }
    let before_line = steps.last().map(|(_, l)| l.clone()).unwrap_or_default();

    // a line drawn and held snaps; an end of it dragged; kept as the app's Done keeps it
    let line: Vec<Vec2> = rough_line().into_iter().map(|(x, y)| Vec2::new(x, y)).collect();
    let (end, asked) = draw(&s, &mut w, 1, &rough_line(), t + 500.0, true);
    assert!(asked.contains(&TouchCommand::ShapeSnapped), "{brush}: the line didn't snap ({asked:?})");
    let first_line = outline(&s);
    s.set_shape_editing(true);
    w.settle(&s);
    t = drag_handle(&s, &mut w, 1, (0.0, 40.0), end);
    w.settle(&s);
    let edited_line = outline(&s);
    s.quickshape_done();
    s.set_shape_editing(false);
    w.settle(&s);
    let line_kept = layer(&s);
    let (_, off, _) = changed_outside(&line_kept, &before_line, Some(&reach_mask(&[&edited_line], reach)));
    wrong.check(off == 0, || format!("the line kept: {off} pixels painted off it (the line as drawn left behind)"));
    save(&s, &dir, "the line kept", &mut wrong);
    // undone: its edit taken back (all its edits are one step once it is kept), the line as it
    // snapped
    s.undo();
    w.settle(&s);
    let line_snapped = layer(&s);
    let (changed, off, _) = changed_outside(&line_snapped, &before_line, Some(&reach_mask(&[&first_line], reach)));
    wrong.check(changed > 100 && off == 0, || {
        format!("the line's edit undone: {changed} pixels painted, {off} of them off the line as it snapped")
    });
    save(&s, &dir, "the line's edit undone", &mut wrong);
    // undone again: the stroke it was made of, as drawn (where the line went and it didn't, nothing)
    s.undo();
    w.settle(&s);
    let as_drawn = layer(&s);
    let (changed, off, _) = changed_outside(&as_drawn, &before_line, Some(&reach_mask(&[&line], hand_reach)));
    wrong.check(changed > 100 && off == 0, || {
        format!("the line undone to its stroke: {changed} pixels painted, {off} of them off the stroke as drawn")
    });
    let (_, off, _) = changed_outside(&as_drawn, &line_snapped, Some(&reach_mask(&[&line, &first_line], hand_reach)));
    wrong.check(off == 0, || format!("the line undone to its stroke: {off} pixels changed off both"));
    save(&s, &dir, "the line undone to its stroke", &mut wrong);
    s.undo();
    w.settle(&s);
    let (changed, _, most) = changed_outside(&layer(&s), &before_line, None);
    wrong.check(changed == 0, || format!("the line's stroke undone: {changed} pixels left (a channel off by {most})"));
    save(&s, &dir, "the line's stroke undone", &mut wrong);
    s.redo();
    w.settle(&s);
    let (changed, _, most) = changed_outside(&layer(&s), &as_drawn, None);
    wrong.check(changed == 0, || format!("the line's stroke redone: {changed} pixels unlike it (off by {most})"));
    save(&s, &dir, "the line's stroke redone", &mut wrong);
    s.redo();
    w.settle(&s);
    let (changed, _, most) = changed_outside(&layer(&s), &line_snapped, None);
    wrong.check(changed == 0, || format!("the line redone as it snapped: {changed} pixels unlike it (off by {most})"));
    save(&s, &dir, "the line redone as it snapped", &mut wrong);
    // and its edit redone, as one step
    s.redo();
    w.settle(&s);
    let again = layer(&s);
    let (changed, _, most) = changed_outside(&again, &line_kept, None);
    wrong.check(changed == 0, || format!("the line's edit redone: {changed} pixels unlike it kept (off by {most})"));
    save(&s, &dir, "the line redone", &mut wrong);

    // a second line snapped and kept by a tap away from it, which paints nothing and is no step of
    // its own: undone, the line gives way to the stroke it was made of, as the one kept by Done did,
    // and undone again it is gone; redone, the stroke, then the line as it snapped
    let lower: Vec<(f32, f32)> = rough_line().into_iter().map(|(x, y)| (x, y + 800.0)).collect();
    let lower_drawn: Vec<Vec2> = lower.iter().map(|&(x, y)| Vec2::new(x, y)).collect();
    let (end, asked) = draw(&s, &mut w, 1, &lower, t + 500.0, true);
    assert!(asked.contains(&TouchCommand::ShapeSnapped), "{brush}: the second line didn't snap ({asked:?})");
    s.set_shape_editing(true);
    w.settle(&s);
    let lower_line = outline(&s);
    tap(&s, &mut w, 60.0, 980.0, end);
    w.settle(&s);
    let tapped = layer(&s);
    let (changed, off, _) = changed_outside(&tapped, &again, Some(&reach_mask(&[&lower_line], reach)));
    wrong.check(changed > 100 && off == 0, || {
        format!("the second line kept by a tap: {changed} pixels painted, {off} of them off it")
    });
    save(&s, &dir, "the second line kept", &mut wrong);
    s.undo();
    w.settle(&s);
    let lower_as_drawn = layer(&s);
    let (changed, off, _) = changed_outside(&lower_as_drawn, &again, Some(&reach_mask(&[&lower_drawn], hand_reach)));
    wrong.check(changed > 100 && off == 0, || {
        format!("the second line undone to its stroke: {changed} pixels painted, {off} of them off the stroke as drawn")
    });
    save(&s, &dir, "the second line undone to its stroke", &mut wrong);
    s.undo();
    w.settle(&s);
    let (changed, _, most) = changed_outside(&layer(&s), &again, None);
    wrong.check(changed == 0, || format!("the second line's stroke undone: {changed} pixels left (off by {most})"));
    save(&s, &dir, "the second line's stroke undone", &mut wrong);
    s.redo();
    w.settle(&s);
    let (changed, _, most) = changed_outside(&layer(&s), &lower_as_drawn, None);
    wrong.check(changed == 0, || format!("the second line's stroke redone: {changed} pixels off (by {most})"));
    save(&s, &dir, "the second line's stroke redone", &mut wrong);
    s.redo();
    w.settle(&s);
    let again = layer(&s);
    let (changed, _, most) = changed_outside(&again, &tapped, None);
    wrong.check(changed == 0, || format!("the second line redone: {changed} pixels unlike it (off by {most})"));
    save(&s, &dir, "the second line redone", &mut wrong);

    // the last save opened again holds the layer as it is
    let opened = CanvasSession::open(dir.to_string_lossy().into_owned());
    wrong.check(opened.is_ok(), || format!("the last save didn't open: {:?}", opened.as_ref().err()));
    if let Ok(opened) = opened {
        opened.use_gpu(gpu.clone());
        let read = {
            let mut st = opened.shared.lock();
            st.window_size = (SIDE, SIDE);
            st.view = Some(procraft_engine::view::View::fit((SIDE, SIDE), (SIDE, SIDE)));
            st.ensure_canvas();
            let id = st.doc.current();
            st.layer_pixels(id)
        };
        let (changed, _, most) = changed_outside(&read.unwrap_or_default(), &again, None);
        wrong.check(changed == 0, || format!("opened again: {changed} pixels unlike the layer saved (off by {most})"));
    }
    let _ = std::fs::remove_dir_all(&dir);
    gpu.flush();
    wrong.check(gpu.errors() == 0, || format!("{} GPU errors", gpu.errors()));
    wrong.check(!gpu.is_lost(), || "the GPU's device lost".to_owned());
    println!("  {} frames", w.frames);
    Some(wrong.0.into_iter().map(|said| format!("{brush}{pace}: {said}")).collect())
}

/// Discord (v0.0.8): a rough square drawn with a pencil and held snapped to a Quadrilateral, its
/// corners dragged; strokes drawn after it; undone, the square as drawn showed where the shape
/// didn't go, and leaving, the artwork couldn't be saved. With a pencil whose paint is laid in place
/// (the library's first brush, wet), a textured one, a plain one and a dual one, at the PC's pace
/// and a slow tablet's: see [`quadrilateral_story`] for the story and what is looked at. (Before, at
/// a snap the canvas held the picture as it was until the shape's stroke was all laid, which showed
/// the square as drawn beside the shape: with the dual pencil, 4169 pixels of it off the shape for
/// 10 frames on the PC, 3389 for 32 at the slow pace.)
#[test]
fn a_quadrilateral_edited_kept_drawn_over_undone_and_redone_leaves_no_stroke_behind_and_saves() {
    let mut wrong = Vec::new();
    for (brush, size) in [("Pangolin", 0.35), ("6B Pencil", 0.35), ("Monoline", 0.15), ("Aberdeen", 0.3)] {
        for rate in [None, Some(2e5)] {
            match quadrilateral_story(brush, size, rate) {
                Some(w) => wrong.extend(w),
                None => return,
            }
        }
    }
    assert!(wrong.is_empty(), "{} things went wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// The log's warnings and errors in this process, with the name of the thread each was said on (a
/// test's thread is named after it), once [`hear_the_log`] has set the logger.
static HEARD: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

struct Heard;

impl log::Log for Heard {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }

    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            let thread = std::thread::current().name().unwrap_or_default().to_owned();
            HEARD.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((thread, record.args().to_string()));
        }
    }

    fn flush(&self) {}
}

/// Sets [`Heard`] as the process's logger; false if another was set first.
fn hear_the_log() -> bool {
    static SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SET.get_or_init(|| {
        let set = log::set_logger(&Heard).is_ok();
        if set {
            log::set_max_level(log::LevelFilter::Warn);
        }
        set
    })
}

/// What this thread said in the log.
fn heard_here() -> Vec<String> {
    let thread = std::thread::current().name().unwrap_or_default().to_owned();
    let heard = HEARD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    heard.iter().filter(|(t, _)| *t == thread).map(|(_, said)| said.clone()).collect()
}

/// A save that fails says why in the log: into a folder that can't be made (a file stands where
/// it would be), and from a GPU device that was lost. Before, leaving an artwork that couldn't be
/// saved asked to stay or leave and logged nothing of why.
#[test]
fn a_save_that_fails_says_why_in_the_log() {
    if !hear_the_log() {
        println!("skipped: another logger was set first");
        return;
    }
    let Some(s) = session(64, 64) else { return };
    let blocked = std::env::temp_dir().join(format!("procraft-save-blocked-{}", std::process::id()));
    std::fs::write(&blocked, b"not a folder").unwrap();
    let failed = s.save(blocked.join("artwork").to_string_lossy().into_owned());
    let _ = std::fs::remove_file(&blocked);
    let Err(e) = failed else { panic!("a save under a file worked") };
    let said = heard_here();
    assert!(said.iter().any(|l| l.starts_with("saving the artwork: ") && l.contains(&e.to_string())), "{said:?}");
    // the device lost
    {
        let st = s.shared.lock();
        let gpu = st.gpu.as_ref().unwrap();
        gpu.device.destroy();
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        assert!(gpu.is_lost());
    }
    let dir = std::env::temp_dir().join(format!("procraft-save-lost-{}", std::process::id()));
    let failed = s.save(dir.to_string_lossy().into_owned());
    let _ = std::fs::remove_dir_all(&dir);
    assert!(failed.is_err(), "a save from a lost device worked");
    let said = heard_here();
    assert!(said.iter().any(|l| l.starts_with("saving the artwork: ") && l.contains("lost")), "{said:?}");
}

/// A circle drawn and held snaps; in Edit Shape each of its handles is dragged out, in, past the
/// opposite end and almost onto it (an ellipse a few pixels thin), then it is kept and undone, with
/// a dry brush, a wet one with a second, one built up by its rule and one laid in place (#510:
/// adjusting a circle turned the whole canvas black until undone). At every frame: no GPU error,
/// the device kept, under 1% of the window black (the paint is blue on white), and every value in
/// the strokes' textures a number.
#[test]
fn a_circle_whose_handles_are_dragged_never_turns_the_canvas_black() {
    use procraft_engine::brush::{Brush, Rendering};
    type Wanted = Box<dyn Fn(&Brush) -> bool>;
    let kinds: [(&str, Wanted); 4] = [
        ("dry", Box::new(|b: &Brush| b.secondary.is_none() && !b.mixes_wet() && !b.laid_in_place())),
        ("wet with a second", Box::new(|b: &Brush| b.mixes_wet() && b.secondary.is_some())),
        (
            "built up by its rule",
            Box::new(|b: &Brush| {
                !b.mixes_wet() && !b.laid_in_place() && matches!(b.rendering, Rendering::Gradual | Rendering::Capped)
            }),
        ),
        ("laid in place", Box::new(|b: &Brush| b.laid_in_place())),
    ];
    // round (512, 512), 250 pixels out give or take 4, the pen's points 6 pixels apart, a little
    // past where it began
    let circle: Vec<(f32, f32)> = (0..=275)
        .map(|k| {
            let a = k as f32 * 0.024;
            let r = 250.0 + 4.0 * (a * 5.0).sin();
            (512.0 + r * a.cos(), 512.0 + r * a.sin())
        })
        .collect();
    let black = |px: &[u8]| px.chunks(4).filter(|p| p.iter().take(3).all(|&c| c < 6)).count();
    for (kind, wanted) in &kinds {
        let Some(s) = session(SIDE, SIDE) else { return };
        s.set_display_scale(2.0);
        let at = {
            let st = s.shared.lock();
            st.library.iter().enumerate().find_map(|(set, entry)| {
                let at = entry.brushes.iter().position(wanted)?;
                Some((set as u32, at as u32))
            })
        };
        let (set, index) = at.unwrap_or_else(|| panic!("no {kind} brush in the library"));
        assert!(s.select_brush(set, index));
        crate::big_pictures::wait_for_big_pictures(std::time::Duration::from_secs(60));
        s.set_brush_size(0.3);
        s.set_color(0.2, 0.4, 0.8);
        let gpu = s.shared.lock().gpu.clone().unwrap();
        let mut w = Window::new(&s);
        let look = |w: &Window, when: &str| {
            assert_eq!(gpu.errors(), 0, "{kind}, {when}: GPU errors");
            assert!(!gpu.is_lost(), "{kind}, {when}: the device lost");
            let shown = w.shown(&s);
            let dark = black(&shown);
            assert!(dark * 100 < shown.len() / 4, "{kind}, {when}: {dark} of the window's pixels black");
            let floats = {
                let st = s.shared.lock();
                st.canvas.as_ref().unwrap().stroke_floats(&gpu).unwrap()
            };
            for (k, f) in floats.iter().enumerate() {
                let bad = f.iter().filter(|v| !v.is_finite()).count();
                assert_eq!(bad, 0, "{kind}, {when}: {bad} values not numbers or infinite in stroke texture {k}");
            }
        };
        w.frame(&s);
        let (mut t, asked) = draw(&s, &mut w, 1, &circle, 1000.0, true);
        assert!(asked.contains(&TouchCommand::ShapeSnapped), "{kind}: the circle didn't snap ({asked:?})");
        let info = s.quickshape_info().expect("the shape open after the lift");
        if info.choices.contains(&QuickShapeKind::Circle) {
            s.quickshape_choose(QuickShapeKind::Circle);
        }
        s.set_shape_editing(true);
        w.settle(&s);
        look(&w, "snapped");
        let kept = s.quickshape_info().expect("the shape edited");
        assert!(
            matches!(kept.kind, QuickShapeKind::Circle | QuickShapeKind::Ellipse),
            "{kind}: snapped to {:?}",
            kept.kind
        );
        // each handle by the pen: out, in, past the opposite end, and almost onto it
        for (index, by) in
            [(0, (120.0, 0.0)), (1, (0.0, -150.0)), (2, (-40.0, 30.0)), (3, (0.0, -900.0)), (0, (-700.0, 0.0))]
        {
            let info = s.quickshape_info().expect("the shape edited");
            let (hx, hy) = (info.handles[2 * index], info.handles[2 * index + 1]);
            s.touch_down(8, PointerKind::Stylus, pen(hx, hy, t));
            for k in 1..=10 {
                let f = k as f32 / 10.0;
                s.touch_move(8, pen(hx + by.0 * f, hy + by.1 * f, t + f64::from(k) * 16.0));
                w.frame(&s);
                look(&w, &format!("handle {index} dragged by {by:?}, move {k}"));
            }
            s.touch_up(8, pen(hx + by.0, hy + by.1, t + 180.0));
            w.settle(&s);
            look(&w, &format!("handle {index} let go"));
            t += 300.0;
        }
        tap(&s, &mut w, 40.0, 1000.0, t);
        w.settle(&s);
        look(&w, "kept");
        s.undo();
        w.settle(&s);
        look(&w, "undone");
    }
}
