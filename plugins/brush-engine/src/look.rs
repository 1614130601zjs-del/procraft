//! Loading: a brush's data (its own `.brush` file) read into ProCraft's brush as ProCraft reads it,
//! and how it looks to the app: its shape as a tip, its grain as a texture, its dual brush's second
//! as a second stroke, how its stamps build up and its blend. And each stamp ProCraft's stroke
//! builder makes, as the dab the app lays (see [`Mapping`]).

use procraft_engine::brush::{
    Brush, FULL_GRAIN_MOST, FullGrain, GrainFile, GrainMode, Rendering, ShapeFile, Source, StockImage, StockImages,
};
use procraft_engine::brushfile::{self, BrushFile, Texture};
use procraft_engine::curve::Curve;
use procraft_engine::stroke::{Stamp, Tint};
use procraft_engine::textures::{TEXTURE_SIZE, shape};

use crate::rec::Record;
use crate::stock;

/// A brush read to draw: ProCraft's brush, as its file made it.
pub struct Loaded {
    pub brush: Brush,
}

/// The brush in `data` (a `.brush` file), read as ProCraft reads it; none if it isn't one. Its
/// pictures are made grey only if `pictures` (for its look: drawing needs only its settings, and
/// whether it has a shape and grain at all).
pub fn load(data: &[u8], pictures: bool) -> Option<Loaded> {
    let file = brushfile::read(data)?;
    Some(Loaded { brush: brush_of(&file, pictures) })
}

/// The brush a file holds, as ProCraft makes it of one (its `brush_files::brush_from`): every
/// setting and curve the file has, its shape and grain made grey (or our stand-ins for the stock
/// ones it names), its dual brush's second likewise. Without `pictures`, a picture the file
/// carries stands as a blank one of its own (what drawing reads of it is only that it is there).
pub fn brush_of(file: &BrushFile, pictures: bool) -> Brush {
    // only the curves the file has (a control without one doesn't follow the pressure)
    let mut b = Brush { name: file.name.clone(), pressure_curves: Default::default(), ..Brush::round_pen() };
    let (image, source, hardness, full) = shape_for(&file.shape, pictures);
    b.shape.image = image;
    b.shape_file = source.as_ref().zip(full).map(|(s, full)| ShapeFile { source: s.id, full });
    b.shape.source = source;
    if let Some(h) = hardness {
        b.hardness = h;
    }
    for (key, value) in &file.settings {
        b.set_setting(key, *value);
    }
    brushfile::set_sizes(&mut b, file.max_size, file.min_size);
    b.shape.rotation = file.shape_angle;
    for (points, curve) in [(&file.size_curve, &mut b.size_curve), (&file.opacity_curve, &mut b.opacity_curve)] {
        if let Some(points) = points {
            *curve = Curve::new(points);
        }
    }
    if let Some(points) = &file.pressure_curve {
        b.pressure_curve = Curve::new(points);
    }
    for (kind, points) in &file.pressure_curves {
        b.pressure_curves.set(*kind, Some(Curve::new(points)));
    }
    b.notches = file.notches.clone();
    b.sliders = file.sliders;
    b.secondary = file.secondary.as_deref().map(|second| Box::new(brush_of(second, pictures)));
    let (image, source, grain_file) = grain_for(&file.grain, file.thumbnail.as_deref(), pictures);
    b.grain.image = image;
    b.grain_file = grain_file;
    b.grain.source = source;
    let stock = |t: &Texture| match t {
        Texture::Stock { name, inverted } => Some(StockImage { name: name.clone(), inverted: *inverted }),
        _ => None,
    };
    b.stock = StockImages {
        shape: stock(&file.shape),
        grain: stock(&file.grain),
        metallic: stock(&file.metallic),
        roughness: stock(&file.roughness),
    };
    b
}

/// The side of the square a picture `longest` pixels across is kept in (as ProCraft keeps a brush
/// file's own: as much of it as it keeps of any, never less than a source holds).
fn picture_side(longest: usize) -> usize {
    longest.next_power_of_two().clamp(TEXTURE_SIZE, FULL_GRAIN_MOST)
}

