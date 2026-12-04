//! QuickShape as a hand meets it: small ellipses drawn by hand (a lumpy loop, the pen landing with
//! a tick, slowing into the hold, sampled as a tablet samples), the finger that snaps a held shape,
//! and how long a big shape takes to follow a drag.

use std::f32::consts::TAU;

use procraft_engine::geom::Vec2;

use crate::tests::{sample, session};
use crate::{CanvasSession, PenSample, PointerKind, QuickShapeInfo, QuickShapeKind, TouchCommand};

/// A loop as a hand draws it, in window points.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hand {
    pub(crate) centre: (f32, f32),
    /// Its half-axes, and the turn of the first from across.
    pub(crate) rx: f32,
    pub(crate) ry: f32,
    pub(crate) tilt: f32,
    /// Where on it the pen lands (a turn about the centre), which way it goes (1 or -1), and how
    /// far round (1 is once round, more runs on past its start).
    pub(crate) start: f32,
    pub(crate) way: f32,
    pub(crate) turns: f32,
    /// How long the loop takes, ms.
    pub(crate) ms: f64,
    /// How lumpy it is: the radius wanders by this share.
    pub(crate) lump: f32,
    /// How far in from its start the end comes as it runs on (window points), as a loop that
    /// crosses inside its start.
    pub(crate) end_in: f32,
    /// The tick the pen lands with (window points), outwards before it sets off round.
    pub(crate) tick: f32,
    pub(crate) seed: u32,
}

impl Hand {
    pub(crate) fn small(turns: f32) -> Hand {
        Hand {
            centre: (300.0, 300.0),
            rx: 48.0,
            ry: 34.0,
            tilt: 0.35,
            start: -1.9,
            way: -1.0,
            turns,
            ms: 620.0,
            lump: 0.05,
            end_in: 0.0,
            tick: 0.0,
            seed: 7,
        }
    }

    /// The pen's samples, 240 a second (with the hand's tremor of a third of a point), then held
    /// still for the shape to snap (`hold_ms`, trembling on the spot).
    pub(crate) fn samples(&self, hold_ms: f64) -> Vec<PenSample> {
        let mut seed = self.seed.wrapping_mul(2_654_435_761).wrapping_add(1);
        let mut tremor = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.7
        };
        let (sin, cos) = self.tilt.sin_cos();
        let at = |a: f32, inward: f32| {
            let lumps = 1.0 + self.lump * (0.6 * (2.0 * a + 1.3).sin() + 0.4 * (3.0 * a + 0.4).sin());
            let (x, y) = ((self.rx * lumps - inward) * a.cos(), (self.ry * lumps - inward) * a.sin());
            (self.centre.0 + x * cos - y * sin, self.centre.1 + x * sin + y * cos)
        };
        let step = 1000.0 / 240.0;
        let n = (self.ms / step).ceil() as usize;
        let mut out = Vec::with_capacity(n + 200);
        // the tick: the pen lands off the loop and sweeps onto it
        let first = at(self.start, 0.0);
        let out_way = (first.0 - self.centre.0, first.1 - self.centre.1);
        let len = (out_way.0 * out_way.0 + out_way.1 * out_way.1).sqrt().max(1.0);
        let ticks = if self.tick > 0.0 { 6 } else { 0 };
        for k in 0..ticks {
            let f = 1.0 - k as f32 / ticks as f32;
            let off = self.tick * f;
            out.push((first.0 + out_way.0 / len * off, first.1 + out_way.1 / len * off));
        }
        for i in 0..=n {
            let u = (i as f64 / n as f64) as f32;
            // setting off, going on, slowing into the hold
            let p = 0.25 * u + 0.75 * u * u * (3.0 - 2.0 * u);
            let a = self.start + self.way * self.turns * TAU * p;
            out.push(at(a, self.end_in * p.powi(8)));
        }
        let mut samples: Vec<PenSample> = out
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| PenSample {
                x: x + tremor(),
                y: y + tremor(),
                pressure: 0.6,
                tilt: 0.0,
                orientation: 0.0,
                time_ms: i as f64 * step,
                roll: 0.0,
            })
            .collect();
        if let Some(&end) = samples.last() {
            let held = (hold_ms / step) as usize;
            for k in 1..=held {
                let (x, y) = (end.x + tremor() * 0.6, end.y + tremor() * 0.6);
                samples.push(PenSample { x, y, time_ms: end.time_ms + k as f64 * step, ..end });
            }
        }
        samples
    }
}

/// The widest gap, in turns, between the turns about `centre` of the points of `outline`, the
/// ellipse with half-axes `a` and `b` (from its centre) taken as round.
fn widest_gap(outline: &[Vec2], centre: Vec2, a: Vec2, b: Vec2) -> f32 {
    let det = a.x * b.y - a.y * b.x;
    if det.abs() < 1e-6 || outline.is_empty() {
        return 1.0;
    }
    let mut turns: Vec<f32> = outline
        .iter()
        .map(|p| {
            let d = *p - centre;
            let (u, v) = ((d.x * b.y - d.y * b.x) / det, (a.x * d.y - a.y * d.x) / det);
            v.atan2(u).rem_euclid(TAU) / TAU
        })
        .collect();
    turns.sort_by(f32::total_cmp);
    let wrap = turns.first().copied().unwrap_or(0.0) + 1.0 - turns.last().copied().unwrap_or(0.0);
    turns.windows(2).map(|w| w[1] - w[0]).fold(wrap, f32::max)
}

/// What a held stroke of `samples` snapped to, and the widest gap (in turns) its outline leaves.
fn snap(s: &CanvasSession, samples: &[PenSample], kind: PointerKind) -> (Option<QuickShapeKind>, f32) {
    s.stroke_begin(kind, samples[..1].to_vec());
    s.stroke_add(samples[1..].to_vec());
    let shape = s.quickshape_hold().map(|i| i.kind);
    let gap = {
        let st = s.shared.lock();
        st.shape.as_ref().map_or(1.0, |edit| {
            let (_, nodes) = edit.geometry();
            let outline: Vec<Vec2> = edit.samples().iter().map(|s| s.pos).collect();
            match nodes.as_slice() {
                [c, a, b, ..] if matches!(shape, Some(QuickShapeKind::Ellipse | QuickShapeKind::Circle)) => {
                    widest_gap(&outline, *c, *a - *c, *b - *c)
                }
                _ => 1.0,
            }
        })
    };
    s.stroke_end(vec![]);
    s.quickshape_done();
    s.undo();
    (shape, gap)
}

/// An ellipse's or circle's centre and mean radius (window points), from its handles (the ends of
/// its axes).
fn round_of(info: &QuickShapeInfo) -> (Vec2, f32) {
    let h = |i: usize| Vec2::new(info.handles[2 * i], info.handles[2 * i + 1]);
    let c = (h(0) + h(2)) * 0.5;
    (c, (h(0).distance(c) + h(1).distance(c)) * 0.5)
}

fn touch_at(x: f32, y: f32, time_ms: f64) -> Vec<PenSample> {
    vec![PenSample { x, y, pressure: 0.6, tilt: 0.0, orientation: 0.0, time_ms, roll: 0.0 }]
}

/// A loop drawn by `kind` (pointer 1) and held until it snaps, through the touches as the app
/// hands them over. Its last sample.
fn draw_and_hold(s: &CanvasSession, kind: PointerKind, hand: &Hand) -> PenSample {
    let samples = hand.samples(700.0);
    s.touch_down(1, kind, samples[..1].to_vec());
    for chunk in samples[1..].chunks(4) {
        s.touch_move(1, chunk.to_vec());
    }
    let last = *samples.last().unwrap();
    // (the hand's tremor restarts the wait, so it runs out after the last sample)
    let out = s.touch_tick(last.time_ms + 700.0);
    assert!(out.contains(&TouchCommand::ShapeSnapped), "{kind:?}: no snap ({out:?})");
    last
}

/// #411: a held ellipse snapped to a circle by a second finger, sized by the pen still holding it
/// and dropped, keeps the size it was dragged to, wherever the snapping finger was: the pen's lift
/// lets the shape go as it shows, and the finger lifting after it does nothing more. (The finger's
/// lift ended the stroke, and the shape grew or shrank to where the finger was, here more than
/// four times as big.) A finger snaps beside a pen as beside a finger: it was taken for a hand.
#[test]
fn a_circle_snapped_by_a_finger_keeps_the_size_it_was_dragged_to_when_dropped() {
    for kind in [PointerKind::Finger, PointerKind::Stylus] {
        let Some(s) = session(1024, 1024) else { return };
        s.set_display_scale(2.0);
        s.set_brush_size(0.1);
        let hand = Hand::small(1.04);
        let last = draw_and_hold(&s, kind, &hand);
        let snapped = s.quickshape_info().expect("a shape");
        assert_eq!(snapped.kind, QuickShapeKind::Ellipse, "{kind:?}");
        // a finger down far off, in a corner: a circle
        let t = last.time_ms;
        let out = s.touch_down(2, PointerKind::Finger, touch_at(60.0, 980.0, t + 20.0));
        assert!(out.contains(&TouchCommand::ShapeChanged), "{kind:?}: {out:?}");
        let circle = s.quickshape_info().unwrap();
        assert_eq!(circle.kind, QuickShapeKind::Circle, "{kind:?}");
        let (centre, r0) = round_of(&circle);
        // the pen drags it out half as big again, straight away from its middle
        let from = Vec2::new(last.x, last.y);
        let away = (from - centre).normalized_or(Vec2::new(1.0, 0.0));
        let reach = from.distance(centre);
        for k in 1..=10 {
            let at = from + away * (reach * 0.5 * k as f32 / 10.0);
            s.touch_move(1, touch_at(at.x, at.y, t + 40.0 + f64::from(k) * 8.0));
        }
        let (c_drag, r_drag) = round_of(&s.quickshape_info().unwrap());
        assert!((r_drag / r0 - 1.5).abs() < 0.02, "{kind:?}: dragged from {r0} to {r_drag}");
        assert!(c_drag.distance(centre) < 0.5);
        // the pen lifts where it is; the finger then wanders off and lifts
        let end = from + away * (reach * 0.5);
        let out = s.touch_up(1, touch_at(end.x, end.y, t + 140.0));
        assert!(out.contains(&TouchCommand::StrokeEnded), "{kind:?}: {out:?}");
        s.touch_move(2, touch_at(40.0, 1000.0, t + 160.0));
        s.touch_up(2, touch_at(30.0, 1010.0, t + 180.0));
        let dropped = s.quickshape_info().expect("still open to edit");
        let (c_end, r_end) = round_of(&dropped);
        assert_eq!(dropped.kind, QuickShapeKind::Circle, "{kind:?}");
        assert!((r_end - r_drag).abs() < 0.5, "{kind:?}: dragged to {r_drag}, dropped at {r_end}");
        assert!(c_end.distance(c_drag) < 0.5, "{kind:?}: moved from {c_drag:?} to {c_end:?}");
        println!("{kind:?}: snapped r {r0:.1}, dragged to {r_drag:.1}, dropped at {r_end:.1}");
        s.quickshape_done();
    }
}

/// A finger tapped while the pen holds a snapped ellipse switches it to a circle, and it stays a
/// circle as the finger lifts (the tester's video of the reference: a quick tap turns it, and each
/// tap after turns it back and forth); the pen's lift keeps what shows. Before, the circle showed
/// only while the finger was down, so a quick tap seemed to do nothing.
#[test]
fn a_finger_tapped_on_a_held_shape_switches_it_and_it_stays_switched() {
    let Some(s) = session(1024, 1024) else { return };
    s.set_display_scale(2.0);
    s.set_brush_size(0.1);
    let last = draw_and_hold(&s, PointerKind::Stylus, &Hand::small(1.04));
    let t = last.time_ms;
    let mut kinds = Vec::new();
    // four quick taps (60 ms down, 250 ms apart), as in the video
    for (k, at) in [(60.0f32, 980.0f32), (90.0, 960.0), (70.0, 990.0), (100.0, 970.0)].into_iter().enumerate() {
        let down = t + 20.0 + 250.0 * k as f64;
        let id = 2 + k as u64;
        let out = s.touch_down(id, PointerKind::Finger, touch_at(at.0, at.1, down));
        assert!(out.contains(&TouchCommand::ShapeChanged), "tap {k}: {out:?}");
        s.touch_up(id, touch_at(at.0, at.1, down + 60.0));
        kinds.push(s.quickshape_info().unwrap().kind);
    }
    use QuickShapeKind::{Circle, Ellipse};
    assert_eq!(kinds, vec![Circle, Ellipse, Circle, Ellipse]);
    // once more, and the pen lifts: the circle is kept
    let down = t + 1100.0;
    s.touch_down(9, PointerKind::Finger, touch_at(60.0, 980.0, down));
    s.touch_up(9, touch_at(60.0, 980.0, down + 60.0));
    let circle = s.quickshape_info().unwrap();
    assert_eq!(circle.kind, Circle);
    s.touch_up(1, touch_at(last.x, last.y, down + 120.0));
    let kept = s.quickshape_info().unwrap();
    assert_eq!((kept.kind, kept.handles), (Circle, circle.handles));
    s.quickshape_done();
}

