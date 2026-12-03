//! The interface and the touches on a GPU as slow as a budget tablet's (modelled: see the GPU
//! crate's `slow_model`): a heavy brush's stroke drawn by the render loop as on a tablet, the
//! touches handed over by the app's thread as they come, and the interface reading the canvas as
//! it lays itself out and its Layers panel reads thumbnails. What matters is how long each waited
//! for the canvas: a frame holding it while it waited for the GPU to get through the frames before
//! (2 to 5 s on a tablet's Mali on OpenGL ES) froze the interface. Frames now wait for the GPU with
//! the canvas let go, and reads and saves beside them likewise.

// (the helpers too are the test's)
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use procraft_engine::view::View;
use procraft_gpu::{Gpu, SlowModel, wgpu};

use crate::frame_loop::{Acquired, Screen};
use crate::{CanvasSession, PenSample, PointerKind};

/// The window the render loop draws into, an offscreen texture; and whether its frames wait for the
/// GPU to get through the one before (`coalesce`), as the tablets' window does.
struct SlowScreen {
    texture: wgpu::Texture,
    gpu: Gpu,
    coalesce: bool,
    shown: Option<procraft_gpu::Sent>,
}

impl Screen for SlowScreen {
    type Image = wgpu::Texture;

    fn configure(
        &mut self,
        _gpu: &Gpu,
        _size: (u32, u32),
        _wide: bool,
    ) -> Option<(wgpu::TextureFormat, procraft_engine::profile::Profile)> {
        Some((wgpu::TextureFormat::Rgba8Unorm, procraft_engine::profile::Profile::Srgb))
    }

    fn acquire(&mut self) -> Acquired<wgpu::Texture> {
        Acquired::Ready(self.texture.clone())
    }

    fn view(&self, image: &wgpu::Texture) -> wgpu::TextureView {
        image.create_view(&Default::default())
    }

    fn present(&mut self, _image: wgpu::Texture) {
        self.shown = Some(self.gpu.sent());
    }

    fn gpu_idle(&mut self) -> bool {
        self.gpu.idle()
    }

    fn behind(&mut self) -> bool {
        self.coalesce && self.shown.as_ref().is_some_and(|s| !self.gpu.finished(s))
    }
}

/// How long the touches and the interface waited for the canvas, at most, ms; and the longest any
/// call of theirs took, ms.
#[derive(Debug, Default)]
struct Waits {
    touch_wait: f64,
    touch_call: f64,
    interface_wait: f64,
    interface_call: f64,
    thumbnail_wait: f64,
    frames: u64,
    coalesced: u64,
    /// When the stroke was all laid, from the lift and from its first sample (the lift comes late
    /// where the app's thread waited for the canvas meanwhile), ms.
    laid_after_ms: f64,
    laid_ms: f64,
    /// The frames' longest hold of the canvas (ms), how much of it was a wait for the GPU, and their
    /// holds together.
    frame_hold: f64,
    frame_hold_waited: f64,
    frame_holds: f64,
    /// The work the stroke's tips were last given a render, and their stamps given and laid.
    tips: (u64, (u64, u64)),
    /// The strokes' work the frames' renders laid, all told: paint laid in place, the rest.
    work: (u64, u64),
}

fn longest_wait() -> f64 {
    crate::held::take_longest_wait().map_or(0.0, |(d, _)| d.as_secs_f64() * 1e3)
}

