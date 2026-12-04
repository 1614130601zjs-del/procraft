//! The `.brush` engine plugin (`plugins/brush-engine`, built to WebAssembly) against ProCraft's own
//! drawing: every brush of the brush sets in `legacy-brushes/` imported through it, loaded, and drawn
//! along the same samples on each engine (the interpreter and the compiler), its dabs read back as
//! the app reads any engine's dabs, against the stamps ProCraft's own stroke builder makes of the
//! brush as the app reads the file itself.
//!
//! The module is the plugin's release build (`python tools/pack_plugin_v2.py plugins/brush-engine`
//! builds it), or the file `BRUSH_ENGINE_WASM` names; the test says so and passes over the
//! comparison when it isn't there (the app doesn't come with the plugin, so its module isn't in the
//! repo).

use std::path::PathBuf;

use craft_plugin_host::brushes::{self as host, BrushCalls};
use craft_plugin_host::doors::{DoorCopy, Limits, MOST_CALLS_DEEP, Owner};
use craft_plugin_host::runtime::{Config, Engine as Runner, EngineKind, compiler_built_in};
use procraft_engine::brush::{Brush, Rendering};
use procraft_engine::brushfile;
use procraft_engine::geom::Vec2;
use procraft_engine::input::{Pointer, Sample};
use procraft_engine::stroke::{Stamp, StrokeBuilder, Tint};

use super::{Build, stamp_of};

/// The plugin's module, if it is built: as `BRUSH_ENGINE_WASM` names it, as the pack script builds
/// it, or as its crate builds alone.
fn module() -> Option<Vec<u8>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let built = "wasm32-unknown-unknown/release/brush_engine.wasm";
    let named = std::env::var_os("BRUSH_ENGINE_WASM").map(PathBuf::from);
    let places = [root.join("target/plugins-v2").join(built), root.join("plugins/brush-engine/target").join(built)];
    named.into_iter().chain(places).find_map(|path| std::fs::read(path).ok())
}

fn runners() -> Vec<(EngineKind, Runner)> {
    let kinds = if compiler_built_in() {
        vec![EngineKind::Interpreter, EngineKind::Compiler]
    } else {
        vec![EngineKind::Interpreter]
    };
    kinds
        .into_iter()
        .map(|kind| {
            (
                kind,
                Runner::new(Config::default().consume_fuel(true).set_max_recursion_depth(MOST_CALLS_DEEP).engine(kind)),
            )
        })
        .collect()
}

/// A copy of the plugin's code behind its door, as an import and a look have it (1 GiB).
fn copy(runner: &Runner, module: &[u8]) -> (DoorCopy<Owner>, BrushCalls) {
    let limits = Limits { memory: 1 << 30, table: 10_000, start_fuel: 1_000_000_000, control_fuel: 100_000 };
    let mut copy = DoorCopy::start_on(runner, module, Owner::new("brush-engine"), limits, &[]).unwrap();
    let calls = BrushCalls::of(&mut copy).unwrap();
    (copy, calls)
}

/// A wavy stroke of `n` samples, its pressure rising and falling, the pen leaning and turning, a
/// sample every 4 ms.
fn wavy(n: usize) -> Vec<Sample> {
    (0..n)
        .map(|i| {
            let t = i as f32 / (n - 1) as f32;
            let pos = Vec2::new(40.0 + 420.0 * t, 200.0 + 60.0 * (t * 9.0).sin());
            let pressure = 0.15 + 0.85 * (t * std::f32::consts::PI).sin();
            Sample { pos, pressure, tilt: 0.3 + 0.5 * t, azimuth: 1.0 + t, roll: 0.0, time_ms: 4.0 * i as f64 }
        })
        .collect()
}

fn legacy_sets() -> Vec<(String, Vec<u8>)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../legacy-brushes");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    files
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "brushset"))
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap()))
        .collect()
}

