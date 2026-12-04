//! Brush engines of plugins' own, through the `brush_engine` door: a plugin reads brush files of a
//! kind the app doesn't draw as their own app does, and draws the brushes it makes of them: the app
//! hands it each stroke's input and lays the dabs it answers with its own brush engine, so the
//! sliders, the colour, the tools, undo and every layer work as with any brush.
//!
//! The same exports, records and dabs as version 1's brush engines (each app's plugin docs, "Brush
//! engines of its own"), under the module's prefix:
//!
//! ```text
//! <prefix>_brush_in(len: i32) -> i32                   // where `len` bytes go, for the next call
//! <prefix>_brush_out() -> i32                          // where an answer is
//! <prefix>_brush_import(engine: i32, len: i32) -> i32  // a file: the brushes made of it, its length
//! <prefix>_brush_load(engine: i32, len: i32) -> i32    // a brush: how it looks, its length; -1 not one
//! <prefix>_brush_begin(len: i32) -> i32                // a stroke starts: its number; -1 load it first
//! <prefix>_brush_add(stroke: i32, len: i32) -> i32     // its samples: how many dabs
//! <prefix>_brush_end(stroke: i32) -> i32               // it ends: how many dabs
//! <prefix>_brush_under(stroke: i32, len: i32) -> i32   // optional: the colours under dabs it asked about
//! ```
//!
//! What is app-neutral is here: the engines a plugin declares ([`Engine`], checked as the app takes
//! them), the records each call is handed and answers ([`field`], [`file_record`], [`load_record`],
//! [`Begin`], [`samples_record`]), what they mean read back ([`read_made`], [`read_look`],
//! [`Dab`]), and the calls on a door copy, capped ([`BrushCalls`]). Laying the dabs, picking a
//! tip for each and keeping a brush's data in the library are each app's own.

use std::time::{Duration, Instant};

use crate::doors::DoorCopy;
use crate::records::{Record, f32_of, fields, u32_of};
use crate::stop::Stop;

/// What making brushes of a file may spend and take (a big bundle takes many times what a stroke
/// ever may), and reading one brush (its tips decoded).
pub const IMPORT_FUEL: u64 = 2_000_000_000_000;
pub const MOST_IMPORT_TIME: Duration = Duration::from_secs(10 * 60);
pub const LOAD_FUEL: u64 = 2_000_000_000;
pub const MOST_LOAD_TIME: Duration = Duration::from_secs(10);
/// What a stroke's start, a batch of its samples or its end may spend, and take: as a touch.
pub const DAB_FUEL: u64 = 40_000_000;
pub const MOST_DAB_TIME: Duration = Duration::from_millis(250);
/// The bytes of one dab, and the most dabs one call may answer.
pub const DAB_BYTES: usize = 96;
pub const MOST_DABS: usize = 1 << 16;
/// The bytes of one sample handed to an engine, and the most handed at once.
pub const SAMPLE_BYTES: usize = 32;
pub const SAMPLES_A_CALL: usize = 4;
/// The most a brush's look or the brushes made of a file may be, in bytes.
pub const MOST_LOOK: usize = 128 << 20;
pub const MOST_MADE: usize = i32::MAX as usize;
/// The most engines a plugin has, file endings each reads, and tips a look has; the largest side
/// of a tip or a texture.
pub const MOST_ENGINES: usize = 4;
pub const MOST_ACCEPTS: usize = 8;
/// The most characters of a file ending an engine accepts (`brushlibrary` is twelve).
pub const MOST_ENDING: usize = 16;
pub const MOST_TIPS: usize = 255;
pub const MOST_TIP_SIDE: u32 = 4096;
/// The most a look's colours under a stroke's start may ask for (a square's side), and how often
/// at most an airbrush is handed the pen (ms).
pub const MOST_UNDER_START: u32 = 512;
pub const MOST_AIRBRUSH_MS: f32 = 4.0;

/// The exports, by what they are for (under the module's prefix: [`DoorCopy::export`]).
pub const IN: &str = "brush_in";
pub const OUT: &str = "brush_out";
pub const IMPORT: &str = "brush_import";
pub const LOAD: &str = "brush_load";
pub const BEGIN: &str = "brush_begin";
pub const ADD: &str = "brush_add";
pub const END: &str = "brush_end";
pub const UNDER: &str = "brush_under";