/// A stroke of `brush` across a canvas, a second at 240 samples a second, the render loop
/// drawing it into a window as the GPU, modelled as `model`, gets through it (`coalesce`: frames
/// wait for it with the canvas let go); the interface reading the canvas each 8 ms meanwhile, and
/// its Layers panel's thumbnail every 100 ms on a thread of their own.
fn stroke_on_a_slow_gpu(brush: &str, diameter: f32, model: SlowModel, coalesce: bool) -> Option<Waits> {
    let gpu = Gpu::headless().ok()?;
    let canvas = (2048u32, 1536u32);
    let screen = (2000u32, 1200u32);
    let s = CanvasSession::new(canvas.0, canvas.1);
    {
        let mut st = s.shared.lock();
        st.window_size = screen;
        st.view = Some(View::fit(canvas, screen));
        st.gpu = Some(gpu.clone());
        st.ensure_canvas();
    }
    s.shared.set_touch_mail_on(true);
    let found = {
        let st = s.shared.lock();
        st.library.iter().enumerate().find_map(|(i, entry)| {
            let j = entry.brushes.iter().position(|b| b.name == brush)?;
            Some((i as u32, j as u32))
        })
    };
    let (set, index) = found.unwrap_or_else(|| panic!("no brush {brush}"));
    assert!(s.select_brush(set, index));
    crate::big_pictures::wait_for_big_pictures(Duration::from_secs(60));
    s.shared.lock().load_brush_pictures();
    let b = s.shared.lock().brush(crate::ToolKind::Paint).clone();
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if b.diameter(mid) < diameter { lo = mid } else { hi = mid }
    }
    s.set_brush_size(hi);
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("window"),
        size: wgpu::Extent3d { width: screen.0, height: screen.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let mut window = SlowScreen { texture, gpu: gpu.clone(), coalesce, shown: None };
    {
        let mut st = s.shared.lock();
        st.reconfigure = true;
        st.needs_frame = true;
        st.frame_spacing = crate::frame::frame_spacing(60.0);
    }
    let shared = Arc::clone(&s.shared);
    let render = std::thread::Builder::new()
        .name("render".into())
        .spawn(move || {
            crate::frame_loop::draw_loop(&shared, &mut window, || {});
        })
        .unwrap();
    crate::tests::settled(&s);
    procraft_gpu::model_slow(&gpu.device, Some(model));
    let before = s.activity();
    let _ = crate::frame_loop::holds::take();
    let drawing = Arc::new(AtomicBool::new(true));
    // the interface: what it reads of the canvas each frame as it lays itself out, and the
    // layers' list; its Layers panel's thumbnails on a thread of their own
    let interface = {
        let (s, drawing) = (Arc::clone(&s), Arc::clone(&drawing));
        std::thread::Builder::new()
            .name("interface".into())
            .spawn(move || {
                let _ = longest_wait();
                let mut call = 0.0f64;
                while drawing.load(Ordering::Relaxed) {
                    let t = Instant::now();
                    let _ = s.view_matrix();
                    let _ = s.layers();
                    call = call.max(t.elapsed().as_secs_f64() * 1e3);
                    std::thread::sleep(Duration::from_millis(8));
                }
                (longest_wait(), call)
            })
            .unwrap()
    };
    let thumbnails = {
        let (s, drawing) = (Arc::clone(&s), Arc::clone(&drawing));
        std::thread::Builder::new()
            .name("thumbnails".into())
            .spawn(move || {
                let _ = longest_wait();
                let id = s.layers().first().map(|l| l.id).unwrap_or_default();
                while drawing.load(Ordering::Relaxed) {
                    let _ = s.layer_versions();
                    let _ = s.layer_thumbnail(id, 96);
                    std::thread::sleep(Duration::from_millis(100));
                }
                longest_wait()
            })
            .unwrap()
    };
    // the app's thread: the pen, a sample each 1/240 s, handed over as it comes
    let to_screen = s.shared.lock().view.unwrap().to_screen();
    let (w, h) = (canvas.0 as f32, canvas.1 as f32);
    let sample = |k: usize| {
        let t = k as f32 / 240.0;
        let p = to_screen.apply(procraft_engine::geom::Vec2::new(
            w * (0.15 + 0.7 * (0.5 + 0.5 * (t * 2.3).sin())),
            h * (0.2 + 0.6 * (t / 1.5)),
        ));
        PenSample {
            x: p.x,
            y: p.y,
            pressure: 0.7,
            tilt: 0.0,
            orientation: 0.0,
            time_ms: 50_000.0 + k as f64 * 1000.0 / 240.0,
            roll: 0.0,
        }
    };
    const SAMPLES: usize = 240;
    let _ = longest_wait();
    let mut touch_call = 0.0f64;
    let began = Instant::now();
    let mut timed = |f: &mut dyn FnMut()| {
        let t = Instant::now();
        f();
        touch_call = touch_call.max(t.elapsed().as_secs_f64() * 1e3);
    };
    timed(&mut || drop(s.touch_down(1, PointerKind::Stylus, vec![sample(0)])));
    for k in 1..SAMPLES {
        let due = began + Duration::from_secs_f64(k as f64 / 240.0);
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        timed(&mut || drop(s.touch_move(1, vec![sample(k)])));
        if let Some(due) = s.kept_input_due() {
            let _ = due;
            timed(&mut || drop(s.touch_tick(sample(k).time_ms + 1.0)));
        }
    }
    timed(&mut || drop(s.touch_up(1, vec![sample(SAMPLES)])));
    // the kept input taken, as the app's ticks would
    for k in 0..2000 {
        if s.kept_input_due().is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(4));
        timed(&mut || drop(s.touch_tick(sample(SAMPLES).time_ms + 4.0 * f64::from(k + 1))));
    }
    let lifted = Instant::now();
    let touch_wait = longest_wait();
    // until the stroke is all laid (the frames drawn as the GPU gets through them)
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        let laying = {
            let st = s.shared.lock();
            st.needs_frame || st.canvas.as_deref().is_some_and(|c| c.lays_over_frames() || c.catching_up())
        };
        if !laying && (gpu.is_lost() || gpu.idle()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let laid_after_ms = lifted.elapsed().as_secs_f64() * 1e3;
    let laid_ms = began.elapsed().as_secs_f64() * 1e3;
    drawing.store(false, Ordering::Relaxed);
    let (interface_wait, interface_call) = interface.join().unwrap();
    let thumbnail_wait = thumbnails.join().unwrap();
    let after = s.activity().since(&before);
    let ((hold, hold_waited, holds, _, work), longest) = crate::frame_loop::holds::take();
    println!("the longest frame ({:.0} ms) spent {longest}", hold.as_secs_f64() * 1e3);
    let tips = s.shared.lock().canvas.as_ref().map(|c| c.tip_work()).unwrap_or_default();
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    procraft_gpu::model_slow(&gpu.device, None);
    {
        let mut st = s.shared.lock();
        st.stop = true;
        s.shared.wake.notify_all();
    }
    render.join().unwrap();
    assert_eq!(gpu.errors(), 0, "GPU validation errors");
    Some(Waits {
        touch_wait,
        touch_call,
        interface_wait,
        interface_call,
        thumbnail_wait,
        frames: after.frames,
        coalesced: after.coalesced,
        laid_after_ms,
        laid_ms,
        frame_hold: ms(hold),
        frame_hold_waited: ms(hold_waited),
        frame_holds: ms(holds),
        tips,
        work,
    })
}