/// A brush file's picture `bytes` made grey: a source, and the picture at more than a source holds
/// if it has more; and its width. Without `pictures`, a blank source of its own (by its bytes).
fn grey(bytes: &[u8], inverted: bool, pictures: bool) -> Option<(Source, Option<FullGrain>, u32)> {
    if !pictures {
        // known by its bytes, as different pictures are told apart (nothing reads its pixels)
        let id =
            bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        let source = Source::drawn_later(id ^ u64::from(inverted), procraft_engine::brush::Pixels::later(|| None));
        let width = png_width(bytes).unwrap_or(TEXTURE_SIZE as u32);
        return Some((source, None, width));
    }
    let rgba = crate::utilities::decode_image(bytes)?;
    let source = Source::new(rgba.grey_square(inverted, TEXTURE_SIZE))?;
    let longest = rgba.width.max(rgba.height) as usize;
    let full = (longest > TEXTURE_SIZE)
        .then(|| picture_side(longest))
        .and_then(|side| FullGrain::new(side as u32, rgba.grey_square(inverted, side)));
    Some((source, full, rgba.width))
}

/// A PNG's width, from its header.
fn png_width(bytes: &[u8]) -> Option<u32> {
    (bytes.get(..8)? == b"\x89PNG\r\n\x1a\n").then_some(())?;
    Some(u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?))
}

/// The shape for a file's: its image (and its full picture), or our stand-in, or the round tip at a
/// hardness (ProCraft's `shape_for`).
fn shape_for(t: &Texture, pictures: bool) -> (Option<u32>, Option<Source>, Option<f32>, Option<FullGrain>) {
    match t {
        Texture::None => (None, None, None, None),
        Texture::Image { bytes, inverted } => match grey(bytes, *inverted, pictures) {
            Some((s, full, _)) => (None, Some(s), None, full),
            None => (Some(shape::GRAINY_DISC), None, None, None),
        },
        Texture::Stock { name, inverted } => {
            let (i, s, h) = stock::drawn_shape(&stock::shape_stand_in(name, *inverted));
            (i, s, h, None)
        }
        Texture::Drawn(s) => {
            let (i, s, h) = stock::drawn_shape(s);
            (i, s, h, None)
        }
    }
}

/// The grain for a file's: its image (with what its file gives it), or our stand-in; the blank
/// grain for none (ProCraft's `grain_for`).
fn grain_for(t: &Texture, preview: Option<&[u8]>, pictures: bool) -> (Option<u32>, Option<Source>, Option<GrainFile>) {
    let plain = |(i, s): (Option<u32>, Option<Source>)| (i, s, None);
    match t {
        Texture::None => plain(stock::blank_grain(false)),
        Texture::Image { bytes, inverted } => match grey(bytes, *inverted, pictures) {
            Some((s, full, width)) => {
                let file = GrainFile { source: s.id, width, full };
                (None, Some(s), Some(file))
            }
            None => plain(stock::blank_grain(*inverted)),
        },
        Texture::Stock { name, inverted } => {
            plain(stock::drawn_grain(&stock::grain_stand_in(name, *inverted, preview)))
        }
        Texture::Drawn(s) => plain(stock::drawn_grain(s)),
    }
}

/// How a brush's grain is read by each dab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grain {
    None,
    /// Fixed to the canvas, over the whole stroke: read where each dab lands.
    Fixed,
    /// Each stamp its own patch, as ProCraft's stamps say where.
    Moving,
}

/// What a stroke's stamps become as dabs: the colours (sRGB 0..1), how they build up, the grain's
/// way and depth, whether its tip is the round one (and how hard), and whether they are the second
/// stroke's.
#[derive(Clone, Copy, Debug)]
pub struct Mapping {
    pub colour: [f32; 3],
    pub secondary: [f32; 3],
    pub rendering: Rendering,
    pub grain: Grain,
    pub grain_depth: f32,
    pub round: Option<f32>,
    pub second: bool,
}