/// The ids of the records' fields.
pub mod field {
    /// The file handed to an engine: its name, its bytes.
    pub const FILE_NAME: u16 = 1;
    pub const FILE_BYTES: u16 = 2;
    /// The brushes made of it, each a record of its name, data and preview.
    pub const MADE: u16 = 1;
    pub const MADE_NAME: u16 = 1;
    pub const MADE_DATA: u16 = 2;
    pub const MADE_THUMBNAIL: u16 = 3;
    /// A look: its tips (each width, height, pixels), how its dabs build up, its blend mode,
    /// whether it erases, its texture and its second stroke.
    pub const TIP: u16 = 1;
    pub const TIP_WIDTH: u16 = 1;
    pub const TIP_HEIGHT: u16 = 2;
    pub const TIP_PIXELS: u16 = 3;
    pub const BUILD: u16 = 2;
    pub const BLEND: u16 = 3;
    pub const ERASES: u16 = 4;
    pub const TEXTURE: u16 = 5;
    pub const TEXTURE_SCALE: u16 = 4;
    pub const TEXTURE_MODE: u16 = 5;
    /// The texture fixed to the canvas, over the whole stroke as its dabs build it, at this strength
    /// (f32, 0..1; the dabs' own strengths aside), and turned this far (f32 radians).
    pub const TEXTURE_FIXED: u16 = 6;
    pub const TEXTURE_TURN: u16 = 7;
    pub const SECOND: u16 = 6;
    pub const SECOND_COMBINE: u16 = 3;
    /// What its tips are (u8: 0 masks, 1 pictures, 2 lightness, 3 gradient).
    pub const TIP_KIND: u16 = 7;
    /// How often it lays a dab while the pen holds still (f32 ms), if it does (an airbrush).
    pub const AIRBRUSH: u16 = 8;
    /// Its dabs move paint (u8 1): a smudge whose stamps pick up behind them.
    pub const SMUDGES: u16 = 9;
    /// What its dabs pick up is the image as shown (every layer), not their layer alone (u8 1).
    pub const FROM_IMAGE: u16 = 10;
    /// Its strokes want the colours of their layer under where they start, a square this many
    /// pixels a side (u32).
    pub const UNDER_START: u16 = 11;
    /// What its strokes keep with their layer between strokes (u8, a layer store's kind), with
    /// field 9.
    pub const STORE: u16 = 12;
    /// How the opacity slider sets its strokes' opacity: from the least to the most (two f32,
    /// 0..1); from 0 to 1 if it doesn't say.
    pub const OPACITY_RANGE: u16 = 13;
    /// A load: the brush's id and data, and whether the app holds its look already.
    pub const LOAD_ID: u16 = 1;
    pub const LOAD_DATA: u16 = 2;
    pub const LOAD_LOOK_HELD: u16 = 3;
    /// A stroke starting: the brush's id, the colour and the secondary colour, the size now and
    /// where it starts, the opacity slider, the tool, the pointer, a seed and the view's turn.
    pub const BEGIN_BRUSH: u16 = 1;
    pub const BEGIN_COLOUR: u16 = 2;
    pub const BEGIN_SECONDARY: u16 = 3;
    pub const BEGIN_DIAMETER: u16 = 4;
    pub const BEGIN_OPACITY: u16 = 5;
    pub const BEGIN_TOOL: u16 = 6;
    pub const BEGIN_POINTER: u16 = 7;
    pub const BEGIN_SEED: u16 = 8;
    pub const BEGIN_TURN: u16 = 9;
    pub const BEGIN_START_DIAMETER: u16 = 10;
    /// The colours under where the stroke starts, if its look asks: the square's left and top
    /// (i32, canvas pixels), its side (u32), then its pixels (RGBA8, straight, rows from the top).
    pub const BEGIN_UNDER: u16 = 11;
    /// The canvas's width and height (f32, canvas pixels).
    pub const BEGIN_CANVAS: u16 = 12;
}

/// A dab's flags (its word 8).
pub mod flag {
    pub const FLIP_ACROSS: u32 = 1;
    pub const FLIP_DOWN: u32 = 2;
    pub const OWN_COLOUR: u32 = 4;
    pub const FOR_SECOND: u32 = 8;
    /// It moves the paint under where the stroke's last dab lay; that paint made one colour first;
    /// that weighed by its tip; the colour it mixes in clear; what it moves laid over what is
    /// there; picking up where it lies itself.
    pub const MOVES_PAINT: u32 = 16;
    pub const DULLS: u32 = 32;
    pub const WEIGHED: u32 = 64;
    pub const CLEAR_PAINT: u32 = 128;
    pub const LAID_OVER: u32 = 256;
    pub const PICKS_HERE: u32 = 512;
    /// It picks up from elsewhere: as far from where it lies as words 20 and 21 say.
    pub const PICKS_FROM: u32 = 1024;
    /// What it picks up comes through a warp: its kind (word 23), amount (22) and shift (20, 21).
    pub const WARPS: u32 = 2048;
    /// What it picks up is blurred (word 22) and then sharpened (word 23) before it is laid.
    pub const FILTERS: u32 = 4096;
    /// It picks up from the layer as it was before the stroke.
    pub const PICKS_BEFORE: u32 = 8192;
    /// It lays nothing: its engine is told the colours under it before its next samples.
    pub const TELLS_UNDER: u32 = 16384;
    /// Its own colour is as opaque as word 22 says.
    pub const SEE_THROUGH: u32 = 32768;
    /// Into its layer's store: its tip's grey goes over the height there, as opaque as word 20.
    pub const LAYS_HEIGHT: u32 = 65536;
}

