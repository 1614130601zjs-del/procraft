//! Drawing on an imported PSD of many layers, as a report's tablet had one (Discord): 3475 x 3072,
//! 41 layers in groups, some blended, with room on the GPU for 16 of them (the rest kept
//! compressed off it). A stroke drawn on a layer in a group, a frame at a time as the screen asks
//! for them, takes frames that redraw only where it went: the canvas's caches are made once, as it
//! opens, and none is made again while it is drawn. Before, a remake of nothing began at every
//! frame (the group counted as a layer to bring back), and every frame composited the whole canvas
//! again: about 7 frames a second on the report's Mali-G52. Each frame's time is printed. A bench,
//! run by hand in a release build:
//! `cargo test --release -p procraft-core --test psd_stroke_frames -- --ignored --nocapture`.

// (the helpers too are the test's)
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use procraft_core::{CanvasSession, PenSample, PointerKind, PsdOutcome, import_psd};
use procraft_engine::document::BlendMode;
use procraft_engine::formats::{PsdKind, PsdLayer, PsdPixels, write_psd};
use procraft_gpu::{Gpu, wgpu};

const W: u32 = 3475;
const H: u32 = 3072;
/// Painted layers (groups apart).
const LAYERS: usize = 41;
/// The layers the GPU has room for, as on the report's tablet.
const RESIDENT: u64 = 16;
const SCREEN: (u32, u32) = (2000, 1200);

/// The log's lines, kept to be read: the canvas tells when it remakes its caches.
struct Kept(Mutex<Vec<String>>);

impl log::Log for Kept {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info
    }

    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            self.0.lock().unwrap().push(r.args().to_string());
        }
    }

    fn flush(&self) {}
}

static KEPT: Kept = Kept(Mutex::new(Vec::new()));

/// The log's lines since last asked.
fn logged() -> Vec<String> {
    std::mem::take(&mut *KEPT.0.lock().unwrap())
}

/// Layer `i`'s pixels, straight: a soft band of its own colour across the canvas somewhere, and
/// clear elsewhere (as an illustration's layers mostly are).
fn layer_pixels(i: usize) -> Vec<u8> {
    let (w, h) = (W as usize, H as usize);
    let mut px = vec![0u8; w * h * 4];
    let y0 = (i * 71) % (h - 200);
    for y in y0..y0 + 160 {
        let a = (255 - (y - y0) * 255 / 160) as u8;
        for x in (i * 37) % 400..w - 300 {
            px[(y * w + x) * 4..][..4].copy_from_slice(&[(i * 6) as u8, 200 - (i * 3) as u8, (x % 256) as u8, a]);
        }
    }
    px
}

/// The PSD, top first: 5 plain layers, then 4 groups of 9 (each a multiplied and a screened layer
/// among them, one clipped), written a layer at a time.
fn write_file(path: &Path) {
    let names: Vec<String> = (0..LAYERS).map(|i| format!("Layer {}", i + 1)).collect();
    let group_names: Vec<String> = (0..4).map(|g| format!("Group {}", g + 1)).collect();
    let mut layers = Vec::new();
    // which painted layer each record is (none for a group's start or end)
    let mut painted = Vec::new();
    let layer = |i: usize, blend: BlendMode, clipped: bool| PsdLayer {
        name: &names[i],
        kind: PsdKind::Read { masked: false },
        opacity: 1.0,
        visible: true,
        blend,
        clipped,
    };
    for i in 0..5 {
        layers.push(layer(i, BlendMode::Normal, false));
        painted.push(Some(i));
    }
    for (g, name) in group_names.iter().enumerate() {
        layers.push(PsdLayer {
            name,
            kind: PsdKind::GroupStart { open: true },
            opacity: 1.0,
            visible: true,
            blend: BlendMode::Normal,
            clipped: false,
        });
        painted.push(None);
        for k in 0..9 {
            let i = 5 + g * 9 + k;
            let blend = match k {
                2 => BlendMode::Multiply,
                5 => BlendMode::Screen,
                _ => BlendMode::Normal,
            };
            layers.push(layer(i, blend, k == 3));
            painted.push(Some(i));
        }
        layers.push(PsdLayer {
            name,
            kind: PsdKind::GroupEnd,
            opacity: 1.0,
            visible: true,
            blend: BlendMode::Normal,
            clipped: false,
        });
        painted.push(None);
    }
    let composite = vec![255u8; W as usize * H as usize * 4];
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut read = |at: usize| -> std::io::Result<PsdPixels> {
        let i = painted.get(at).copied().flatten().ok_or_else(|| std::io::Error::other("no pixels"))?;
        Ok(PsdPixels { rgba: layer_pixels(i), mask: None })
    };
    write_psd(&mut out, W, H, 72.0, &[], &layers, &mut read, &composite, None).unwrap();
}

/// Draws a frame as the screen would; how long it took, the GPU's work done.
fn frame(s: &CanvasSession, gpu: &Gpu, view: &wgpu::TextureView) -> (Duration, Option<Duration>) {
    let t = Instant::now();
    let again = s.draw(view, wgpu::TextureFormat::Rgba8Unorm, SCREEN, procraft_engine::profile::Profile::Srgb, t);
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    (t.elapsed(), again)
}