impl Mapping {
    /// The mapping for a stroke of `brush` in `colour` and `secondary`.
    pub fn of(brush: &Brush, colour: [f32; 3], secondary: [f32; 3], second: bool) -> Mapping {
        Mapping {
            colour,
            secondary,
            rendering: brush.rendering,
            grain: grain_way(brush),
            grain_depth: brush.grain.depth.clamp(0.0, 1.0),
            round: brush.round_tip().then_some(brush.hardness),
            second,
        }
    }
}

/// How `brush`'s grain is read (as ProCraft's GPU reads it): none without a picture or depth.
fn grain_way(brush: &Brush) -> Grain {
    let has = (brush.grain.image.is_some() || brush.grain.source.is_some()) && brush.grain.depth > 0.0;
    match brush.grain.mode {
        _ if !has => Grain::None,
        GrainMode::Texturized if !brush.grain_each_stamp() => Grain::Fixed,
        _ => Grain::Moving,
    }
}

/// The dab's flags (the brush engine door's).
const FLIP_ACROSS: u32 = 1;
const FLIP_DOWN: u32 = 2;
const OWN_COLOUR: u32 = 4;
const FOR_SECOND: u32 = 8;

/// The round tip's reach past its radius `r` at its hardness: (scale, growth), its drawn radius
/// scale·r + growth (as ProCraft's GPU draws it).
fn round_tip_reach(hardness: f32, r: f32) -> (f32, f32) {
    let t = if hardness.is_finite() { ((hardness - 0.75) / 0.2).clamp(0.0, 1.0) } else { 1.0 };
    let small = 1.0 - t * (0.45 - 0.14 * r).max(0.0);
    (1.096 + (0.971 - 1.096) * t, (0.36 + (0.735 - 0.36) * t) * small)
}

/// The colour `c` tinted by `t`, as ProCraft's stamp shader tints it.
fn tinted(c: [f32; 3], t: Tint) -> [f32; 3] {
    let [keep_s, add_s] = t.saturation;
    let [keep_b, add_b] = t.brightness;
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
    let saturation = (saturation * keep_s + add_s).clamp(0.0, 1.0);
    let brightness = (high * keep_b + add_b).clamp(0.0, 1.0);
    [5.0, 3.0, 1.0].map(|n: f32| {
        let k = (hue + n / 6.0).rem_euclid(1.0) * 6.0;
        brightness - brightness * saturation * k.min(4.0 - k).clamp(0.0, 1.0)
    })
}