/// The blend modes a look names by number (its blend, its texture's mode below 32, its second
/// stroke's combine), the same in every app: the layers' modes, two heights and behind.
pub mod blend {
    pub const NORMAL: u32 = 0;
    pub const MULTIPLY: u32 = 1;
    pub const DARKEN: u32 = 2;
    pub const COLOR_BURN: u32 = 3;
    pub const LINEAR_BURN: u32 = 4;
    pub const DARKER_COLOR: u32 = 5;
    pub const LIGHTEN: u32 = 6;
    pub const SCREEN: u32 = 7;
    pub const COLOR_DODGE: u32 = 8;
    /// Linear dodge.
    pub const ADD: u32 = 9;
    pub const LIGHTER_COLOR: u32 = 10;
    pub const OVERLAY: u32 = 11;
    pub const SOFT_LIGHT: u32 = 12;
    pub const HARD_LIGHT: u32 = 13;
    pub const VIVID_LIGHT: u32 = 14;
    pub const LINEAR_LIGHT: u32 = 15;
    pub const PIN_LIGHT: u32 = 16;
    pub const HARD_MIX: u32 = 17;
    pub const DIFFERENCE: u32 = 18;
    pub const EXCLUSION: u32 = 19;
    pub const SUBTRACT: u32 = 20;
    pub const DIVIDE: u32 = 21;
    pub const HUE: u32 = 22;
    pub const SATURATION: u32 = 23;
    pub const COLOR: u32 = 24;
    pub const LUMINOSITY: u32 = 25;
    /// The darker of what is below and the paint laid over it normally, alpha included (nothing
    /// shows where nothing is below).
    pub const SHADE: u32 = 26;
    /// A texture's or second stroke's only: the coverage raised twelvefold by the strength as a
    /// height the texture (or the second's coverage) cuts into, plainly, or also thinned over its
    /// light.
    pub const HEIGHT: u32 = 27;
    pub const LINEAR_HEIGHT: u32 = 28;
    /// A look's blend only: the stroke laid under what the layer has.
    pub const BEHIND: u32 = 29;
}

/// How a look's texture combines with a dab's coverage at the dab's strength, from 32 (below 32 its
/// mode is a [`blend`] mode, combining as a brush's grain combines with its shape): fourteen rules,
/// then the texture's grey as the colour's lightness or along the gradient from the colour to the
/// secondary colour. A rule from [`texture::MULTIPLY`] to [`texture::WEIGHED_LINEAR_HEIGHT`] with
/// [`texture::SOFT`] added is the same rule taken softly (the strength taking the texture away, not
/// the paint).
pub mod texture {
    pub const MULTIPLY: u32 = 32;
    pub const SUBTRACT: u32 = 33;
    pub const DARKEN: u32 = 34;
    pub const OVERLAY: u32 = 35;
    pub const COLOR_DODGE: u32 = 36;
    pub const COLOR_BURN: u32 = 37;
    pub const LINEAR_DODGE: u32 = 38;
    pub const LINEAR_BURN: u32 = 39;
    pub const HARD_MIX: u32 = 40;
    pub const SOFTER_HARD_MIX: u32 = 41;
    pub const HEIGHT: u32 = 42;
    pub const LINEAR_HEIGHT: u32 = 43;
    /// The heights weighed as image editors weigh them.
    pub const WEIGHED_HEIGHT: u32 = 44;
    pub const WEIGHED_LINEAR_HEIGHT: u32 = 45;
    pub const LIGHTNESS: u32 = 46;
    pub const GRADIENT: u32 = 47;
    pub const SOFT: u32 = 16;
}

/// A brush engine a plugin declares: its key (`<plugin id>.<key>` once the app takes it), what it
/// is called, the endings of the names of the brush files it reads, and the action that is its
/// brushes' studio, if it has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Engine {
    pub key: String,
    pub label: String,
    pub accepts: Vec<String>,
    pub studio: Option<String>,
}

