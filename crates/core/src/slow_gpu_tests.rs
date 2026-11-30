//! Strokes on a GPU as slow as a budget tablet's on OpenGL ES (a Galaxy Tab S10 Lite's Mali-G68):
//! each frame's share of a stroke's work is held to what that GPU gets through in a frame's while,
//! whatever the brush, and the stroke is all laid in the end. The GPU here is as fast as it is; the
//! canvas is told it gets through the stroke's work as slowly as that tablet's did, as its frames
//! measure it, and paces it as on OpenGL ES; each frame's share is read in that GPU's time.

use std::time::Instant;

use procraft_engine::brush::Brush;
use procraft_engine::profile::Profile;
use procraft_engine::view::View;
use procraft_gpu::{Gpu, wgpu};

use crate::{CanvasSession, PenSample, PointerKind, ToolKind};

/// How fast that tablet's GPU got through paint laid in place, work a millisecond (as the canvas
/// counts work: a stamp's pixels, and more for one laid in place): a tester's log had a frame of
/// 197 new stamps of a 17 px brush in Uniform Blending (some 53 million work, laid in one frame
/// however slow the GPU) hold the canvas 5.2 s; a few hundred like it, 2 to 3.5 s each.
const MALI_GL_RATE: f64 = 10_000.0;

/// The most of that GPU's time a frame may give a stroke's stamps laid in its textures, ms: a
/// frame's share (150 ms, the canvas's `PACED_MOST_MS`) and a piece more, the first piece of what
/// waits being laid whatever it costs.
const FRAME_SHARE_MOST_MS: f64 = 600.0;

/// The same for paint laid in place, dry or wet, while the pen draws: a frame's input of it is
/// never cut finer than it always is (cut finer, an Adreno's OpenGL ES laid it otherwise), so a
/// frame gives it at least that: 3,600 ms of the small dry brush's at this rate, 2,700 of the wet
/// one's. Before, a frame laid the least share however slow the GPU: 6,700 ms of the dry one's.
const IN_PLACE_INPUT_MOST_MS: f64 = 4_000.0;

/// The same as the stroke is laid again as it ends, and for a dual wet brush (its paint's input and
/// its second's lot, neither cut: a lot of a second built up by its rule and not carried from lot
/// to lot rounds its sums where it ends): a piece of the most a piece may be (the canvas's
/// `WORK_AT_ONCE`) and a share, 6,200 to 6,700 ms at this rate, as before.
const IN_PLACE_PIECE_MOST_MS: f64 = 7_000.0;

/// Which brushes of the library are of a kind, and what is changed in the one taken.
type Wanted = Box<dyn Fn(&Brush) -> bool>;
type Change = Box<dyn Fn(&mut Brush)>;

/// The tablet's canvas and screen.
const CANVAS: (u32, u32) = (3000, 2000);
const SCREEN: (u32, u32) = (2112, 1320);

/// The stock brush `wanted` takes first, chosen, made `diameter` canvas pixels across, and changed
/// by `change`; its name, or none if the library has no such brush.
fn choose(
    s: &CanvasSession,
    wanted: impl Fn(&Brush) -> bool,
    diameter: f32,
    change: impl Fn(&mut Brush),
) -> Option<String> {
    let found = {
        let st = s.shared.lock();
        st.library.iter().enumerate().find_map(|(i, entry)| {
            let j = entry.brushes.iter().position(&wanted)?;
            Some((i as u32, j as u32, entry.brushes.get(j)?.name.clone()))
        })
    };
    let (set, index, name) = found?;
    assert!(s.select_brush(set, index));
    crate::big_pictures::wait_for_big_pictures(std::time::Duration::from_secs(60));
    {
        let mut st = s.shared.lock();
        change(st.brush_mut(ToolKind::Paint)?);
        st.load_brush_pictures();
    }
    let brush = s.shared.lock().brush(ToolKind::Paint).clone();
    // the size slider that makes it that wide, or its most
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if brush.diameter(mid) < diameter { lo = mid } else { hi = mid }
    }
    s.set_brush_size(hi);
    Some(name)
}

/// What a stroke's frames took and held: the most of the slow GPU's time a frame gave the stroke's
/// stamps (ms), the frames, and the most the canvas held in its textures and work buffers (MB) over
/// what it held before the stroke.
struct Drawn {
    share_most_ms: f64,
    /// The most of the slow GPU's time a frame gave the stroke while the pen drew, ms.
    drawing_most_ms: f64,
    frames: usize,
    held_most_mb: u64,
    laid: bool,
    /// What the frame that laid the most of the stroke's work laid (see the canvas's `RenderNote`).
    worst: procraft_gpu::RenderNote,
}

