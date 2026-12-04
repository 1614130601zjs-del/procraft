//! Drawing: a stroke's samples through ProCraft's stroke builder (its spacing, jitter, scatter,
//! rotation, tapers, the pen's pressure, tilt and speed, colour dynamics), as ProCraft builds a
//! stroke of the brush, and its dual brush's second beside it; each stamp laid as a dab as soon as
//! it no longer changes (dabs once laid stay as they are), the rest as the stroke ends.

use procraft_engine::brush::{Brush, FLOW_POWER, SIZE_CURVE};
use procraft_engine::geom::Vec2;
use procraft_engine::input::{Pointer, Sample};
use procraft_engine::stroke::StrokeBuilder;

use crate::look::{Loaded, Mapping, dab_of_stamp};

/// A stroke starting, as the app hands it: the colour and the secondary colour, the size the slider
/// asks for (canvas pixels) and where it starts for the brush, the opacity slider, the tool (0
/// paint, 1 erase, 2 smudge), the pointer (0 finger, 1 pen, 2 mouse), a seed and the view's turn.
#[derive(Clone, Debug)]
pub struct Begin {
    pub colour: [f32; 3],
    pub secondary: [f32; 3],
    pub diameter: f32,
    pub start_diameter: Option<f32>,
    pub opacity: f32,
    pub tool: u8,
    pub pointer: u8,
    pub seed: u32,
    pub turn: f32,
}

impl Default for Begin {
    fn default() -> Begin {
        Begin {
            colour: [0.0; 3],
            secondary: [1.0; 3],
            diameter: 20.0,
            start_diameter: None,
            opacity: 1.0,
            tool: 0,
            pointer: 1,
            seed: 1,
            turn: 0.0,
        }
    }
}

/// The seed a dual brush's second takes from its first's (as ProCraft seeds it).
const SECOND_SEED: u32 = 0x5eed_0002;

/// One half of a stroke: its builder and how its stamps become dabs.
struct Half {
    builder: StrokeBuilder,
    mapping: Mapping,
}

impl Half {
    fn new(brush: Brush, diameter: f32, begin: &Begin, seed: u32, second: bool) -> Half {
        let mapping = Mapping::of(&brush, begin.colour, begin.secondary, second);
        let pointer = match begin.pointer {
            0 => Pointer::Finger,
            2 => Pointer::Mouse,
            _ => Pointer::Stylus,
        };
        let builder = StrokeBuilder::with_seed(brush, diameter, pointer, seed).on_view_turned(begin.turn);
        Half { builder, mapping }
    }

    /// The stamps `samples` lay for good now, as dabs into `out`: how many.
    fn add(&mut self, samples: &[Sample], out: &mut Vec<u8>) -> usize {
        let stamps = self.builder.add_short_of_end(samples);
        write(&stamps, &self.mapping, out)
    }

    /// The rest of its stamps as it ends, as dabs into `out`: how many.
    fn finish(&mut self, out: &mut Vec<u8>) -> usize {
        let laid = self.builder.laid_short_of_end().unwrap_or(0);
        let stamps = self.builder.finish_from(laid);
        write(&stamps, &self.mapping, out)
    }
}

fn write(stamps: &[procraft_engine::stroke::Stamp], mapping: &Mapping, out: &mut Vec<u8>) -> usize {
    for s in stamps {
        for word in dab_of_stamp(s, mapping) {
            out.extend_from_slice(&word.to_le_bytes());
        }
    }
    stamps.len()
}

/// A stroke being drawn: its first half and its dual brush's second, if it has one.
pub struct Stroke {
    first: Half,
    second: Option<Half>,
}

/// The size slider's place (0..1) that gives `brush` a stamp `diameter` canvas pixels across.
fn slider_for(brush: &Brush, diameter: f32) -> f32 {
    let most = brush.biggest();
    let least = brush.min_size.min(most);
    if most - least <= 1e-6 {
        return 1.0;
    }
    ((diameter - least) / (most - least)).clamp(0.0, 1.0).powf(1.0 / SIZE_CURVE)
}

impl Stroke {
    /// A stroke of `loaded` as `begin` says.
    pub fn new(loaded: &Loaded, begin: &Begin) -> Stroke {
        let mut brush = loaded.brush.clone();
        let opacity = begin.opacity.clamp(0.0, 1.0);
        brush.touch_opacity = opacity;
        // a blending brush's opacity slider lightens each stamp, as its flow does (its stroke laid
        // whole: the look says so)
        let paints = begin.tool != 2;
        if brush.blends() && paints {
            brush.flow *= opacity.powf(FLOW_POWER);
        }
        let diameter = if begin.diameter.is_finite() && begin.diameter > 0.0 { begin.diameter } else { 1.0 };
        let second = brush.secondary.as_deref().filter(|_| paints).map(|second| {
            let mut second = second.clone().as_second();
            if second.blends() {
                second.flow *= opacity.powf(FLOW_POWER);
            }
            // as big as the slider that sizes the first sizes it
            let d = second.diameter(slider_for(&brush, diameter));
            Half::new(second, d, begin, begin.seed ^ SECOND_SEED, true)
        });
        Stroke { first: Half::new(brush, diameter, begin, begin.seed, false), second }
    }