/// Whether `ending` may be one an engine accepts: one to [`MOST_ENDING`] lower-case letters or
/// digits.
pub fn ending(ending: &str) -> bool {
    (1..=MOST_ENDING).contains(&ending.len()) && ending.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// Whether `engines` (as a plugin declares them, keys its own) hold up: at most [`MOST_ENGINES`],
/// keys of their own (`key_ok` says which may be keys), labels `label_ok` takes, one to
/// [`MOST_ACCEPTS`] endings each, each once, and a studio only among `actions`.
pub fn engines_fit(
    engines: &[Engine],
    key_ok: impl Fn(&str) -> bool,
    label_ok: impl Fn(&str) -> bool,
    actions: &[&str],
) -> bool {
    let mut keys = std::collections::HashSet::new();
    engines.len() <= MOST_ENGINES
        && engines.iter().all(|e| {
            let mut endings = std::collections::HashSet::new();
            key_ok(&e.key)
                && label_ok(&e.label)
                && keys.insert(e.key.clone())
                && (1..=MOST_ACCEPTS).contains(&e.accepts.len())
                && e.accepts.iter().all(|a| ending(a) && endings.insert(a.clone()))
                && e.studio.as_deref().is_none_or(|key| actions.contains(&key))
        })
}

/// The engines of `engines` that read a file called `name` (any, for a file with no name), by
/// their place.
pub fn engines_for<'a>(engines: &'a [Engine], name: &str) -> impl Iterator<Item = (usize, &'a Engine)> {
    let ending = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    engines.iter().enumerate().filter(move |(_, e)| match &ending {
        Some(ending) => e.accepts.iter().any(|a| a == ending),
        None => name.is_empty(),
    })
}

/// A brush an engine made of a file: its name, its data (kept with the brush in the library, as it
/// is) and its preview (a PNG), if it gave one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Made {
    pub name: String,
    pub data: Vec<u8>,
    pub thumbnail: Option<Vec<u8>>,
}

/// The record a file called `name` holding `bytes` is handed to an engine as.
pub fn file_record(name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut r = Record::default();
    r.field(field::FILE_NAME, name.as_bytes()).field(field::FILE_BYTES, bytes);
    r.bytes()
}

/// The brushes an import's answer `record` holds: each with a name (at most 256 characters) and
/// data; a preview only if it is a PNG.
pub fn read_made(record: &[u8]) -> Vec<Made> {
    let mut made = Vec::new();
    for (f, value) in fields(record) {
        if f != field::MADE {
            continue;
        }
        let (mut name, mut data, mut thumbnail) = (None, None, None);
        for (f, value) in fields(value) {
            match f {
                field::MADE_NAME => name = std::str::from_utf8(value).ok().map(|n| n.chars().take(256).collect()),
                field::MADE_DATA => data = Some(value.to_vec()),
                field::MADE_THUMBNAIL => thumbnail = Some(value.to_vec()).filter(|t| t.starts_with(b"\x89PNG")),
                _ => {}
            }
        }
        if let (Some(name), Some(data)) = (name, data) {
            made.push(Made { name, data, thumbnail });
        }
    }
    made
}

/// What a brush's load hands its engine: the app's id for the brush and its data, and, if the app
/// holds its look, that it needn't answer one.
pub fn load_record(id: u64, data: &[u8], look_held: bool) -> Vec<u8> {
    let mut r = Record::default();
    r.field(field::LOAD_ID, &id.to_le_bytes()).field(field::LOAD_DATA, data);
    if look_held {
        r.field(field::LOAD_LOOK_HELD, &[1]);
    }
    r.bytes()
}

/// How a stroke's dabs build up (the look's u8: 0 to 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Build {
    /// Each laid over those before.
    Over,
    /// Each towards its opacity by its flow, never past it nor back.
    Towards,
    /// None over another: each pixel keeps the strongest dab laid on it.
    Strongest,
    /// Each adds less the more is there: by its opacity of what is left, squared.
    Gradual,
}

fn read_build(value: &[u8]) -> Build {
    match value.first() {
        Some(1) => Build::Towards,
        Some(2) => Build::Strongest,
        Some(3) => Build::Gradual,
        _ => Build::Over,
    }
}

/// A tip as a look gives it: its width, height and pixels (a byte each for masks, else four).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tip {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// A tip of `channels` bytes a pixel, if its fields hold up: both sides 1 to [`MOST_TIP_SIDE`] and
/// as many bytes as they say.
pub fn read_tip(bytes: &[u8], channels: usize) -> Option<Tip> {
    let (mut w, mut h, mut pixels) = (None, None, None);
    for (f, value) in fields(bytes) {
        match f {
            field::TIP_WIDTH => w = u32_of(value),
            field::TIP_HEIGHT => h = u32_of(value),
            field::TIP_PIXELS => pixels = Some(value),
            _ => {}
        }
    }
    let (width, height, pixels) = (w?, h?, pixels?);
    let fits = (1..=MOST_TIP_SIDE).contains(&width) && (1..=MOST_TIP_SIDE).contains(&height);
    (fits && pixels.len() == (width as usize) * (height as usize) * channels).then(|| Tip {
        width,
        height,
        pixels: pixels.to_vec(),
    })
}

