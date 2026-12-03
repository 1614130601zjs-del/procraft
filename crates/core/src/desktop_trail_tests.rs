//! A heavy brush drawn as on a desktop: Verbena (dual, wet) 36 px on a 3300 × 2550 canvas shown
//! whole in a 1440 × 900 window (zoom 35%), what a desktop gives its canvases on a built-in GPU, the
//! app's motion filtering at a quarter, a fast scribble from a pen at `TRAIL_RATE` Hz (200), its
//! samples taken in as a window's events bring them (stamped when the window's thread gets to them,
//! handed to the canvas once a frame), each frame drawn and shown as the window's swapchain shows it
//! (`TRAIL_PRESENT`: two pictures, a picture each 60 Hz refresh, as the app asks for). Per frame:
//! what the canvas held, the GPU's time, and how far the ink as shown trails the pen, read from the
//! frame's own pixels. A bench, run by hand with `--ignored --nocapture` (`TRAIL_BRUSH`,
//! `TRAIL_STROKES`, `TRAIL_BUDGET_MB`, `TRAIL_GPU_LOAD`, `TRAIL_NO_TIPS`, `TRAIL_ENGINE`,
//! `TRAIL_FRAMES`, `TRAIL_LIST`; `WGPU_BACKEND` and `WGPU_POWER_PREF=low` for a built-in GPU); and
//! the test it led to.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use procraft_engine::geom::{Affine, Vec2};
use procraft_engine::profile::Profile;
use procraft_engine::view::View;
use procraft_gpu::{Gpu, wgpu};

use crate::{CanvasSession, PenSample, PointerKind, ToolKind};

const WINDOW: (u32, u32) = (1440, 900);
const CANVAS: (u32, u32) = (3300, 2550);
const REFRESH_MS: f64 = 1000.0 / 60.0;
/// A row of the window read back, padded as a copy needs.
const ROW: u32 = 5888;

/// The pen at `t` ms into the stroke (window pixels, pressure): up and down 230 px at 1.9 Hz,
/// moving right 480 px a second (the tester's video moved the pen a median 1700 px a second).
fn pen(t: f64) -> (f32, f32, f32) {
    let s = t / 1000.0;
    let x = 230.0 + 480.0 * s;
    let y = 450.0 + 230.0 * (std::f64::consts::TAU * 1.9 * s).sin();
    let p = 0.55 + 0.25 * (std::f64::consts::TAU * 0.7 * s).sin();
    (x as f32, y as f32, p as f32)
}

/// A frame drawn (times in ms from the stroke's start).
#[derive(Clone, Debug, Default)]
struct Frame {
    begun: f64,
    acquire: f64,
    canvas: f64,
    /// The newest pen sample handed to the canvas before it drew.
    fed: usize,
    gpu_done: f64,
    shown: f64,
    /// The newest pen sample the ink as shown reaches.
    tip: Option<usize>,
    /// The newest pen sample the stroke's placed stamps reach (the brush engine's own lag).
    placed: Option<usize>,
    placed_at: Option<(f32, f32)>,
    laid: Option<usize>,
    pending: bool,
    /// The work the tips were given, and the tips' stamps given and laid so far.
    tips: (u64, (u64, u64)),
}

struct Slot {
    buffer: wgpu::Buffer,
    mapped: Arc<AtomicBool>,
    frame: Option<usize>,
}

fn quantile(v: &[f64], q: f64) -> f64 {
    let mut v: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * q).round() as usize]
}

/// The newest sample `from..=to` whose spot in `pixels` (Bgra8, `ROW` a row) is inked against
/// `blank`, or `from`'s.
fn ink_tip(pixels: &[u8], blank: &[u8], path: &[(f32, f32)], from: Option<usize>, to: usize) -> Option<usize> {
    let mut tip = from;
    let start = from.map_or(0, |f| f + 1);
    for (j, &(x, y)) in path.iter().enumerate().take(to.saturating_add(1)).skip(start) {
        let (cx, cy) = (x.round() as i64, y.round() as i64);
        let mut inked = false;
        'look: for dy in -2..=2 {
            for dx in -2..=2 {
                let (px, py) = (cx + dx, cy + dy);
                if px < 0 || py < 0 || px >= WINDOW.0 as i64 || py >= WINDOW.1 as i64 {
                    continue;
                }
                let i = py as usize * ROW as usize + px as usize * 4;
                if (0..3).any(|c| pixels[i + c].abs_diff(blank[i + c]) > 24) {
                    inked = true;
                    break 'look;
                }
            }
        }
        if inked {
            tip = Some(j);
        }
    }
    tip
}