/// A stamp of ProCraft's stroke builder as the dab the app lays (twenty-four words, as the brush
/// engine door's docs say): its place and size (the round tip's as far as ProCraft draws it), turn,
/// squash, opacity and flow as its stroke builds up, mirroring, its colour where it moves from the
/// stroke's (its tint and secondary colour mixed in as ProCraft's shader does), and where and how
/// strongly it reads the texture; and its threshold.
pub fn dab_of_stamp(s: &Stamp, m: &Mapping) -> [u32; 24] {
    let mut w = [0_u32; 24];
    let put = |w: &mut [u32; 24], i: usize, v: f32| {
        if let Some(word) = w.get_mut(i) {
            *word = v.to_bits();
        }
    };
    put(&mut w, 0, s.center.x);
    put(&mut w, 1, s.center.y);
    // its width across and height down its turn: the longer is the dab's diameter
    let radius = match m.round {
        Some(hardness) => {
            let taper = if s.taper.is_finite() { s.taper.clamp(0.0, 1.0) } else { 1.0 };
            let r = s.radius.max(0.0);
            let (scale, growth) = round_tip_reach(hardness, if taper > 0.0 { r / taper } else { r });
            r * scale + growth * taper
        }
        None => s.radius,
    };
    let roundness = if s.roundness.is_finite() { s.roundness.max(0.05) } else { 1.0 };
    let (diameter, squash, angle) = if roundness > 1.0 {
        // taller than wide: its height the diameter, squashed across a turn a quarter on
        (2.0 * radius * roundness, 1.0 / roundness, s.angle + std::f32::consts::FRAC_PI_2)
    } else {
        (2.0 * radius, roundness, s.angle)
    };
    put(&mut w, 2, diameter);
    put(&mut w, 3, angle);
    put(&mut w, 4, squash);
    let alpha = s.alpha.clamp(0.0, 1.0);
    let (opacity, flow) = match m.rendering {
        Rendering::Capped => (s.transfer.clamp(0.0, 1.0), alpha),
        Rendering::Gradual => (s.over_alpha(), 1.0),
        Rendering::BuildUp | Rendering::Strongest => (alpha, 1.0),
    };
    put(&mut w, 5, opacity);
    put(&mut w, 6, flow);
    let mut flags = 0;
    if s.flip[0] {
        flags |= FLIP_ACROSS;
    }
    if s.flip[1] {
        flags |= FLIP_DOWN;
    }
    if m.second {
        flags |= FOR_SECOND;
    }
    // its own colour, where its tint or the secondary colour moves it from the stroke's
    let share = if s.secondary.is_finite() { s.secondary.clamp(0.0, 1.0) } else { 0.0 };
    if s.tint != Tint::NONE || share > 0.0 {
        let [r, g, b] = tinted(m.colour, s.tint);
        let towards = |from: f32, to: f32| from + (to - from) * share;
        let own = [towards(r, m.secondary[0]), towards(g, m.secondary[1]), towards(b, m.secondary[2])];
        flags |= OWN_COLOUR;
        put(&mut w, 9, own[0]);
        put(&mut w, 10, own[1]);
        put(&mut w, 11, own[2]);
    }
    if let Some(word) = w.get_mut(7) {
        *word = s.tip;
    }
    if let Some(word) = w.get_mut(8) {
        *word = flags;
    }
    // the texture: fixed to the canvas, read where the dab lands at the brush's depth; moving, read
    // where the stamp says (its own tile's patch, taken at the stroke's tile) at its own depth
    let (strength, shift) = match m.grain {
        Grain::None => (0.0, [0.0; 2]),
        Grain::Fixed => (m.grain_depth, [0.0; 2]),
        Grain::Moving => {
            let size = if s.grain_size.is_finite() && s.grain_size > 1e-3 { s.grain_size } else { 1.0 };
            let at = [s.grain_offset.x / size - s.center.x, s.grain_offset.y / size - s.center.y];
            ((m.grain_depth * s.grain_depth).clamp(0.0, 1.0), at)
        }
    };
    put(&mut w, 12, strength);
    put(&mut w, 13, shift[0]);
    put(&mut w, 14, shift[1]);
    put(&mut w, 15, if s.lightness.is_finite() { s.lightness.clamp(0.0, 1.0) } else { 1.0 });
    put(&mut w, 16, s.threshold[0]);
    put(&mut w, 17, s.threshold[1]);
    w
}

/// The look's field ids (the brush engine door's).
mod field {
    pub const TIP: u16 = 1;
    pub const TIP_WIDTH: u16 = 1;
    pub const TIP_HEIGHT: u16 = 2;
    pub const TIP_PIXELS: u16 = 3;
    pub const BUILD: u16 = 2;
    pub const BLEND: u16 = 3;
    pub const TEXTURE: u16 = 5;
    pub const TEXTURE_SCALE: u16 = 4;
    pub const TEXTURE_MODE: u16 = 5;
    /// The texture is fixed to the canvas, over the whole stroke as its dabs build it, at this
    /// strength (f32), and turned this far (f32 radians).
    pub const TEXTURE_FIXED: u16 = 6;
    pub const TEXTURE_TURN: u16 = 7;
    pub const SECOND: u16 = 6;
    pub const SECOND_COMBINE: u16 = 3;
    /// How the opacity slider sets the stroke's opacity: from the least to the most (two f32).
    pub const OPACITY_RANGE: u16 = 13;
}

/// How a stroke of `rendering` builds up, as the look says it.
fn build_of(rendering: Rendering) -> u8 {
    match rendering {
        Rendering::BuildUp => 0,
        Rendering::Capped => 1,
        Rendering::Strongest => 2,
        Rendering::Gradual => 3,
    }
}