/// What a look's tips are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TipKind {
    /// A byte a pixel: how much it paints.
    Mask,
    /// RGBA, straight: painting in their own colours as far as they are opaque.
    Picture,
    /// RGBA: the colour at the lightness their grey says.
    Lightness,
    /// RGBA: a colour between the colour (black) and the secondary colour (white).
    Gradient,
}

impl TipKind {
    /// The bytes of one of its pixels.
    pub fn channels(self) -> usize {
        if self == TipKind::Mask { 1 } else { 4 }
    }
}

/// A texture each dab reads where it lands: its picture (a tip's fields), how many canvas pixels
/// each of its pixels takes, and how it combines with a dab; whether it is fixed to the canvas over
/// the whole stroke (at what strength) rather than read by each dab, and how far it is turned.
#[derive(Clone, Debug, PartialEq)]
pub struct LookTexture {
    pub tip: Tip,
    pub scale: f32,
    pub mode: u32,
    pub fixed: Option<f32>,
    pub turn: f32,
}

/// A look's second stroke along the same path: its tips (masks), how they build up and how its
/// coverage combines with the first's (a dual brush's mode).
#[derive(Clone, Debug, PartialEq)]
pub struct SecondLook {
    pub tips: Vec<Tip>,
    pub build: Build,
    pub combine: u32,
}

/// How a brush an engine draws looks, as its load answers it (each app's docs, "Brush engines of
/// its own", say what each part means). The app fits the tips and the texture to its own engine.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub tip_kind: TipKind,
    /// At least one, at most [`MOST_TIPS`].
    pub tips: Vec<Tip>,
    pub build: Build,
    pub blend: Option<u32>,
    pub erases: bool,
    pub texture: Option<LookTexture>,
    pub second: Option<SecondLook>,
    /// Every how many milliseconds its engine is handed the pen while it holds still.
    pub airbrush: Option<f32>,
    /// Its dabs move paint (as a smudge's stamps do).
    pub smudges: bool,
    /// What they pick up is the image as shown, every layer.
    pub from_image: bool,
    /// How big a square of the layer's colours under where a stroke starts it wants (0 none).
    pub under_start: u32,
    /// What its strokes keep with their layer between strokes (a layer store's kind, 0 none; only
    /// with `smudges`).
    pub store: u8,
    /// The stroke's opacity at the opacity slider's least and most (0 and 1 if it doesn't say).
    pub opacity: [f32; 2],
}

/// The look a load answered (`bytes`); none if it doesn't hold up (a tip that doesn't, none, or
/// too many). A texture or a second stroke that doesn't hold up is left out.
pub fn read_look(bytes: &[u8]) -> Option<Look> {
    let tip_kind = match fields(bytes).find(|(f, _)| *f == field::TIP_KIND).and_then(|(_, v)| v.first()) {
        Some(1) => TipKind::Picture,
        Some(2) => TipKind::Lightness,
        Some(3) => TipKind::Gradient,
        _ => TipKind::Mask,
    };
    let mut look = Look {
        tip_kind,
        tips: Vec::new(),
        build: Build::Over,
        blend: None,
        erases: false,
        texture: None,
        second: None,
        airbrush: None,
        smudges: false,
        from_image: false,
        under_start: 0,
        store: 0,
        opacity: [0.0, 1.0],
    };
    for (f, value) in fields(bytes) {
        match f {
            field::OPACITY_RANGE => look.opacity = read_range(value).unwrap_or(look.opacity),
            field::STORE => look.store = value.first().copied().unwrap_or(0),
            field::SMUDGES => look.smudges = value.first() == Some(&1),
            field::FROM_IMAGE => look.from_image = value.first() == Some(&1),
            field::UNDER_START => look.under_start = u32_of(value).unwrap_or(0).min(MOST_UNDER_START),
            field::AIRBRUSH => {
                look.airbrush = f32_of(value).filter(|ms| *ms > 0.0).map(|ms| ms.max(MOST_AIRBRUSH_MS));
            }
            field::TIP => look.tips.push(read_tip(value, tip_kind.channels())?),
            field::BUILD => look.build = read_build(value),
            field::BLEND => look.blend = u32_of(value),
            field::ERASES => look.erases = value.first().is_some_and(|&b| b != 0),
            field::TEXTURE => look.texture = read_texture(value),
            field::SECOND => look.second = read_second(value),
            _ => {}
        }
    }
    if !look.smudges {
        look.store = 0;
    }
    (!look.tips.is_empty() && look.tips.len() <= MOST_TIPS).then_some(look)
}