/// The window: its swapchain's pictures, each frame read back after it is drawn, and when each was
/// through the GPU and shown.
struct Window<'a> {
    s: &'a CanvasSession,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pictures: Vec<(wgpu::Texture, wgpu::TextureView)>,
    slots: Vec<Slot>,
    submissions: Vec<wgpu::SubmissionIndex>,
    done_at: Arc<Mutex<Vec<(usize, Instant)>>>,
    frames: Vec<Frame>,
    shown: Vec<f64>,
    t0: Instant,
    started: Instant,
    /// Other work the GPU is given each frame (`TRAIL_GPU_LOAD` copies of a 4096 × 4096 picture),
    /// as a slower GPU would have less to spare.
    load: Option<(wgpu::Texture, wgpu::Texture, usize)>,
    /// How the window's pictures are shown (`TRAIL_PRESENT`): `fifo2`, a picture each refresh from
    /// a swapchain of two (one frame in flight, as the app asks: a frame begins once the one before
    /// is on screen); `fifo3`, of three; `mailbox`, the newest picture each refresh, a frame
    /// beginning once the GPU is through the one before.
    present: String,
}

impl Window<'_> {
    fn ms(&self) -> f64 {
        self.t0.elapsed().as_secs_f64() * 1000.0
    }

    fn reset(&mut self) {
        self.read_all(None, &[]);
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        self.frames.clear();
        self.submissions.clear();
        self.shown.clear();
        self.done_at.lock().unwrap().clear();
        self.t0 = Instant::now();
    }

    fn done(&self, n: usize) -> Option<f64> {
        self.done_at
            .lock()
            .unwrap()
            .iter()
            .find(|(m, _)| *m == n)
            .map(|(_, at)| at.saturating_duration_since(self.t0).as_secs_f64() * 1000.0)
    }

    /// When frame `n` is shown: at the first refresh after the GPU is through it, a refresh after
    /// the one before. Waits for the GPU.
    fn shown_at(&mut self, n: usize) -> f64 {
        while self.shown.len() <= n {
            let m = self.shown.len();
            let _ = self
                .device
                .poll(wgpu::PollType::Wait { submission_index: Some(self.submissions[m].clone()), timeout: None });
            let f = &self.frames[m];
            let ready = self.done(m).unwrap_or(f.begun).max(f.begun + f.acquire + f.canvas);
            let last = self.shown.last().copied().unwrap_or(f64::NEG_INFINITY);
            let at = (ready / REFRESH_MS).ceil() * REFRESH_MS;
            let shown = if self.present == "mailbox" { at.max(last) } else { at.max(last + REFRESH_MS) };
            self.shown.push(shown);
        }
        self.shown[n]
    }

    /// A frame: a picture once one is free (the one shown two frames before is on screen), the
    /// canvas drawn into it, sent, and read back.
    fn frame(&mut self, fed: usize) {
        let n = self.frames.len();
        let begun = self.ms();
        let asked = Instant::now();
        let behind = if self.present == "fifo3" { 2 } else { 1 };
        if n >= behind {
            if self.present == "mailbox" {
                let index = self.submissions[n - 1].clone();
                let _ = self.device.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: None });
            } else {
                let free = self.shown_at(n - behind);
                while self.ms() < free {
                    std::thread::sleep(Duration::from_micros(200));
                }
            }
        }
        let acquire = asked.elapsed().as_secs_f64() * 1000.0;
        if let Some((a, b, copies)) = &self.load {
            let mut enc = self.device.create_command_encoder(&Default::default());
            for k in 0..*copies {
                let (from, to) = if k % 2 == 0 { (a, b) } else { (b, a) };
                enc.copy_texture_to_texture(
                    from.as_image_copy(),
                    to.as_image_copy(),
                    wgpu::Extent3d { width: 4096, height: 4096, depth_or_array_layers: 1 },
                );
            }
            self.queue.submit([enc.finish()]);
        }
        let c = Instant::now();
        let _ =
            self.s.draw(&self.pictures[n % 3].1, wgpu::TextureFormat::Bgra8Unorm, WINDOW, Profile::Srgb, self.started);
        let canvas = c.elapsed().as_secs_f64() * 1000.0;
        let (laid, pending, placed_at, tips) = {
            let st = self.s.shared.lock();
            let c = st.canvas.as_deref();
            let tips = c.map(procraft_gpu::Canvas::tip_work).unwrap_or_default();
            let laid = c.and_then(|c| c.laid_count());
            let pending = st.needs_frame || c.is_some_and(|c| c.lays_over_frames() || c.catching_up());
            let placed = if std::env::var_os("TRAIL_ENGINE").is_some() {
                // what the stroke shows when its tip is drawn whole: its held-back stamps and on to
                // the input, else what it has placed
                st.stroke.as_ref().and_then(|b| {
                    let mut copy = (**b).clone();
                    let shown_tip = c.is_some_and(|c| c.shows_tip()) && copy.shows_tip();
                    let mut tip = if shown_tip { copy.tip_now() } else { copy.held_back() };
                    if !shown_tip {
                        tip.extend(copy.preview_to_input(&[]));
                    }
                    tip.last().or(b.placed_stamps().last()).map(|s| s.center)
                })
            } else {
                st.stroke.as_ref().and_then(|b| b.placed_stamps().last().map(|s| s.center))
            };
            let to_screen = st.view.map(|v| v.to_screen());
            (laid, pending, placed.zip(to_screen).map(|(p, m)| m.apply(p)).map(|p| (p.x, p.y)), tips)
        };
        let slot = n % self.slots.len();
        if self.slots[slot].frame.is_some() {
            let m = self.slots[slot].frame;
            while !self.slots[slot].mapped.load(Ordering::Acquire) {
                let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
            }
            let _ = m;
            self.slots[slot].buffer.unmap();
            self.slots[slot].frame = None;
        }
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            self.pictures[n % 3].0.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.slots[slot].buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(ROW), rows_per_image: None },
            },
            wgpu::Extent3d { width: WINDOW.0, height: WINDOW.1, depth_or_array_layers: 1 },
        );
        let idx = self.queue.submit([enc.finish()]);
        self.submissions.push(idx);
        let done = self.done_at.clone();
        self.queue.on_submitted_work_done(move || done.lock().unwrap().push((n, Instant::now())));
        let mapped = self.slots[slot].mapped.clone();
        mapped.store(false, Ordering::Release);
        self.slots[slot]
            .buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |_| mapped.store(true, Ordering::Release));
        self.slots[slot].frame = Some(n);
        self.frames.push(Frame { begun, acquire, canvas, fed, laid, pending, placed_at, tips, ..Default::default() });
    }

    /// The frames read back so far, in order, their ink's tips found (with `blank` and `path`);
    /// all of them if `all`.
    fn read_all(&mut self, blank: Option<&[u8]>, path: &[(f32, f32)]) {
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        self.read_ready(blank, path, true);
    }

    fn read_ready(&mut self, blank: Option<&[u8]>, path: &[(f32, f32)], wait: bool) {
        let _ = self.device.poll(wgpu::PollType::Poll);
        let mut order: Vec<usize> = (0..self.slots.len()).filter(|&i| self.slots[i].frame.is_some()).collect();
        order.sort_by_key(|&i| self.slots[i].frame);
        for i in order {
            if !self.slots[i].mapped.load(Ordering::Acquire) {
                if !wait {
                    break;
                }
                while !self.slots[i].mapped.load(Ordering::Acquire) {
                    let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
                }
            }
            let n = self.slots[i].frame.take().unwrap_or(0);
            if let Some(blank) = blank {
                let prev = (0..n).rev().find_map(|m| self.frames[m].tip);
                let fed = self.frames[n].fed;
                let tip = match self.slots[i].buffer.slice(..).get_mapped_range() {
                    Ok(data) => ink_tip(&data, blank, path, prev, fed),
                    Err(_) => prev,
                };
                self.frames[n].tip = tip;
            }
            self.slots[i].buffer.unmap();
        }
    }

    /// The last frame's picture, read back.
    fn picture(&mut self) -> Vec<u8> {
        let n = self.frames.len() - 1;
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let slot = n % self.slots.len();
        while !self.slots[slot].mapped.load(Ordering::Acquire) {
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        }
        self.slots[slot].buffer.slice(..).get_mapped_range().map(|d| d.to_vec()).unwrap_or_default()
    }
}

