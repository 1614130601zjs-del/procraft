//! #481: lasso fill through Infinite Plugins, the plugin the app comes with, as the apps work it:
//! its Fills brushes by their own row and any brush while Lasso fill is on for every stroke, on a
//! painted layer and on a vector layer, with the pen and with a finger, shown as it grows and
//! filled as the pen lifts, the frames drawn on a thread of their own and held up as a slow GPU
//! holds them.

use std::sync::Arc;
use std::time::{Duration, Instant};

use procraft_engine::document::LayerId;
use procraft_engine::geom::Vec2;

use crate::lasso_fill::STEP;
use crate::plugins::Plugins;
use crate::tests::{READY, run_loop, sample, session};
use crate::{CanvasSession, PointerKind};

const INFINITE: &str = "io.github.artcraftandroid.infinite-plugins";
const VECTOR_KIND: &str = "io.github.artcraftandroid.vector-layers.vector";

/// A folder of its own for `name`'s store, emptied.
fn store(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("procraft-lasso-fill-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The plugins the app comes with, kept in `dir`, their settings read back as Android reads them:
/// Infinite Plugins on with Lasso fill, the vector layers plugin on, and Lasso fill's own switches
/// as `settings` has them (by key).
fn app(dir: &std::path::Path, settings: &[(&str, bool)]) -> Arc<Plugins> {
    let plugins = Plugins::with_bundled(dir.join("plugins").to_string_lossy().into_owned());
    let on = [
        (format!("{INFINITE}.on"), true),
        (format!("{INFINITE}.lasso_fill"), true),
        ("io.github.artcraftandroid.vector-layers.on".to_owned(), true),
    ];
    let own = settings.iter().map(|(key, on)| (format!("{INFINITE}.{key}"), *on));
    for (key, value) in on.into_iter().chain(own) {
        plugins.read_kept(key, value.to_string());
    }
    plugins
}

/// A session `side` pixels square going through `plugins`, its brushes opened (and Fills given),
/// painting green; none without a GPU.
fn painting(plugins: &Arc<Plugins>, dir: &std::path::Path, side: u32) -> Option<Arc<CanvasSession>> {
    let s = session(side, side)?;
    s.use_plugins(Arc::clone(plugins));
    s.open_brushes(dir.join("brushes").to_string_lossy().into_owned());
    s.use_plugins(Arc::clone(plugins));
    s.set_color(0.0, 1.0, 0.0);
    Some(s)
}

/// The place in the library of the set called `name`.
fn set_of(s: &CanvasSession, name: &str) -> u32 {
    s.brush_library().iter().position(|set| set.name == name).unwrap() as u32
}

/// A stroke through `points` (window pixels, the canvas's here) by `pointer`, a sample each, 8 ms
/// apart.
fn draw(s: &CanvasSession, pointer: PointerKind, points: &[Vec2]) {
    let at = |i: usize, p: &Vec2| sample(p.x, p.y, i as f64 * 8.0);
    s.stroke_begin(pointer, vec![at(0, &points[0])]);
    for (i, p) in points.iter().enumerate().skip(1) {
        s.stroke_add(vec![at(i, p)]);
    }
    s.stroke_end(vec![]);
}

/// A loop about (`x`, `y`), `r` across, `n` points a turn, `turns` times round, ending where it
/// began.
fn circle(x: f32, y: f32, r: f32, n: usize, turns: usize) -> Vec<Vec2> {
    (0..=n * turns)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            Vec2::new(x + r * a.cos(), y + r * a.sin())
        })
        .collect()
}