/// An opacity range: two f32 within 0..1, the least not past the most.
fn read_range(value: &[u8]) -> Option<[f32; 2]> {
    let least = f32_of(value)?;
    let most = f32_of(value.get(4..)?)?;
    ((0.0..=1.0).contains(&least) && (least..=1.0).contains(&most)).then_some([least, most])
}

fn read_second(bytes: &[u8]) -> Option<SecondLook> {
    let mut second = SecondLook { tips: Vec::new(), build: Build::Towards, combine: 1 };
    for (f, value) in fields(bytes) {
        match f {
            field::TIP => second.tips.push(read_tip(value, 1)?),
            field::BUILD => second.build = read_build(value),
            field::SECOND_COMBINE => second.combine = u32_of(value)?,
            _ => {}
        }
    }
    (!second.tips.is_empty() && second.tips.len() <= MOST_TIPS).then_some(second)
}

fn read_texture(bytes: &[u8]) -> Option<LookTexture> {
    let (mut scale, mut mode, mut fixed, mut turn) = (1.0, 1, None, 0.0);
    // its picture's fields are a tip's
    let mut picture = Record::default();
    for (f, value) in fields(bytes) {
        match f {
            field::TIP_WIDTH | field::TIP_HEIGHT | field::TIP_PIXELS => {
                picture.field(f, value);
            }
            field::TEXTURE_SCALE => scale = f32_of(value)?,
            field::TEXTURE_MODE => mode = u32_of(value)?,
            field::TEXTURE_FIXED => fixed = f32_of(value).map(|s| s.clamp(0.0, 1.0)),
            field::TEXTURE_TURN => turn = f32_of(value).unwrap_or(0.0).rem_euclid(std::f32::consts::TAU),
            _ => {}
        }
    }
    let tip = read_tip(&picture.bytes(), 1)?;
    (0.01..=1000.0).contains(&scale).then_some(LookTexture { tip, scale, mode, fixed, turn })
}

/// A stroke starting, as its engine is handed it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Begin {
    /// The app's id for the brush (as its load was handed).
    pub brush: u64,
    /// The colour and the secondary colour, sRGB 0..1.
    pub colour: [f32; 3],
    pub secondary: [f32; 3],
    /// The size the slider asks for, and where it starts for the brush (canvas pixels).
    pub diameter: f32,
    pub start_diameter: f32,
    /// The opacity slider, 0..1.
    pub opacity: f32,
    /// 0 paint, 1 erase, 2 smudge.
    pub tool: u8,
    /// 0 finger, 1 pen, 2 mouse.
    pub pointer: u8,
    pub seed: u32,
    /// How far the canvas is turned on screen (radians).
    pub turn: f32,
    /// The canvas's width and height (canvas pixels).
    pub canvas: [f32; 2],
    /// The colours under where it starts, if its look asks: the square's left and top, its side,
    /// and its pixels (RGBA8, straight, rows from the top, clear off the canvas).
    pub under: Option<(i32, i32, u32, Vec<u8>)>,
}

impl Begin {
    /// The record it is handed as.
    pub fn record(&self) -> Vec<u8> {
        let mut r = Record::default();
        r.field(field::BEGIN_BRUSH, &self.brush.to_le_bytes())
            .floats(field::BEGIN_COLOUR, &self.colour)
            .floats(field::BEGIN_SECONDARY, &self.secondary)
            .floats(field::BEGIN_DIAMETER, &[self.diameter])
            .floats(field::BEGIN_OPACITY, &[self.opacity])
            .field(field::BEGIN_TOOL, &[self.tool])
            .field(field::BEGIN_POINTER, &[self.pointer])
            .field(field::BEGIN_SEED, &self.seed.to_le_bytes())
            .floats(field::BEGIN_TURN, &[self.turn])
            .floats(field::BEGIN_START_DIAMETER, &[self.start_diameter])
            .floats(field::BEGIN_CANVAS, &self.canvas);
        if let Some((left, top, side, pixels)) = &self.under {
            let mut under = Vec::with_capacity(12 + pixels.len());
            under.extend_from_slice(&left.to_le_bytes());
            under.extend_from_slice(&top.to_le_bytes());
            under.extend_from_slice(&side.to_le_bytes());
            under.extend_from_slice(pixels);
            r.field(field::BEGIN_UNDER, &under);
        }
        r.bytes()
    }
}

