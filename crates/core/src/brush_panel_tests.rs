//! The brush library's panel and the brush studio on a slow GPU (#448, #438, #435): the library
//! opened over a tablet-sized canvas, its sample strokes drawn one at a time as its rows ask, a
//! brush chosen and the panel closed, then a stroke; and the studio's sliders dragged with strokes
//! on its drawing pad. What the app's own thread waits for, how soon the panel's glass goes once it
//! closes, and what the GPU holds.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use procraft_gpu::Gpu;

use crate::tests::{READY, run_loop, sample};
use crate::{CanvasSession, PenSample, PointerKind};

/// The core's warnings and errors said on stderr, the first hundred (for the probes, run alone).
fn said_on_stderr() {
    struct Stderr(std::sync::atomic::AtomicUsize);
    impl log::Log for Stderr {
        fn enabled(&self, metadata: &log::Metadata) -> bool {
            metadata.level() <= log::Level::Warn
        }
        fn log(&self, record: &log::Record) {
            if self.enabled(record.metadata()) && self.0.fetch_add(1, Ordering::Relaxed) < 100 {
                eprintln!("[{} {}] {}", record.level(), record.target(), record.args());
            }
        }
        fn flush(&self) {}
    }
    if log::set_logger(Box::leak(Box::new(Stderr(std::sync::atomic::AtomicUsize::new(0))))).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// The app's own thread as it goes on while the panel is open: every 16 ms it reads what the
/// interface reads of the canvas. The longest any of its calls took, and when.
struct AppThread {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<(Duration, f64)>>,
}

impl AppThread {
    fn start(s: &Arc<CanvasSession>, began: Instant) -> AppThread {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (s, stop) = (Arc::clone(s), Arc::clone(&stop));
            std::thread::spawn(move || {
                let (mut most, mut at) = (Duration::ZERO, 0.0);
                while !stop.load(Ordering::Relaxed) {
                    let t = Instant::now();
                    let _ = s.info();
                    let _ = s.view_moving();
                    if t.elapsed() > most {
                        (most, at) = (t.elapsed(), ms(t - began));
                    }
                    std::thread::sleep(Duration::from_millis(16));
                }
                (most, at)
            })
        };
        AppThread { stop, thread: Some(thread) }
    }

    fn stop(mut self) -> (Duration, f64) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().map(|t| t.join().unwrap()).unwrap_or_default()
    }
}

/// The glass of the bars (the top bar across, the side bar at the left) on a window `w` wide at
/// `pt` pixels a point, and with the brush library's panel at the right shown `shown` (0..1, its
/// scale and alpha as it opens).
fn glass(w: f32, pt: f32, shown: Option<f32>) -> Vec<f32> {
    let mut regions =
        vec![0.0, 0.0, w, 32.0 * pt, 0.0, 1.0, 8.0 * pt, 150.0 * pt, 52.0 * pt, 480.0 * pt, 14.0 * pt, 1.0];
    if let Some(k) = shown {
        let (x0, y0, x1, y1) = (w - 16.0 * pt - 420.0 * pt, 52.0 * pt, w - 16.0 * pt, 52.0 * pt + 640.0 * pt);
        let (px, py) = (x1, y0);
        let scale = 0.85 + 0.15 * k;
        regions.extend([
            px + (x0 - px) * scale,
            py + (y0 - py) * scale,
            px + (x1 - px) * scale,
            py + (y1 - py) * scale,
        ]);
        regions.extend([12.0 * pt * scale, k]);
    }
    regions
}