/// The loop shapes a fill is drawn in about (`x`, `y`), `r` across, each named, with a place
/// (from the middle) it surely fills, away from its path.
fn loops(x: f32, y: f32, r: f32) -> Vec<(&'static str, Vec<Vec2>, (f32, f32))> {
    let tau = std::f32::consts::TAU;
    let spiral = (0..=270)
        .map(|i| {
            let t = i as f32 / 270.0;
            let (a, radius) = (t * 3.0 * tau, r * (1.0 - 0.8 * t));
            Vec2::new(x + radius * a.cos(), y + radius * a.sin())
        })
        .collect();
    let eight = (0..=120)
        .map(|i| i as f32 / 120.0 * tau)
        .map(|a| Vec2::new(x + r * a.sin(), y + r * 0.6 * (2.0 * a).sin()))
        .collect();
    // a five-pointed star drawn as one line, crossing itself, a point every quarter side
    let corner = |k: usize| {
        let a = (k * 2) as f32 / 5.0 * tau - tau / 4.0;
        Vec2::new(x + r * a.cos(), y + r * a.sin())
    };
    let star = (0..=20).map(|i| corner(i / 4) + (corner(i / 4 + 1) - corner(i / 4)) * ((i % 4) as f32 / 4.0)).collect();
    let u = (0..=60)
        .map(|i| match i {
            0..=20 => Vec2::new(x - r, y - r + 2.0 * r * i as f32 / 20.0),
            21..=40 => Vec2::new(x - r + 2.0 * r * (i - 20) as f32 / 20.0, y + r),
            _ => Vec2::new(x + r, y + r - 2.0 * r * (i - 40) as f32 / 20.0),
        })
        .collect();
    vec![
        ("a loop", circle(x, y, r, 72, 1), (0.0, 0.0)),
        ("a loop drawn twice", circle(x, y, r, 72, 2), (0.0, 0.0)),
        ("an open loop", circle(x, y, r, 72, 1).into_iter().take(58).collect(), (-0.3 * r, 0.0)),
        ("a spiral", spiral, (-0.5 * r, 0.0)),
        ("a figure eight", eight, (-0.5 * r, -0.2 * r)),
        ("a star", star, (0.0, 0.0)),
        ("three sides of a square", u, (0.0, -0.9 * r)),
    ]
}

/// Layer `id`'s pixels as the canvas has them now.
fn layer_rgba(s: &CanvasSession, id: u64) -> Vec<u8> {
    s.shared.lock().layer_pixels(LayerId(id)).unwrap()
}

/// The alpha of pixel (`x`, `y`) of `rgba`, a picture `side` pixels wide.
fn alpha(rgba: &[u8], side: u32, x: f32, y: f32) -> u8 {
    rgba[((y as u32 * side + x as u32) * 4 + 3) as usize]
}

/// How far two layers' alphas differ: on average, and how many pixels are solid in one and clear
/// in the other.
fn apart(a: &[u8], b: &[u8]) -> (f64, usize) {
    let (mut sum, mut flipped, mut n) = (0u64, 0, 0);
    for (p, q) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        let (x, y) = (p[3], q[3]);
        sum += u64::from(x.abs_diff(y));
        flipped += usize::from((x == 0 && y == 255) || (x == 255 && y == 0));
        n += 1;
    }
    (sum as f64 / n.max(1) as f64, flipped)
}

