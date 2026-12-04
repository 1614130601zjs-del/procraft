//! Brush engine, a plugin for the Craft apps (ProCraft and ToonCraft, one file: its manifest's
//! `apps`): a version 2 plugin whose brush engine (its card's `brush_engines`, behind the
//! `brush_engine` door) reads `.brush`, `.brushset` and `.brushlibrary` files and draws their
//! brushes with ProCraft's own engine, the same code ProCraft draws them with: the app hands it each
//! stroke's input and lays the dabs it answers with its own stamp engine.
//!
//! - Importing: each brush in the file becomes a brush whose data is that brush's own `.brush`
//!   file (its settings and pictures). See `import.rs`.
//! - Loading: the data read again into ProCraft's brush, and how it looks to the app (its shape as
//!   a tip, its grain as a texture, its dual brush's second as a second stroke, how its stamps
//!   build up, its blend), unless the app holds that already. See `look.rs`.
//! - Drawing: ProCraft's stroke builder makes the stamps (spacing, jitter, scatter, rotation,
//!   tapers, the pen's dynamics, colour dynamics), each laid as a dab. See `stroke.rs`.

mod files;
pub mod import;
pub mod look;
mod rec;
mod stock;
pub mod stroke;
mod utilities;

use std::cell::RefCell;
use std::rc::Rc;

use rec::{f32_of, f32s, fields, u32_of, u64_of};
use stroke::{Begin, Stroke};

/// What it holds between calls: what the app hands over and takes back, the brushes it has read by
/// the app's ids for them (the latest last), and the strokes being drawn.
#[derive(Default)]
struct State {
    input: Vec<u8>,
    output: Vec<u8>,
    brushes: Vec<(u64, Rc<look::Loaded>)>,
    strokes: Vec<(i32, Stroke)>,
    next_stroke: i32,
}

/// How many brushes it keeps read, and strokes open at once.
const BRUSHES_KEPT: usize = 24;
const MOST_STROKES: usize = 16;

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// The bytes the app handed over for this call.
fn handed(s: &State, len: i32) -> &[u8] {
    s.input.get(..usize::try_from(len).unwrap_or(0)).unwrap_or_default()
}

/// Where `len` bytes go for the next call.
pub fn brush_in(len: i32) -> i32 {
    with(|s| {
        s.input.clear();
        s.input.resize(usize::try_from(len).unwrap_or(0), 0);
        s.input.as_mut_ptr() as usize as i32
    })
}

/// Where the last answer is.
pub fn brush_out() -> i32 {
    with(|s| s.output.as_ptr() as usize as i32)
}

/// A brush file (a record of its name and bytes): the brushes made of it, as a record; its length.
pub fn brush_import(_engine: i32, len: i32) -> i32 {
    with(|s| {
        let (mut name, mut bytes) = (String::new(), &[][..]);
        for (id, value) in fields(handed(s, len)) {
            match id {
                1 => name = String::from_utf8_lossy(value).into_owned(),
                2 => bytes = value,
                _ => {}
            }
        }
        let made = import::import(&name, bytes);
        s.output = made;
        s.output.len() as i32
    })
}

/// A brush (a record of the app's id for it, its data, and whether the app holds its look): read,
/// kept, and how it looks (nothing if the app holds that); its length, or -1 if it isn't one this
/// engine draws.
pub fn brush_load(_engine: i32, len: i32) -> i32 {
    with(|s| {
        let (mut id, mut data, mut look_held) = (None, &[][..], false);
        for (field, value) in fields(handed(s, len)) {
            match field {
                1 => id = u64_of(value),
                2 => data = value,
                3 => look_held = value.first() == Some(&1),
                _ => {}
            }
        }
        let Some(loaded) = look::load(data, !look_held) else { return -1 };
        let answer = if look_held { Vec::new() } else { loaded.look() };
        if let Some(id) = id {
            s.brushes.retain(|(i, _)| *i != id);
            s.brushes.push((id, Rc::new(loaded)));
            let over = s.brushes.len().saturating_sub(BRUSHES_KEPT);
            s.brushes.drain(..over);
        }
        s.output = answer;
        s.output.len() as i32
    })
}