/// The colour `c` tinted by `t`, as the stamp shader tints it.
fn tinted(c: [f32; 3], t: Tint) -> [f32; 3] {
    if t == Tint::NONE {
        return c;
    }
    let [r, g, b] = c;
    let high = r.max(g).max(b);
    let range = high - r.min(g).min(b);
    let (hue, saturation) = if range <= 1e-5 {
        (0.0, 0.0)
    } else if high == r {
        ((g - b) / range, range / high)
    } else if high == g {
        ((b - r) / range + 2.0, range / high)
    } else {
        ((r - g) / range + 4.0, range / high)
    };
    let hue = (hue / 6.0 + t.hue).rem_euclid(1.0);
    let saturation = (saturation * t.saturation[0] + t.saturation[1]).clamp(0.0, 1.0);
    let brightness = (high * t.brightness[0] + t.brightness[1]).clamp(0.0, 1.0);
    [5.0, 3.0, 1.0].map(|n: f32| {
        let k = (hue + n / 6.0).rem_euclid(1.0) * 6.0;
        brightness - brightness * saturation * k.min(4.0 - k).clamp(0.0, 1.0)
    })
}

const COLOUR: [f32; 3] = [0.2, 0.4, 0.8];
const SECONDARY: [f32; 3] = [0.9, 0.8, 0.1];
const SLIDER: f32 = 0.45;
const SEED: u32 = 0x1234_5679;

/// One half of a stroke as ProCraft draws it natively: its stamps, how they build up, its grain's
/// tile and depth (none if it has none), and whether it is fixed to the canvas.
struct Native {
    stamps: Vec<Stamp>,
    rendering: Rendering,
    round: bool,
    grain: Option<(f32, f32, bool)>,
}

fn native(brush: Brush, diameter: f32, seed: u32, samples: &[Sample]) -> Native {
    use procraft_engine::brush::GrainMode;
    let has = (brush.grain.image.is_some() || brush.grain.source.is_some()) && brush.grain.depth > 0.0;
    let grain = has.then(|| {
        let fixed = brush.grain.mode == GrainMode::Texturized && !brush.grain_each_stamp();
        (brush.grain_tile().max(1.0), brush.grain.depth.clamp(0.0, 1.0), fixed)
    });
    let (rendering, round) = (brush.rendering, brush.round_tip());
    let mut builder = StrokeBuilder::with_seed(brush, diameter, Pointer::Stylus, seed).on_view_turned(0.0);
    builder.add(samples);
    Native { stamps: builder.finish(), rendering, round, grain }
}