/// A fast stroke (`samples` pen samples 4 ms apart, zigzagging across the canvas, a frame every four
/// of them, as a tablet drawing at 60 frames a second with a 240 Hz pen) with the chosen brush, the
/// canvas told its GPU is as slow as [`MALI_GL_RATE`]; then frames until it is all laid.
fn draw(s: &CanvasSession, samples: usize) -> Drawn {
    let gpu = s.shared.lock().gpu.clone().expect("a GPU");
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("screen"),
        size: wgpu::Extent3d { width: SCREEN.0, height: SCREEN.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let began = Instant::now();
    let held = |s: &CanvasSession| {
        s.shared.lock().canvas.as_ref().map_or(0, |c| (c.texture_bytes() + c.work_buffer_bytes()) >> 20)
    };
    let before = held(s);
    let mut held_most = before;
    let mut worst = procraft_gpu::RenderNote::default();
    let frame = |s: &CanvasSession, held_most: &mut u64, worst: &mut procraft_gpu::RenderNote| -> bool {
        let (more, note) = {
            let mut st = s.shared.lock();
            st.draw_frame(&view, wgpu::TextureFormat::Rgba8Unorm, SCREEN, Profile::Srgb, began);
            let c = st.canvas.as_deref();
            let more = st.needs_frame || c.is_some_and(|c| c.lays_over_frames() || c.catching_up());
            (more, c.map(procraft_gpu::Canvas::last_render).unwrap_or_default())
        };
        if note.in_place + note.dry > worst.in_place + worst.dry {
            *worst = note;
        }
        *held_most = (*held_most).max(held(s));
        let _ = gpu.wait();
        more
    };
    {
        let mut st = s.shared.lock();
        let canvas = st.canvas.as_mut().expect("a canvas");
        canvas.pace_as_on_gl(true);
        // (no tips shown ahead of the stroke: the work they are given grows while the GPU keeps up
        // with the frames, as this one, as fast as it is, always does, and halves while it doesn't:
        // on that tablet's, down to the least, a million work a frame)
        canvas.set_tips_ahead(false);
        canvas.set_in_place_rate(Some(MALI_GL_RATE));
        canvas.set_dry_paced(true, Some(MALI_GL_RATE));
    }
    let (w, h) = (CANVAS.0 as f32, CANVAS.1 as f32);
    let screen = |p: (f32, f32)| {
        let st = s.shared.lock();
        let view = st.view.expect("a view");
        let at = view.to_screen().apply(procraft_engine::geom::Vec2::new(p.0, p.1));
        (at.x, at.y)
    };
    let (mut x, mut y, mut dx, mut dy) = (w * 0.2, h * 0.3, 9.0f32, 6.0f32);
    let pen = |p: (f32, f32), k: usize| PenSample {
        x: p.0,
        y: p.1,
        pressure: 0.5 + 0.4 * (k as f32 * 0.05).sin().abs(),
        tilt: 0.0,
        orientation: 0.0,
        time_ms: k as f64 * 4.0,
        roll: 0.0,
    };
    let mut frames = 0;
    let mut drawing_most_ms = 0.0f64;
    let ms = |note: &procraft_gpu::RenderNote| (note.in_place + note.dry) as f64 / MALI_GL_RATE;
    s.stroke_begin(PointerKind::Stylus, vec![pen(screen((x, y)), 0)]);
    let mut batch = Vec::new();
    for k in 1..samples {
        (x, y) = (x + dx, y + dy);
        if x < w * 0.1 || x > w * 0.9 {
            dx = -dx;
        }
        if y < h * 0.1 || y > h * 0.9 {
            dy = -dy;
        }
        batch.push(pen(screen((x, y)), k));
        if k % 4 == 0 {
            s.stroke_add(std::mem::take(&mut batch));
            frame(s, &mut held_most, &mut worst);
            let note = s.shared.lock().canvas.as_deref().map(procraft_gpu::Canvas::last_render).unwrap_or_default();
            drawing_most_ms = drawing_most_ms.max(ms(&note));
            frames += 1;
        }
    }
    s.stroke_end(batch);
    let mut laid = false;
    for _ in 0..20_000 {
        frames += 1;
        if !frame(s, &mut held_most, &mut worst) {
            laid = true;
            break;
        }
    }
    let share_most_ms = s.shared.lock().canvas.as_ref().map_or(0.0, |c| c.paced_spent().0);
    Drawn { share_most_ms, drawing_most_ms, frames, held_most_mb: held_most.saturating_sub(before), laid, worst }
}

/// A tester's Galaxy Tab S10 Lite (Mali-G68 on OpenGL ES, 6 GB): frames held the canvas 2 to 5 s
/// with brushes brought in from elsewhere, a small dry one in Uniform Blending ("72 Chisel", laid in
/// place) and a dual wet one among them, on a 3000 × 2000 canvas; the system's own drawing stalled
/// with them and the tester ended the app. Each frame laid at least the least share of each kind of
/// a stroke's work (paint laid in place, the rest) however slow the GPU was seen to be. Now no frame
/// gives a stroke's stamps laid in its textures more of that GPU's time than its share and a piece
/// (bound [`FRAME_SHARE_MOST_MS`]), as the pen draws and after: Heavy Glaze (laid by its rule) as
/// brought-in brushes often are, and a textured pencil; paint laid in place (small dry Uniform
/// Blending, a wet brush, a dual wet one) no more than what is never cut
/// ([`IN_PLACE_INPUT_MOST_MS`] while the pen draws, [`IN_PLACE_PIECE_MOST_MS`] after and for the
/// dual one); the stroke is all laid in the end, and what the canvas holds for it stays within its
/// textures for the stroke and a bounded work area (bound 400 MB over what it held before: a 3000 ×
/// 2000 canvas's stroke textures take 96 MB). Printed: each brush's frames, its most share while
/// drawn and in all, memory, and what the frame laying the most laid.
#[test]
fn on_a_gpu_as_slow_as_a_mali_on_opengl_es_no_frame_takes_seconds() {
    let plain = |b: &Brush| b.secondary.is_none() && !b.mixes_wet() && b.grain.image.is_none() && !b.laid_in_place();
    let kinds: [(&str, f32, Wanted, Change); 5] = [
        (
            "small, dry, Uniform Blending (laid in place)",
            17.0,
            Box::new(plain),
            Box::new(|b| {
                b.set_setting("rendering_mode", 4.0);
                b.set_setting("blend_mode", 0.0);
            }),
        ),
        (
            "small, dry, Heavy Glaze (laid by its rule)",
            17.0,
            Box::new(plain),
            Box::new(|b| b.set_setting("rendering_mode", 3.0)),
        ),
        ("a textured pencil", 24.0, Box::new(|b: &Brush| b.name == "6B Pencil"), Box::new(|_| {})),
        ("wet", 60.0, Box::new(|b: &Brush| b.secondary.is_none() && b.mixes_wet()), Box::new(|_| {})),
        ("dual and wet", 19.0, Box::new(|b: &Brush| b.secondary.is_some() && b.mixes_wet()), Box::new(|_| {})),
    ];
    let mut wrong = Vec::new();
    for (kind, diameter, wanted, change) in kinds {
        let gpu = match Gpu::headless() {
            Ok(gpu) => gpu,
            Err(e) => {
                eprintln!("skipped: {e}");
                return;
            }
        };
        let s = CanvasSession::new(CANVAS.0, CANVAS.1);
        {
            let mut st = s.shared.lock();
            st.window_size = SCREEN;
            st.view = Some(View::fit(CANVAS, SCREEN));
            st.gpu = Some(gpu);
            st.ensure_canvas();
        }
        let name = choose(&s, wanted, diameter, change).unwrap_or_else(|| panic!("no brush for {kind}"));
        s.set_color(0.2, 0.1, 0.5);
        let laid_in_place = s.shared.lock().brush(ToolKind::Paint).laid_in_place();
        let drawn = draw(&s, 240);
        println!(
            "{kind} ({name}{}): {} frames, a frame's share at most {:.0} ms of the slow GPU while drawn, {:.0} ms in \
             all, {} MB held over before; the frame laying the most {}",
            if laid_in_place { ", laid in place" } else { "" },
            drawn.frames,
            drawn.drawing_most_ms,
            drawn.share_most_ms,
            drawn.held_most_mb,
            drawn.worst
        );
        if !drawn.laid {
            wrong.push(format!("{kind}: not all laid after {} frames", drawn.frames));
        }
        let (drawing, after) = match kind {
            "dual and wet" => (IN_PLACE_PIECE_MOST_MS, IN_PLACE_PIECE_MOST_MS),
            _ if laid_in_place || kind == "wet" => (IN_PLACE_INPUT_MOST_MS, IN_PLACE_PIECE_MOST_MS),
            _ => (FRAME_SHARE_MOST_MS, FRAME_SHARE_MOST_MS),
        };
        if drawn.drawing_most_ms > drawing || drawn.share_most_ms > after {
            wrong.push(format!(
                "{kind}: a frame gave the stroke {:.0} ms of the slow GPU ({:.0} while drawn)",
                drawn.share_most_ms, drawn.drawing_most_ms
            ));
        }
        if drawn.held_most_mb > 400 {
            wrong.push(format!("{kind}: {} MB held over what it held before", drawn.held_most_mb));
        }
        let gpu = s.shared.lock().gpu.clone();
        assert_eq!(gpu.map_or(0, |g| g.errors()), 0, "{kind}: GPU validation errors");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