/// #448 probe: the brush library opened on a canvas the size of an old tablet's screen (2048 ×
/// 1536 at 2 pixels a point), on a slow GPU (the system's software one, held to an old GPU's
/// limits; `PANEL_GPU=hw` for the PC's own), the render loop drawing frames as the app's does; its
/// rows' sample strokes drawn one at a time, a brush tapped now and then, then the panel closed
/// and a stroke drawn with the brush chosen. Printed: each stroke's time, each call of the app's
/// thread, how long the panel's glass stayed after it closed, and the GPU's memory.
#[test]
#[ignore]
fn brush_panel_probe() {
    let env = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_owned());
    let gpu = if env("PANEL_GPU", "software") == "hw" { Gpu::headless_old() } else { Gpu::headless_software_old() };
    let Ok(gpu) = gpu else { return eprintln!("skipped: no such GPU") };
    said_on_stderr();
    // the canvases' pipelines made first, as the app makes them as it starts
    gpu.prepare_canvases();
    let rows: usize = env("PANEL_ROWS", "12").parse().unwrap_or(12);
    let (w, h, pt) = (2048u32, 1536u32, 2.0f32);
    let dir = std::env::temp_dir().join(format!("procraft-panel-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let s = CanvasSession::new(w, h);
    s.open_brushes(dir.to_string_lossy().into_owned());
    s.use_gpu(gpu.clone());
    s.show_in(w, h);
    s.set_display_scale(pt);
    s.set_refresh_rate(60.0);
    s.set_glass(glass(w as f32, pt, None), Vec::new());
    // something painted
    for k in 0..3 {
        let y = 300.0 + 300.0 * k as f32;
        s.stroke_begin(PointerKind::Stylus, vec![sample(200.0, y, 0.0)]);
        for i in 1..40 {
            s.stroke_add(vec![sample(200.0 + i as f32 * 40.0, y + (i as f32 * 0.3).sin() * 80.0, f64::from(i) * 8.0)]);
        }
        s.stroke_end(vec![]);
    }
    let began = Instant::now();
    let running = run_loop(&s, READY);
    crate::tests::settled(&s);
    let info = gpu.adapter.get_info();
    println!("{} ({:?})", info.name, info.backend);
    let main_bytes = |s: &CanvasSession| {
        let st = s.shared.lock();
        st.canvas.as_ref().map_or(0, |c| c.texture_bytes() + c.work_buffer_bytes())
    };
    println!("the canvas holds {} MB", main_bytes(&s) >> 20);
    let app = AppThread::start(&s, began);
    // the panel opens over 0.3 s, a glass told each frame (the app's thread, timed)
    let mut calls: Vec<(String, Duration)> = Vec::new();
    let mut timed = |name: &str, f: &mut dyn FnMut()| {
        let t = Instant::now();
        f();
        calls.push((name.to_owned(), t.elapsed()));
    };
    for k in 0..=18 {
        timed("set_glass (opening)", &mut || s.set_glass(glass(w as f32, pt, Some(k as f32 / 18.0)), Vec::new()));
        std::thread::sleep(Duration::from_millis(16));
    }
    // the set the current brush is in, and the one after: their rows' strokes, one at a time
    let library = s.brush_library();
    let current = s.current_brush();
    let places: Vec<(u32, u32, String)> = library
        .iter()
        .skip(current.set as usize)
        .flat_map(|set| set.brushes.iter().map(|b| (b.set, b.index, b.name.clone())))
        .take(rows)
        .collect();
    let drawn: Arc<std::sync::Mutex<Vec<(String, f64, bool)>>> = Arc::default();
    let worker = {
        let (s, drawn, places) = (Arc::clone(&s), Arc::clone(&drawn), places.clone());
        std::thread::spawn(move || {
            for (set, index, name) in places {
                let t = Instant::now();
                let ok = s.brush_preview(set, index, 530, 162).is_some();
                drawn.lock().unwrap().push((name, ms(t.elapsed()), ok));
            }
        })
    };
    // a brush tapped every second while they come (choosing it), the last the one painted with
    let mut preview_bytes = 0u64;
    let taps: Vec<&(u32, u32, String)> = places.iter().step_by(3).collect();
    for (set, index, _) in &taps {
        std::thread::sleep(Duration::from_millis(1000));
        timed("select_brush", &mut || _ = s.select_brush(*set, *index));
        timed("current_brush", &mut || _ = s.current_brush());
        preview_bytes = preview_bytes.max(s.preview_canvas_bytes().map_or(0, |b| b.iter().sum()));
    }
    let chosen = s.current_brush();
    // the panel closes over 0.3 s, then the library lets go of what drew its strokes
    let close_from = s.activity().frames;
    let closing = Instant::now();
    for k in (0..=18).rev() {
        let shown = (k > 0).then_some(k as f32 / 18.0);
        timed("set_glass (closing)", &mut || s.set_glass(glass(w as f32, pt, shown), Vec::new()));
        std::thread::sleep(Duration::from_millis(16));
    }
    let closed = Instant::now();
    {
        let s = Arc::clone(&s);
        std::thread::spawn(move || {
            s.library_closed(crate::LibraryScroll {
                shown_set: 0,
                sets_first: 0,
                sets_offset: 0.0,
                brushes_first: 0,
                brushes_offset: 0.0,
            });
            s.let_go_of_previews();
        });
    }
    // how soon a frame shows the canvas without the panel's glass
    let bars = glass(w as f32, pt, None);
    let glass_gone = loop {
        let gone = !s.shared.glass_waiting() && {
            let st = s.shared.lock();
            st.backdrops.iter().flatten().copied().collect::<Vec<f32>>() == bars
        };
        if gone && s.activity().frames > close_from {
            break closed.elapsed();
        }
        if closed.elapsed() > Duration::from_secs(60) {
            break Duration::MAX;
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    // a stroke with the brush chosen, at 240 samples a second, each call timed
    let stroke = Instant::now();
    let mut stroke_most = Duration::ZERO;
    let at = |k: usize| PenSample { pressure: 0.6, ..sample(300.0 + k as f32 * 6.0, 900.0, k as f64 * 4.17) };
    let t = Instant::now();
    s.stroke_begin(PointerKind::Stylus, vec![at(0)]);
    stroke_most = stroke_most.max(t.elapsed());
    for k in 1..240 {
        let t = Instant::now();
        s.stroke_add(vec![at(k)]);
        stroke_most = stroke_most.max(t.elapsed());
        let due = stroke + Duration::from_secs_f64(k as f64 / 240.0);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
    }
    let t = Instant::now();
    s.stroke_end(vec![]);
    stroke_most = stroke_most.max(t.elapsed());
    worker.join().unwrap();
    crate::tests::settled(&s);
    let (app_most, app_at) = app.stop();
    drop(running);
    for (name, took, ok) in drawn.lock().unwrap().iter() {
        println!("  stroke {name}: {took:.0} ms{}", if *ok { "" } else { " (none)" });
    }
    let mut longest: Vec<&(String, Duration)> = calls.iter().collect();
    longest.sort_by_key(|(_, d)| std::cmp::Reverse(*d));
    for (name, d) in longest.iter().take(6) {
        println!("  app call {name}: {:.1} ms", ms(*d));
    }
    println!(
        "chosen {}; the app's reads waited {:.0} ms at most ({:.0} ms in); the panel's glass gone {:.0} ms after it \
         closed (its 0.3 s closing took {:.0} ms); the stroke's calls {:.1} ms at most; the canvas {} MB, the strokes' \
         canvas {} MB at most, {} MB after",
        chosen.name,
        ms(app_most),
        app_at,
        ms(glass_gone),
        ms(closed - closing),
        ms(stroke_most),
        main_bytes(&s) >> 20,
        preview_bytes >> 20,
        s.preview_canvas_bytes().map_or(0, |b| b.iter().sum::<u64>()) >> 20,
    );
    assert_eq!(gpu.errors(), 0);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The library's brush named `name`, by its set and place.
fn named(s: &CanvasSession, name: &str) -> Option<(u32, u32)> {
    s.brush_library().iter().flat_map(|set| set.brushes.iter()).find(|b| b.name == name).map(|b| (b.set, b.index))
}

/// A stroke across `pad` (`w` × `h`) a band down at `y` (0..1), at 240 samples a second for half
/// a second, each call timed: the longest.
fn pad_stroke(pad: &CanvasSession, w: f32, h: f32, y: f32) -> Duration {
    let at = |k: usize| PenSample {
        pressure: 0.3 + 0.6 * (k as f32 * 0.07).sin().abs(),
        ..sample(w * (0.1 + 0.8 * k as f32 / 120.0), h * (y + 0.04 * (k as f32 * 0.1).sin()), k as f64 * 4.17)
    };
    let began = Instant::now();
    let mut most = Duration::ZERO;
    let mut timed = |f: &mut dyn FnMut()| {
        let t = Instant::now();
        f();
        most = most.max(t.elapsed());
    };
    timed(&mut || pad.begin_own_stroke());
    timed(&mut || pad.stroke_begin(PointerKind::Stylus, vec![at(0)]));
    for k in 1..=120 {
        timed(&mut || pad.stroke_add(vec![at(k)]));
        let due = began + Duration::from_secs_f64(k as f64 / 240.0);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
    }
    timed(&mut || pad.stroke_end(vec![]));
    most
}

/// #438, #435 probe: the brush studio open on a brush (`STUDIO_BRUSH`, Shorewalker: wet paint with
/// a second) over a tablet-sized canvas, its drawing pad (1000 × 1100) painted with
/// `STUDIO_STROKES` (8) strokes, then a slider (`STUDIO_KEY`, spacing) dragged for two seconds as
/// the app drags it: each step set, the pad drawn again with it, the studio's sample stroke drawn
/// once the slider rests 60 ms; a stroke drawn on the pad meanwhile. On a slow GPU (the system's
/// software one; `PANEL_GPU=hw` for the PC's own), each render loop drawing as the app's. Printed:
/// what the app's thread waited for, how many strokes the pad laid again, how long after the last
/// step it showed the brush as it is, and the GPU's memory.
#[test]
#[ignore]
fn brush_studio_probe() {
    let env = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_owned());
    let gpu = if env("PANEL_GPU", "software") == "hw" { Gpu::headless_old() } else { Gpu::headless_software_old() };
    let Ok(gpu) = gpu else { return eprintln!("skipped: no such GPU") };
    said_on_stderr();
    // the canvases' pipelines made first, as the app makes them as it starts
    gpu.prepare_canvases();
    let name = env("STUDIO_BRUSH", "Shorewalker");
    let key = env("STUDIO_KEY", "spacing");
    let strokes: usize = env("STUDIO_STROKES", "8").parse().unwrap_or(8);
    let (w, h, pt) = (2048u32, 1536u32, 2.0f32);
    let (pw, ph) = (1000u32, 1100u32);
    let dir = std::env::temp_dir().join(format!("procraft-studio-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let s = CanvasSession::new(w, h);
    s.open_brushes(dir.to_string_lossy().into_owned());
    s.use_gpu(gpu.clone());
    s.show_in(w, h);
    s.set_display_scale(pt);
    s.set_refresh_rate(60.0);
    let Some((set, index)) = named(&s, &name) else { return eprintln!("no brush {name}") };
    assert!(s.select_brush(set, index));
    s.studio_begin();
    let pad = CanvasSession::new(pw, ph);
    pad.use_gpu(gpu.clone());
    pad.show_in(pw, ph);
    pad.set_display_scale(pt);
    pad.set_refresh_rate(60.0);
    pad.keep_strokes();
    Arc::clone(&pad).sync_pad(Arc::clone(&s), 1.0, 1.0, 1.0);
    while pad.pad_syncing() {
        std::thread::sleep(Duration::from_millis(5));
    }
    let main_loop = run_loop(&s, READY);
    let pad_loop = run_loop(&pad, READY);
    pad.draw_sample_scribble();
    crate::tests::settled(&pad);
    let info = gpu.adapter.get_info();
    println!("{} ({:?}), {name}, {key}, {strokes} strokes on the pad", info.name, info.backend);
    let mut drawing_most = Duration::ZERO;
    let painted = Instant::now();
    for k in 0..strokes {
        drawing_most = drawing_most.max(pad_stroke(&pad, pw as f32, ph as f32, 0.1 + 0.8 * k as f32 / strokes as f32));
    }
    crate::tests::settled(&pad);
    println!(
        "{strokes} strokes drawn in {:.0} ms, their calls {:.1} ms at most",
        ms(painted.elapsed()),
        ms(drawing_most)
    );
    let bytes = |s: &CanvasSession| {
        let st = s.shared.lock();
        st.canvas.as_ref().map_or(0, |c| c.texture_bytes() + c.work_buffer_bytes()) >> 20
    };
    let laid = |pad: &CanvasSession| pad.shared.lock().strokes;
    let laid_before = laid(&pad);
    let began = Instant::now();
    let app = AppThread::start(&pad, began);
    // the studio's sample stroke, drawn 60 ms after the last change, as the app's job does
    let asked = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let previews = {
        let (s, asked, stop) = (Arc::clone(&s), Arc::clone(&asked), Arc::clone(&stop));
        std::thread::spawn(move || {
            let (mut seen, mut drawn, mut longest) = (0, 0, Duration::ZERO);
            while !stop.load(Ordering::Relaxed) {
                let now = asked.load(Ordering::SeqCst);
                if now == seen {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                seen = now;
                std::thread::sleep(Duration::from_millis(60));
                if asked.load(Ordering::SeqCst) != seen {
                    continue;
                }
                let t = Instant::now();
                drawn += usize::from(s.studio_preview(1060, 324).is_some());
                longest = longest.max(t.elapsed());
            }
            (drawn, longest)
        })
    };
    let start = s.studio_settings(vec![key.clone()])[0];
    let mut steps = Vec::new();
    let mut step = |v: f32| {
        let t = Instant::now();
        s.set_studio_setting(key.clone(), v);
        Arc::clone(&pad).sync_pad(Arc::clone(&s), 1.0, 1.0, 1.0);
        asked.fetch_add(1, Ordering::SeqCst);
        steps.push(t.elapsed());
    };
    let dragged = Instant::now();
    for k in 0..120 {
        step((start + 0.4 * (k as f32 / 30.0).sin()).clamp(0.0, 1.0));
        std::thread::sleep(Duration::from_millis(16));
    }
    // a stroke drawn on the pad between drags (the user trying the brush), then another drag
    let tried = pad_stroke(&pad, pw as f32, ph as f32, 0.5);
    for k in 0..60 {
        step((start + 0.3 * (k as f32 / 20.0).cos()).clamp(0.0, 1.0));
        std::thread::sleep(Duration::from_millis(16));
    }
    let last_step = Instant::now();
    let frames_then = pad.activity().frames;
    while pad.pad_syncing() && last_step.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(2));
    }
    let synced = last_step.elapsed();
    crate::tests::settled(&pad);
    let shown = last_step.elapsed();
    stop.store(true, Ordering::Relaxed);
    let (drawn, preview_longest) = previews.join().unwrap();
    let (app_most, app_at) = app.stop();
    let laid_again = laid(&pad) - laid_before;
    steps.sort();
    let pad_frames = pad.activity().frames - frames_then;
    let pad_history = pad.shared.lock().canvas.as_ref().map_or(0, |c| c.history_bytes()) >> 20;
    if let Some(c) = pad.shared.lock().canvas.as_ref() {
        println!(
            "the pad's canvas: textures {} MB, work buffers {} MB, {} undo steps",
            c.texture_bytes() >> 20,
            c.work_buffer_bytes() >> 20,
            c.undo_steps()
        );
    }
    drop(pad_loop);
    drop(main_loop);
    println!(
        "{} steps over {:.0} ms: each call {:.1} ms at most (median {:.1}); a stroke on the pad meanwhile {:.1} ms at most; \
         the pad laid {laid_again} strokes again ({:.1} a step); done {:.0} ms after the last step, settled {:.0} ms after \
         ({pad_frames} frames); the app's reads of the pad waited {:.0} ms at most ({:.0} ms in); the studio's stroke drawn \
         {drawn} times, {:.0} ms at most; the canvas {} MB, the pad {} MB ({pad_history} MB of it its undo history), \
         the strokes' canvas {} MB",
        steps.len(),
        ms(dragged.elapsed()),
        ms(*steps.last().unwrap()),
        ms(steps[steps.len() / 2]),
        ms(tried),
        laid_again as f64 / steps.len() as f64,
        ms(synced),
        ms(shown),
        ms(app_most),
        app_at,
        ms(preview_longest),
        bytes(&s),
        bytes(&pad),
        s.preview_canvas_bytes().map_or(0, |b| b.iter().sum::<u64>()) >> 20,
    );
    s.studio_end(true);
    assert_eq!(gpu.errors(), 0);
    drop(pad);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The longest the app's own thread may wait on the canvas while the brush library's panel is open,
/// its strokes drawn, a brush chosen and the panel closed (see
/// `the_brush_panel_s_glass_goes_as_it_closes_and_the_app_never_waits_long`): a frame's hold is a
/// millisecond or so, run alone, and a tenth of a second beside the other tests on the same GPU.
const APP_WAIT_MOST: Duration = Duration::from_millis(250);

/// How soon after the brush library's panel closes a frame takes the canvas without its glass.
const GLASS_GONE_MOST: Duration = Duration::from_millis(250);

/// #448: the brush library's panel opened over a canvas, its rows' sample strokes drawn one at a
/// time as the app draws them, a brush chosen now and then, then the panel closed, the render loop
/// drawing frames as the app's does: the app's own thread never waits more than [`APP_WAIT_MOST`]
/// (its reads each frame, the brushes chosen, the glass told as the panel opens and closes); the
/// panel's glass is gone from the canvas within [`GLASS_GONE_MOST`] of its closing, strokes still
/// being drawn; and the canvas the strokes were drawn on is let go once the library has closed and
/// the last is drawn (within the time it is kept, two seconds, and a second more). Printed: the
/// times.
#[test]
fn the_brush_panel_s_glass_goes_as_it_closes_and_the_app_never_waits_long() {
    let Ok(gpu) = Gpu::headless() else { return eprintln!("skipped: no GPU") };
    let (w, h, pt) = (1600u32, 1200u32, 2.0f32);
    let dir = std::env::temp_dir().join(format!("procraft-panel-glass-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let s = CanvasSession::new(w, h);
    s.open_brushes(dir.to_string_lossy().into_owned());
    s.use_gpu(gpu.clone());
    s.show_in(w, h);
    s.set_display_scale(pt);
    s.set_refresh_rate(60.0);
    s.set_glass(glass(w as f32, pt, None), Vec::new());
    let running = run_loop(&s, READY);
    crate::tests::settled(&s);
    let began = Instant::now();
    let app = AppThread::start(&s, began);
    let mut most = Duration::ZERO;
    let mut timed = |f: &mut dyn FnMut()| {
        let t = Instant::now();
        f();
        most = most.max(t.elapsed());
    };
    for k in 0..=12 {
        timed(&mut || s.set_glass(glass(w as f32, pt, Some(k as f32 / 12.0)), Vec::new()));
        std::thread::sleep(Duration::from_millis(16));
    }
    // the rows of the set the brush in use is in, one at a time, as they are asked for
    let current = s.current_brush();
    let places: Vec<(u32, u32)> = s
        .brush_library()
        .iter()
        .skip(current.set as usize)
        .flat_map(|set| set.brushes.iter().map(|b| (b.set, b.index)))
        .take(8)
        .collect();
    let worker = {
        let (s, places) = (Arc::clone(&s), places.clone());
        std::thread::spawn(move || places.iter().all(|&(set, index)| s.brush_preview(set, index, 530, 162).is_some()))
    };
    for &(set, index) in places.iter().step_by(3) {
        std::thread::sleep(Duration::from_millis(150));
        timed(&mut || assert!(s.select_brush(set, index)));
    }
    // the panel closes (the glass told each frame as it goes), and the library lets go of its strokes
    for k in (1..=12).rev() {
        timed(&mut || s.set_glass(glass(w as f32, pt, Some(k as f32 / 12.0)), Vec::new()));
        std::thread::sleep(Duration::from_millis(16));
    }
    let shown = s.activity().frames;
    let closed = Instant::now();
    timed(&mut || s.set_glass(glass(w as f32, pt, None), Vec::new()));
    {
        let s = Arc::clone(&s);
        std::thread::spawn(move || s.let_go_of_previews());
    }
    let bars = glass(w as f32, pt, None);
    let gone = loop {
        let taken = !s.shared.glass_waiting() && {
            let st = s.shared.lock();
            st.backdrops.iter().flatten().copied().eq(bars.iter().copied())
        };
        if taken && s.activity().frames > shown {
            break closed.elapsed();
        }
        assert!(closed.elapsed() < Duration::from_secs(10), "the panel's glass never went");
        std::thread::sleep(Duration::from_millis(1));
    };
    assert!(worker.join().unwrap(), "every stroke drawn");
    let last = Instant::now();
    while s.preview_canvas_bytes().is_some() && last.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let let_go = last.elapsed();
    let (app_most, _) = app.stop();
    drop(running);
    println!(
        "the app's calls took {:.1} ms at most, its reads {:.1} ms; the panel's glass gone {:.0} ms after it closed; \
         the strokes' canvas let go {:.0} ms after the last",
        ms(most),
        ms(app_most),
        ms(gone),
        ms(let_go)
    );
    assert!(most <= APP_WAIT_MOST && app_most <= APP_WAIT_MOST, "the app waited {most:?}, {app_most:?}");
    assert!(gone <= GLASS_GONE_MOST, "the panel's glass stayed {gone:?}");
    assert!(s.preview_canvas_bytes().is_none(), "the strokes' canvas kept {let_go:?} after the last");
    assert_eq!(gpu.errors(), 0);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The longest a read of the studio's drawing pad (as the app's thread makes each frame) or a
/// stroke drawn on it may wait while it is drawn again as a slider moves (tens of milliseconds,
/// beside the other tests on the same GPU).
const PAD_WAIT_MOST: Duration = Duration::from_millis(200);

/// How soon after a slider's last step the drawing pad has been drawn again with the brush as it is.
const PAD_DONE_MOST: Duration = Duration::from_secs(5);

/// #438, #435: a studio slider dragged with strokes of a wet dual brush on the drawing pad, each
/// step drawing the pad again as the app asks, the pad's render loop drawing as the app's, a
/// stroke drawn on the pad between drags: the pad is never held long (the app's reads of it and
/// the stroke's calls wait at most [`PAD_WAIT_MOST`]: each redraw waited a quarter of a second for
/// frames it held, then laid the redraw before it at once under the pad's lock, half a second on
/// this PC's GPU and seconds on a tablet's), it keeps one undo step however often it is drawn again
/// (a hundred of its strokes' steps held their pixels on the GPU), and it shows the brush as it is
/// within [`PAD_DONE_MOST`] of the last step. Printed: the times and what the pad holds.
#[test]
fn a_studio_slider_dragged_never_holds_the_pad_long_nor_keeps_its_strokes_steps() {
    let Ok(gpu) = Gpu::headless() else { return eprintln!("skipped: no GPU") };
    let s = CanvasSession::new(256, 256);
    s.use_gpu(gpu.clone());
    s.show_in(256, 256);
    let Some((set, index)) = named(&s, "Shorewalker") else { return eprintln!("skipped: the stock brushes changed") };
    assert!(s.select_brush(set, index));
    s.studio_begin();
    let (pw, ph) = (600u32, 660u32);
    let pad = CanvasSession::new(pw, ph);
    pad.use_gpu(gpu.clone());
    pad.show_in(pw, ph);
    pad.set_refresh_rate(60.0);
    pad.keep_strokes();
    Arc::clone(&pad).sync_pad(Arc::clone(&s), 1.0, 1.0, 1.0);
    while pad.pad_syncing() {
        std::thread::sleep(Duration::from_millis(5));
    }
    let running = run_loop(&pad, READY);
    pad.draw_sample_scribble();
    crate::tests::settled(&pad);
    for k in 0..4 {
        pad_stroke(&pad, pw as f32, ph as f32, 0.15 + 0.2 * k as f32);
    }
    crate::tests::settled(&pad);
    let app = AppThread::start(&pad, Instant::now());
    let start = s.studio_settings(vec!["spacing".to_owned()])[0];
    let step = |k: usize| {
        s.set_studio_setting("spacing".to_owned(), (start + 0.3 * (k as f32 / 10.0).sin()).clamp(0.0, 1.0));
        Arc::clone(&pad).sync_pad(Arc::clone(&s), 1.0, 1.0, 1.0);
        std::thread::sleep(Duration::from_millis(16));
    };
    (0..40).for_each(step);
    let tried = pad_stroke(&pad, pw as f32, ph as f32, 0.5);
    (40..80).for_each(step);
    let last_step = Instant::now();
    while pad.pad_syncing() && last_step.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(2));
    }
    crate::tests::settled(&pad);
    let done = last_step.elapsed();
    let (app_most, _) = app.stop();
    drop(running);
    let (steps, history, textures) = {
        let st = pad.shared.lock();
        let c = st.canvas.as_ref().unwrap();
        (c.undo_steps(), c.history_bytes(), c.texture_bytes())
    };
    println!(
        "the app's reads of the pad waited {:.0} ms at most, a stroke's calls {:.0} ms; drawn again {:.0} ms after the \
         last step; {steps} undo steps of {} KB, its textures {} MB",
        ms(app_most),
        ms(tried),
        ms(done),
        history >> 10,
        textures >> 20
    );
    assert!(app_most <= PAD_WAIT_MOST, "the app's reads waited {app_most:?}");
    assert!(tried <= PAD_WAIT_MOST, "a stroke on the pad waited {tried:?}");
    assert!(done <= PAD_DONE_MOST, "drawn again {done:?} after the last step");
    assert!(steps <= 1 && history <= u64::from(pw * ph * 4), "{steps} steps of {history} bytes");
    assert_eq!(gpu.errors(), 0);
    s.studio_end(false);
}