/// Draws frames until the session wants no more.
fn settle(s: &CanvasSession, gpu: &Gpu, view: &wgpu::TextureView) {
    for _ in 0..20_000 {
        let (_, again) = frame(s, gpu, view);
        if again.is_none_or(|d| d > Duration::from_millis(100)) && !s.wants_frame() {
            return;
        }
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

#[test]
#[ignore]
fn a_stroke_on_a_big_imported_psd_redraws_only_where_it_goes() {
    if cfg!(debug_assertions) {
        eprintln!("(a debug build: its times say little)");
    }
    let _ = log::set_logger(&KEPT);
    log::set_max_level(log::LevelFilter::Info);
    let gpu = match Gpu::headless() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: {e}");
            return;
        }
    };
    procraft_core::keep_device(&gpu);
    let per = u64::from(W) * u64::from(H) * 4;
    procraft_core::set_layer_budget(8 << 30);
    // the canvas's own textures (seven layers' worth) and 16 layers
    procraft_core::set_resident_budget((7 + RESIDENT) * per);
    let root = std::env::temp_dir().join(format!("procraft-psd-stroke-frames-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("big.psd");
    let t = Instant::now();
    write_file(&path);
    eprintln!(
        "PSD written in {:.1} s ({:.0} MB)",
        t.elapsed().as_secs_f64(),
        std::fs::metadata(&path).unwrap().len() as f64 / 1e6
    );
    let dir = root.join("artwork");
    std::fs::create_dir_all(&dir).unwrap();
    let t = Instant::now();
    let outcome = import_psd(path.to_string_lossy().into_owned(), dir.to_string_lossy().into_owned(), "Big".to_owned());
    assert_eq!(outcome, PsdOutcome::Imported);
    eprintln!("imported in {:.1} s", t.elapsed().as_secs_f64());

    let t = Instant::now();
    let s = CanvasSession::open(dir.to_string_lossy().into_owned()).unwrap();
    s.use_gpu(gpu.clone());
    assert!(s.canvas_made());
    s.set_display_scale(2.0);
    let screen = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("screen"),
        size: wgpu::Extent3d { width: SCREEN.0, height: SCREEN.1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = screen.create_view(&wgpu::TextureViewDescriptor::default());
    s.show_in(SCREEN.0, SCREEN.1);
    settle(&s, &gpu, &view);
    let opened = logged();
    let made = opened.iter().find(|l| l.starts_with("canvas made")).cloned().unwrap_or_default();
    eprintln!("opened and shown in {:.0} ms ({made})", ms(t.elapsed()));
    let layers = s.layers();
    assert_eq!(layers.iter().filter(|l| l.parent.is_some()).count(), 36, "the groups' layers");
    assert!(made.contains("kept compressed") && !made.contains(" 0 kept compressed"), "parked: {made}");

    // a layer in the second group from the top, chosen and shown
    let drawn_on = layers.iter().filter(|l| l.parent.is_some()).nth(13).unwrap().id;
    assert!(s.select_layer(drawn_on));
    settle(&s, &gpu, &view);
    let chosen = logged();
    let remade_choosing = chosen.iter().filter(|l| l.starts_with("caches remade")).count();

    // a pen's stroke across the screen, a second long: 4 samples a frame at 240 a second
    let at = |k: usize| {
        let u = k as f32 / 240.0;
        PenSample {
            x: 300.0 + 1400.0 * u,
            y: 600.0 + 300.0 * (u * 6.0).sin(),
            pressure: 0.6,
            tilt: 0.0,
            orientation: 0.0,
            time_ms: 10_000.0 + f64::from(k as u32) * 1000.0 / 240.0,
            roll: 0.0,
        }
    };
    s.touch_down(1, PointerKind::Stylus, vec![at(0)]);
    let mut times = Vec::new();
    for f in 0..60 {
        s.touch_move(1, (f * 4 + 1..=f * 4 + 4).map(at).collect());
        times.push(ms(frame(&s, &gpu, &view).0));
    }
    s.touch_up(1, vec![at(241)]);
    let (lift, _) = frame(&s, &gpu, &view);
    settle(&s, &gpu, &view);
    let drawing = logged();
    let remade: Vec<&String> = drawing.iter().filter(|l| l.starts_with("caches remade")).collect();
    let mut sorted = times.clone();
    sorted.sort_by(f64::total_cmp);
    let pick = |q: f64| sorted[((sorted.len() - 1) as f64 * q).round() as usize];
    eprintln!(
        "a stroke's 60 frames: median {:.1} ms, 95th {:.1} ms, worst {:.1} ms; let go {:.1} ms; the caches remade {} times \
         meanwhile ({} as the layer was chosen){}",
        pick(0.5),
        pick(0.95),
        pick(1.0),
        ms(lift),
        remade.len(),
        remade_choosing,
        remade.first().map(|l| format!(": {l}")).unwrap_or_default()
    );
    assert!(remade.is_empty(), "caches remade while drawing: {remade:?}");
    drop(s);
    let _ = std::fs::remove_dir_all(&root);
}