/// A stroke starts (a record of the brush's id, colours, size, tool, pointer, seed and turn): its
/// number, or -1 if its brush isn't read yet.
pub fn brush_begin(len: i32) -> i32 {
    with(|s| {
        let mut id = None;
        let mut begin = Begin::default();
        for (field, value) in fields(handed(s, len)) {
            let three = |v: &[u8]| {
                let f = f32s(v);
                (f.len() >= 3).then(|| [f[0], f[1], f[2]].map(|c| if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 }))
            };
            match field {
                1 => id = u64_of(value),
                2 => begin.colour = three(value).unwrap_or(begin.colour),
                3 => begin.secondary = three(value).unwrap_or(begin.secondary),
                4 => begin.diameter = f32_of(value).unwrap_or(begin.diameter),
                5 => begin.opacity = f32_of(value).map_or(begin.opacity, |o| o.clamp(0.0, 1.0)),
                6 => begin.tool = value.first().copied().unwrap_or(0),
                7 => begin.pointer = value.first().copied().unwrap_or(1),
                8 => begin.seed = u32_of(value).unwrap_or(begin.seed),
                9 => begin.turn = f32_of(value).unwrap_or(0.0),
                10 => begin.start_diameter = f32_of(value),
                _ => {}
            }
        }
        let Some(brush) = id.and_then(|id| s.brushes.iter().find(|(i, _)| *i == id)).map(|(_, b)| Rc::clone(b)) else {
            return -1;
        };
        let number = s.next_stroke;
        s.next_stroke = s.next_stroke.wrapping_add(1).max(0);
        // a stroke the app let go of long ago goes
        if s.strokes.len() >= MOST_STROKES {
            s.strokes.remove(0);
        }
        s.strokes.push((number, Stroke::new(&brush, &begin)));
        number
    })
}

/// Samples of stroke `stroke` (32 bytes each): the dabs they lay, at out; how many.
pub fn brush_add(stroke: i32, len: i32) -> i32 {
    with(|s| {
        let samples = stroke::samples(handed(s, len));
        let State { strokes, output, .. } = s;
        output.clear();
        let Some((_, open)) = strokes.iter_mut().find(|(n, _)| *n == stroke) else { return 0 };
        open.add(&samples, output) as i32
    })
}

/// Stroke `stroke` ends: its last dabs (most are laid as their samples come).
pub fn brush_end(stroke: i32) -> i32 {
    with(|s| {
        let State { strokes, output, .. } = s;
        output.clear();
        let laid = strokes.iter_mut().find(|(n, _)| *n == stroke).map_or(0, |(_, open)| open.finish(output));
        strokes.retain(|(n, _)| *n != stroke);
        laid as i32
    })
}

/// The brush engine's exports under the interface's prefix: `craft_brush_*` with the `craft`
/// feature, `procraft_brush_*` without (version 1's names, which every app reads too).
#[cfg_attr(not(target_arch = "wasm32"), allow(unused_macros))]
macro_rules! brush_exports {
    ($($name:ident => $inner:ident ($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {
        $(
            #[cfg_attr(not(feature = "craft"), unsafe(export_name = concat!("procraft_", stringify!($inner))))]
            #[cfg_attr(feature = "craft", unsafe(export_name = concat!("craft_", stringify!($inner))))]
            pub extern "C" fn $name($($arg: $ty),*) -> $ret {
                $inner($($arg),*)
            }
        )*
    };
}

#[cfg(target_arch = "wasm32")]
mod exports {
    use super::*;

    brush_exports! {
        brush_in_export => brush_in(len: i32) -> i32;
        brush_out_export => brush_out() -> i32;
        brush_import_export => brush_import(engine: i32, len: i32) -> i32;
        brush_load_export => brush_load(engine: i32, len: i32) -> i32;
        brush_begin_export => brush_begin(len: i32) -> i32;
        brush_add_export => brush_add(stroke: i32, len: i32) -> i32;
        brush_end_export => brush_end(stroke: i32) -> i32;
    }
}

/// The plugin as it runs (version 2): its brush engine behind the `brush_engine` door, answered by
/// the exports above in the copy of its code there.
#[derive(Default)]
struct BrushEngine;

impl procraft_plugin::Plugin for BrushEngine {
    fn start(&mut self) -> procraft_plugin::Result<()> {
        procraft_plugin::doors::open("brush_engine")
    }
}

procraft_plugin::export!(BrushEngine);