/// How far `dab` (as the app reads it) is from the native stamp `s` of `half`, field by field, as
/// what each draws; the first that is off past its tolerance.
fn differs(dab: &[u8; host::DAB_BYTES], s: &Stamp, half: &Native, texture_tile: Option<f32>) -> Option<String> {
    let build = if half.rendering == Rendering::Capped { Build::Towards } else { Build::Over };
    let read = stamp_of(dab, COLOUR, 1, build, 0.0)?;
    let near = |a: f32, b: f32, tol: f32| (a - b).abs() <= tol * (1.0 + a.abs().max(b.abs()));
    if !near(read.center.x, s.center.x, 1e-5) || !near(read.center.y, s.center.y, 1e-5) {
        return Some(format!("centre {:?} vs {:?}", read.center, s.center));
    }
    let tall = s.roundness > 1.0;
    let (radius, roundness, angle) = if tall {
        (s.radius * s.roundness, (1.0 / s.roundness).max(0.05), s.angle + std::f32::consts::FRAC_PI_2)
    } else {
        (s.radius, s.roundness.max(0.05), s.angle)
    };
    if !half.round && !near(read.radius, radius, 1e-5) {
        return Some(format!("radius {} vs {radius}", read.radius));
    }
    if !near(read.roundness, roundness, 1e-5) {
        return Some(format!("roundness {} vs {roundness}", read.roundness));
    }
    let turn = (read.angle - angle).rem_euclid(std::f32::consts::TAU);
    if turn.min(std::f32::consts::TAU - turn) > 1e-4 {
        return Some(format!("angle {} vs {angle}", read.angle));
    }
    // what it lays: alpha (towards the transfer, for a capped stroke; as a gradual stroke lays it)
    let alpha = if half.rendering == Rendering::Gradual { s.over_alpha() } else { s.alpha };
    if !near(read.alpha, alpha, 1e-5) {
        return Some(format!("alpha {} vs {alpha}", read.alpha));
    }
    if half.rendering == Rendering::Capped && !near(read.transfer, s.transfer, 1e-5) {
        return Some(format!("transfer {} vs {}", read.transfer, s.transfer));
    }
    if read.flip != s.flip {
        return Some(format!("flip {:?} vs {:?}", read.flip, s.flip));
    }
    let paint = {
        let [r, g, b] = tinted(COLOUR, s.tint);
        let k = s.secondary.clamp(0.0, 1.0);
        [r + (SECONDARY[0] - r) * k, g + (SECONDARY[1] - g) * k, b + (SECONDARY[2] - b) * k]
    };
    let laid = tinted(COLOUR, read.tint);
    if paint.iter().zip(laid).any(|(a, b)| (a - b).abs() > 2e-3) {
        return Some(format!("colour {laid:?} vs {paint:?}"));
    }
    if read.threshold != s.threshold {
        return Some(format!("threshold {:?} vs {:?}", read.threshold, s.threshold));
    }
    // the texture: read at the same place under the stamp's middle, as deep
    if let (Some((tile, depth, fixed)), Some(look_tile)) = (half.grain, texture_tile) {
        if !near(look_tile, tile, 1e-5) {
            return Some(format!("texture tile {look_tile} vs {tile}"));
        }
        let (at, wanted, deep) = if fixed {
            (read.grain_offset, s.center, depth)
        } else {
            let size = if s.grain_size > 1e-3 { s.grain_size } else { 1.0 };
            (read.grain_offset, Vec2::new(s.grain_offset.x / size, s.grain_offset.y / size), depth * s.grain_depth)
        };
        if !near(at.x, wanted.x, 1e-4) || !near(at.y, wanted.y, 1e-4) {
            return Some(format!("texture read at {at:?} vs {wanted:?}"));
        }
        if !near(read.grain_depth, deep.clamp(0.0, 1.0), 1e-5) {
            return Some(format!("texture depth {} vs {deep}", read.grain_depth));
        }
    }
    None
}