/// A phone's Mali-G52 on OpenGL ES, as its logs had it: a frame's own while (compositing, the screen)
/// beside paint laid in place at 200k work a millisecond and stamps at 20k, its driver holding a
/// call that sends work while what was sent before is more than two refreshes ahead.
fn mali_gl() -> SlowModel {
    SlowModel { in_place_rate: 200_000.0, dry_rate: 20_000.0, render_ms: 40.0, queue_ms: Some(33.0) }
}

/// The interface never freezes because the GPU is slow: on a modelled Mali on OpenGL ES, a wet dual
/// brush's heavy stroke drawn by the render loop, the app's thread (the touches) waits for the
/// canvas no longer than a frame usually holds it, and the interface's reads (the view, the layers,
/// the thumbnails beside the frames) no more than 50 ms; frames wait for the GPU instead, the canvas
/// let go, and take all that came meanwhile; and the stroke is all laid in the end. With frames not
/// waiting (as before), the same stroke kept the canvas for the GPU's backlog: printed beside, for
/// the numbers.
#[test]
fn on_a_slow_gpu_the_interface_and_touches_never_wait_on_its_backlog() {
    let Some(before) = stroke_on_a_slow_gpu("Grey Heron", 90.0, mali_gl(), false) else {
        return eprintln!("skipped: no GPU");
    };
    let Some(now) = stroke_on_a_slow_gpu("Grey Heron", 90.0, mali_gl(), true) else { return };
    println!("frames drawn at once (as before): {before:?}");
    println!("frames waiting for the GPU:       {now:?}");
    assert!(now.coalesced > 0 && now.frames > 0, "no frame waited for the GPU: {now:?}");
    // no frame held the canvas while it waited for the GPU (only its own recording)
    assert!(
        now.frame_hold_waited <= 50.0,
        "a frame held the canvas {:.0} ms waiting for the GPU",
        now.frame_hold_waited
    );
    println!(
        "frames held the canvas {:.0} ms at most ({:.0} in all) before, {:.0} ms ({:.0}) now; the tips {:?} before, {:?} \
         now; their renders laid {:.0}M work in place and {:.0}M the rest before, {:.0}M and {:.0}M now; all laid \
         {:.0} ms after the first sample before, {:.0} ms now; the longest call of the touches {:.0} ms before, {:.0} \
         ms now, of the interface {:.0} ms before, {:.0} ms now",
        before.frame_hold,
        before.frame_holds,
        now.frame_hold,
        now.frame_holds,
        before.tips,
        now.tips,
        before.work.0 as f64 / 1e6,
        before.work.1 as f64 / 1e6,
        now.work.0 as f64 / 1e6,
        now.work.1 as f64 / 1e6,
        before.laid_ms,
        now.laid_ms,
        before.touch_call,
        now.touch_call,
        before.interface_call,
        now.interface_call
    );
    assert!(now.touch_wait <= 50.0, "the touches waited {:.0} ms for the canvas", now.touch_wait);
    assert!(now.interface_wait <= 50.0, "the interface waited {:.0} ms for the canvas", now.interface_wait);
    assert!(now.thumbnail_wait <= 50.0, "the thumbnails waited {:.0} ms for the canvas", now.thumbnail_wait);
    assert!(now.laid_after_ms < 60_000.0, "the stroke wasn't all laid: {now:?}");
}