/// A sample of a stroke as its engine is handed it: where (canvas pixels), the pressure (through
/// the app's pressure curve), tilt, azimuth and roll (radians), and the milliseconds since the
/// stroke's first sample.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
    pub tilt: f32,
    pub azimuth: f32,
    pub roll: f32,
    pub time_ms: f64,
}

/// `samples` as they are handed to an engine, [`SAMPLE_BYTES`] each.
pub fn samples_record(samples: &[Sample]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(samples.len() * SAMPLE_BYTES);
    for s in samples {
        for v in [s.x, s.y, s.pressure, s.tilt, s.azimuth, s.roll] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes.extend_from_slice(&s.time_ms.to_le_bytes());
    }
    bytes
}

/// A dab an engine answered: twenty-four 32-bit words (each app's docs say what each holds and
/// what its flags mean).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dab {
    pub words: [u32; 24],
}

impl Dab {
    /// The dab of `bytes` ([`DAB_BYTES`] of them).
    pub fn of(bytes: &[u8; DAB_BYTES]) -> Dab {
        let mut words = [0_u32; 24];
        for (word, b) in words.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*b);
        }
        Dab { words }
    }

    /// Its word `i` as a float (none past the end: 0).
    pub fn float(&self, i: usize) -> f32 {
        f32::from_bits(self.word(i))
    }

    /// Its word `i` (none past the end: 0).
    pub fn word(&self, i: usize) -> u32 {
        self.words.get(i).copied().unwrap_or(0)
    }

    pub fn x(&self) -> f32 {
        self.float(0)
    }

    pub fn y(&self) -> f32 {
        self.float(1)
    }

    /// The longer side of its tip, canvas pixels.
    pub fn diameter(&self) -> f32 {
        self.float(2)
    }

    pub fn tip(&self) -> u32 {
        self.word(7)
    }

    pub fn flags(&self) -> u32 {
        self.word(8)
    }

    /// Whether it lays nothing but asks the colours under it.
    pub fn asks_under(&self) -> bool {
        self.flags() & flag::TELLS_UNDER != 0
    }
}

/// The dabs in `bytes`, [`DAB_BYTES`] each (a part left over is no dab).
pub fn read_dabs(bytes: &[u8]) -> Vec<Dab> {
    bytes.as_chunks::<DAB_BYTES>().0.iter().map(Dab::of).collect()
}

/// A brush engine's exports in a door copy.
pub struct BrushCalls {
    input: crate::runtime::TypedFunc<i32, i32>,
    out: crate::runtime::TypedFunc<(), i32>,
    import: crate::runtime::TypedFunc<(i32, i32), i32>,
    load: crate::runtime::TypedFunc<(i32, i32), i32>,
    begin: crate::runtime::TypedFunc<i32, i32>,
    add: crate::runtime::TypedFunc<(i32, i32), i32>,
    end: crate::runtime::TypedFunc<i32, i32>,
    under: Option<crate::runtime::TypedFunc<(i32, i32), i32>>,
}