#[test]
fn the_brush_engine_plugin_draws_each_brush_of_a_brush_file_as_procraft_does_on_each_engine() {
    let Some(module) = module() else {
        eprintln!("the brush engine plugin isn't built (plugins/brush-engine): nothing compared");
        return;
    };
    crate::plugin_commands::give_decoder();
    let samples = wavy(90);
    let sets = legacy_sets();
    assert!(sets.len() >= 20);
    for (kind, runner) in runners() {
        let (mut copy, calls) = copy(&runner, &module);
        let (mut brushes, mut dabs_compared, mut carried_not) = (0, 0, Vec::new());
        for (name, bytes) in &sets {
            // as the app reads the set itself
            let (_, files) = brushfile::read_set(bytes).unwrap();
            let made = host::read_made(
                &calls
                    .import(&mut copy, 0, &host::file_record(name, bytes), (host::IMPORT_FUEL, host::MOST_IMPORT_TIME))
                    .unwrap(),
            );
            let names: Vec<&str> = made.iter().map(|m| m.name.as_str()).collect();
            let wanted: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
            assert_eq!(names, wanted, "{name} on the {kind:?}");
            for (i, (m, file)) in made.iter().zip(&files).enumerate() {
                brushes += 1;
                let id = (brushes as u64) << 8;
                let look = calls.load(&mut copy, 0, &host::load_record(id, &m.data, false)).unwrap().unwrap();
                let look = host::read_look(&look).unwrap_or_else(|| panic!("{name} {}: no look", m.name));
                let brush = crate::brush_files::brush_from(file);
                let diameter = brush.diameter(SLIDER);
                let begin = host::Begin {
                    brush: id,
                    colour: COLOUR,
                    secondary: SECONDARY,
                    diameter,
                    start_diameter: diameter,
                    opacity: 1.0,
                    tool: 0,
                    pointer: 1,
                    seed: SEED,
                    turn: 0.0,
                    canvas: [2048.0, 2048.0],
                    under: None,
                };
                let stroke = calls.begin(&mut copy, &begin.record()).unwrap().unwrap();
                let mut dabs = Vec::new();
                for batch in samples.chunks(host::SAMPLES_A_CALL) {
                    let handed: Vec<host::Sample> = batch
                        .iter()
                        .map(|s| host::Sample {
                            x: s.pos.x,
                            y: s.pos.y,
                            pressure: s.pressure,
                            tilt: s.tilt,
                            azimuth: s.azimuth,
                            roll: s.roll,
                            time_ms: s.time_ms,
                        })
                        .collect();
                    dabs.extend(calls.add(&mut copy, stroke, &host::samples_record(&handed)).unwrap());
                }
                dabs.extend(calls.end(&mut copy, stroke).unwrap());
                // ProCraft's own: the brush and its dual brush's second, as a stroke of the app's
                let first = native(brush.clone(), diameter, SEED, &samples);
                let second = brush.secondary.as_deref().map(|b| {
                    let b = b.clone().as_second();
                    let d = b.diameter(SLIDER);
                    native(b, d, SEED ^ 0x5eed_0002, &samples)
                });
                let texture_tile = look.texture.as_ref().map(|t| t.tip.width.max(t.tip.height) as f32 * t.scale);
                let (ours, theirs): (Vec<_>, Vec<_>) =
                    dabs.iter().partition(|d| d.flags() & host::flag::FOR_SECOND == 0);
                let label = format!("{name} {} ({i}) on the {kind:?}", m.name);
                assert_eq!(ours.len(), first.stamps.len(), "{label}: dabs");
                assert_eq!(theirs.len(), second.as_ref().map_or(0, |s| s.stamps.len()), "{label}: second's dabs");
                let bytes_of = |d: &host::Dab| {
                    let mut b = [0_u8; host::DAB_BYTES];
                    for (i, w) in d.words.iter().enumerate() {
                        b[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
                    }
                    b
                };
                for (n, (d, s)) in ours.iter().zip(&first.stamps).enumerate() {
                    if let Some(off) = differs(&bytes_of(d), s, &first, texture_tile) {
                        panic!("{label}: dab {n} of {}: {off}", ours.len());
                    }
                }
                if let Some(second) = &second {
                    for (n, (d, s)) in theirs.iter().zip(&second.stamps).enumerate() {
                        if let Some(off) = differs(&bytes_of(d), s, second, None) {
                            panic!("{label}: second's dab {n}: {off}");
                        }
                    }
                }
                dabs_compared += dabs.len();
                // what the dabs can't carry, noted
                let mut not = Vec::new();
                let stamps = first.stamps.iter().chain(second.iter().flat_map(|s| &s.stamps));
                let (mut graded, mut bled, mut turned, mut sized) = (false, false, false, false);
                for s in stamps {
                    graded |= s.gradation > 0.0;
                    bled |= s.grain_bleed > 0.0;
                    turned |= s.grain_turn != 0.0;
                    sized |= first.grain.is_some_and(|(_, _, fixed)| !fixed) && (s.grain_size - 1.0).abs() > 1e-3;
                }
                for (on, what) in [
                    (graded, "tilt gradation"),
                    (bled, "pressure bleed"),
                    (turned, "grain turned per stamp"),
                    (sized, "grain tile per stamp"),
                    (brush.mixes_wet(), "wet mix"),
                    (second.as_ref().is_some_and(|s| s.grain.is_some()), "dual brush's grain"),
                ] {
                    if on {
                        not.push(what);
                    }
                }
                if !not.is_empty() {
                    carried_not.push(format!(
                        "{} ({}): {}",
                        m.name,
                        name.trim_end_matches(".brushset"),
                        not.join(", ")
                    ));
                }
            }
        }
        eprintln!(
            "{kind:?}: {brushes} brushes, {dabs_compared} dabs as ProCraft's stamps; {} draw with what dabs don't carry:\n  {}",
            carried_not.len(),
            carried_not.join("\n  ")
        );
        assert!(brushes > 100);
    }
}
