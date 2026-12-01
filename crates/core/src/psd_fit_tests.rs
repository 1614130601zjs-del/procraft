//! An imported PSD of many layers shown fit to a tablet's screen (a report: "lags fit to the screen,
//! fine zoomed in", a MatePad's Mali-G52 with 4 GB): what each frame composites again and what it
//! takes, at the fit view and zoomed in, at rest and while a stroke is drawn.

// (the helpers too are the test's)
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::path::Path;
use std::time::{Duration, Instant};

use procraft_engine::document::BlendMode;
use procraft_engine::formats::{PsdKind, PsdLayer, PsdPixels, write_psd};
use procraft_engine::geom::IRect;
use procraft_gpu::{Gpu, wgpu};

use crate::{CanvasSession, PenSample, PointerKind, PsdOutcome, import_psd};

const W: u32 = 3475;
const H: u32 = 3072;
/// Painted layers (groups apart).
const LAYERS: usize = 41;
/// The tablet's screen, portrait, and its density.
const SCREEN: (u32, u32) = (1200, 2000);

/// Layer `i`'s pixels, straight: a soft band of its own colour across the canvas somewhere, and
/// clear elsewhere.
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
/// among them, one clipped).
fn write_file(path: &Path) {
    let names: Vec<String> = (0..LAYERS).map(|i| format!("Layer {}", i + 1)).collect();
    let group_names: Vec<String> = (0..4).map(|g| format!("Group {}", g + 1)).collect();
    let mut layers = Vec::new();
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
        let edge =
            |kind| PsdLayer { name, kind, opacity: 1.0, visible: true, blend: BlendMode::Normal, clipped: false };
        layers.push(edge(PsdKind::GroupStart { open: true }));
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
        layers.push(edge(PsdKind::GroupEnd));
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

/// What a run of frames did: each frame's time (its GPU work waited for), and the canvas pixels
/// composited again in all, and the frames that composited any.
#[derive(Default)]
struct Run {
    times: Vec<f64>,
    composited: u64,
    compositing: usize,
    remade: u64,
    /// Frames the caches were being remade in, and remakes begun.
    remaking: usize,
}

impl Run {
    fn said(&self) -> String {
        let mut sorted = self.times.clone();
        sorted.sort_by(f64::total_cmp);
        let pick = |q: f64| sorted.get(((sorted.len().max(1) - 1) as f64 * q).round() as usize).copied().unwrap_or(0.0);
        format!(
            "{} frames: median {:.1} ms, worst {:.1} ms; {} composited, {:.1} Mpx a frame on average; {} frames              remaking the caches, {} remakes begun",
            self.times.len(),
            pick(0.5),
            pick(1.0),
            self.compositing,
            self.composited as f64 / 1e6 / self.times.len().max(1) as f64,
            self.remaking,
            self.remade,
        )
    }
}

fn area(r: IRect) -> u64 {
    u64::from(r.width()) * u64::from(r.height())
}

/// Draws a frame as the screen would, into `run`.
fn frame(s: &CanvasSession, gpu: &Gpu, view: &wgpu::TextureView, run: &mut Run) -> bool {
    let (before, was_busy) = s.shared.lock().canvas.as_ref().map_or((0, false), |c| (c.composites(), c.busy()));
    let t = Instant::now();
    let again = s.draw(view, wgpu::TextureFormat::Rgba8Unorm, SCREEN, procraft_engine::profile::Profile::Srgb, t);
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    run.times.push(t.elapsed().as_secs_f64() * 1e3);
    let st = s.shared.lock();
    let c = st.canvas.as_ref().unwrap();
    if c.busy() {
        run.remaking += 1;
        if !was_busy {
            run.remade += 1;
        }
    }
    if c.composites() != before {
        run.compositing += 1;
        run.composited += area(c.last_composited());
    }
    again.is_some_and(|d| d < Duration::from_millis(100)) || st.needs_frame
}

fn settle(s: &CanvasSession, gpu: &Gpu, view: &wgpu::TextureView) {
    let mut run = Run::default();
    for _ in 0..20_000 {
        if !frame(s, gpu, view, &mut run) {
            return;
        }
    }
}

/// A 41-layer PSD at the fit view and zoomed in: at rest (frames asked for as the interface does,
/// its frosted panels told again) and while a stroke is drawn. Printed: each run's frame times and
/// what it composited. A bench: `cargo test -p procraft-core psd_fit -- --ignored --nocapture`.
#[test]
#[ignore]
fn a_big_imported_psd_fit_to_the_screen_composites_only_what_changes() {
    let Ok(gpu) = Gpu::headless() else { return eprintln!("skipped: no GPU") };
    let per = u64::from(W) * u64::from(H) * 4;
    // a 4 GB tablet's budgets, as the app sets them
    crate::layers::set_layer_budget(2 << 30);
    crate::layers::set_resident_budget(1 << 30);
    let root = std::env::temp_dir().join(format!("procraft-psd-fit-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("big.psd");
    write_file(&path);
    let dir = root.join("artwork");
    std::fs::create_dir_all(&dir).unwrap();
    let outcome = import_psd(path.to_string_lossy().into_owned(), dir.to_string_lossy().into_owned(), "Big".to_owned());
    assert_eq!(outcome, PsdOutcome::Imported);
    let s = CanvasSession::open(dir.to_string_lossy().into_owned()).unwrap();
    s.use_gpu(gpu.clone());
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
    // the top bar and the side bar, frosted
    let glass = vec![0.0, 0.0, SCREEN.0 as f32, 96.0, 0.0, 0.0, 0.0, 300.0, 90.0, 1000.0, 20.0, 0.0];
    s.set_glass(glass.clone(), Vec::new());
    settle(&s, &gpu, &view);
    {
        let st = s.shared.lock();
        let c = st.canvas.as_ref().unwrap();
        eprintln!(
            "opened: {} MB of textures, {} layers fit ({} MB each)",
            c.texture_bytes() >> 20,
            c.most_resident(),
            per >> 20
        );
    }
    let layers = s.layers();
    let drawn_on = layers.iter().filter(|l| l.parent.is_some()).nth(13).unwrap().id;
    assert!(s.select_layer(drawn_on));
    settle(&s, &gpu, &view);
    let fit = s.shared.lock().view;
    let views = [("fit", None), ("zoomed in 300%", Some(3.0f32))];
    for (brush, (name, zoom)) in
        ["(as it opened)", "Ibis", "Pangolin"].into_iter().flat_map(|b| views.iter().map(move |v| (b, *v)))
    {
        if brush != "(as it opened)" {
            let found = {
                let st = s.shared.lock();
                st.library.iter().enumerate().find_map(|(i, entry)| {
                    let j = entry.brushes.iter().position(|b| b.name == brush)?;
                    Some((i as u32, j as u32))
                })
            };
            let Some((set, index)) = found else {
                eprintln!("no brush {brush}");
                continue;
            };
            assert!(s.select_brush(set, index));
            crate::big_pictures::wait_for_big_pictures(Duration::from_secs(60));
        }
        {
            let mut st = s.shared.lock();
            st.view = match zoom {
                Some(zoom) => {
                    let centre = procraft_engine::geom::Vec2::new(W as f32 * 0.4, H as f32 * 0.3);
                    procraft_engine::view::View::centred(centre, zoom, 0.0, SCREEN)
                }
                None => fit,
            };
            st.needs_frame = true;
        }
        let name = format!("{brush}, {name}");
        settle(&s, &gpu, &view);
        // at rest: the interface tells its panels each frame and asks for frames
        let mut rest = Run::default();
        for _ in 0..30 {
            s.set_glass(glass.clone(), Vec::new());
            frame(&s, &gpu, &view, &mut rest);
        }
        // a stroke across the screen, 4 samples a frame at 240 a second
        let at = |k: usize| {
            let u = k as f32 / 240.0;
            PenSample {
                x: 200.0 + 800.0 * u,
                y: 600.0 + 300.0 * (u * 6.0).sin(),
                pressure: 0.6,
                tilt: 0.0,
                orientation: 0.0,
                time_ms: 10_000.0 + f64::from(k as u32) * 1000.0 / 240.0,
                roll: 0.0,
            }
        };
        let mut stroke = Run::default();
        s.touch_down(1, PointerKind::Stylus, vec![at(0)]);
        for f in 0..60 {
            s.touch_move(1, (f * 4 + 1..=f * 4 + 4).map(at).collect());
            frame(&s, &gpu, &view, &mut stroke);
        }
        s.touch_up(1, vec![at(241)]);
        let mut after = Run::default();
        for _ in 0..200 {
            if !frame(&s, &gpu, &view, &mut after) {
                break;
            }
        }
        eprintln!("PSD {name}: at rest {}", rest.said());
        eprintln!("PSD {name}: drawing {}", stroke.said());
        eprintln!("PSD {name}: after the lift {}", after.said());
        s.undo();
        settle(&s, &gpu, &view);
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&root);
}