impl BrushCalls {
    /// `copy`'s brush engine exports, if it has them all (`brush_under` may be left out).
    pub fn of<T: 'static>(copy: &mut DoorCopy<T>) -> Option<BrushCalls> {
        Some(BrushCalls {
            input: copy.func(IN)?,
            out: copy.func(OUT)?,
            import: copy.func(IMPORT)?,
            load: copy.func(LOAD)?,
            begin: copy.func(BEGIN)?,
            add: copy.func(ADD)?,
            end: copy.func(END)?,
            under: copy.func(UNDER),
        })
    }

    /// `bytes` written where its next call takes what it is handed: their length.
    fn hand<T: 'static>(
        &self,
        copy: &mut DoorCopy<T>,
        bytes: &[u8],
        left: &mut u64,
        until: Instant,
    ) -> Result<i32, Stop> {
        let len = i32::try_from(bytes.len()).map_err(|_| Stop::Nonsense)?;
        let at = copy.call_long(&self.input, len, left, until)?;
        if !copy.write(at, bytes) {
            return Err(Stop::Nonsense);
        }
        Ok(len)
    }

    /// The `len` bytes it answered, at most `most`.
    fn answer<T: 'static>(
        &self,
        copy: &mut DoorCopy<T>,
        len: i32,
        most: usize,
        left: &mut u64,
        until: Instant,
    ) -> Result<Vec<u8>, Stop> {
        let len = usize::try_from(len).map_err(|_| Stop::Nonsense)?;
        if len > most {
            return Err(Stop::Nonsense);
        }
        if len == 0 {
            return Ok(Vec::new());
        }
        let at = copy.call_long(&self.out, (), left, until)?;
        copy.read(at, len).ok_or(Stop::Nonsense)
    }

    /// The brushes engine `engine` (its place) makes of the file `record` ([`file_record`]), within
    /// `steps` and `time`, as its answer ([`read_made`] reads it).
    pub fn import<T: 'static>(
        &self,
        copy: &mut DoorCopy<T>,
        engine: usize,
        record: &[u8],
        (steps, time): (u64, Duration),
    ) -> Result<Vec<u8>, Stop> {
        let (mut left, until) = (steps, Instant::now() + time);
        let len = self.hand(copy, record, &mut left, until)?;
        let engine = i32::try_from(engine).map_err(|_| Stop::Nonsense)?;
        let made = copy.call_long(&self.import, (engine, len), &mut left, until)?;
        self.answer(copy, made, MOST_MADE, &mut left, until)
    }

    /// How a brush engine `engine` made looks (`record`, a [`load_record`]), as its answer
    /// ([`read_look`] reads it); none if it refuses the data. Empty if the app held its look.
    pub fn load<T: 'static>(
        &self,
        copy: &mut DoorCopy<T>,
        engine: usize,
        record: &[u8],
    ) -> Result<Option<Vec<u8>>, Stop> {
        let (mut left, until) = (LOAD_FUEL, Instant::now() + MOST_LOAD_TIME);
        let len = self.hand(copy, record, &mut left, until)?;
        let engine = i32::try_from(engine).map_err(|_| Stop::Nonsense)?;
        let look = copy.call_long(&self.load, (engine, len), &mut left, until)?;
        if look < 0 {
            return Ok(None);
        }
        self.answer(copy, look, MOST_LOOK, &mut left, until).map(Some)
    }

    /// A stroke started (`begin`'s record): its number, or none if its brush must be loaded first.
    pub fn begin<T: 'static>(&self, copy: &mut DoorCopy<T>, begin: &[u8]) -> Result<Option<i32>, Stop> {
        let (mut left, until) = (DAB_FUEL, Instant::now() + MOST_DAB_TIME);
        let len = self.hand(copy, begin, &mut left, until)?;
        match copy.call_long(&self.begin, len, &mut left, until)? {
            -1 => Ok(None),
            number if number >= 0 => Ok(Some(number)),
            _ => Err(Stop::Nonsense),
        }
    }

    /// The dabs stroke `stroke`'s `samples` (a [`samples_record`]) lay.
    pub fn add<T: 'static>(&self, copy: &mut DoorCopy<T>, stroke: i32, samples: &[u8]) -> Result<Vec<Dab>, Stop> {
        let (mut left, until) = (DAB_FUEL, Instant::now() + MOST_DAB_TIME);
        let len = self.hand(copy, samples, &mut left, until)?;
        let count = copy.call_long(&self.add, (stroke, len), &mut left, until)?;
        self.dabs(copy, count, &mut left, until)
    }

    /// Stroke `stroke` handed the colours under the dabs it asked about (four f32 each), if it takes
    /// them.
    pub fn under<T: 'static>(&self, copy: &mut DoorCopy<T>, stroke: i32, colours: &[u8]) -> Result<(), Stop> {
        let Some(under) = &self.under else { return Ok(()) };
        let (mut left, until) = (DAB_FUEL, Instant::now() + MOST_DAB_TIME);
        let len = self.hand(copy, colours, &mut left, until)?;
        copy.call_long(under, (stroke, len), &mut left, until).map(|_| ())
    }

    /// The dabs stroke `stroke` lays as it ends.
    pub fn end<T: 'static>(&self, copy: &mut DoorCopy<T>, stroke: i32) -> Result<Vec<Dab>, Stop> {
        let (mut left, until) = (DAB_FUEL, Instant::now() + MOST_DAB_TIME);
        let count = copy.call_long(&self.end, stroke, &mut left, until)?;
        self.dabs(copy, count, &mut left, until)
    }

    fn dabs<T: 'static>(
        &self,
        copy: &mut DoorCopy<T>,
        count: i32,
        left: &mut u64,
        until: Instant,
    ) -> Result<Vec<Dab>, Stop> {
        let count = usize::try_from(count).map_err(|_| Stop::Nonsense)?;
        if count > MOST_DABS {
            return Err(Stop::Nonsense);
        }
        let len = i32::try_from(count * DAB_BYTES).map_err(|_| Stop::Nonsense)?;
        Ok(read_dabs(&self.answer(copy, len, MOST_DABS * DAB_BYTES, left, until)?))
    }
}

#[cfg(test)]
mod tests;