    /// The dabs `samples` lay, into `out`: how many.
    pub fn add(&mut self, samples: &[Sample], out: &mut Vec<u8>) -> usize {
        let mut n = self.first.add(samples, out);
        if let Some(second) = &mut self.second {
            n += second.add(samples, out);
        }
        n
    }

    /// The stroke's last dabs as it ends, into `out`: how many.
    pub fn finish(&mut self, out: &mut Vec<u8>) -> usize {
        let mut n = self.first.finish(out);
        if let Some(second) = &mut self.second {
            n += second.finish(out);
        }
        n
    }
}

/// The samples in `bytes`, 32 bytes each as the app hands them: x, y, pressure, tilt, azimuth,
/// roll (f32 each), then the milliseconds since the stroke's first (f64).
pub fn samples(bytes: &[u8]) -> Vec<Sample> {
    bytes
        .as_chunks::<32>()
        .0
        .iter()
        .map(|b| {
            let f = |i: usize| f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]));
            let ms = f64::from_le_bytes(b[24..32].try_into().unwrap_or([0; 8]));
            Sample { pos: Vec2::new(f(0), f(1)), pressure: f(2), tilt: f(3), azimuth: f(4), roll: f(5), time_ms: ms }
        })
        .collect()
}

/// A whole stroke of `loaded` as `begin` says, its `samples` handed four at a time as the app hands
/// them: every dab it lays, in order (for tests, and the app's own checks).
pub fn stroke_dabs(loaded: &Loaded, begin: &Begin, samples: &[Sample]) -> Vec<[u32; 24]> {
    let mut stroke = Stroke::new(loaded, begin);
    let mut out = Vec::new();
    for batch in samples.chunks(4) {
        stroke.add(batch, &mut out);
    }
    stroke.finish(&mut out);
    out.as_chunks::<96>()
        .0
        .iter()
        .map(|d| std::array::from_fn(|i| u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wavy stroke of `n` samples, its pressure rising and falling, the pen leaning and turning,
    /// a sample every 4 ms.
    pub fn wavy(n: usize) -> Vec<Sample> {
        (0..n)
            .map(|i| {
                let t = i as f32 / (n - 1) as f32;
                let pos = Vec2::new(40.0 + 420.0 * t, 200.0 + 60.0 * (t * 9.0).sin());
                let pressure = 0.15 + 0.85 * (t * std::f32::consts::PI).sin();
                Sample { pos, pressure, tilt: 0.3 + 0.5 * t, azimuth: 1.0 + t, roll: 0.0, time_ms: 4.0 * i as f64 }
            })
            .collect()
    }

    fn legacy_brushes() -> Vec<(String, Vec<u8>)> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../legacy-brushes");
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
        files.sort();
        let mut all = Vec::new();
        for path in files.iter().filter(|p| p.extension().is_some_and(|e| e == "brushset")) {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            all.extend(crate::import::brushes(&name, &std::fs::read(path).unwrap()));
        }
        all
    }

    #[test]
    fn dabs_laid_as_they_settle_are_the_stroke_its_builder_finishes() {
        let brushes = legacy_brushes();
        assert!(brushes.len() > 100, "{}", brushes.len());
        let samples = wavy(90);
        let begin = Begin { colour: [0.2, 0.4, 0.8], secondary: [0.9, 0.8, 0.1], diameter: 30.0, ..Begin::default() };
        let mut differ = Vec::new();
        for (name, data) in &brushes {
            let loaded = crate::look::load(data, false).unwrap();
            let laid = stroke_dabs(&loaded, &begin, &samples);
            // the whole stroke as the builder finishes it, at once
            let mut stroke = Stroke::new(&loaded, &begin);
            let mut whole = Vec::new();
            stroke.first.builder.add(&samples);
            write(&stroke.first.builder.finish(), &stroke.first.mapping, &mut whole);
            if let Some(second) = &mut stroke.second {
                second.builder.add(&samples);
                write(&second.builder.finish(), &second.mapping, &mut whole);
            }
            let whole: Vec<[u32; 24]> = whole
                .as_chunks::<96>()
                .0
                .iter()
                .map(|d| std::array::from_fn(|i| u32::from_le_bytes(d[i * 4..i * 4 + 4].try_into().unwrap())))
                .collect();
            let (mut first_laid, mut first_whole) = (laid.clone(), whole.clone());
            // (the halves are laid each in its order)
            first_laid.sort_by_key(|d| d[8] & 8);
            first_whole.sort_by_key(|d| d[8] & 8);
            if first_laid != first_whole {
                differ.push(format!("{name}: {} laid, {} whole", laid.len(), whole.len()));
            }
        }
        assert!(differ.is_empty(), "{} of {} differ:\n{}", differ.len(), brushes.len(), differ.join("\n"));
    }
}