/// #411: small loops drawn by hand (lumpy, landing with a tick or not, slowing into the hold)
/// snap to ellipses: one run on past its start, crossing inside it or not, closes with no piece
/// missing; one stopped short half way round or more is the ellipse left open by the gap the
/// stroke left, as the reference has it (it goes by how far round the ellipse a stroke goes); one
/// that goes less far is an arc of it.
#[test]
fn small_hand_drawn_loops_snap_to_ellipses_closed_or_open_as_drawn() {
    let Some(s) = session(1024, 1024) else { return };
    s.set_display_scale(2.0);
    s.set_brush_size(0.1);
    let mut wrong = Vec::new();
    let mut loops = 0;
    for (rx, ry) in [(30.0, 22.0), (48.0, 34.0), (80.0, 58.0)] {
        for (turns, tick, end_in) in [
            (1.03, 0.0, 0.0),
            (1.08, 4.0, 0.0),
            (1.12, 0.0, 6.0),
            (1.18, 5.0, 4.0),
            (1.5, 0.0, 0.0),
            (1.8, 4.0, 4.0),
            (0.62, 0.0, 0.0),
            (0.75, 4.0, 0.0),
            (0.85, 0.0, 0.0),
            (0.92, 5.0, 0.0),
            (0.4, 0.0, 0.0),
        ] {
            for seed in [3, 11] {
                loops += 1;
                let hand = Hand { rx, ry, turns, tick, end_in, seed, ..Hand::small(turns) };
                let (kind, gap) = snap(&s, &hand.samples(700.0), PointerKind::Finger);
                let what =
                    format!("{rx}x{ry} {turns} round, tick {tick}, {end_in} in, seed {seed}: {kind:?}, gap {gap:.3}");
                let right = if turns < 0.5 {
                    kind == Some(QuickShapeKind::Arc)
                } else if turns >= 1.0 {
                    kind == Some(QuickShapeKind::Ellipse) && gap < 0.02
                } else {
                    kind == Some(QuickShapeKind::Ellipse) && (gap - (1.0 - turns)).abs() < 0.05
                };
                if !right {
                    wrong.push(what);
                }
            }
        }
    }
    println!("{} of {loops} hand-drawn loops snapped wrong", wrong.len());
    assert!(wrong.is_empty(), "{} of {loops} snapped wrong: {wrong:#?}", wrong.len());
}

#[test]
#[ignore]
fn survey_hand_drawn_small_ellipses() {
    let Some(s) = session(1024, 1024) else { return };
    s.set_display_scale(2.0);
    s.set_brush_size(0.1);
    for (rx, ry) in [(30.0, 22.0), (48.0, 34.0), (80.0, 58.0), (140.0, 100.0)] {
        for turns in [0.62, 0.75, 0.85, 0.92, 0.97, 1.0, 1.04, 1.1, 1.18] {
            for (lump, tick, end_in) in [(0.03, 0.0, 0.0), (0.06, 4.0, 0.0), (0.05, 0.0, 6.0), (0.08, 5.0, 4.0)] {
                let hand = Hand { rx, ry, turns, lump, tick, end_in, ..Hand::small(turns) };
                let (kind, gap) = snap(&s, &hand.samples(700.0), PointerKind::Finger);
                let want = (1.0 - turns).max(0.0);
                println!(
                    "r {rx:>3}x{ry:<3} turns {turns:.2} lump {lump:.2} tick {tick} in {end_in}: {kind:?}, gap {gap:.3} (drawn {want:.3})"
                );
            }
        }
    }
}

/// The brushes a big shape's drag is timed with.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DragBrush {
    /// A plain round pen, packed tight.
    RoundPen,
    /// The stock pastel: a grain, big soft stamps.
    SoftPastel,
    /// Wet paint laid in place, with a second.
    WetDual,
}

/// What one drag of a big shape measured: per frame, how long it took (the move, the frame drawn
/// and the GPU waited for, ms) and how many moves the stroke laid trailed behind the shape; the
/// frames after the drag until the stroke caught up; the stamps laid; and the line's width across
/// the outline (canvas pixels) as the shape first snapped, once caught up after the drag, and kept.
struct DragTimes {
    frames: Vec<f64>,
    behind: Vec<u64>,
    catch_up: usize,
    stamps: usize,
    width_snapped: usize,
    width_dragged: usize,
    width_kept: usize,
}

fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

fn worst(v: &[f64]) -> f64 {
    v.iter().copied().fold(0.0, f64::max)
}

/// The width (pixels) of the dark run crossing row `y` of `shown` (`side` square) nearest `x`.
fn width_at(shown: &[u8], side: u32, x: i32, y: i32) -> usize {
    let dark = |x: i32| (0..side as i32).contains(&x) && shown[((y as u32 * side + x as u32) * 4) as usize] < 128;
    let Some(near) = (0..side as i32).filter(|&i| dark(i)).min_by_key(|&i| (i - x).abs()) else { return 0 };
    let (mut a, mut b) = (near, near);
    while dark(a - 1) {
        a -= 1;
    }
    while dark(b + 1) {
        b += 1;
    }
    (b - a + 1) as usize
}

/// How many moves the stroke laid trails behind the shape.
fn behind(st: &crate::State) -> u64 {
    st.shape.as_ref().map_or(0, |edit| edit.moves_behind())
}

/// A circle of 50 window points (200 canvas pixels, the canvas 4096 square in a 1024 window)
/// drawn with `brush`, held until it snaps, let go, and its outline dragged out to 448 window points
/// (1792 canvas pixels) 16 at a time, a move and a frame (drawn and waited for) each display frame.
fn drag_a_big_circle(brush: DragBrush) -> Option<DragTimes> {
    use procraft_engine::brush::{Brush, Taper};
    use procraft_engine::profile::Profile;
    use procraft_gpu::wgpu;
    use std::time::Instant;
    const SIDE: u32 = 1024;
    const CANVAS: u32 = 4096;
    let s = session(CANVAS, SIDE)?;
    let gpu = s.shared.lock().gpu.clone()?;
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("quickshape drag"),
        size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let started = Instant::now();
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    {
        let mut st = s.shared.lock();
        let tool = st.tool;
        let pastel = st
            .library
            .iter()
            .flat_map(|set| set.brushes.iter())
            .find(|b| b.grain.image.is_some() && b.secondary.is_none() && !b.mixes_wet() && b.name.contains("Pastel"))
            .cloned();
        let chosen = st.brush_mut(tool)?;
        *chosen = match (brush, pastel) {
            (DragBrush::SoftPastel, Some(b)) => Brush { pen_taper: Taper::NONE, ..b },
            (DragBrush::SoftPastel, None) => return None,
            _ => Brush { spacing: 0.03, pen_taper: Taper::NONE, ..Brush::round_pen() },
        };
        if brush == DragBrush::WetDual {
            chosen.set_setting("wet_dilution", 0.6);
            chosen.set_setting("wet_charge", 0.5);
            chosen.set_setting("wet_pull", 0.5);
            chosen.secondary = Some(Box::new(Brush::round_pen()));
            chosen.set_setting("dual_blend", 1.0);
        }
    }
    s.set_color(0.0, 0.0, 0.0);
    s.set_brush_size(0.2);
    let frame = |st: &mut crate::State| {
        st.draw_frame(&view, wgpu::TextureFormat::Rgba8Unorm, (SIDE, SIDE), Profile::Srgb, started);
    };
    // the line's width across the outline's left, where it crosses the middle row (canvas pixels)
    let width = |radius: f32| -> Option<usize> {
        let mut guard = s.shared.lock();
        let st = &mut *guard;
        let (canvas, gpu) = (st.canvas.as_mut()?, st.gpu.as_ref()?);
        canvas.render(gpu, &mut st.doc, None);
        let shown = canvas.read_composite(gpu).ok()?;
        Some(width_at(&shown, CANVAS, (2048.0 - radius * 4.0) as i32, 2048))
    };
    let (cx, cy, r0) = (512.0f32, 512.0f32, 50.0f32);
    let pen: Vec<PenSample> = (0..=100)
        .map(|i| {
            let a = i as f32 / 100.0 * TAU;
            PenSample {
                x: cx + r0 * a.cos(),
                y: cy + r0 * a.sin(),
                pressure: 1.0,
                tilt: 0.0,
                orientation: 0.0,
                time_ms: f64::from(i) * 8.0,
                roll: 0.0,
            }
        })
        .collect();
    s.stroke_begin(PointerKind::Stylus, pen[..1].to_vec());
    s.stroke_add(pen[1..].to_vec());
    s.quickshape_hold()?;
    s.stroke_end(vec![]);
    frame(&mut s.shared.lock());
    gpu.wait().ok()?;
    let width_snapped = width(r0)?;
    let mut times = DragTimes {
        frames: Vec::new(),
        behind: Vec::new(),
        catch_up: 0,
        stamps: 0,
        width_snapped,
        width_dragged: 0,
        width_kept: 0,
    };
    // a move and a frame each display frame (60 a second), as a screen draws them
    let display = std::time::Duration::from_micros(16_667);
    let vsync = |since: Instant| std::thread::sleep(display.saturating_sub(since.elapsed()));
    s.quickshape_pin(cx + r0, cy, true)?;
    let mut x = cx + r0;
    while x < cx + 448.0 {
        x += 16.0;
        let t = Instant::now();
        s.quickshape_pin(x, cy, false)?;
        let mut st = s.shared.lock();
        frame(&mut st);
        gpu.wait().ok()?;
        times.frames.push(ms(t));
        times.behind.push(behind(&st));
        drop(st);
        vsync(t);
    }
    // let go: frames go on until the stroke laid is the shape's
    s.quickshape_unpin();
    while behind(&s.shared.lock()) > 0 && times.catch_up < 600 {
        let t = Instant::now();
        frame(&mut s.shared.lock());
        gpu.wait().ok()?;
        times.catch_up += 1;
        vsync(t);
    }
    times.stamps = s.shared.lock().stroke.as_ref().map_or(0, |b| b.stamps().len());
    let radius = x - cx;
    times.width_dragged = width(radius)?;
    s.quickshape_done();
    times.width_kept = width(radius)?;
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    Some(times)
}