/// #481: a Fills brush (and any brush while Lasso fill is on for every stroke) fills on a vector
/// layer as on a painted one: there the stroke was laid as a plain stroke. Each loop shape, with
/// the pen and with a finger, shown as it grows and filled as the pen lifts: what the vector layer
/// lays is what the painted layer lays, one undo takes it back, the layer's plugin keeps it as an
/// item filling the region, and the layer drawn again from its items is as it was. Printed: how far
/// apart the two layers are on average, at worst. Bounds: no pixel solid in one and clear in the
/// other, under 3 levels apart on average.
#[test]
fn a_fill_on_a_vector_layer_fills_as_on_a_painted_layer() {
    let side = 200;
    for (round, settings) in [&[][..], &[("every", true), ("growing", false)][..]].into_iter().enumerate() {
        let dir = store(&format!("vector-{round}"));
        let plugins = app(&dir, settings);
        let Some(s) = painting(&plugins, &dir, side) else { return };
        // the Fills brushes by their row, or another while every stroke fills
        if settings.is_empty() {
            assert!(s.select_brush(set_of(&s, "Fills"), 0));
        }
        let painted = s.shared.lock().doc.current().0;
        let vector = s.add_plugin_layer(VECTOR_KIND.to_owned());
        assert_ne!(vector, 0);
        let mut worst = 0.0f64;
        for (i, (what, path, (dx, dy))) in loops(100.0, 100.0, 70.0).into_iter().enumerate() {
            let pointer = if i % 2 == 0 { PointerKind::Stylus } else { PointerKind::Finger };
            let mut laid = Vec::new();
            for layer in [painted, vector] {
                assert!(s.select_layer(layer));
                draw(&s, pointer, &path);
                laid.push(layer_rgba(&s, layer));
            }
            let (on_painted, on_vector) = (&laid[0], &laid[1]);
            assert_eq!(alpha(on_painted, side, 100.0 + dx, 100.0 + dy), 255, "{what}: filled on the painted layer");
            assert_eq!(alpha(on_vector, side, 100.0 + dx, 100.0 + dy), 255, "{what}: filled on the vector layer");
            let (mean, flipped) = apart(on_painted, on_vector);
            worst = worst.max(mean);
            assert_eq!(flipped, 0, "{what}");
            assert!(mean < 3.0, "{what}: {mean}");
            // kept as an item filling the region; drawn again from it, as it was
            let items = s.shared.lock().layer_items(LayerId(vector)).unwrap();
            assert!(items.len() == 1 && items[0].region.is_some() && items[0].samples.is_empty(), "{what}");
            assert!(s.shared.lock().draw_plugin_layer_again(LayerId(vector)));
            let (again, _) = apart(&layer_rgba(&s, vector), on_vector);
            assert!(again < 0.01, "{what}: drawn again {again}");
            // one undo takes each back (the redraw first; choosing the layers are steps too)
            assert_eq!(s.undo().as_deref(), Some("Redraw layer"), "{what}");
            assert_eq!(s.undo().as_deref(), Some(STEP), "{what}: on the vector layer");
            assert!(layer_rgba(&s, vector).as_chunks::<4>().0.iter().all(|p| p[3] == 0), "{what}");
            assert!(s.shared.lock().layer_items(LayerId(vector)).unwrap().is_empty(), "{what}");
            let mut undone = Vec::new();
            while undone.last().map(String::as_str) != Some(STEP) && undone.len() < 3 {
                undone.push(s.undo().unwrap_or_default());
            }
            assert_eq!(undone.last().map(String::as_str), Some(STEP), "{what}: on the painted layer, {undone:?}");
            assert!(layer_rgba(&s, painted).as_chunks::<4>().0.iter().all(|p| p[3] == 0), "{what}");
        }
        println!(
            "settings {settings:?}: the vector layer's fill within {worst:.2} levels of the painted one's on average"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Every brush in the library (the stock ones, the Legacy set's and Fills) fills every time while
/// Lasso fill is on for every stroke, by the pen and by a finger in turn: dual, wet, textured,
/// grained and shape brushes alike, the plugin answering each within its caps (it never stops). A
/// loop drawn in a second, a sample every 8 ms. The region is what the path encloses as the brush
/// smooths it (its StreamLine), so a brush that smooths much fills a loop drawn fast smaller than
/// it was drawn; and it takes the brush's grain, fixed to the canvas, so it may show on only part of
/// it (Victorian's leaves this loop's inside clear). Printed: how many, in how long; the least share
/// of the loop's inside a region came to and how many came to under half; the least share a fill
/// showed on. Bound: every one laid its region as one step, Lasso fill, a tenth of the loop's inside
/// at least.
#[test]
fn every_brush_fills_every_time() {
    let dir = store("every-brush");
    let plugins = app(&dir, &[("every", true)]);
    let side = 128;
    let Some(s) = painting(&plugins, &dir, side) else { return };
    let layer = s.shared.lock().doc.current().0;
    let rim = circle(64.0, 64.0, 50.0, 120, 1);
    let region_laid = |s: &CanvasSession| s.shared.lock().canvas.as_ref().map_or(0, |c| c.region_pixels_laid());
    let inside = std::f64::consts::PI * 50.0 * 50.0;
    let (mut missed, mut count, mut smallest, mut small, mut least) = (Vec::new(), 0, f64::MAX, 0, 1.0f64);
    let t = Instant::now();
    for (set_at, set) in s.brush_library().iter().enumerate() {
        for (at, brush) in set.brushes.iter().enumerate() {
            assert!(s.select_brush(set_at as u32, at as u32));
            let pointer = if count % 2 == 0 { PointerKind::Stylus } else { PointerKind::Finger };
            let before = region_laid(&s);
            draw(&s, pointer, &rim);
            // the share of the pixels inside the loop the fill shows on (shown as it grows, it lays
            // no stamps along the path: anything laid is the fill's)
            let rgba = layer_rgba(&s, layer);
            let laid = region_laid(&s).saturating_sub(before) as f64 / inside;
            let shown: Vec<u8> = (16..112)
                .flat_map(|y| (16..112).map(move |x| (x, y)))
                .filter(|&(x, y)| (x - 64) * (x - 64) + (y - 64) * (y - 64) < 48 * 48)
                .map(|(x, y)| alpha(&rgba, side, x as f32, y as f32))
                .collect();
            let covered = shown.iter().filter(|&&a| a > 0).count() as f64 / shown.len() as f64;
            let step = s.undo();
            if step.as_deref() != Some(STEP) || laid < 0.1 {
                missed.push(format!(
                    "{}/{}: {step:?}, its region {:.0}% of the loop",
                    set.name,
                    brush.name,
                    laid * 100.0
                ));
            }
            (smallest, least) = (smallest.min(laid), least.min(covered));
            small += usize::from(laid < 0.5);
            count += 1;
        }
    }
    println!(
        "{count} brushes each filled in {:?} on average; regions {:.0}% of the loop at least, under half for {small}; shown on {:.1}% of it at least",
        t.elapsed() / count.max(1),
        smallest * 100.0,
        least * 100.0
    );
    assert!(count > 500, "{count}");
    assert!(missed.is_empty(), "{} of {count}: {missed:#?}", missed.len());
    assert!(plugins.hooks().listens(crate::plugin_run::Hook::StrokeFill), "the plugin is still on");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Waits (a few seconds at most) until the render loop owes the canvas nothing.
fn settled(s: &CanvasSession) {
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
        let st = s.shared.lock();
        let owed = st.needs_frame || st.canvas.as_ref().is_some_and(|c| c.wants_frame() || c.lays_over_frames());
        if !owed && !s.shared.input_waiting() && st.filling.is_none() {
            return;
        }
    }
}

/// Each loop shape drawn through the touches as Android draws them, the render loop on a thread of
/// its own, by the pen and by a finger, shown as it grows and filled as the pen lifts; and again
/// while something holds the canvas 150 ms in every 200 (a slow GPU's frames), the input waiting
/// in its queue meanwhile: each fills, and as it does with nothing held up. Bounds: the same place
/// filled; no pixel solid one way and clear the other, under a level apart on average.
#[test]
fn a_fill_takes_all_its_input_while_slow_frames_hold_the_canvas() {
    let side = 200;
    for growing in [true, false] {
        let dir = store(&format!("slow-{growing}"));
        let plugins = app(&dir, &[("every", true), ("growing", growing)]);
        let Some(s) = painting(&plugins, &dir, side) else { return };
        let layer = s.shared.lock().doc.current().0;
        let running = run_loop(&s, READY);
        let mut ms = 0.0;
        for (i, (what, path, (dx, dy))) in loops(100.0, 100.0, 70.0).into_iter().enumerate() {
            let pointer = if i % 2 == 0 { PointerKind::Stylus } else { PointerKind::Finger };
            let mut laid = Vec::new();
            for slow in [false, true] {
                let holding = Arc::new(std::sync::atomic::AtomicBool::new(slow));
                let holder = {
                    let (s, holding) = (Arc::clone(&s), Arc::clone(&holding));
                    std::thread::spawn(move || {
                        while holding.load(std::sync::atomic::Ordering::Relaxed) {
                            let held = s.shared.lock();
                            std::thread::sleep(Duration::from_millis(150));
                            drop(held);
                            std::thread::sleep(Duration::from_millis(50));
                        }
                    })
                };
                // (a finger soon after the pen is a palm resting: it comes once the pen is gone)
                if pointer == PointerKind::Finger {
                    std::thread::sleep(Duration::from_millis(600));
                }
                let _ = s.touch_down(1, pointer, vec![sample(path[0].x, path[0].y, ms)]);
                for p in &path[1..] {
                    ms += 8.0;
                    let _ = s.touch_move(1, vec![sample(p.x, p.y, ms)]);
                    std::thread::sleep(Duration::from_millis(4));
                }
                holding.store(false, std::sync::atomic::Ordering::Relaxed);
                let _ = s.touch_up(1, vec![]);
                holder.join().unwrap();
                ms += 5000.0;
                settled(&s);
                let rgba = layer_rgba(&s, layer);
                assert_eq!(alpha(&rgba, side, 100.0 + dx, 100.0 + dy), 255, "{what}, {pointer:?}, slow {slow}");
                laid.push(rgba);
                assert_eq!(s.undo().as_deref(), Some(STEP), "{what}, {pointer:?}, slow {slow}");
                settled(&s);
            }
            let (mean, flipped) = apart(&laid[0], &laid[1]);
            println!("{what} ({pointer:?}, growing {growing}): held up, {mean:.3} levels apart on average");
            assert_eq!(flipped, 0, "{what}");
            assert!(mean < 1.0, "{what}: {mean}");
        }
        drop(running);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