/// A tip of `side` square grey `pixels`, as the look's field holds it.
fn tip(side: usize, pixels: &[u8]) -> Vec<u8> {
    let mut r = Record::new();
    r.word(field::TIP_WIDTH, side as u32).word(field::TIP_HEIGHT, side as u32).field(field::TIP_PIXELS, pixels);
    r.bytes()
}

/// The round tip at `hardness`, `side` square, as ProCraft's GPU draws it filling the dab: its
/// falloff from the hardness's share of the radius out to the rim.
fn round_tip(hardness: f32, side: usize) -> Vec<u8> {
    let h = hardness.clamp(0.0, 0.999);
    let half = side as f32 / 2.0;
    (0..side * side)
        .map(|i| {
            let (x, y) = ((i % side) as f32 + 0.5 - half, (i / side) as f32 + 0.5 - half);
            let d = (x * x + y * y).sqrt() / half;
            let t = ((d - h) / (1.0 - h)).clamp(0.0, 1.0);
            let soft = 1.0 - t * t * (3.0 - 2.0 * t);
            (soft * 255.0).round() as u8
        })
        .collect()
}

/// A brush's shape as its tip: its file's picture at its own size (as far as ProCraft keeps it),
/// else its source, else our shape, else the round tip; and the side.
fn shape_tip(b: &Brush) -> (usize, Vec<u8>) {
    if let Some(full) = b.shape_file_now().map(|f| &f.full)
        && let Some(pixels) = &full.pixels
    {
        return (full.side as usize, pixels.to_vec());
    }
    if let Some(s) = &b.shape.source {
        // a stand-in drawn sharper, where it is drawn bigger
        let most = s.pixels.most_side().min(FULL_GRAIN_MOST);
        if most > TEXTURE_SIZE
            && let Some(sharper) = s.pixels.sharper(most)
        {
            return (most, sharper);
        }
        return (TEXTURE_SIZE, s.pixels.to_vec());
    }
    if let Some(pixels) = b.shape.image.and_then(|i| procraft_engine::textures::shape_at(i, TEXTURE_SIZE)) {
        return (TEXTURE_SIZE, pixels);
    }
    (TEXTURE_SIZE, round_tip(b.hardness, TEXTURE_SIZE))
}

/// A brush's grain as its texture's picture: its file's at its own size, else its source, else our
/// grain; its brightness and contrast in it (as ProCraft's shader takes them); and the side.
fn grain_picture(b: &Brush) -> Option<(usize, Vec<u8>)> {
    let (side, mut pixels) = if let Some(full) = b.grain_file_now().and_then(|f| f.full.as_ref())
        && let Some(pixels) = &full.pixels
    {
        (full.side as usize, pixels.to_vec())
    } else if let Some(s) = &b.grain.source {
        (TEXTURE_SIZE, s.pixels.to_vec())
    } else {
        (TEXTURE_SIZE, b.grain.image.and_then(|i| procraft_engine::textures::grain_at(i, TEXTURE_SIZE))?)
    };
    let brightness = b.setting("grain_brightness").clamp(-1.0, 1.0);
    let contrast = b.setting("grain_contrast").clamp(-1.0, 1.0);
    if brightness != 0.0 || contrast != 0.0 {
        for v in &mut pixels {
            let raw = f32::from(*v) / 255.0;
            let g = ((raw - 0.5) * (1.0 + contrast) + 0.5 + brightness).clamp(0.0, 1.0);
            *v = (g * 255.0).round() as u8;
        }
    }
    Some((side, pixels))
}