#[test]
#[ignore]
fn desktop_trail_bench() {
    let env = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_owned());
    let rate: f64 = env("TRAIL_RATE", "200").parse().unwrap_or(200.0);
    let strokes: usize = env("TRAIL_STROKES", "3").parse().unwrap_or(3);
    let stroke_ms: f64 = env("TRAIL_STROKE_MS", "2000").parse().unwrap_or(2000.0);
    let brush_name = env("TRAIL_BRUSH", "Verbena");
    let diameter: f32 = env("TRAIL_SIZE", "36").parse().unwrap_or(36.0);
    let motion: f32 = env("TRAIL_MOTION", "0.251497").parse().unwrap_or(0.251497);
    let label = env("TRAIL_LABEL", "");
    let gpu = match Gpu::headless() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("skipped: {e}");
            return;
        }
    };
    let info = gpu.adapter.get_info();
    println!("GPU: {} ({:?})", info.name, info.backend);
    let (device, queue) = (gpu.device.clone(), wgpu::Queue::clone(&gpu.queue));
    let s = CanvasSession::new(CANVAS.0, CANVAS.1);
    // what the desktop gives the layers' textures on a GPU sharing the computer's memory (the
    // tester's log: 1970 MB)
    let budget: u64 = env("TRAIL_BUDGET_MB", "1970").parse().unwrap_or(1970);
    s.set_display_scale(1.0);
    s.use_gpu(gpu);
    if let Some(c) = s.shared.lock().canvas.as_mut() {
        c.set_resident_budget(budget << 20);
    }
    s.show_in(WINDOW.0, WINDOW.1);
    {
        let mut st = s.shared.lock();
        let zoom = 0.35f32;
        let offset = Vec2::new(
            (WINDOW.0 as f32 - CANVAS.0 as f32 * zoom) / 2.0,
            (WINDOW.1 as f32 - CANVAS.1 as f32 * zoom) / 2.0,
        );
        st.view = Some(View::from_affine(Affine::scale(zoom).then(Affine::translate(offset))));
        st.needs_frame = true;
    }
    s.set_input_settings(0.0, motion, 0.0, 0.0, true, Vec::new());
    s.set_color(0.1, 0.1, 0.12);
    if std::env::var_os("TRAIL_LIST").is_some() {
        let st = s.shared.lock();
        for set in &st.library {
            for b in &set.brushes {
                println!(
                    "{}	{}	dual {}	streamline {:.3}	stabilization {:.3}	motion {:.3}	spacing {:.4}",
                    set.name,
                    b.name,
                    b.secondary.is_some(),
                    b.streamline,
                    b.setting("stabilization"),
                    b.setting("motion_filtering"),
                    b.spacing
                );
            }
        }
        return;
    }
    let found = {
        let st = s.shared.lock();
        st.library.iter().enumerate().find_map(|(i, set)| {
            let j = set.brushes.iter().position(|b| b.name == brush_name)?;
            Some((i as u32, j as u32))
        })
    };
    let Some((set, index)) = found else {
        eprintln!("no brush {brush_name}");
        return;
    };
    assert!(s.select_brush(set, index));
    crate::big_pictures::wait_for_big_pictures(Duration::from_secs(60));
    let brush = s.shared.lock().brush(ToolKind::Paint).clone();
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if brush.diameter(mid) < diameter { lo = mid } else { hi = mid }
    }
    s.set_brush_size(hi);
    if std::env::var_os("TRAIL_NO_TIPS").is_some()
        && let Some(c) = s.shared.lock().canvas.as_mut()
    {
        c.set_tips_ahead(false);
    }
    println!(
        "brush {brush_name}: slider {hi:.4} = {:.1} canvas px, spacing {:.4}, motion filtering {motion}",
        brush.diameter(hi),
        brush.spacing
    );

    let format = wgpu::TextureFormat::Bgra8Unorm;
    let pictures: Vec<(wgpu::Texture, wgpu::TextureView)> = (0..3)
        .map(|_| {
            let t = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("window"),
                size: wgpu::Extent3d { width: WINDOW.0, height: WINDOW.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let v = t.create_view(&Default::default());
            (t, v)
        })
        .collect();
    let slots: Vec<Slot> = (0..8)
        .map(|_| Slot {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("read back"),
                size: u64::from(ROW) * u64::from(WINDOW.1),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            mapped: Arc::new(AtomicBool::new(false)),
            frame: None,
        })
        .collect();
    let started = Instant::now();
    let mut w = Window {
        s: &s,
        device: device.clone(),
        queue,
        pictures,
        slots,
        submissions: Vec::new(),
        done_at: Arc::default(),
        frames: Vec::new(),
        shown: Vec::new(),
        t0: Instant::now(),
        started,
        load: None,
        present: env("TRAIL_PRESENT", "fifo2"),
    };
    println!("present: {}", w.present);
    let copies: usize = env("TRAIL_GPU_LOAD", "0").parse().unwrap_or(0);
    if copies > 0 {
        let make = || {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("load"),
                size: wgpu::Extent3d { width: 4096, height: 4096, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let (a, b) = (make(), make());
        // how long the copies take the GPU alone
        let timed = Instant::now();
        for _ in 0..5 {
            let mut enc = device.create_command_encoder(&Default::default());
            for k in 0..copies {
                let (from, to) = if k % 2 == 0 { (&a, &b) } else { (&b, &a) };
                enc.copy_texture_to_texture(
                    from.as_image_copy(),
                    to.as_image_copy(),
                    wgpu::Extent3d { width: 4096, height: 4096, depth_or_array_layers: 1 },
                );
            }
            w.queue.submit([enc.finish()]);
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
        }
        println!(
            "GPU load: {copies} copies a frame, {:.1} ms of the GPU's time",
            timed.elapsed().as_secs_f64() * 200.0
        );
        w.load = Some((a, b, copies));
    }

    let mut all: Vec<[Vec<f64>; 6]> = Vec::new();
    let mut caught_all = Vec::new();
    println!(
        "label\tstroke\tframes\tframe ms p50\tp90\tmax\tcanvas ms p50\tp90\tmax\tgpu ms p50\tp90\tmax\t\
         trail ms p50\tp90\tmax\ttrail px p50\tp90\tmax\tengine lag ms p50\tcatch-up ms\tstamps"
    );
    let id = 1u64;
    // (a first stroke left out: the GPU's pipelines and the stroke's textures made as it goes)
    let warm = usize::from(env("TRAIL_WARMUP", "1") == "1");
    for stroke in 0..strokes + warm {
        let samples = (stroke_ms / 1000.0 * rate) as usize;
        let path: Vec<(f32, f32)> = (0..=samples)
            .map(|k| {
                let (x, y, _) = pen(k as f64 * 1000.0 / rate);
                (x, y)
            })
            .collect();
        let sample = |k: usize, at: f64| {
            let (x, y, p) = pen(k as f64 * 1000.0 / rate);
            PenSample { x, y, pressure: p, tilt: 0.0, orientation: 0.0, time_ms: at, roll: 0.0 }
        };
        // idle frames until the canvas wants none, the last one's picture the blank one
        w.reset();
        let mut idle = 0;
        loop {
            w.frame(0);
            idle += 1;
            let _ = w.shown_at(idle - 1);
            // (read back as the ring goes round: the last kept for the blank picture)
            if idle > 20 && !w.frames.last().is_some_and(|f| f.pending) {
                break;
            }
        }
        let blank = w.picture();
        w.reset();

        // the stroke
        let clock = |w: &Window| w.started.elapsed().as_secs_f64() * 1000.0;
        let _ = s.touch_down(id, PointerKind::Stylus, vec![sample(0, clock(&w))]);
        let mut next_k = 1usize;
        let mut waiting: Vec<PenSample> = Vec::new();
        let mut lifted_at: Option<f64> = None;
        let mut after_lift = 0usize;
        loop {
            // the window's events: each sample due by now taken in (stamped now)
            let take_in =
                |w: &Window, waiting: &mut Vec<PenSample>, next_k: &mut usize, lifted_at: &mut Option<f64>| {
                    if lifted_at.is_some() {
                        return;
                    }
                    let due = ((w.ms() / 1000.0 * rate) as usize).min(samples);
                    while *next_k <= due {
                        if *next_k == samples {
                            // the lift: the moves waiting go first
                            if !waiting.is_empty() {
                                let _ = s.touch_move(id, std::mem::take(waiting));
                            }
                            let _ = s.touch_up(id, vec![sample(samples, clock(w))]);
                            *lifted_at = Some(w.ms());
                        } else {
                            waiting.push(sample(*next_k, clock(w)));
                        }
                        *next_k += 1;
                    }
                };
            take_in(&w, &mut waiting, &mut next_k, &mut lifted_at);
            if !waiting.is_empty() {
                let _ = s.touch_move(id, std::mem::take(&mut waiting));
            }
            let _ = s.touch_tick(clock(&w));
            w.frame(next_k - 1);
            take_in(&w, &mut waiting, &mut next_k, &mut lifted_at);
            w.read_ready(Some(&blank), &path, false);
            if lifted_at.is_some() {
                after_lift += 1;
                if (!w.frames.last().is_some_and(|f| f.pending) && after_lift > 3) || after_lift > 900 {
                    break;
                }
            }
            // the next frame no sooner than 0.9 of a refresh after this one began, input taken in
            // meanwhile as it comes
            let next = w.frames.last().map_or(0.0, |f| f.begun) + REFRESH_MS * 0.9;
            while w.ms() < next {
                take_in(&w, &mut waiting, &mut next_k, &mut lifted_at);
                let _ = w.device.poll(wgpu::PollType::Poll);
                std::thread::sleep(Duration::from_micros(300));
            }
        }
        w.read_all(Some(&blank), &path);
        let n_frames = w.frames.len();
        if n_frames > 0 {
            let _ = w.shown_at(n_frames - 1);
        }
        for n in 0..n_frames {
            w.frames[n].gpu_done = w.done(n).unwrap_or(f64::NAN);
            w.frames[n].shown = w.shown[n];
            let f = &w.frames[n];
            let placed = f.placed_at.and_then(|(x, y)| {
                let lo = f.fed.saturating_sub((rate * 0.6) as usize);
                (lo..=f.fed.min(samples)).min_by(|&a, &b| {
                    let da = (path[a].0 - x).powi(2) + (path[a].1 - y).powi(2);
                    let db = (path[b].0 - x).powi(2) + (path[b].1 - y).powi(2);
                    da.total_cmp(&db)
                })
            });
            w.frames[n].placed = placed;
        }
        let frames = &w.frames;
        let lift = lifted_at.unwrap_or(f64::INFINITY);
        let arc = |a: usize, b: usize| -> f64 {
            (a..b).map(|k| f64::from((path[k + 1].0 - path[k].0).hypot(path[k + 1].1 - path[k].1))).sum()
        };
        let [mut intervals, mut canvas_ms, mut gpu_ms, mut trail_ms, mut trail_px, mut engine_ms]: [Vec<f64>; 6] =
            Default::default();
        let mut tip_mb = Vec::new();
        let first_tip = frames.first().map(|f| f.tips.1).unwrap_or_default();
        let last_tip = frames
            .iter()
            .rev()
            .find(|f| f.shown <= lifted_at.unwrap_or(f64::INFINITY))
            .map(|f| f.tips.1)
            .unwrap_or_default();
        let mut prev_done = 0.0f64;
        let mut prev_shown: Option<f64> = None;
        for f in frames {
            let submitted = f.begun + f.acquire + f.canvas;
            let g = f.gpu_done - submitted.max(prev_done);
            prev_done = f.gpu_done;
            if f.begun < 150.0 || f.shown > lift {
                prev_shown = Some(f.shown);
                continue;
            }
            gpu_ms.push(g.max(0.0));
            canvas_ms.push(f.canvas);
            tip_mb.push(f.tips.0 as f64 / f64::from(1u32 << 20));
            if let Some(p) = prev_shown {
                intervals.push(f.shown - p);
            }
            prev_shown = Some(f.shown);
            let pen_k = ((f.shown / 1000.0 * rate) as usize).min(samples);
            if let Some(tip) = f.tip {
                trail_ms.push(f.shown - tip as f64 * 1000.0 / rate);
                trail_px.push(arc(tip.min(pen_k), pen_k));
            }
            if let Some(p) = f.placed {
                engine_ms.push((f.fed as f64 - p as f64) * 1000.0 / rate);
            }
        }
        // caught up: the first frame shown after the lift whose ink reaches the end with no work left
        let caught = frames
            .iter()
            .find(|f| f.shown >= lift && f.tip.is_some_and(|t| t + 2 >= samples) && !f.pending)
            .map_or(f64::NAN, |f| f.shown - lift);
        let stamps = frames.iter().filter_map(|f| f.laid).max().unwrap_or(0);
        let q = |v: &[f64]| format!("{:.1}\t{:.1}\t{:.1}", quantile(v, 0.5), quantile(v, 0.9), quantile(v, 1.0));
        println!(
            "{label}\t{stroke}\t{n_frames}\t{}\t{}\t{}\t{}\t{}\t{:.0}\t{caught:.0}\t{stamps}\ttip MB p50 {:.1} p10 {:.1}, tip stamps laid {} of {}",
            q(&intervals),
            q(&canvas_ms),
            q(&gpu_ms),
            q(&trail_ms),
            q(&trail_px),
            quantile(&engine_ms, 0.5),
            quantile(&tip_mb, 0.5),
            quantile(&tip_mb, 0.1),
            last_tip.1.saturating_sub(first_tip.1),
            last_tip.0.saturating_sub(first_tip.0)
        );
        if std::env::var_os("TRAIL_FRAMES").is_some() {
            for (n, f) in frames.iter().enumerate() {
                println!(
                    "  frame {n}: begun {:.1} acquire {:.1} canvas {:.1} gpu done {:.1} shown {:.1} fed {} tip {:?} placed {:?} laid {:?} tips {:?}{}",
                    f.begun,
                    f.acquire,
                    f.canvas,
                    f.gpu_done,
                    f.shown,
                    f.fed,
                    f.tip,
                    f.placed,
                    f.laid,
                    f.tips,
                    if f.pending { " pending" } else { "" }
                );
            }
        }
        if stroke >= warm {
            all.push([intervals, canvas_ms, gpu_ms, trail_ms, trail_px, engine_ms]);
            caught_all.push(caught);
        }
        let _ = s.undo();
    }
    let join = |k: usize| -> Vec<f64> { all.iter().flat_map(|r| r[k].clone()).collect() };
    let q = |v: &[f64]| format!("{:.1}/{:.1}/{:.1}", quantile(v, 0.5), quantile(v, 0.9), quantile(v, 1.0));
    println!(
        "ALL {label}: frame ms {} | canvas ms {} | gpu ms {} | trail ms {} | trail px {} | engine lag ms p50 {:.0} | catch-up ms max {:.0}  (p50/p90/max)",
        q(&join(0)),
        q(&join(1)),
        q(&join(2)),
        q(&join(3)),
        q(&join(4)),
        quantile(&join(5), 0.5),
        quantile(&caught_all, 1.0)
    );
}

/// A session as the tester's desktop had it: a 3300 × 2550 canvas shown whole at 35% in a 1440 × 900
/// window, given what the desktop gives its canvases on a built-in GPU (1970 MB), the app's motion
/// filtering at a quarter, and the stock brush `name` 36 px across. None without a GPU, on OpenGL
/// (where the tips are held to its own most), or without the brush.
fn desktop_session(name: &str) -> Option<std::sync::Arc<CanvasSession>> {
    let gpu = Gpu::headless().ok().filter(|g| !g.is_gl())?;
    let s = CanvasSession::new(CANVAS.0, CANVAS.1);
    {
        let mut st = s.shared.lock();
        st.window_size = WINDOW;
        let zoom = 0.35f32;
        let offset = Vec2::new(
            (WINDOW.0 as f32 - CANVAS.0 as f32 * zoom) / 2.0,
            (WINDOW.1 as f32 - CANVAS.1 as f32 * zoom) / 2.0,
        );
        st.view = Some(View::from_affine(Affine::scale(zoom).then(Affine::translate(offset))));
        st.gpu = Some(gpu);
        st.ensure_canvas();
        let canvas = st.canvas.as_mut()?;
        canvas.set_resident_budget(1970 << 20);
        // (each render lays all of the stroke's stamps that came, however busy the computer is: what
        // runs ahead of them is what is measured)
        canvas.set_in_place_paced(false);
        canvas.set_dry_paced(false, None);
    }
    s.set_input_settings(0.0, 0.251497, 0.0, 0.0, true, Vec::new());
    s.set_color(0.1, 0.1, 0.12);
    let found = {
        let st = s.shared.lock();
        st.library.iter().enumerate().find_map(|(i, set)| {
            let j = set.brushes.iter().position(|b| b.name == name)?;
            Some((i as u32, j as u32))
        })
    }?;
    assert!(s.select_brush(found.0, found.1));
    crate::big_pictures::wait_for_big_pictures(Duration::from_secs(60));
    let brush = s.shared.lock().brush(ToolKind::Paint).clone();
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if brush.diameter(mid) < 36.0 { lo = mid } else { hi = mid }
    }
    s.set_brush_size(hi);
    Some(s)
}

/// The tester's case (a Windows desktop on its processor's built-in GPU): a fast scribble (the
/// bench's: a 200 Hz pen, 1700 px a second on the screen) with two 36 px dual brushes laid in place
/// (Verbena, wet, and Swallow) under the app's motion filtering at a quarter, on a 3300 × 2550 canvas
/// shown whole, a frame every 16.7 ms with the GPU waited for after each (it keeps up). Once the
/// tips' work has grown to what they take (a sixteenth more a frame from 16 MB: the first 1.5 s),
/// each frame lays the stroke's tip on to the pen: of the tips' stamps over the rest of the stroke,
/// 98% at least are laid (100% of each). Held to a quarter of what the canvases are given (492 MB
/// of work; the tips given 369 MB), Verbena's were 46% (the bench: the stroke shown 143 to 173 ms
/// behind the pen, against 35 to 62 ms with the whole tip). Printed: the tips' share laid, the work
/// they were given at the end.
#[test]
fn a_fast_stroke_s_tip_reaches_the_pen_on_a_desktop_s_built_in_gpu() {
    for name in ["Verbena", "Swallow"] {
        let Some(s) = desktop_session(name) else {
            eprintln!("skipped: no GPU, OpenGL, or no {name}");
            return;
        };
        let gpu = s.shared.lock().gpu.clone().expect("a GPU");
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("window"),
            size: wgpu::Extent3d { width: WINDOW.0, height: WINDOW.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let began = Instant::now();
        let frame = |s: &CanvasSession| {
            {
                let mut st = s.shared.lock();
                st.draw_frame(&view, wgpu::TextureFormat::Rgba8Unorm, WINDOW, Profile::Srgb, began);
            }
            let _ = gpu.wait();
        };
        let tips = |s: &CanvasSession| s.shared.lock().canvas.as_ref().map_or((0, (0, 0)), |c| c.tip_work());
        let rate = 200.0;
        let sample = |k: usize| {
            let t = k as f64 * 1000.0 / rate;
            let (x, y, pressure) = pen(t);
            PenSample { x, y, pressure, tilt: 0.0, orientation: 0.0, time_ms: t, roll: 0.0 }
        };
        frame(&s);
        let samples = 500;
        s.stroke_begin(PointerKind::Stylus, vec![sample(0)]);
        let (mut next_frame, mut frames) = (REFRESH_MS, 0);
        let mut from = None;
        for k in 1..samples {
            s.stroke_add(vec![sample(k)]);
            if (k as f64 * 1000.0 / rate) < next_frame {
                continue;
            }
            next_frame += REFRESH_MS;
            frame(&s);
            frames += 1;
            if frames == 90 {
                from = Some(tips(&s).1);
            }
        }
        let (work, to) = tips(&s);
        s.stroke_end(vec![sample(samples)]);
        for _ in 0..200 {
            frame(&s);
            let st = s.shared.lock();
            if !st.needs_frame && !st.canvas.as_ref().is_some_and(|c| c.lays_over_frames() || c.catching_up()) {
                break;
            }
        }
        assert_eq!(gpu.errors(), 0, "{name}: GPU errors");
        let from = from.expect("90 frames");
        let (given, laid) = (to.0 - from.0, to.1 - from.1);
        let share = laid as f64 / given.max(1) as f64;
        println!(
            "{name}: tips' stamps laid {laid} of {given} ({:.0}%), the tips given {} MB a frame at the end",
            share * 100.0,
            work >> 20
        );
        assert!(given > 0 && share >= 0.98, "{name}: the tips laid {laid} of {given} stamps ({:.0}%)", share * 100.0);
    }
}