/// How long a big shape takes to follow a drag (see [`drag_a_big_circle`]), by brush: a frame of
/// the drag at most as long as the bound says, the stroke caught up within a few frames of the
/// drag's end, and the line as wide dragged out as it was snapped and as it is kept (the stroke is
/// laid again along the shape, never stretched).
/// `cargo test -p procraft-core --release quickshape_drag_frames -- --ignored --nocapture --test-threads 1`
#[test]
#[ignore]
fn quickshape_drag_frames() {
    let mut wrong = Vec::new();
    for (brush, bound) in [(DragBrush::RoundPen, 12.0), (DragBrush::SoftPastel, 12.0), (DragBrush::WetDual, 60.0)] {
        let Some(t) = drag_a_big_circle(brush) else { return };
        let most_behind = t.behind.iter().copied().max().unwrap_or(0);
        println!(
            "{brush:?}: {} stamps; a drag frame {:.2} ms median, {:.2} worst ({} frames); the stroke trailing by {most_behind} moves at most, caught up {} frames after; width snapped {} px, dragged {} px, kept {} px",
            t.stamps,
            median(&t.frames),
            worst(&t.frames),
            t.frames.len(),
            t.catch_up,
            t.width_snapped,
            t.width_dragged,
            t.width_kept,
        );
        if median(&t.frames) >= bound {
            wrong.push(format!("{brush:?}: frames of {:.2} ms", median(&t.frames)));
        }
        if t.catch_up >= 120 {
            wrong.push(format!("{brush:?}: caught up {} frames after the drag", t.catch_up));
        }
        // (a soft grained line's width, read across it, goes with the grain where it is read)
        if t.width_snapped == 0 || t.width_dragged as f32 > t.width_snapped as f32 * 1.25 + 1.0 {
            wrong.push(format!("{brush:?}: stretched"));
        }
        if t.width_kept.abs_diff(t.width_dragged) > 1 {
            wrong.push(format!("{brush:?}: shown otherwise than kept"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// How the canvas lays a heavy shape's strokes in [`heavy_shape`]: at its own pace, all of it in
/// each frame, or as a slow GPU's pace allows (two million work a millisecond, set).
#[derive(Clone, Copy, Debug, PartialEq)]
enum ShapePace {
    Own,
    AtOnce,
    SlowGpu,
}

/// What [`heavy_shape`] measured (ms): the longest any frame held the canvas, and the longest a
/// frame's GPU work took after it (waited for); each frame's hold; the drag's frames, in how many
/// the picture changed; the frames and the time from
/// the lift until the shape's stroke was all laid, and from keeping it until it was in its layer;
/// the most GPU time a frame gave the stamps by the rates it went by (ms); the stamps along the
/// shape; and the layer as kept.
struct HeavyShape {
    longest_hold: f64,
    longest_gpu: f64,
    holds: Vec<f64>,
    drag_frames: usize,
    drag_shown: usize,
    spent_most: f64,
    drag_moves_behind: u64,
    settle_frames: usize,
    settle_ms: f64,
    keep_frames: usize,
    keep_ms: f64,
    stamps: usize,
    layer: Vec<u8>,
}

/// QuickShape with a heavy brush (`brush`, from the library, at full size) on a 1600 x 2560 canvas
/// in a window of that size, by finger as a tablet's test drives it: a circle of 250 pixels drawn
/// in a second, held until it snaps, dragged out to 650 pixels over 1.3 s (a move every 8 ms, as
/// many as came while the frame before was drawn going in at once), lifted (a time-lapse frame
/// asked for, as the app asks), frames drawn until its stroke is laid, then kept and frames drawn
/// until it is in its layer. Each frame's GPU work is waited for after it (outside the canvas's
/// lock).
fn heavy_shape(brush: &str, pace: ShapePace) -> Option<HeavyShape> {
    use procraft_engine::profile::Profile;
    use procraft_engine::view::View;
    use procraft_gpu::{Gpu, wgpu};
    use std::time::{Duration, Instant};
    let (width, height) = (1600u32, 2560u32);
    let gpu = Gpu::headless().ok()?;
    let s = CanvasSession::new(width, height);
    {
        let mut st = s.shared.lock();
        st.window_size = (width, height);
        st.view = Some(View::fit((width, height), (width, height)));
        st.gpu = Some(gpu.clone());
        st.ensure_canvas();
        let canvas = st.canvas.as_mut()?;
        match pace {
            ShapePace::Own => {}
            ShapePace::AtOnce => {
                canvas.set_dry_paced(false, None);
                canvas.set_in_place_paced(false);
                canvas.set_relay_at_once(Duration::from_secs(3600));
                canvas.set_record_most(Duration::from_secs(3600));
            }
            ShapePace::SlowGpu => {
                canvas.set_dry_paced(true, Some(2e6));
                canvas.set_in_place_rate(Some(2e6));
            }
        }
    }
    let at = {
        let st = s.shared.lock();
        st.library.iter().enumerate().find_map(|(set, entry)| {
            let at = entry.brushes.iter().position(|b| b.name == brush)?;
            Some((set as u32, at as u32))
        })
    };
    let (set, index) = at?;
    assert!(s.select_brush(set, index));
    crate::big_pictures::wait_for_big_pictures(Duration::from_secs(60));
    s.set_brush_size(1.0);
    s.set_color(0.1, 0.2, 0.5);
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("window"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let started = Instant::now();
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    let (mut longest_hold, mut longest_gpu, mut holds) = (0.0f64, 0.0f64, Vec::new());
    let changed = std::cell::Cell::new(false);
    // a frame drawn (timed under the lock) and its GPU work waited for; whether more are wanted
    let mut frame = |s: &CanvasSession| -> bool {
        let more = {
            let mut st = s.shared.lock();
            let queued = st.canvas.as_ref().map(|c| c.queued_work()).unwrap_or_default();
            let before = st.canvas.as_ref().map_or(0, |c| c.composites());
            let t = Instant::now();
            st.draw_frame(&view, format, (width, height), Profile::Srgb, started);
            let held = ms(t.elapsed());
            changed.set(st.canvas.as_ref().map_or(0, |c| c.composites()) != before);
            if held > 200.0 && std::env::var("HEAVY_SHAPE_SAY").is_ok() {
                println!("  frame {} held {held:.0} ms; queued before it: {queued}", holds.len());
            }
            longest_hold = longest_hold.max(held);
            holds.push(held);
            st.needs_frame
                || st.shape.as_ref().is_some_and(|e| e.moves_behind() > 0)
                || st.canvas.as_ref().is_some_and(|c| c.lays_over_frames() || c.catching_up() || c.relaying())
        };
        let t = Instant::now();
        gpu.flush();
        longest_gpu = longest_gpu.max(ms(t.elapsed()));
        more
    };
    let (cx, cy) = (800.0f32, 1280.0f32);
    let pen =
        |x: f32, y: f32, t: f64| PenSample { x, y, pressure: 1.0, tilt: 0.0, orientation: 0.0, time_ms: t, roll: 0.0 };
    // the circle, a sample every 8 ms over a second, then held still
    let round: Vec<PenSample> = (0..=125)
        .map(|i| {
            let a = i as f32 / 125.0 * TAU - TAU / 4.0;
            pen(cx + 250.0 * a.cos(), cy + 250.0 * a.sin(), f64::from(i) * 8.0)
        })
        .collect();
    s.stroke_begin(PointerKind::Finger, round[..1].to_vec());
    for chunk in round[1..].chunks(2) {
        s.stroke_add(chunk.to_vec());
        frame(&s);
    }
    let last = round[round.len() - 1];
    s.stroke_add((1..60).map(|i| pen(last.x, last.y, last.time_ms + f64::from(i) * 8.0)).collect());
    s.quickshape_hold()?;
    frame(&s);
    // dragged from its top out to 650 pixels from the centre, a move every 8 ms in real time
    let drag: Vec<PenSample> =
        (0..=162).map(|i| pen(cx, cy - 250.0 - 400.0 * i as f32 / 162.0, 2000.0 + f64::from(i) * 8.0)).collect();
    let drag_began = Instant::now();
    let mut sent = 0;
    let mut drag_frames = 0;
    let mut drag_shown = 0;
    let mut drag_moves_behind = 0;
    while sent < drag.len() {
        let due = ((ms(drag_began.elapsed()) / 8.0) as usize + 1).min(drag.len());
        if due > sent {
            s.stroke_add(drag[sent..due].to_vec());
            sent = due;
        }
        frame(&s);
        drag_frames += 1;
        drag_shown += usize::from(changed.get());
        drag_moves_behind = drag_moves_behind.max(s.shared.lock().shape.as_ref().map_or(0, |e| e.moves_behind()));
        if drag_began.elapsed() > Duration::from_secs(300) {
            break;
        }
    }
    let dir = std::env::temp_dir().join(format!("procraft-heavy-shape-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let lapse = crate::TimeLapse::new(dir.to_string_lossy().into_owned());
    s.stroke_end(vec![]);
    // (the app asks for a time-lapse frame as the pen lifts)
    s.record_time_lapse(std::sync::Arc::clone(&lapse));
    if std::env::var("HEAVY_SHAPE_SAY").is_ok() {
        let st = s.shared.lock();
        println!(
            "  lifted after {drag_frames} drag frames: {}",
            st.canvas.as_ref().map(|c| c.queued_work()).unwrap_or_default()
        );
    }
    let lifted = Instant::now();
    let mut settle_frames = 0;
    while frame(&s) && settle_frames < 5000 && lifted.elapsed() < Duration::from_secs(300) {
        settle_frames += 1;
    }
    let settle_ms = ms(lifted.elapsed());
    let stamps = s.shared.lock().stroke.as_ref().map_or(0, |b| b.stamps().len());
    let kept = Instant::now();
    s.quickshape_done();
    let mut keep_frames = 0;
    while frame(&s) && keep_frames < 5000 && kept.elapsed() < Duration::from_secs(300) {
        keep_frames += 1;
    }
    let keep_ms = ms(kept.elapsed());
    s.keep_time_lapse();
    let _ = std::fs::remove_dir_all(&dir);
    let spent_most = s.shared.lock().canvas.as_ref().map_or(0.0, |c| c.paced_spent().0);
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    let current = s.layers().iter().find(|l| l.current).map_or(0, |l| l.id);
    let layer = s.shared.lock().layer_pixels(procraft_engine::document::LayerId(current))?;
    Some(HeavyShape {
        longest_hold,
        longest_gpu,
        holds,
        drag_frames,
        drag_shown,
        spent_most,
        drag_moves_behind,
        settle_frames,
        settle_ms,
        keep_frames,
        keep_ms,
        stamps,
        layer,
    })
}

/// A heavy brush's shape dragged big (see [`heavy_shape`]), Quicksilver at full size unless
/// `HEAVY_SHAPE_BRUSH` names another: what each frame holds the canvas for, how the picture follows
/// the drag, how long the stroke takes to be laid and kept, and whether it is kept as laid at once.
/// Bounds: no frame holds the canvas a second; the shape is laid within 30 s of the lift and kept
/// within 10 s; the picture changes through the drag (its stroke laid as itself at the GPU's pace,
/// each time the last is laid, so on a slow GPU not every frame); a slow GPU's frames give the stamps
/// at most 200 ms (150 ms and the least lot of each part); kept as laid at once, bit for bit.
/// (Before: one frame held it 2.1 s, the picture never changed through the drag, and the stroke
/// was laid 97 s after the lift, 28 moves of it queued and laid in turn.)
/// `cargo test -p procraft-core --release heavy_shape_frames -- --ignored --nocapture --test-threads 1`
#[test]
#[ignore]
fn heavy_shape_frames() {
    let brush = std::env::var("HEAVY_SHAPE_BRUSH").unwrap_or_else(|_| "Quicksilver".to_owned());
    let paces = std::env::var("HEAVY_SHAPE_PACES").unwrap_or_else(|_| "own,once,slow".to_owned());
    let mut kept: Vec<(ShapePace, Vec<u8>)> = Vec::new();
    let mut wrong = Vec::new();
    for pace in [ShapePace::Own, ShapePace::AtOnce, ShapePace::SlowGpu] {
        let name = match pace {
            ShapePace::Own => "own",
            ShapePace::AtOnce => "once",
            ShapePace::SlowGpu => "slow",
        };
        if !paces.split(',').any(|p| p == name) {
            continue;
        }
        let Some(h) = heavy_shape(&brush, pace) else { return };
        let mut sorted = h.holds.clone();
        sorted.sort_by(f64::total_cmp);
        let top: Vec<String> = sorted.iter().rev().take(6).map(|v| format!("{v:.0}")).collect();
        println!(
            "{brush} {pace:?}: {} stamps; longest hold {:.0} ms (top {}), longest GPU wait {:.0} ms; drag {} frames, \
             the picture changed in {}, {} moves behind at most; settled {} frames {:.0} ms after the \
             lift; kept {} frames {:.0} ms; {} frames; a frame gave the stamps {:.0} ms of the GPU at most by its rates",
            h.stamps,
            h.longest_hold,
            top.join(" "),
            h.longest_gpu,
            h.drag_frames,
            h.drag_shown,
            h.drag_moves_behind,
            h.settle_frames,
            h.settle_ms,
            h.keep_frames,
            h.keep_ms,
            h.holds.len(),
            h.spent_most
        );
        if h.longest_hold >= 1000.0 {
            wrong.push(format!("{pace:?}: a frame held the canvas {:.0} ms", h.longest_hold));
        }
        if h.settle_ms >= 30_000.0 || h.keep_ms >= 10_000.0 {
            wrong.push(format!("{pace:?}: laid {:.0} ms after the lift, kept {:.0} ms after", h.settle_ms, h.keep_ms));
        }
        if pace != ShapePace::AtOnce && h.drag_shown < 3 {
            wrong.push(format!("{pace:?}: the picture changed in {} of {} drag frames", h.drag_shown, h.drag_frames));
        }
        if pace == ShapePace::SlowGpu && h.spent_most > 200.0 {
            wrong.push(format!("{pace:?}: a frame gave the stamps {:.0} ms of the GPU", h.spent_most));
        }
        kept.push((pace, h.layer));
    }
    if let Some((_, at_once)) = kept.iter().find(|(p, _)| *p == ShapePace::AtOnce) {
        for (pace, layer) in kept.iter().filter(|(p, _)| *p != ShapePace::AtOnce) {
            let differ = layer.iter().zip(at_once).filter(|(a, b)| a != b).count();
            let most = layer.iter().zip(at_once).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
            println!("{brush} {pace:?}: {differ} channels kept otherwise than laid at once, by {most} levels at most");
            if differ > 0 {
                wrong.push(format!("{pace:?}: {differ} channels kept otherwise than laid at once"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// What one drag of a heavy shape did (see [`drag_heavy_shape`]): the drag's frames, in how many the
/// picture changed, how many of its moves were shown once their stroke was laid, and the most frames
/// a move took to be laid; the frames after the lift until its stroke was laid, and after it was
/// kept until it was in its layer; the most GPU time a frame was taken to give the stroke's stamps
/// (ms, by the rates set), and the most stamps queued after a frame (first, second); the stamps
/// renders that showed nothing laid from the lift on, and the time-lapse frames taken; the layer as
/// kept.
struct HeavyDrag {
    drag_frames: usize,
    drag_changed: usize,
    moves_shown: usize,
    most_frames_a_move: usize,
    settle_frames: usize,
    keep_frames: usize,
    spent_most: f64,
    queued_most: (usize, usize),
    laid_unshown: u64,
    lapse_frames: u32,
    layer: Vec<u8>,
}

/// A shape of a heavy brush (wet paint laid in place, a second, big and packed tight) dragged out
/// by the pen that drew it on a 1024 square canvas in a 512 window: a circle of 60 points drawn,
/// held until it snaps, and dragged out to 140 points in 12 moves, frames drawn (their GPU work
/// waited for) after each until the stroke laid is made for it; lifted, and frames drawn until its
/// stroke is laid (a time-lapse frame asked for as it lifts, as the app asks); kept, and frames
/// drawn until it is in its layer. `slow`: the canvas lays its stamps as a slow GPU's pace allows (two million
/// work a millisecond, each frame its share of 150 ms), else all of them in each frame. `hurried`:
/// dragged out as far in 40 moves, a move every frame however far behind the stroke laid is.
fn drag_heavy_shape(slow: bool, hurried: bool) -> Option<HeavyDrag> {
    use procraft_engine::brush::{Brush, Taper};
    use procraft_engine::profile::Profile;
    use procraft_gpu::wgpu;
    use std::time::{Duration, Instant};
    const SIDE: u32 = 512;
    let s = session(1024, SIDE)?;
    let gpu = s.shared.lock().gpu.clone()?;
    {
        let mut st = s.shared.lock();
        let canvas = st.canvas.as_mut()?;
        // (recorded for as long as the pace allows, however long a debug build takes)
        canvas.set_record_most(Duration::from_secs(3600));
        if slow {
            canvas.set_in_place_rate(Some(2e6));
            canvas.set_dry_paced(true, Some(2e6));
        } else {
            canvas.set_in_place_paced(false);
            canvas.set_dry_paced(false, None);
            canvas.set_relay_at_once(Duration::from_secs(3600));
        }
        let tool = st.tool;
        let chosen = st.brush_mut(tool)?;
        *chosen = Brush { spacing: 0.03, pen_taper: Taper::NONE, ..Brush::round_pen() };
        chosen.set_setting("wet_dilution", 0.6);
        chosen.set_setting("wet_charge", 0.5);
        chosen.set_setting("wet_pull", 0.5);
        chosen.secondary = Some(Box::new(Brush::round_pen()));
        chosen.set_setting("dual_blend", 1.0);
    }
    s.set_color(0.1, 0.2, 0.6);
    s.set_brush_size(0.25);
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("heavy shape"),
        size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let started = Instant::now();
    let mut queued_most = (0, 0);
    // a frame drawn and its GPU work waited for: whether the picture changed, how many moves the
    // stroke trails, whether more frames are wanted, and whether the canvas is still laying it
    let mut frame = |s: &CanvasSession| -> Option<(bool, u64, bool, bool)> {
        let mut st = s.shared.lock();
        let before = st.canvas.as_ref()?.composites();
        st.draw_frame(&view, wgpu::TextureFormat::Rgba8Unorm, (SIDE, SIDE), Profile::Srgb, started);
        let canvas = st.canvas.as_ref()?;
        let queued = canvas.queued_stamps();
        queued_most = (queued_most.0.max(queued.0), queued_most.1.max(queued.1));
        let changed = canvas.composites() != before;
        let laying = canvas.lays_over_frames() || canvas.catching_up() || canvas.relaying();
        let behind = st.shape.as_ref().map_or(0, |e| e.moves_behind());
        let more = st.needs_frame || behind > 0 || laying;
        drop(st);
        gpu.wait().ok()?;
        Some((changed, behind, more, laying))
    };
    let (cx, cy, r0) = (256.0f32, 256.0f32, 60.0f32);
    let pen =
        |x: f32, y: f32, t: f64| PenSample { x, y, pressure: 1.0, tilt: 0.0, orientation: 0.0, time_ms: t, roll: 0.0 };
    let round: Vec<PenSample> = (0..=100)
        .map(|i| {
            let a = i as f32 / 100.0 * TAU;
            pen(cx + r0 * a.cos(), cy + r0 * a.sin(), f64::from(i) * 8.0)
        })
        .collect();
    s.stroke_begin(PointerKind::Stylus, round[..1].to_vec());
    s.stroke_add(round[1..].to_vec());
    s.quickshape_hold()?;
    frame(&s)?;
    let mut drag = HeavyDrag {
        drag_frames: 0,
        drag_changed: 0,
        moves_shown: 0,
        most_frames_a_move: 0,
        settle_frames: 0,
        keep_frames: 0,
        spent_most: 0.0,
        queued_most: (0, 0),
        laid_unshown: 0,
        lapse_frames: 0,
        layer: Vec::new(),
    };
    let moves = if hurried { 40 } else { 12 };
    for k in 1..=moves {
        let x = cx + r0 + 80.0 * k as f32 / moves as f32;
        let before = s.shared.lock().canvas.as_ref()?.composites();
        s.stroke_add(vec![pen(x, cy, 1000.0 + f64::from(k) * 16.0)]);
        if hurried {
            // (the next move at the next frame, laid or not)
            let (changed, _, _, _) = frame(&s)?;
            drag.drag_frames += 1;
            drag.drag_changed += usize::from(changed);
            continue;
        }
        // (frames until the stroke made for it is laid: whether it then shows)
        let mut frames = 0;
        loop {
            let (changed, behind, _, laying) = frame(&s)?;
            frames += 1;
            drag.drag_changed += usize::from(changed);
            if (behind == 0 && !laying) || frames >= 500 {
                break;
            }
        }
        let shown = s.shared.lock().canvas.as_ref()?.composites() != before;
        drag.drag_frames += frames;
        drag.most_frames_a_move = drag.most_frames_a_move.max(frames);
        drag.moves_shown += usize::from(shown);
        if std::env::var("HEAVY_DRAG_SAY").is_ok() {
            let st = s.shared.lock();
            let c = st.canvas.as_ref()?;
            println!(
                "move {k}: {frames} frames, shown {shown}, relaying {} catching up {}; {}",
                c.relaying(),
                c.catching_up(),
                c.queued_work()
            );
        }
    }
    let dir = std::env::temp_dir().join(format!("procraft-heavy-shape-lapse-{}-{slow}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let lapse = crate::TimeLapse::new(dir.to_string_lossy().into_owned());
    let unshown = s.shared.lock().canvas.as_ref()?.laid_unshown();
    s.stroke_end(vec![]);
    s.record_time_lapse(std::sync::Arc::clone(&lapse));
    while drag.settle_frames < 3000 && frame(&s)?.2 {
        drag.settle_frames += 1;
    }
    s.quickshape_done();
    while drag.keep_frames < 3000 && frame(&s)?.2 {
        drag.keep_frames += 1;
    }
    drag.laid_unshown = s.shared.lock().canvas.as_ref()?.laid_unshown() - unshown;
    s.keep_time_lapse();
    drag.lapse_frames = lapse.count();
    let _ = std::fs::remove_dir_all(&dir);
    drag.queued_most = queued_most;
    drag.spent_most = s.shared.lock().canvas.as_ref()?.paced_spent().0;
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    let current = s.layers().iter().find(|l| l.current).map_or(0, |l| l.id);
    drag.layer = s.shared.lock().layer_pixels(procraft_engine::document::LayerId(current))?;
    Some(drag)
}

/// A shape of a brush painting in place with a second, dragged out on a canvas that can't lay it
/// whole again at each move within a frame (a slow GPU's pace, set), shows every move through the
/// drag, laid whole each frame on a canvas a k-th of the size (see `quickshape/provisional.rs`), and
/// is laid as itself once let go. Before (#431), its
/// stroke was begun again at every move before the last was laid, so the picture never changed
/// through the drag, and each move's stroke was queued to be laid whole one after another after the
/// lift (28 moves of a big brush took a tablet a minute and a half, the frame that laid them holding
/// the canvas the whole time); and after that, a slow GPU showed the drag by a dry preview without
/// its second. Bounds: every move shown as itself once laid (each waited for), and dragged a move a
/// frame (faster than it is laid), the picture still changes through the drag; none of its stamps
/// laid by a render that shows nothing (the time-lapse frame waits); no more than one move's stamps
/// queued; no frame gives the stamps over 200 ms of the GPU (150 ms, and the least lot of each part
/// a frame lays however little time is left); laid within 400 frames of the lift; kept exactly as
/// it is laid all at once.
#[test]
fn a_heavy_shape_dragged_about_shows_every_move_and_is_kept_as_laid_at_once() {
    let (Some(at_once), Some(slow), Some(hurried)) =
        (drag_heavy_shape(false, false), drag_heavy_shape(true, false), drag_heavy_shape(true, true))
    else {
        return;
    };
    for (name, d) in [("at once", &at_once), ("slow", &slow), ("slow, a move a frame", &hurried)] {
        println!(
            "{name}: {} drag frames, the picture changed in {}; {} moves shown as laid, {} frames a move at most; \
             laid {} frames after the lift, kept {} frames after; {:.1} ms of the GPU a frame at most; {:?} stamps \
             queued at most; {} laid by renders showing nothing; {} time-lapse frames",
            d.drag_frames,
            d.drag_changed,
            d.moves_shown,
            d.most_frames_a_move,
            d.settle_frames,
            d.keep_frames,
            d.spent_most,
            d.queued_most,
            d.laid_unshown,
            d.lapse_frames
        );
    }
    assert_eq!(at_once.moves_shown, 12, "laid all at once, every move shows");
    assert_eq!(slow.moves_shown, 12, "{} of 12 moves shown once laid", slow.moves_shown);
    assert!(slow.most_frames_a_move < 500, "a move took {} frames to be laid", slow.most_frames_a_move);
    // the hurried drag's moves come faster than they are laid: some wait, but it shows through the drag
    assert!(hurried.drag_changed >= 3, "the picture changed in {} of 40 drag frames", hurried.drag_changed);
    for (name, d) in [("slow", &slow), ("hurried", &hurried)] {
        // the time-lapse frame asked for as the pen lifted waited for the frames to lay the stroke
        assert_eq!(d.laid_unshown, 0, "{name}: renders showing nothing laid stamps");
        assert!(d.lapse_frames >= 1, "{name}: no time-lapse frame");
        assert!(d.settle_frames < 400, "{name}: laid {} frames after the lift", d.settle_frames);
        // one move's stamps queued (a dual brush's every move was)
        let (first, second) = d.queued_most;
        assert!(first <= 3000 && second <= 3000, "{name}: {first} and {second} stamps queued");
        assert!(d.spent_most <= 200.0, "{name}: a frame gave the stamps {:.0} ms of the GPU", d.spent_most);
    }
    for (name, d) in [("slow", &slow), ("hurried", &hurried)] {
        let differ = at_once.layer.iter().zip(&d.layer).filter(|(a, b)| a != b).count();
        assert_eq!(differ, 0, "{name}: kept otherwise than laid all at once");
    }
}

/// A shape of wet paint laid in place shows, while it is still open, as it is kept: its stroke is
/// all there is of it, so its last display frame's stamps are laid with the rest rather than held
/// for more of that frame to come (a big circle showed a gap at its seam until it was kept).
#[test]
fn an_open_shape_of_wet_paint_shows_as_it_is_kept() {
    use procraft_engine::brush::{Brush, Taper};
    use std::time::Duration;
    let Some(s) = session(512, 512) else { return };
    {
        let mut st = s.shared.lock();
        let Some(canvas) = st.canvas.as_mut() else { return };
        canvas.set_relay_at_once(Duration::from_secs(3600));
        let tool = st.tool;
        let Some(chosen) = st.brush_mut(tool) else { return };
        *chosen = Brush { spacing: 0.05, pen_taper: Taper::NONE, ..Brush::round_pen() };
        chosen.set_setting("wet_dilution", 0.4);
        chosen.set_setting("wet_charge", 0.6);
        chosen.set_setting("wet_pull", 0.5);
    }
    s.set_color(0.1, 0.2, 0.6);
    s.set_brush_size(0.2);
    let composite = |s: &CanvasSession| -> Vec<u8> {
        let mut guard = s.shared.lock();
        let st = &mut *guard;
        let (Some(canvas), Some(gpu)) = (st.canvas.as_mut(), st.gpu.as_ref()) else { return Vec::new() };
        canvas.render_finished(gpu, &mut st.doc);
        canvas.read_composite(gpu).unwrap_or_default()
    };
    let pen =
        |x: f32, y: f32, t: f64| PenSample { x, y, pressure: 1.0, tilt: 0.0, orientation: 0.0, time_ms: t, roll: 0.0 };
    let round: Vec<PenSample> = (0..=120)
        .map(|i| {
            let a = i as f32 / 120.0 * TAU;
            pen(256.0 + 150.0 * a.cos(), 256.0 + 150.0 * a.sin(), f64::from(i) * 8.0)
        })
        .collect();
    s.stroke_begin(PointerKind::Stylus, round[..1].to_vec());
    s.stroke_add(round[1..].to_vec());
    assert!(s.quickshape_hold().is_some());
    s.stroke_end(vec![]);
    let open = composite(&s);
    s.quickshape_done();
    let kept = composite(&s);
    let differ = open.chunks(4).zip(kept.chunks(4)).filter(|(a, b)| a != b).count();
    println!("{differ} pixels shown otherwise while open than kept");
    assert_eq!(differ, 0, "shown otherwise while open than kept");
}

/// A loop's pen input that came while a frame held the canvas (waiting for the next frame) is
/// part of what its hold snaps: the shape is fitted to all of it, as with none waiting. Before, the
/// hold fitted the line without it, and a heavy brush's loop (whose frames hold the canvas long)
/// snapped to a part of itself or to nothing.
#[test]
fn a_hold_snaps_the_whole_loop_with_its_input_still_waiting_for_a_frame() {
    let mut hand = Hand::small(1.04);
    hand.centre = (500.0, 500.0);
    hand.rx = 220.0;
    hand.ry = 160.0;
    let samples = hand.samples(700.0);
    let snapped = |waiting: bool| {
        let s = session(1024, 1024)?;
        s.stroke_begin(PointerKind::Stylus, samples[..1].to_vec());
        s.stroke_add(samples[1..12].to_vec());
        if waiting {
            // the rest comes while a frame holds the canvas
            let (taken, held) = std::sync::mpsc::channel();
            let (go, gone) = std::sync::mpsc::channel::<()>();
            let holder = std::thread::spawn({
                let s = std::sync::Arc::clone(&s);
                move || {
                    let _st = s.shared.lock();
                    let _ = taken.send(());
                    let _ = gone.recv();
                }
            });
            let _ = held.recv();
            s.stroke_add(samples[12..].to_vec());
            assert!(s.shared.input_waiting(), "the input taken with the canvas held");
            let _ = go.send(());
            holder.join().unwrap();
        } else {
            s.stroke_add(samples[12..].to_vec());
        }
        s.quickshape_hold()
    };
    if session(16, 16).is_none() {
        return;
    }
    let all = snapped(false).expect("no shape");
    let waited = snapped(true).expect("no shape with the input waiting");
    assert_eq!(all.kind, QuickShapeKind::Ellipse);
    assert_eq!(waited.kind, all.kind, "snapped otherwise with the input waiting");
    let most = waited.handles.iter().zip(&all.handles).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(most < 0.01, "its handles {most} points off");
}

/// What [`drag_from_a_smaller_canvas`] saw: each drag frame's time (ms, its GPU work waited for),
/// whether every frame showed the latest move from the smaller canvas, the layer as the last drag
/// frame showed it, the shape's bounds then (canvas pixels), and the layer as kept.
struct ShownDrag {
    frame_ms: Vec<f64>,
    every_move: bool,
    shown: Vec<u8>,
    bounds: [i32; 4],
    kept: Vec<u8>,
}

/// A big wet dual brush's circle on a 4096 square canvas fitted to a 1024 window (four canvas pixels
/// a screen pixel), drawn, held till it snaps, and dragged out by the pen that drew it in `moves`
/// moves to the same place, a frame after each (its GPU work waited for); then lifted, kept, and
/// frames drawn until it is in its layer.
fn drag_from_a_smaller_canvas(moves: usize) -> Option<ShownDrag> {
    use procraft_engine::brush::{Brush, Taper};
    use procraft_engine::profile::Profile;
    use procraft_gpu::wgpu;
    use std::time::Instant;
    const SIDE: u32 = 1024;
    let s = session(4096, SIDE)?;
    let gpu = s.shared.lock().gpu.clone()?;
    {
        let mut st = s.shared.lock();
        let tool = st.tool;
        let chosen = st.brush_mut(tool)?;
        *chosen = Brush { spacing: 0.03, pen_taper: Taper::NONE, ..Brush::round_pen() };
        chosen.set_setting("wet_dilution", 0.6);
        chosen.set_setting("wet_charge", 0.5);
        chosen.set_setting("wet_pull", 0.5);
        chosen.secondary = Some(Box::new(Brush::round_pen()));
        chosen.set_setting("dual_blend", 1.0);
    }
    s.set_color(0.1, 0.2, 0.6);
    s.set_brush_size(0.25);
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shown drag"),
        size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let started = Instant::now();
    // a frame drawn and its GPU work waited for: its time, whether it showed the shape from the
    // smaller canvas at its latest move, and whether more frames are wanted
    let frame = |s: &CanvasSession| -> Option<(f64, bool, bool)> {
        let t = Instant::now();
        let mut st = s.shared.lock();
        st.draw_frame(&view, wgpu::TextureFormat::Rgba8Unorm, (SIDE, SIDE), Profile::Srgb, started);
        let canvas = st.canvas.as_ref()?;
        let laying = canvas.lays_over_frames() || canvas.catching_up() || canvas.relaying();
        let latest = canvas.shows_provisional() && st.shape.as_ref().is_some_and(|e| e.moves_behind() == 0);
        let more = st.needs_frame || laying || st.shape.as_ref().is_some_and(|e| e.moves_behind() > 0);
        drop(st);
        gpu.wait().ok()?;
        Some((t.elapsed().as_secs_f64() * 1e3, latest, more))
    };
    let (cx, cy, r0) = (512.0f32, 512.0f32, 150.0f32);
    let pen =
        |x: f32, y: f32, t: f64| PenSample { x, y, pressure: 1.0, tilt: 0.0, orientation: 0.0, time_ms: t, roll: 0.0 };
    let round: Vec<PenSample> = (0..=100)
        .map(|i| {
            let a = i as f32 / 100.0 * TAU;
            pen(cx + r0 * a.cos(), cy + r0 * a.sin(), f64::from(i) * 8.0)
        })
        .collect();
    s.stroke_begin(PointerKind::Stylus, round[..1].to_vec());
    s.stroke_add(round[1..].to_vec());
    s.quickshape_hold()?;
    for _ in 0..400 {
        if !frame(&s)?.2 {
            break;
        }
    }
    let mut drag =
        ShownDrag { frame_ms: Vec::new(), every_move: true, shown: Vec::new(), bounds: [0; 4], kept: Vec::new() };
    for k in 1..=moves {
        let x = cx + r0 + 200.0 * k as f32 / moves as f32;
        s.stroke_add(vec![pen(x, cy, 1000.0 + k as f64 * 16.0)]);
        let (ms, latest, _) = frame(&s)?;
        drag.frame_ms.push(ms);
        drag.every_move &= latest;
    }
    let current = s.layers().iter().find(|l| l.current).map_or(0, |l| l.id);
    let layer = procraft_engine::document::LayerId(current);
    // (read as it shows: not kept first, as reading it for keeps would)
    drag.shown = {
        let mut st = s.shared.lock();
        let gpu = st.gpu.clone()?;
        st.canvas.as_mut()?.read_layer(&gpu, layer).ok()?
    };
    // (the circle's bounds, canvas pixels: four a window point, the brush's reach round it)
    let r = (r0 + 200.0 + 40.0) * 4.0;
    let (x0, y0) = ((cx * 4.0 - r).max(0.0) as i32, (cy * 4.0 - r).max(0.0) as i32);
    drag.bounds = [x0, y0, (cx * 4.0 + r).min(4096.0) as i32, (cy * 4.0 + r).min(4096.0) as i32];
    s.stroke_end(vec![]);
    for _ in 0..3000 {
        if !frame(&s)?.2 {
            break;
        }
    }
    s.quickshape_done();
    for _ in 0..3000 {
        if !frame(&s)?.2 {
            break;
        }
    }
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    drag.kept = s.shared.lock().layer_pixels(layer)?;
    Some(drag)
}

/// A heavy brush's shape (wet paint laid in place, with a second) dragged fast on a big canvas shows
/// every move in the frame after it, from a canvas a k-th of the size (k the canvas pixels a screen
/// pixel shows, four here), wet mixing and second and all; and once let go is laid at the canvas's
/// resolution once and kept exactly as laid so. Laid again at each move at the canvas's resolution,
/// such a shape trailed its handle (a big wet ellipse by seventy pixels on a tablet, a move shown
/// every 30 ms). Bounds: every frame shows the latest move; kept bit for bit as dragged in one move;
/// as shown while moving, within two levels a channel of the stroke laid at the canvas's resolution
/// on average over the shape's bounds (a quarter of a level on the PC), and nothing of the layer past
/// them drawn otherwise. (Its frames' time is bounded by [`heavy_shape_drag_frames`], run alone.)
#[test]
fn a_heavy_shape_dragged_fast_shows_every_move_from_a_smaller_canvas_and_is_kept_as_laid_once() {
    let (Some(fast), Some(once)) = (drag_from_a_smaller_canvas(30), drag_from_a_smaller_canvas(1)) else { return };
    let mut sorted = fast.frame_ms.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
    let most = sorted.last().copied().unwrap_or(0.0);
    // as shown while moving against as laid at the canvas's resolution, over the shape's bounds
    let [x0, y0, x1, y1] = fast.bounds;
    let (mut sum, mut n, mut worst) = (0u64, 0u64, 0u8);
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y as usize) * 4096 + x as usize) * 4;
            for c in 0..4 {
                let (a, b) = (fast.shown[i + c], fast.kept[i + c]);
                sum += u64::from(a.abs_diff(b));
                worst = worst.max(a.abs_diff(b));
                n += 1;
            }
        }
    }
    let mean = sum as f64 / n.max(1) as f64;
    // and nothing else of the layer drawn otherwise while it moved
    let outside = (0..4096usize * 4096)
        .filter(|&i| {
            let (x, y) = ((i % 4096) as i32, (i / 4096) as i32);
            !(x0..x1).contains(&x) || !(y0..y1).contains(&y)
        })
        .filter(|&i| fast.shown.get(i * 4..i * 4 + 4) != fast.kept.get(i * 4..i * 4 + 4))
        .count();
    let differ = fast.kept.iter().zip(&once.kept).filter(|(a, b)| a != b).count();
    println!(
        "{} drag frames: {median:.1} ms the median, {most:.1} at most; every move shown {}; shown while moving \
         {mean:.2} levels a channel from laid whole on average, {worst} at most, {outside} pixels changed past it; kept: {differ} bytes unlike \
         dragged in one move",
        fast.frame_ms.len(),
        fast.every_move
    );
    assert!(fast.every_move && once.every_move, "a frame showed an older move than the latest");
    assert!(mean <= 2.0, "shown while moving {mean:.2} levels a channel from laid whole");
    assert_eq!(outside, 0, "the layer drawn otherwise past the shape while it moved");
    assert_eq!(differ, 0, "kept otherwise than dragged in one move");
}

/// [`drag_from_a_smaller_canvas`]'s drag frames timed, run alone: the median at most 40 ms, its GPU
/// work waited for (about 20 on the PC's GPU; laid again at each move at the canvas's resolution, a
/// tablet took 30 ms a move and trailed the handle).
/// `cargo test -p procraft-core --release heavy_shape_drag_frames -- --ignored --nocapture --test-threads 1`
#[test]
#[ignore = "a bench: run alone"]
fn heavy_shape_drag_frames() {
    let Some(fast) = drag_from_a_smaller_canvas(30) else { return };
    let mut sorted = fast.frame_ms.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
    let most = sorted.last().copied().unwrap_or(0.0);
    println!("{} drag frames: {median:.1} ms the median, {most:.1} at most", sorted.len());
    assert!(fast.every_move, "a frame showed an older move than the latest");
    assert!(median <= 40.0, "a drag frame took {median:.1} ms");
}

/// #443: QuickShape with Aberdeen (a pencil whose stroke is wet paint laid in place, with a second
/// built up by its rule), drawn with a finger as the reporter drew: a line drawn and held till it
/// snaps, another finger pressed on the screen meanwhile, the shape dragged about by its held end
/// (shown from a smaller canvas meanwhile), let go, then two strokes drawn after it. At every frame, as a window draws it: no GPU error and the device kept,
/// the window not black, and no value in the strokes' textures that isn't a number or is infinite;
/// then the composite whole: every pixel opaque (the background is) and none black (the paint is
/// blue). (A NaN draws clear on the PC's GPU and may draw black on others.)
#[test]
fn a_shape_snapped_with_aberdeen_and_strokes_after_it_show_no_black_or_nan() {
    use procraft_gpu::wgpu;
    let side = 1024;
    let Some(s) = session(side, side) else { return };
    s.set_display_scale(2.0);
    let library = s.brush_library();
    let Some((set, at)) = library
        .iter()
        .enumerate()
        .find_map(|(i, set)| set.brushes.iter().position(|b| b.name == "Aberdeen").map(|j| (i as u32, j as u32)))
    else {
        panic!("no Aberdeen in the library")
    };
    assert!(s.select_brush(set, at));
    s.set_color(0.2, 0.4, 0.8);
    let gpu = s.shared.lock().gpu.clone().unwrap();
    let window = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("window"),
        size: wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = window.create_view(&Default::default());
    let started = std::time::Instant::now();
    let black = |px: &[u8]| px.chunks(4).filter(|p| p.iter().take(3).all(|&c| c < 6)).count();
    // a frame drawn and looked at
    let frame = |when: &str| {
        s.draw(&view, wgpu::TextureFormat::Rgba8Unorm, (side, side), procraft_engine::profile::Profile::Srgb, started);
        assert_eq!(gpu.errors(), 0, "{when}: GPU errors");
        assert!(!gpu.is_lost(), "{when}: the device lost");
        let shown = procraft_gpu::read_texture(&gpu, &window, side, side).unwrap();
        assert!(black(&shown) * 100 < shown.len() / 4, "{when}: {} of the window's pixels black", black(&shown));
        let floats = {
            let st = s.shared.lock();
            st.canvas.as_ref().unwrap().stroke_floats(&gpu).unwrap()
        };
        for (k, f) in floats.iter().enumerate() {
            let bad = f.iter().filter(|v| !v.is_finite()).count();
            assert_eq!(bad, 0, "{when}: {bad} values not numbers or infinite in stroke texture {k}");
        }
    };
    let touch = |x: f32, y: f32, t: f64| touch_at(x, y, t);
    let mut t = 0.0;
    // a line drawn and held till it snaps
    s.touch_down(1, PointerKind::Finger, touch(150.0, 400.0, t));
    for k in 1..=60 {
        t += 8.0;
        s.touch_move(1, touch(150.0 + k as f32 * 10.0, 400.0 - k as f32 * 3.0, t));
        if k % 6 == 0 {
            frame("the line drawn");
        }
    }
    let end = (750.0, 220.0);
    for _ in 0..10 {
        t += 8.0;
        s.touch_move(1, touch(end.0, end.1, t));
    }
    t += 700.0;
    assert!(s.touch_tick(t).contains(&TouchCommand::ShapeSnapped), "the line snapped");
    frame("snapped");
    // another finger pressed on the screen meanwhile, as the reporter did
    t += 20.0;
    s.touch_down(2, PointerKind::Finger, touch(80.0, 950.0, t));
    frame("a second finger down");
    // dragged about by its held end
    for k in 0..40 {
        t += 16.0;
        let a = k as f32 * 0.15;
        s.touch_move(1, touch(end.0 + 100.0 * a.sin(), end.1 + 60.0 * (1.0 - a.cos()), t));
        frame("the shape dragged");
        if k == 20 {
            s.touch_up(2, touch(80.0, 950.0, t));
            frame("the second finger up");
        }
    }
    t += 16.0;
    s.touch_up(1, touch(end.0, end.1, t));
    frame("the shape let go");
    // strokes drawn after it
    for round in 0..2 {
        t += 400.0;
        let y = 600.0 + round as f32 * 150.0;
        s.touch_down(1, PointerKind::Finger, touch(100.0, y, t));
        for k in 1..=40 {
            t += 8.0;
            s.touch_move(1, touch(100.0 + k as f32 * 20.0, y + (k as f32 * 0.4).sin() * 50.0, t));
            if k % 5 == 0 {
                frame("a stroke after the shape");
            }
        }
        t += 8.0;
        s.touch_up(1, touch(900.0, y, t));
        frame("a stroke after the shape ended");
    }
    let composite = {
        let mut guard = s.shared.lock();
        let st = &mut *guard;
        let (canvas, gpu) = (st.canvas.as_mut().unwrap(), st.gpu.as_ref().unwrap());
        canvas.render_finished(gpu, &mut st.doc);
        canvas.read_composite(gpu).unwrap()
    };
    let clear = composite.chunks(4).filter(|p| p.get(3) != Some(&255)).count();
    assert_eq!(clear, 0, "{clear} of the composite's pixels not opaque");
    assert_eq!(black(&composite), 0, "the composite's pixels black");
    let painted = composite.chunks(4).filter(|p| p.iter().take(3).any(|&c| c < 250)).count();
    assert!(painted > 1000, "painted {painted} pixels");
}

/// A heavy brush's shape (wet paint laid in place, a second) dragged out by the pen that drew it on
/// a canvas laying its stamps at a slow GPU's pace, the stamps it was laid with not kept to move
/// along (so the drag's first stroke is made afresh elsewhere first, as for a shape opened again),
/// shows its stroke in every frame: as the drag begins (the stroke as laid until the smaller
/// canvas has one), through it, and as it is let go (the smaller canvas's until the stroke made for
/// where it stopped is laid). Each showed only the handles for a tenth of a second or more on a
/// tablet. Bounds: no frame from the first move till it is laid shows under half the ink it showed
/// before the drag; the drag shown from the smaller canvas at each move, and the stroke laid at the
/// canvas's resolution in the end.
#[test]
fn a_heavy_shape_shows_its_stroke_in_every_frame_as_its_drag_begins_and_ends() {
    use procraft_engine::brush::{Brush, Taper};
    use procraft_engine::profile::Profile;
    use procraft_gpu::wgpu;
    use std::time::Instant;
    const SIDE: u32 = 512;
    let Some(s) = session(1024, SIDE) else { return };
    let Some(gpu) = s.shared.lock().gpu.clone() else { return };
    {
        let mut st = s.shared.lock();
        let Some(canvas) = st.canvas.as_mut() else { return };
        canvas.set_in_place_rate(Some(2e6));
        canvas.set_dry_paced(true, Some(2e6));
        let tool = st.tool;
        let Some(chosen) = st.brush_mut(tool) else { return };
        *chosen = Brush { spacing: 0.03, pen_taper: Taper::NONE, ..Brush::round_pen() };
        chosen.set_setting("wet_dilution", 0.6);
        chosen.set_setting("wet_charge", 0.5);
        chosen.set_setting("wet_pull", 0.5);
        chosen.secondary = Some(Box::new(Brush::round_pen()));
        chosen.set_setting("dual_blend", 1.0);
    }
    s.set_color(0.1, 0.2, 0.6);
    s.set_brush_size(0.25);
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shape in every frame"),
        size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let started = Instant::now();
    // a frame drawn and its GPU work waited for: the ink the picture shows (pixels well off white),
    // whether it shows the shape from the smaller canvas, and whether more frames are wanted
    let frame = |s: &CanvasSession| -> Option<(usize, bool, bool)> {
        let mut st = s.shared.lock();
        st.draw_frame(&view, wgpu::TextureFormat::Rgba8Unorm, (SIDE, SIDE), Profile::Srgb, started);
        let more = st.needs_frame
            || st.shape.as_ref().is_some_and(|e| e.moves_behind() > 0)
            || st.canvas.as_ref().is_some_and(|c| c.lays_over_frames() || c.catching_up() || c.relaying());
        let canvas = st.canvas.as_ref()?;
        let small = canvas.shows_provisional();
        let shown = canvas.read_composite(&gpu).ok()?;
        drop(st);
        gpu.wait().ok()?;
        let ink = shown.chunks(4).filter(|p| p.first().is_some_and(|&r| r < 200)).count();
        Some((ink, small, more))
    };
    let (cx, cy, r0) = (256.0f32, 256.0f32, 60.0f32);
    let pen =
        |x: f32, y: f32, t: f64| PenSample { x, y, pressure: 1.0, tilt: 0.0, orientation: 0.0, time_ms: t, roll: 0.0 };
    let round: Vec<PenSample> = (0..=100)
        .map(|i| {
            let a = i as f32 / 100.0 * TAU;
            pen(cx + r0 * a.cos(), cy + r0 * a.sin(), f64::from(i) * 8.0)
        })
        .collect();
    s.stroke_begin(PointerKind::Stylus, round[..1].to_vec());
    s.stroke_add(round[1..].to_vec());
    assert!(s.quickshape_hold().is_some());
    let mut before = 0;
    for _ in 0..500 {
        let Some((ink, _, more)) = frame(&s) else { return };
        before = ink;
        if !more {
            break;
        }
    }
    assert!(before > 1000, "the shape's stroke shows: {before} pixels of ink");
    if let Some(edit) = s.shared.lock().shape.as_mut() {
        edit.forget_plots();
    }
    // dragged out: frames until it shows from the smaller canvas, then a frame a move (the least
    // ink as it began, through the drag, and from the lift till laid)
    let (mut least, mut small_frames, mut waited) = ([usize::MAX; 3], 0, 0);
    for k in 1..=8 {
        let x = cx + r0 + 30.0 * k as f32 / 8.0;
        s.stroke_add(vec![pen(x, cy, 1000.0 + f64::from(k) * 16.0)]);
        for _ in 0..200 {
            let Some((ink, small, _)) = frame(&s) else { return };
            let phase = usize::from(small_frames > 0 || small);
            least[phase] = least[phase].min(ink);
            if small {
                small_frames += 1;
                break;
            }
            waited += 1;
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    // let go: frames until it is laid as itself
    s.stroke_end(vec![]);
    let (mut frames, mut small_after) = (0, 0);
    loop {
        let Some((ink, small, more)) = frame(&s) else { return };
        least[2] = least[2].min(ink);
        frames += 1;
        small_after += usize::from(small);
        if !more || frames >= 1000 {
            break;
        }
    }
    let small_at_end = s.shared.lock().canvas.as_ref().is_some_and(|c| c.shows_provisional());
    println!(
        "{before} pixels of ink before the drag; the least in a frame as it began, through it and once let go {least:?}; {waited} frames waited for its first stroke; {small_after} of {frames} frames after the lift from the smaller canvas"
    );
    assert!(small_frames >= 8, "the drag showed from the smaller canvas in {small_frames} of 8 moves");
    assert!(!small_at_end, "still shown from the smaller canvas");
    assert!(
        least.iter().all(|&least| least * 2 >= before),
        "a frame showed {least:?} pixels of ink (as it began, through it, once let go), against {before} before the drag"
    );
}

#[test]
fn dragging_moves_a_quickshape_only_while_editing() {
    let Some(s) = session(400, 400) else { return };
    s.set_brush_size(0.05);
    s.set_color(0.1, 0.2, 0.6);
    let snap = |cx: f32, cy: f32, t0: f64| {
        let round: Vec<PenSample> = (0..=100)
            .map(|i| {
                let a = i as f32 / 100.0 * TAU;
                sample(cx + 80.0 * a.cos(), cy + 48.0 * a.sin(), t0 + f64::from(i) * 8.0)
            })
            .collect();
        s.stroke_begin(PointerKind::Stylus, round[..1].to_vec());
        s.stroke_add(round[1..].to_vec());
        let info = s.quickshape_hold().expect("the ellipse snapped");
        s.stroke_end(vec![]);
        assert_eq!(info.kind, QuickShapeKind::Ellipse);
        info
    };
    let painted = |x: u32, y: u32| {
        let current = s.layers().iter().find(|l| l.current).map_or(0, |l| l.id);
        let layer = s.shared.lock().layer_pixels(procraft_engine::document::LayerId(current)).unwrap_or_default();
        (y - 3..=y + 3)
            .any(|y| (x - 3..=x + 3).any(|x| layer.get(((y * 400 + x) * 4 + 3) as usize).is_some_and(|&a| a > 64)))
    };
    let drag = |kind, (x, y), (dx, dy), t: f64| {
        let mut out = s.touch_down(9, kind, vec![sample(x, y, t)]);
        for i in 1..=6 {
            let part = i as f32 / 6.0;
            out.extend(s.touch_move(9, vec![sample(x + dx * part, y + dy * part, t + f64::from(i) * 16.0)]));
        }
        out.extend(s.touch_up(9, vec![]));
        out
    };

    let mut before = snap(120.0, 120.0, 0.0);
    s.set_shape_editing(true);
    // The mouse starts well outside the ellipse. The pen then starts in its moved centre.
    let mut centre = (120.0, 120.0);
    for (kind, at, (dx, dy), t) in [
        (PointerKind::Mouse, Some((300.0, 300.0)), (30.0, 40.0), 2000.0),
        (PointerKind::Stylus, None, (-15.0, 60.0), 3000.0),
    ] {
        let out = drag(kind, at.unwrap_or(centre), (dx, dy), t);
        assert!(out.contains(&TouchCommand::ShapeChanged), "{kind:?} drag sent {out:?}");
        assert!(!out.contains(&TouchCommand::StrokeEnded));
        let moved = s.quickshape_info().expect("a drag should leave the shape open for editing");
        // it moves from the first move more than 10 points (window pixels at the display's scale)
        // from where the drag began, not before
        let slop = 10.0 * s.shared.lock().display_scale;
        let begun = (1..=6).map(|i| i as f32 / 6.0).find(|part| f32::hypot(dx, dy) * part > slop).unwrap_or(1.0);
        let (dx, dy) = (dx * (1.0 - begun), dy * (1.0 - begun));
        let (old, _) = before.handles.as_chunks::<2>();
        let (new, _) = moved.handles.as_chunks::<2>();
        for (a, b) in old.iter().zip(new) {
            assert!((b[0] - a[0] - dx).abs() < 0.5 && (b[1] - a[1] - dy).abs() < 0.5, "{a:?} -> {b:?}");
        }
        before = moved;
        centre = (centre.0 + dx, centre.1 + dy);
    }

    s.touch_down(9, PointerKind::Stylus, vec![sample(300.0, 120.0, 4000.0)]);
    let out = s.touch_up(9, vec![sample(300.0, 120.0, 4060.0)]);
    assert!(out.contains(&TouchCommand::ShapeEnded));
    assert!(!painted(300, 120), "a tap ending the editing painted");
    assert!(!painted(315, 320), "the mouse drag painted");

    snap(120.0, 300.0, 5000.0);
    let out = drag(PointerKind::Stylus, (100.0, 300.0), (60.0, 0.0), 6000.0);
    assert!(out.contains(&TouchCommand::ShapeEnded));
    assert!(out.contains(&TouchCommand::StrokeEnded));
    assert!(painted(120, 300), "dragging without opening the editor should paint");
}

/// In Edit Shape, a drag away from the shape's handles and outline moves it once it has gone 10
/// points, from there (the 10 points not added back); each drag is a step of undo while the shape
/// is edited. A tap away ends the editing as no step of its own, a wobble within a tap's slop moving
/// nothing. Kept so, undo takes back all its drags as one step, then the snap (its stroke as drawn
/// back), then the stroke; redo puts them back the same.
#[test]
fn a_quickshape_edited_and_kept_by_a_tap_undoes_its_drags_as_one_step() {
    let Some(s) = session(400, 400) else { return };
    // (a window pixel a point, so the drags below go as many points as pixels)
    s.set_display_scale(1.0);
    s.set_brush_size(0.05);
    s.set_color(0.1, 0.2, 0.6);
    // whether the current layer has paint within three pixels of (`x`, `y`) (a read keeps an open
    // shape, so only once it is kept)
    let painted = |x: u32, y: u32| {
        let current = s.layers().iter().find(|l| l.current).map_or(0, |l| l.id);
        let layer = s.shared.lock().layer_pixels(procraft_engine::document::LayerId(current)).unwrap_or_default();
        (y - 3..=y + 3)
            .any(|y| (x - 3..=x + 3).any(|x| layer.get(((y * 400 + x) * 4 + 3) as usize).is_some_and(|&a| a > 64)))
    };
    // how far each handle of `to` is from the same of `from`, if all by the same
    let shift = |from: &QuickShapeInfo, to: &QuickShapeInfo| {
        let (a, _) = from.handles.as_chunks::<2>();
        let (b, _) = to.handles.as_chunks::<2>();
        let by = b.first().zip(a.first()).map(|(b, a)| (b[0] - a[0], b[1] - a[1])).unwrap_or_default();
        for (a, b) in a.iter().zip(b) {
            assert!((b[0] - a[0] - by.0).abs() < 0.01 && (b[1] - a[1] - by.1).abs() < 0.01, "{a:?} -> {b:?}");
        }
        by
    };
    // a pen drag through `points` (window points) from `t` (ms)
    let drag = |points: &[(f32, f32)], t: f64| {
        let mut out = Vec::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            let at = vec![sample(x, y, t + 16.0 * i as f64)];
            out.extend(if i == 0 { s.touch_down(9, PointerKind::Stylus, at) } else { s.touch_move(9, at) });
        }
        out.extend(s.touch_up(9, vec![]));
        assert!(!out.contains(&TouchCommand::ShapeEnded) && !out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        s.quickshape_info().expect("still edited after a drag")
    };

    // an ellipse about (120, 120), 80 by 48 across its half-axes, drawn and held: it snaps, edited
    let round: Vec<PenSample> = (0..=100)
        .map(|i| {
            let a = i as f32 / 100.0 * TAU;
            sample(120.0 + 80.0 * a.cos(), 120.0 + 48.0 * a.sin(), f64::from(i) * 8.0)
        })
        .collect();
    s.stroke_begin(PointerKind::Stylus, round[..1].to_vec());
    s.stroke_add(round[1..].to_vec());
    let snapped = s.quickshape_hold().expect("the ellipse snapped");
    assert_eq!(snapped.kind, QuickShapeKind::Ellipse);
    s.stroke_end(vec![]);
    s.set_shape_editing(true);
    let first = s.quickshape_info().expect("the shape edited");

    // dragged from (300, 300), far from it: 6 points on, it stays; 12 points on, the drag has
    // begun, from there; 20 by 20 more, it has gone 20 by 20 (not the 12 points before as well)
    let mut out = s.touch_down(9, PointerKind::Stylus, vec![sample(300.0, 300.0, 2000.0)]);
    out.extend(s.touch_move(9, vec![sample(306.0, 300.0, 2016.0)]));
    assert!(!out.contains(&TouchCommand::ShapeChanged), "6 points moved it: {out:?}");
    out.extend(s.touch_move(9, vec![sample(312.0, 300.0, 2032.0)]));
    assert!(out.contains(&TouchCommand::ShapeChanged), "12 points didn't begin the drag: {out:?}");
    let begun = s.quickshape_info().expect("still edited as the drag begins");
    assert_eq!(shift(&first, &begun), (0.0, 0.0), "the shape moved as the drag began");
    s.touch_move(9, vec![sample(322.0, 310.0, 2048.0)]);
    s.touch_move(9, vec![sample(332.0, 320.0, 2064.0)]);
    s.touch_up(9, vec![]);
    let once = s.quickshape_info().expect("still edited after the drag");
    let (x, y) = shift(&first, &once);
    assert!((x - 20.0).abs() < 0.01 && (y - 20.0).abs() < 0.01, "dragged by ({x}, {y}), not (20, 20)");
    // and again, from (300, 60) down by 52, 12 of them before it begins: 40 more down
    let twice = drag(&[(300.0, 60.0), (300.0, 72.0), (300.0, 92.0), (300.0, 112.0)], 2500.0);
    let (x, y) = shift(&once, &twice);
    assert!(x.abs() < 0.01 && (y - 40.0).abs() < 0.01, "dragged by ({x}, {y}), not (0, 40)");

    // while it is edited, each drag is a step: undone, the second goes, the first stays
    s.undo();
    assert_eq!(s.quickshape_info().expect("still edited").handles, once.handles, "undo took more than a drag");
    s.redo();
    assert_eq!(s.quickshape_info().expect("still edited").handles, twice.handles);
    assert!(!s.info().can_redo);

    // a tap away from it, wobbling 4 points: the editing ends, the shape kept where it was dragged,
    // nothing moved or painted
    let mut out = s.touch_down(10, PointerKind::Stylus, vec![sample(340.0, 360.0, 3000.0)]);
    out.extend(s.touch_move(10, vec![sample(343.0, 362.0, 3016.0)]));
    out.extend(s.touch_move(10, vec![sample(344.0, 360.0, 3032.0)]));
    out.extend(s.touch_up(10, vec![sample(344.0, 360.0, 3060.0)]));
    assert!(out.contains(&TouchCommand::ShapeEnded), "the tap sent {out:?}");
    assert!(!out.contains(&TouchCommand::ShapeChanged) && !out.contains(&TouchCommand::StrokeEnded), "{out:?}");
    assert!(s.quickshape_info().is_none(), "the tap didn't end the editing");
    assert!(!painted(342, 360), "the tap painted");
    // (looked at by the top of the ellipse as snapped, (120, 72), dragged once, (140, 92), and
    // twice, (140, 132), where it bends least: each 18 pixels or more from the others' outlines)
    let tops = || [painted(120, 72), painted(140, 92), painted(140, 132)];
    assert_eq!(tops(), [false, false, true], "the shape wasn't kept where it was dragged");

    // undone: the tap was no step; both drags go back at once, the shape kept as it snapped; then
    // the snap, its stroke as drawn back where the shape was; then the stroke, nothing left
    s.undo();
    assert!(s.quickshape_info().is_none());
    assert_eq!(tops(), [true, false, false], "the first undo didn't take back both drags, and only them");
    s.undo();
    assert_eq!(tops(), [true, false, false], "the second undo didn't leave the stroke as drawn");
    assert!(s.info().can_undo, "nothing left to undo after two undos");
    s.undo();
    assert_eq!(tops(), [false, false, false], "the third undo left paint");
    assert!(!s.info().can_undo, "a step left after the edits, the snap and the stroke");
    // redone: the stroke, the shape as it snapped, then both drags at once
    s.redo();
    assert_eq!(tops(), [true, false, false]);
    s.redo();
    assert_eq!(tops(), [true, false, false]);
    assert!(s.info().can_redo, "nothing left to redo after the snap");
    s.redo();
    assert_eq!(tops(), [false, false, true], "the last redo didn't put both drags back");
    assert!(!s.info().can_redo);
}

/// What a heavy shape drawn, snapped, dragged out, its handle then dragged twice and kept, did with
/// the Reference window showing the canvas or not (see [`shape_beside_the_reference`]).
#[derive(Debug, Default)]
struct BesideReference {
    frames: usize,
    /// Frames whose middle (the canvas's background, inside the shape) showed black.
    black: usize,
    /// The longest a frame held the canvas, and the longest it waited for it.
    held_most: std::time::Duration,
    waited_most: std::time::Duration,
    /// The Reference window's reads: made, and the longest one took.
    reads: u32,
    read_most: std::time::Duration,
    /// Stamps laid by renders that showed nothing (a read laying the shape at once).
    laid_unshown: u64,
    /// The most the canvas's textures held over what they held before the shape, MB.
    grew_mb: u64,
    errors: u64,
}

/// The Reference window in [`shape_beside_the_reference`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Window {
    /// Not open.
    Shut,
    /// Open, read as the app reads it ([`CanvasSession::reference_canvas`]).
    Open,
    /// Open, read as v0.0.8 read it: once the canvas had nothing queued for the frames to lay, an
    /// open stroke's work not counted (a shape being edited is one), three seconds at most, from a
    /// render of its own, which lays what is left at once.
    AsBefore,
}

/// A frame drawn for [`shape_beside_the_reference`]: whether more are wanted.
type Frame<'a> = dyn FnMut(&CanvasSession, &mut BesideReference) -> Option<bool> + 'a;

/// Frames drawn until what is asked of them is laid (600 at most).
fn settle(s: &CanvasSession, out: &mut BesideReference, frame: &mut Frame<'_>) -> Option<usize> {
    let mut n = 0;
    while n < 600 && frame(s, out)? {
        n += 1;
    }
    Some(n)
}

/// A shape of a heavy brush (wet paint laid in place, with a second) on a 1024 square canvas in a
/// 512 window, at a slow GPU's pace (two million work a millisecond), the canvas given a 4 GB
/// tablet's budget: a circle drawn and held until it snaps, dragged out in 12 moves, lifted; its
/// handle then dragged twice, 8 moves each; kept. Frames are drawn (their GPU work waited for)
/// until each move is laid, then until the stroke is laid and kept, each read back to see whether
/// its middle shows black. With the Reference window open, it shows the canvas meanwhile, read on
/// a thread of its own every 50 ms once the frames are drawn (the app reads it after each stroke
/// and change, every 300 ms at most).
fn shape_beside_the_reference(window: Window) -> Option<BesideReference> {
    use procraft_engine::brush::{Brush, Taper};
    use procraft_engine::profile::Profile;
    use procraft_gpu::wgpu;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    const SIDE: u32 = 512;
    let s = session(1024, SIDE)?;
    let gpu = s.shared.lock().gpu.clone()?;
    {
        let mut st = s.shared.lock();
        let canvas = st.canvas.as_mut()?;
        canvas.set_record_most(Duration::from_secs(3600));
        canvas.set_in_place_rate(Some(2e6));
        canvas.set_dry_paced(true, Some(2e6));
        canvas.set_resident_budget(1024 << 20);
        let tool = st.tool;
        let chosen = st.brush_mut(tool)?;
        *chosen = Brush { spacing: 0.03, pen_taper: Taper::NONE, ..Brush::round_pen() };
        chosen.set_setting("wet_dilution", 0.6);
        chosen.set_setting("wet_charge", 0.5);
        chosen.set_setting("wet_pull", 0.5);
        chosen.secondary = Some(Box::new(Brush::round_pen()));
        chosen.set_setting("dual_blend", 1.0);
    }
    s.set_color(0.1, 0.2, 0.6);
    s.set_brush_size(0.25);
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
    let before = s.shared.lock().canvas.as_ref()?.texture_bytes();
    let mut out = BesideReference::default();
    let started = Instant::now();
    let mut grew = 0;
    let mut frame = |s: &CanvasSession, out: &mut BesideReference| -> Option<bool> {
        let asked = Instant::now();
        let mut st = s.shared.lock();
        out.waited_most = out.waited_most.max(asked.elapsed());
        let held = Instant::now();
        st.draw_frame(&view, wgpu::TextureFormat::Rgba8Unorm, (SIDE, SIDE), Profile::Srgb, started);
        out.held_most = out.held_most.max(held.elapsed());
        let canvas = st.canvas.as_ref()?;
        grew = grew.max(canvas.texture_bytes().saturating_sub(before));
        let laying = canvas.lays_over_frames() || canvas.catching_up() || canvas.relaying();
        let behind = st.shape.as_ref().map_or(0, |e| e.moves_behind());
        let more = st.needs_frame || behind > 0 || laying;
        drop(st);
        let pixels = procraft_gpu::read_texture(&gpu, &target, SIDE, SIDE).ok()?;
        let at = ((SIDE / 2 * SIDE + SIDE / 2) * 4) as usize;
        let middle = pixels.get(at..at + 3)?;
        out.black += usize::from(middle.iter().all(|&c| c < 24));
        out.frames += 1;
        Some(more)
    };
    // the canvas shown, then the Reference window's reads
    frame(&s, &mut out)?;
    let reading = Arc::new(AtomicBool::new(window != Window::Shut));
    let reader = {
        let (s, reading) = (Arc::clone(&s), Arc::clone(&reading));
        std::thread::spawn(move || {
            let (mut count, mut most) = (0u32, Duration::ZERO);
            while reading.load(Ordering::Relaxed) {
                let t = Instant::now();
                let read = if window == Window::AsBefore {
                    let until = Instant::now() + Duration::from_secs(3);
                    while Instant::now() < until
                        && s.shared.lock().canvas.as_deref().is_some_and(procraft_gpu::Canvas::lays_over_frames)
                    {
                        std::thread::sleep(Duration::from_millis(4));
                    }
                    let pending = {
                        let mut guard = s.shared.lock();
                        let st = &mut *guard;
                        match (st.canvas.as_mut(), st.gpu.as_ref()) {
                            (Some(canvas), Some(gpu)) => {
                                Some(canvas.start_composite_thumbnail_without(gpu, &mut st.doc, 700, &[]))
                            }
                            _ => None,
                        }
                    };
                    pending.is_some_and(|p| p.pixels().is_ok())
                } else {
                    s.reference_canvas(700).is_some()
                };
                count += u32::from(read);
                most = most.max(t.elapsed());
                std::thread::sleep(Duration::from_millis(50));
            }
            (count, most)
        })
    };
    let (cx, cy, r0) = (256.0f32, 256.0f32, 60.0f32);
    let pen =
        |x: f32, y: f32, t: f64| PenSample { x, y, pressure: 1.0, tilt: 0.0, orientation: 0.0, time_ms: t, roll: 0.0 };
    let round: Vec<PenSample> = (0..=100)
        .map(|i| {
            let a = i as f32 / 100.0 * TAU;
            pen(cx + r0 * a.cos(), cy + r0 * a.sin(), f64::from(i) * 8.0)
        })
        .collect();
    // drawn as the frames go on, as a pen draws it
    s.stroke_begin(PointerKind::Stylus, round[..1].to_vec());
    for part in round[1..].chunks(4) {
        s.stroke_add(part.to_vec());
        frame(&s, &mut out)?;
    }
    s.quickshape_hold()?;
    frame(&s, &mut out)?;
    for k in 1..=12 {
        s.stroke_add(vec![pen(cx + r0 + 80.0 * k as f32 / 12.0, cy, 1000.0 + f64::from(k) * 16.0)]);
        settle(&s, &mut out, &mut frame)?;
    }
    s.stroke_end(vec![]);
    settle(&s, &mut out, &mut frame)?;
    // its handle dragged about twice, as a finger drags it
    for way in [1.0f32, -1.0] {
        let info = s.quickshape_info()?;
        let (hx, hy) = (*info.handles.first()?, *info.handles.get(1)?);
        s.quickshape_step();
        for k in 1..=8 {
            let d = 6.0 * k as f32 * way;
            s.quickshape_move_handle(0, hx + d, hy + d / 2.0)?;
            settle(&s, &mut out, &mut frame)?;
        }
        s.quickshape_drag_end();
        settle(&s, &mut out, &mut frame)?;
    }
    s.quickshape_done();
    settle(&s, &mut out, &mut frame)?;
    reading.store(false, Ordering::Relaxed);
    let (reads, read_most) = reader.join().ok()?;
    out.reads = reads;
    out.read_most = read_most;
    out.laid_unshown = s.shared.lock().canvas.as_ref()?.laid_unshown();
    out.grew_mb = grew >> 20;
    out.errors = gpu.errors();
    Some(out)
}

/// A Galaxy Tab S7 FE (Discord, v0.0.8): with the Reference window open, an ellipse made with
/// QuickShape lagged badly, and the canvas then flashed black. In v0.0.8 each read of the canvas
/// for the window, after waiting for the frames to lay what was left of the stroke (three seconds
/// at most), made a render of its own: a heavy shape's stroke still being laid, or laid again as it
/// was edited, was laid all at once there, in its hold of the canvas, the frames and touches
/// waiting on it. Now, beside the window's reads (every 50 ms, more often than the app reads), a
/// heavy shape drawn, dragged out and edited at a slow GPU's pace is laid by the frames alone, the
/// reads laying none of it (bound: no stamp laid by a render that showed nothing); no frame waits
/// for the canvas more than 100 ms longer than without the window (a read's hold is only a copy's
/// start); none shows black; no GPU error comes. Read as v0.0.8 read it, for comparison (printed,
/// not bound: it depends on when a read comes), the reads laid the shape's stroke themselves (1486
/// stamps on the PC, the frames waiting 22 ms for the canvas against 3).
#[test]
fn a_heavy_shape_edited_with_the_reference_window_open_is_laid_by_the_frames_alone() {
    let (Some(alone), Some(beside), Some(before)) = (
        shape_beside_the_reference(Window::Shut),
        shape_beside_the_reference(Window::Open),
        shape_beside_the_reference(Window::AsBefore),
    ) else {
        return;
    };
    for (name, r) in [("without the window", &alone), ("with the window", &beside), ("read as v0.0.8 read it", &before)]
    {
        println!(
            "{name}: {} frames, {} black; a frame held the canvas {} ms and waited {} ms for it at most; {} reads, \
             the longest {} ms; {} stamps laid unshown; the textures grew {} MB; {} GPU errors",
            r.frames,
            r.black,
            r.held_most.as_millis(),
            r.waited_most.as_millis(),
            r.reads,
            r.read_most.as_millis(),
            r.laid_unshown,
            r.grew_mb,
            r.errors
        );
    }
    assert!(beside.reads >= 5, "the window read {} times", beside.reads);
    for (name, r) in [("without the window", &alone), ("with the window", &beside)] {
        assert_eq!(r.black, 0, "{name}: {} of {} frames black", r.black, r.frames);
        assert_eq!(r.laid_unshown, 0, "{name}: renders that showed nothing laid the shape");
        assert_eq!(r.errors, 0, "{name}: GPU errors");
    }
    let over = beside.waited_most.saturating_sub(alone.waited_most);
    assert!(over < std::time::Duration::from_millis(100), "a frame waited {over:?} longer beside the window");
}

/// A stroke of `brush` drawn down an arc bulging right (window points, the pen pressing hardest in
/// its middle) and held until it snaps: its stamps as drawn, and the shape's handles.
fn drawn_arc(
    s: &CanvasSession,
    brush: procraft_engine::brush::Brush,
) -> (Vec<procraft_engine::stroke::Stamp>, Vec<Vec2>) {
    {
        let mut guard = s.shared.lock();
        let st = &mut *guard;
        let tool = st.tool;
        *st.brush_mut(tool).unwrap() = brush;
    }
    s.set_brush_size(0.3);
    let pen: Vec<PenSample> = (0..=150)
        .map(|i| {
            let t = -1.0 + 2.0 * i as f32 / 150.0;
            let a = t * 1.1;
            PenSample {
                x: 300.0 + 300.0 * a.cos(),
                y: 500.0 + 300.0 * a.sin(),
                pressure: 0.3 + 0.5 * (1.0 - t * t),
                tilt: 0.0,
                orientation: 0.0,
                time_ms: f64::from(i) * 4.0,
                roll: 0.0,
            }
        })
        .collect();
    s.stroke_begin(PointerKind::Stylus, pen[..1].to_vec());
    s.stroke_add(pen[1..].to_vec());
    let drawn = s.shared.lock().stroke.as_ref().unwrap().stamps();
    let info = s.quickshape_hold().unwrap();
    assert_eq!(info.kind, QuickShapeKind::Arc);
    s.shared.lock().let_go_shape();
    (drawn, info.handles.chunks(2).map(|h| Vec2::new(h[0], h[1])).collect())
}

/// The open stroke's stamps along the shape as it is now (laid here and now).
fn shape_stamps(s: &CanvasSession) -> Vec<procraft_engine::stroke::Stamp> {
    let mut st = s.shared.lock();
    st.draw_shape_now();
    st.stroke.as_ref().unwrap().stamps()
}

/// A shape's stroke draws its stamps with its stroke's own randomness: snapped, each stamp turns
/// as the stroke's stamp in its place did (a brush scattering its stamps' turns, jittering their
/// size, two at each place and the whole stroke turned at random), and its handles dragged it
/// keeps them, stamp by stamp. (Drawn with a randomness of its own, a fixed one, the snapped
/// shape's stamps all turned otherwise than the stroke's: none of the first ten kept its turn.)
#[test]
fn a_shape_keeps_its_strokes_random_stamps_as_it_snaps_and_is_edited() {
    use procraft_engine::brush::{Brush, Shape};
    let Some(s) = session(1000, 1000) else { return };
    let jittery = Brush {
        shape: Shape { scatter: 0.6, size_jitter: 0.5, count: 2, randomise: true, ..Shape::default() },
        spacing: 0.9,
        ..Brush::round_pen()
    };
    let (drawn, handles) = drawn_arc(&s, jittery);
    let turned_alike = |a: &[procraft_engine::stroke::Stamp], b: &[procraft_engine::stroke::Stamp]| {
        let n = a.len().min(b.len()).min(40);
        let alike = a.iter().zip(b).take(n).filter(|(a, b)| {
            let d = (a.angle - b.angle).rem_euclid(TAU);
            d.min(TAU - d) < 1e-3
        });
        (alike.count(), n)
    };
    let snapped = shape_stamps(&s);
    let (alike, n) = turned_alike(&drawn, &snapped);
    println!(
        "snapped: {alike} of the first {n} stamps turned as the stroke's ({} drawn, {} snapped)",
        drawn.len(),
        snapped.len()
    );
    assert!(n >= 30 && alike == n, "{alike} of {n}");
    for (k, dx) in [-60.0, -160.0, 120.0].into_iter().enumerate() {
        let middle = handles[1];
        s.quickshape_move_handle(1, middle.x + dx, middle.y + 20.0 * k as f32);
        let edited = shape_stamps(&s);
        let (alike, n) = turned_alike(&snapped, &edited);
        println!("its middle moved {dx}: {alike} of the first {n} stamps as snapped ({} stamps)", edited.len());
        assert!(n >= 30 && alike == n, "{dx}: {alike} of {n}");
    }
}

/// A shape's stroke is laid again along it as its handles move: its stamps stay evenly spaced (each
/// gap the same share of its stamps' size, whatever the shape's bend), the first at its start and
/// the last at its end, both as small as the stroke's pen made them there (its taper and the pen's
/// pressure stay at its ends), however long the shape; laid again in well under a frame. Printed:
/// the stamps, the spread of their gaps over their size, the ends and the time each took.
#[test]
fn a_shapes_stamps_stay_evenly_spaced_with_its_ends_at_its_ends_as_it_is_edited() {
    use procraft_engine::brush::Brush;
    let Some(s) = session(1000, 1000) else { return };
    let (_, handles) = drawn_arc(&s, Brush { spacing: 1.2, ..Brush::round_pen() });
    let mut wrong = Vec::new();
    for (k, dx) in [0.0, -100.0, -250.0, -330.0, -420.0, 150.0].into_iter().enumerate() {
        if dx != 0.0 {
            let middle = handles[1];
            s.quickshape_move_handle(1, middle.x + dx, middle.y + 30.0 * k as f32);
        }
        let started = std::time::Instant::now();
        let stamps = shape_stamps(&s);
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        let nodes = s.shared.lock().shape.as_ref().unwrap().geometry().1;
        let (start, end) = (nodes[0], nodes[2]);
        let (first, last) = (stamps[0], stamps[stamps.len() - 1]);
        let biggest = stamps.iter().map(|s| s.radius).fold(0.0, f32::max);
        // each gap over the mean of its two stamps' radii, through the middle 80% of the stroke
        let shares: Vec<f32> = stamps
            .windows(2)
            .map(|w| w[0].center.distance(w[1].center) / (0.5 * (w[0].radius + w[1].radius)))
            .collect();
        let middle = &shares[shares.len() / 10..shares.len() - shares.len() / 10];
        let (least, most) = middle.iter().fold((f32::MAX, 0.0f32), |(a, b), &v| (a.min(v), b.max(v)));
        println!(
            "middle moved {dx:6.0}: {:3} stamps laid in {ms:5.2} ms, gap / size {least:.2}..{most:.2}, first {:.1} px from the start (r {:.1}), last {:.1} from the end (r {:.1}), biggest r {biggest:.1}",
            stamps.len(),
            first.center.distance(start),
            first.radius,
            last.center.distance(end),
            last.radius,
        );
        if most > least * 1.25 {
            wrong.push(format!("{dx}: gaps over size from {least} to {most}"));
        }
        if first.center.distance(start) > 1.0 || last.center.distance(end) > 4.0 * biggest {
            wrong.push(format!(
                "{dx}: its ends {} and {} from the shape's",
                first.center.distance(start),
                last.center.distance(end)
            ));
        }
        if first.radius > 0.5 * biggest || last.radius > 0.75 * biggest {
            wrong.push(format!("{dx}: its ends' stamps {} and {} of {biggest}", first.radius, last.radius));
        }
        if ms > 20.0 {
            wrong.push(format!("{dx}: laid again in {ms} ms"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A dry dual brush's line and ellipse, snapped and resized with the pen still down, show in every
/// frame of the resize and once let go (Discord, 12-03: a dual brush's shape vanished while it was
/// resized, coming back only once the pen lifted).
#[test]
fn a_dual_brush_shape_resized_with_the_pen_down_shows_in_every_frame() {
    use procraft_engine::brush::{Brush, Taper};
    use procraft_engine::document::BlendMode;
    use procraft_engine::profile::Profile;
    use procraft_gpu::wgpu;
    use std::time::Instant;
    const SIDE: u32 = 512;
    for (closed, blend) in [(false, BlendMode::Normal), (false, BlendMode::Multiply), (true, BlendMode::Multiply)] {
        let Some(s) = session(1024, SIDE) else { return };
        let Some(gpu) = s.shared.lock().gpu.clone() else { return };
        {
            let mut st = s.shared.lock();
            let tool = st.tool;
            let Some(chosen) = st.brush_mut(tool) else { return };
            *chosen = Brush { spacing: 0.03, pen_taper: Taper::NONE, ..Brush::round_pen() };
            chosen.secondary = Some(Box::new(Brush { spacing: 0.05, ..Brush::round_pen() }));
            chosen.set_setting("dual_blend", blend.id() as f32);
        }
        s.set_color(0.1, 0.2, 0.6);
        s.set_brush_size(0.2);
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dual shape resized"),
            size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let started = Instant::now();
        // a frame drawn and its GPU work waited for: the ink the picture shows, and whether more
        // frames are wanted
        let frame = |s: &CanvasSession| -> Option<(usize, bool)> {
            let mut st = s.shared.lock();
            st.draw_frame(&view, wgpu::TextureFormat::Rgba8Unorm, (SIDE, SIDE), Profile::Srgb, started);
            let more = st.needs_frame
                || st.shape.as_ref().is_some_and(|e| e.moves_behind() > 0)
                || st.canvas.as_ref().is_some_and(|c| c.lays_over_frames() || c.catching_up() || c.relaying());
            let shown = st.canvas.as_ref()?.read_composite(&gpu).ok()?;
            drop(st);
            gpu.wait().ok()?;
            let ink = shown.chunks(4).filter(|p| p.first().is_some_and(|&r| r < 200)).count();
            Some((ink, more))
        };
        let settle = |s: &CanvasSession, least: &mut usize| -> Option<usize> {
            let mut last = 0;
            for _ in 0..500 {
                let (ink, more) = frame(s)?;
                *least = (*least).min(ink);
                last = ink;
                if !more {
                    break;
                }
            }
            Some(last)
        };
        let pen = |x: f32, y: f32, t: f64| PenSample {
            x,
            y,
            pressure: 1.0,
            tilt: 0.0,
            orientation: 0.0,
            time_ms: t,
            roll: 0.0,
        };
        // drawn and held until it snaps
        let (cx, cy, r0) = (256.0f32, 256.0f32, 60.0f32);
        let drawn: Vec<PenSample> = (0..=100)
            .map(|i| {
                let t = i as f32 / 100.0;
                let (x, y) = if closed {
                    (cx + r0 * (t * TAU).cos(), cy + r0 * (t * TAU).sin())
                } else {
                    (150.0 + 150.0 * t, 150.0 + 150.0 * t)
                };
                pen(x, y, f64::from(i) * 8.0)
            })
            .collect();
        s.stroke_begin(PointerKind::Stylus, drawn[..1].to_vec());
        s.stroke_add(drawn[1..].to_vec());
        assert!(s.quickshape_hold().is_some(), "closed {closed}: it snapped");
        let mut ignored = usize::MAX;
        let Some(before) = settle(&s, &mut ignored) else { return };
        assert!(before > 300, "closed {closed}, {blend:?}: the shape shows before the resize ({before} pixels of ink)");
        // resized, the pen still down: a frame or more a move
        let mut least = usize::MAX;
        let end = drawn.last().map_or((300.0, 300.0), |p| (p.x, p.y));
        for k in 1..=12 {
            let grow = 4.0 * k as f32;
            let (x, y) = if closed { (end.0 + grow, end.1) } else { (end.0 + grow, end.1 + grow) };
            s.stroke_add(vec![pen(x, y, 1000.0 + f64::from(k) * 16.0)]);
            let (ink, _) = frame(&s).unwrap_or_default();
            least = least.min(ink);
        }
        let Some(_) = settle(&s, &mut least) else { return };
        let during = least;
        // let go
        s.stroke_end(vec![]);
        let mut after_least = usize::MAX;
        let Some(after) = settle(&s, &mut after_least) else { return };
        println!(
            "closed {closed}, {blend:?}: {before} pixels of ink before, the least {during} while resized, {after_least} once let go, {after} at the end"
        );
        assert!(
            during * 2 >= before,
            "closed {closed}, {blend:?}: a frame of the resize showed {during} pixels of ink, against {before} before"
        );
        assert!(
            after_least * 2 >= before,
            "closed {closed}, {blend:?}: a frame once let go showed {after_least} pixels of ink, against {before}"
        );
    }
}