impl Loaded {
    /// How the brush looks, as a load answers it: its shape as its tip, how its stamps build up,
    /// its blend mode, its grain as a texture (fixed to the canvas or moving, turned, its brightness
    /// and contrast in it), its dual brush's second as a second stroke, and how its opacity slider
    /// sets the stroke's opacity.
    pub fn look(&self) -> Vec<u8> {
        let b = &self.brush;
        let mut r = Record::new();
        let (side, pixels) = shape_tip(b);
        r.field(field::TIP, &tip(side, &pixels));
        r.byte(field::BUILD, build_of(b.rendering));
        r.word(
            field::BLEND,
            b.setting("blend_mode").round().clamp(0.0, procraft_engine::brush::BRUSH_BEHIND as f32) as u32,
        );
        if grain_way(b) != Grain::None
            && let Some((side, pixels)) = grain_picture(b)
        {
            let mut t = Record::new();
            t.word(field::TIP_WIDTH, side as u32)
                .word(field::TIP_HEIGHT, side as u32)
                .field(field::TIP_PIXELS, &pixels)
                .real(field::TEXTURE_SCALE, b.grain_tile().max(1.0) / side as f32)
                .word(field::TEXTURE_MODE, b.setting("grain_blend").round().clamp(0.0, 28.0) as u32);
            if grain_way(b) == Grain::Fixed {
                t.real(field::TEXTURE_FIXED, b.grain.depth.clamp(0.0, 1.0));
            }
            let turn = b.setting("grain_turn").clamp(-1.0, 1.0) * std::f32::consts::PI;
            if turn != 0.0 {
                t.real(field::TEXTURE_TURN, turn);
            }
            r.field(field::TEXTURE, &t.bytes());
        }
        // a dual brush's second, drawn apart as coverage alone and combined with the first
        if let Some(second) = b.secondary.as_deref() {
            let second = second.clone().as_second();
            let (side, pixels) = shape_tip(&second);
            let mut s = Record::new();
            s.field(field::TIP, &tip(side, &pixels))
                .byte(field::BUILD, build_of(second.rendering))
                .word(field::SECOND_COMBINE, b.setting("dual_blend").round().max(0.0) as u32);
            r.field(field::SECOND, &s.bytes());
        }
        // a blending brush's opacity slider lightens its stamps (the engine does that), its stroke
        // whole; any other's sets the stroke's opacity within the brush's range
        let (least, most) = if b.blends() { (1.0, 1.0) } else { (b.min_opacity, b.max_opacity) };
        if (least, most) != (0.0, 1.0) {
            let mut range = Vec::with_capacity(8);
            range.extend_from_slice(&least.to_le_bytes());
            range.extend_from_slice(&most.to_le_bytes());
            r.field(field::OPACITY_RANGE, &range);
        }
        r.bytes()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A grey PNG `side` square of `value`.
    pub fn png(side: u32, value: u8) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, side, side);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![value; (side * side) as usize]).unwrap();
        writer.finish().unwrap();
        out
    }

    /// Pictures for writing a brush file in tests.
    pub fn pictures() -> brushfile::Pictures<'static> {
        static SHAPE: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| png(64, 200));
        static THUMB: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| png(8, 0));
        brushfile::Pictures {
            shape_png: &SHAPE,
            grain_png: None,
            metallic_png: None,
            roughness_png: None,
            thumbnail_png: &THUMB,
            author_png: None,
            signature_png: None,
            secondary: None,
        }
    }

    #[test]
    fn a_stamp_becomes_a_dab_as_its_stroke_builds_up() {
        let mut s = Stamp::round(procraft_engine::geom::Vec2::new(10.0, 20.0), 4.0, 0.5);
        s.transfer = 0.8;
        s.roundness = 0.5;
        let m = Mapping {
            colour: [1.0, 0.0, 0.0],
            secondary: [1.0; 3],
            rendering: Rendering::Capped,
            grain: Grain::None,
            grain_depth: 0.0,
            round: None,
            second: false,
        };
        let w = dab_of_stamp(&s, &m);
        let f = |i: usize| f32::from_bits(w[i]);
        assert_eq!((f(0), f(1), f(2), f(4), f(5), f(6)), (10.0, 20.0, 8.0, 0.5, 0.8, 0.5));
        assert_eq!(w[8], 0);
        // a tint makes it its own colour
        s.tint = Tint { hue: 0.0, saturation: [1.0, 0.0], brightness: [0.5, 0.0] };
        let w = dab_of_stamp(&s, &Mapping { rendering: Rendering::BuildUp, ..m });
        assert_eq!(w[8], OWN_COLOUR);
        assert_eq!([w[9], w[10], w[11]].map(f32::from_bits), [0.5, 0.0, 0.0]);
        assert_eq!(f32::from_bits(w[5]), 0.5);
    }
}