/// A stroke's look doesn't depend on how its input falls into frames: frames that wait for the GPU
/// take all the input that came meanwhile at once (see `frame_loop::COALESCE_MOST`), so the same
/// samples are laid by fewer, fuller renders on a slow GPU than on a fast one. Wet, dual wet, dry
/// laid in place (Uniform Blending) and dual built up by its rule: the same samples handed over a
/// few at a time with a frame after each, a sixtieth of a second's at a time, and all at once before
/// a frame, come out bit for bit alike. (Uniform Blending is tried on the library's first plain
/// dry brush: no grain at all, neither ours nor a stock picture, as the stock brushes have drawn
/// with the recreated pictures since.)
#[test]
fn a_stroke_comes_out_alike_however_its_input_falls_into_frames() {
    let brushes: [(&str, f32, Option<f32>); 4] =
        [("Belmont", 70.0, None), ("Grey Heron", 60.0, None), ("Ironwood", 80.0, None), ("Uniform", 18.0, Some(4.0))];
    for (brush, diameter, rendering) in brushes {
        let laid = |batch: usize| -> Option<Vec<u8>> {
            let gpu = Gpu::headless().ok()?;
            let (canvas, screen) = ((600u32, 400u32), (600u32, 400u32));
            let s = CanvasSession::new(canvas.0, canvas.1);
            {
                let mut st = s.shared.lock();
                st.window_size = screen;
                st.view = Some(View::fit(canvas, screen));
                st.gpu = Some(gpu.clone());
                st.ensure_canvas();
            }
            let found = {
                let st = s.shared.lock();
                st.library.iter().enumerate().find_map(|(i, entry)| {
                    let j = entry.brushes.iter().position(|b| match rendering {
                        Some(_) => {
                            b.secondary.is_none()
                                && !b.mixes_wet()
                                && b.grain.image.is_none()
                                && b.grain.source.is_none()
                                && !b.laid_in_place()
                        }
                        None => b.name == brush,
                    })?;
                    Some((i as u32, j as u32))
                })
            };
            let (set, index) = found.unwrap_or_else(|| panic!("no brush {brush}"));
            if batch == 1 && rendering.is_some() {
                eprintln!("{brush}: {}", s.shared.lock().library[set as usize].brushes[index as usize].name);
            }
            assert!(s.select_brush(set, index));
            crate::big_pictures::wait_for_big_pictures(Duration::from_secs(60));
            {
                let mut st = s.shared.lock();
                if let (Some(mode), Some(b)) = (rendering, st.brush_mut(crate::ToolKind::Paint)) {
                    b.set_setting("rendering_mode", mode);
                    b.set_setting("blend_mode", 0.0);
                }
                st.load_brush_pictures();
            }
            let b = s.shared.lock().brush(crate::ToolKind::Paint).clone();
            let (mut lo, mut hi) = (0.0f32, 1.0f32);
            for _ in 0..40 {
                let mid = 0.5 * (lo + hi);
                if b.diameter(mid) < diameter { lo = mid } else { hi = mid }
            }
            s.set_brush_size(hi);
            s.set_color(0.3, 0.2, 0.6);
            let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("window"),
                size: wgpu::Extent3d { width: screen.0, height: screen.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let view = target.create_view(&Default::default());
            let began = Instant::now();
            let frame = |s: &CanvasSession| -> bool {
                let mut st = s.shared.lock();
                let profile = procraft_engine::profile::Profile::Srgb;
                st.draw_frame(&view, wgpu::TextureFormat::Rgba8Unorm, screen, profile, began);
                let c = st.canvas.as_deref();
                st.needs_frame || c.is_some_and(|c| c.lays_over_frames() || c.catching_up())
            };
            let to_screen = s.shared.lock().view.unwrap().to_screen();
            let sample = |k: usize| {
                let t = k as f32 / 240.0;
                let p = to_screen
                    .apply(procraft_engine::geom::Vec2::new(60.0 + 480.0 * t / 1.5, 200.0 + 120.0 * (t * 5.0).sin()));
                PenSample {
                    x: p.x,
                    y: p.y,
                    pressure: 0.4 + 0.5 * (t * 3.0).sin().abs(),
                    tilt: 0.0,
                    orientation: 0.0,
                    time_ms: 1000.0 + k as f64 * 1000.0 / 240.0,
                    roll: 0.0,
                }
            };
            const SAMPLES: usize = 360;
            s.stroke_begin(PointerKind::Stylus, vec![sample(0)]);
            let mut k = 1;
            while k < SAMPLES {
                let next = (k + batch).min(SAMPLES);
                s.stroke_add((k..next).map(sample).collect());
                k = next;
                if batch < SAMPLES {
                    frame(&s);
                }
            }
            s.stroke_end(vec![sample(SAMPLES)]);
            for _ in 0..20_000 {
                if !frame(&s) {
                    break;
                }
            }
            let _ = gpu.wait();
            let st = s.shared.lock();
            let (Some(c), Some(gpu)) = (st.canvas.as_ref(), st.gpu.as_ref()) else { return None };
            c.read_layer(gpu, st.doc.current()).ok()
        };
        let Some(one) = laid(1) else { return eprintln!("skipped: no GPU") };
        let painted = one.chunks(4).filter(|p| p[3] > 0).count();
        assert!(painted > 5000, "{brush}: {painted} pixels laid");
        for batch in [4, 360] {
            let other = laid(batch).unwrap();
            let apart = one.chunks(4).zip(other.chunks(4)).filter(|(a, b)| a != b).count();
            assert_eq!(apart, 0, "{brush}: a sample a frame and {batch} a frame laid {apart} pixels apart");
        }
    }
}

/// The system short of memory asks the app's own thread to let go of what it keeps to be quicker
/// (`trim_memory`): with the canvas held a while (a frame on a slow GPU), it doesn't wait, and the
/// next frame lets it go instead. (A tablet short of memory had its interface wait 2 s here, and
/// the system asked whether to close the app.)
#[test]
fn trimming_memory_never_waits_on_a_held_canvas() {
    let s = CanvasSession::new(64, 64);
    let holder = {
        let s = Arc::clone(&s);
        std::thread::spawn(move || {
            let _held = s.shared.lock();
            std::thread::sleep(Duration::from_millis(400));
        })
    };
    while !s.shared.state_locked() {
        std::thread::yield_now();
    }
    let t = Instant::now();
    s.trim_memory();
    let took = t.elapsed();
    holder.join().unwrap();
    assert!(took < Duration::from_millis(100), "trimming waited {took:?} for the canvas");
    assert!(s.shared.trim_wanted.load(Ordering::Acquire), "left to the next frame");
    // free, it's done at once
    s.shared.trim_wanted.store(false, Ordering::Release);
    s.trim_memory();
    assert!(!s.shared.trim_wanted.load(Ordering::Acquire));
}
