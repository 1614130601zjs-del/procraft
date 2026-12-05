//! The brush cursor as the system's own pointer while it hovers the canvas: its outline with its
//! light edge, its hover fill and the fine cross, made into a picture the system moves with the
//! pointer itself. Drawn by the frame, the outline went only as fast as frames came, and a frame
//! the canvas held left it behind, frozen or gone. The picture is made once for each look (the
//! brush's shape, size, zoom and turn, and the colours) and kept by it; the pointer is at the
//! brush's middle. Past [`MOST_SIDE`] the frame draws the outline as before, the pointer a fine
//! cross that never waits on it.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use egui::{Color32, Pos2, Rect, Stroke, Vec2, vec2};
use winit::event_loop::ActiveEventLoop;
use winit::window::{CustomCursor, Window};

/// The largest picture the system's pointer is given, pixels a side (as large as Windows shows
/// one); a larger outline is drawn by the frame.
pub const MOST_SIDE: u32 = 256;
/// The brush cursor's light edge, how wide (points): beside its line, outside it.
pub const EDGE: f32 = 1.0;
/// The fine cross's arms, how long from its middle (points), and its widest line.
const CROSS_ARM: f32 = 7.0;
const CROSS_WIDTH: f32 = 3.0;
/// Pictures kept at most: past it, all go and are made again as they are needed.
const MOST_KEPT: usize = 64;
/// Turns closer than this (radians) share a picture.
const TURN_STEP: f32 = std::f32::consts::PI / 180.0;
/// The most a circle's sides stray from it (pixels).
const CIRCLE_STRAY: f32 = 0.02;

/// The brush's stamp filling the outline while it hovers (its Hover fill).
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    /// `side` x `side` coverage, 0..255.
    pub stamp: Vec<u8>,
    pub side: usize,
    /// What it was made from (see [`crate::chrome::stamp_key`]).
    pub key: u64,
    /// How strongly the brush paints, 0..1.
    pub strength: f32,
    /// How big it is, of the outline, 0..1.
    pub size: f32,
}

/// What the hover cursor shows: everything its picture is made from, none of it where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// The brush's own shape, loops of x, y in brush diameters (none: the round tip's circle).
    pub shape: Vec<Vec<f32>>,
    /// The outline's radius (points).
    pub radius: f32,
    /// How much the shape is turned, radians clockwise.
    pub turn: f32,
    /// How the outline is drawn: 0 not at all, 1 contrasting lines, 2 the colour.
    pub lines: i32,
    /// The paint colour.
    pub colour: Color32,
    pub fill: Option<Fill>,
    /// The fine cross at the middle.
    pub cross: bool,
    /// The picture's pixels a point.
    pub scale: f32,
}

/// A picture for the system's pointer.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// `side` x `side` pixels, RGBA, not premultiplied.
    pub rgba: Vec<u8>,
    pub side: u32,
    /// The pixel the pointer is at, across and down: its middle is the brush's.
    pub hot: u32,
}

/// The brush cursor's lines for an outline drawn `lines` way (1 contrasting, 2 in the paint colour
/// `colour`): the light edge under, run just outside the line, and the line over it.
pub fn strokes(lines: i32, colour: Color32) -> (Stroke, Stroke) {
    match lines {
        2 => (Stroke::new(EDGE, Color32::from_white_alpha(0x99)), Stroke::new(1.5, colour)),
        _ => (Stroke::new(EDGE, Color32::WHITE), Stroke::new(1.0, Color32::BLACK)),
    }
}

impl Look {
    /// The fine cross alone.
    pub fn cross(scale: f32) -> Look {
        Look {
            shape: Vec::new(),
            radius: 0.0,
            turn: 0.0,
            lines: 0,
            colour: Color32::BLACK,
            fill: None,
            cross: true,
            scale,
        }
    }

    /// How far from its middle the picture reaches (points).
    pub fn reach(&self) -> f32 {
        let mut reach = 0.0f32;
        if self.lines != 0 {
            let far = if self.shape.is_empty() {
                0.5
            } else {
                self.shape.iter().flat_map(|r| r.as_chunks::<2>().0).map(|&[x, y]| x.hypot(y)).fold(0.0, f32::max)
            };
            let (under, over) = strokes(self.lines, self.colour);
            // the edge's corners reach out at most twice as far as its sides (`cursor_edge`)
            let out = (under.width + over.width) / 2.0;
            reach = reach.max(far * 2.0 * self.radius + 2.0 * out + under.width.max(over.width) / 2.0);
        }
        if let Some(fill) = &self.fill {
            reach = reach.max(self.radius * fill.size * std::f32::consts::SQRT_2);
        }
        if self.cross {
            reach = reach.max(CROSS_ARM + CROSS_WIDTH / 2.0);
        }
        reach
    }

    /// The picture's side (pixels): odd, the brush's middle in its middle pixel's, two to spare round it.
    pub fn side(&self) -> u32 {
        let half = (self.reach() * self.scale).ceil();
        if half.is_finite() { 2 * (half.clamp(0.0, (u32::MAX / 4) as f32) as u32 + 2) + 1 } else { u32::MAX }
    }

    /// Whether the system's pointer can show it.
    pub fn fits(&self) -> bool {
        self.side() <= MOST_SIDE && self.scale > 0.0
    }

    /// Whether which way it is turned shows: a round tip's circle looks the same any way round.
    fn turned(&self) -> bool {
        (self.lines != 0 && !self.shape.is_empty()) || self.fill.is_some()
    }

    /// Its turn as the picture has it, to the nearest [`TURN_STEP`].
    fn turn_step(&self) -> i64 {
        if self.turned() && self.turn.is_finite() {
            ((self.turn / TURN_STEP).round() as i64).rem_euclid(360)
        } else {
            0
        }
    }

    /// Its radius as the picture has it, to a quarter pixel.
    fn radius_step(&self) -> i64 {
        (self.radius * self.scale * 4.0).round() as i64
    }

    /// What the picture is kept by: the same for looks that make the same picture.
    pub fn key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        ((self.scale * 100.0).round() as i64).hash(&mut h);
        (self.cross, self.lines).hash(&mut h);
        if self.lines != 0 || self.fill.is_some() {
            self.radius_step().hash(&mut h);
        }
        if self.lines != 0 {
            self.shape.len().hash(&mut h);
            for ring in &self.shape {
                ring.len().hash(&mut h);
                ring.iter().for_each(|v| v.to_bits().hash(&mut h));
            }
        }
        if self.lines == 2 || self.fill.is_some() {
            self.colour.to_array().hash(&mut h);
        }
        if let Some(fill) = &self.fill {
            (fill.key, fill.side, (fill.strength * 255.0).round() as i64, (fill.size * 256.0).round() as i64)
                .hash(&mut h);
        }
        self.turn_step().hash(&mut h);
        h.finish()
    }
}

/// The picture of `look`, as the frame draws it; none if it is too big for the system's pointer.
pub fn picture(look: &Look) -> Option<Picture> {
    if !look.fits() {
        return None;
    }
    let side = look.side();
    let hot = side / 2;
    let n = side as usize;
    let mut paint = Paint { side: n, px: vec![[0.0; 4]; n * n] };
    let centre = hot as f32 + 0.5;
    let s = look.scale;
    // the radius (points) as the key has it
    let r = look.radius_step() as f32 / 4.0 / s;
    let (sin, cos) = (look.turn_step() as f32 * TURN_STEP).sin_cos();
    // a point `x`, `y` pixels from the middle, turned as the stamps are
    let place = |x: f32, y: f32| (centre + x * cos - y * sin, centre + x * sin + y * cos);
    if let Some(fill) = look.fill.as_ref().filter(|f| f.stamp.len() >= f.side * f.side && f.side >= 2) {
        let tint = premultiplied(look.colour.gamma_multiply(fill.strength.clamp(0.0, 1.0)));
        let half = r * fill.size * s;
        if half > 0.0 {
            paint.fill(fill, tint, half, (sin, cos), centre);
        }
    }
    if look.lines != 0 {
        let (under, over) = strokes(look.lines, look.colour);
        let out = (under.width + over.width) / 2.0;
        let loops = if look.shape.is_empty() { vec![circle(r * s)] } else { look.shape.clone() };
        let edges = procraft_core::outline_edges(loops.clone());
        for (stroke, by) in [(under, out), (over, 0.0)] {
            let mut cover = vec![0.0; n * n];
            for (ring, edge) in loops.iter().zip(&edges) {
                let points: Vec<(f32, f32)> = ring
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .zip(edge.as_chunks::<2>().0)
                    .map(|(&[x, y], &[ex, ey])| place((x * 2.0 * r + ex * by) * s, (y * 2.0 * r + ey * by) * s))
                    .collect();
                for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
                    line(&mut cover, n, *a, *b, stroke.width * s);
                }
            }
            paint.over(&cover, premultiplied(stroke.color));
        }
    }
    if look.cross {
        // as the frame draws it: a fine dark cross on a light edge, upright
        let arm = CROSS_ARM * s;
        for (width, colour) in [(CROSS_WIDTH, Color32::WHITE), (1.0, Color32::BLACK)] {
            let mut cover = vec![0.0; n * n];
            line(&mut cover, n, (centre - arm, centre), (centre + arm, centre), width * s);
            line(&mut cover, n, (centre, centre - arm), (centre, centre + arm), width * s);
            paint.over(&cover, premultiplied(colour));
        }
    }
    let rgba = paint
        .px
        .iter()
        .flat_map(|&[r, g, b, a]| {
            if a <= 1e-4 {
                return [0; 4];
            }
            let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
            [byte(r / a), byte(g / a), byte(b / a), byte(a)]
        })
        .collect();
    Some(Picture { rgba, side, hot })
}

/// A circle a brush diameter across, its sides within [`CIRCLE_STRAY`] of it at `radius` pixels.
fn circle(radius: f32) -> Vec<f32> {
    let r = radius.max(1.0);
    let n = (std::f32::consts::PI / (1.0 - CIRCLE_STRAY / r).clamp(-1.0, 1.0).acos()).ceil().clamp(16.0, 1024.0);
    let n = n as usize;
    (0..n)
        .flat_map(|k| {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            [0.5 * a.cos(), 0.5 * a.sin()]
        })
        .collect()
}

fn premultiplied(c: Color32) -> [f32; 4] {
    c.to_array().map(|v| f32::from(v) / 255.0)
}

/// What is drawn so far, premultiplied, `side` x `side`.
struct Paint {
    side: usize,
    px: Vec<[f32; 4]>,
}

impl Paint {
    /// `colour` (premultiplied) over what is there, as much as `cover` says of each pixel.
    fn over(&mut self, cover: &[f32], colour: [f32; 4]) {
        for (p, &c) in self.px.iter_mut().zip(cover) {
            if c > 0.0 {
                let a = colour[3] * c;
                for (d, s) in p.iter_mut().zip(colour) {
                    *d = s * c + *d * (1.0 - a);
                }
            }
        }
    }

    /// The stamp in `tint`, `half` pixels from its middle to its sides, turned (`sin`, `cos`) as
    /// the frame draws it.
    fn fill(&mut self, fill: &Fill, tint: [f32; 4], half: f32, (sin, cos): (f32, f32), centre: f32) {
        let side = self.side.max(1);
        for (i, p) in self.px.iter_mut().enumerate() {
            let (x, y) = ((i % side) as f32 + 0.5 - centre, (i / side) as f32 + 0.5 - centre);
            // into the stamp's own square, turned back
            let u = ((x * cos + y * sin) / half + 1.0) / 2.0;
            let v = ((-x * sin + y * cos) / half + 1.0) / 2.0;
            if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                continue;
            }
            let c = sample(&fill.stamp, fill.side, u, v);
            if c > 0.0 {
                let a = tint[3] * c;
                for (d, s) in p.iter_mut().zip(tint) {
                    *d = s * c + *d * (1.0 - a);
                }
            }
        }
    }
}

/// The stamp's coverage at `u`, `v` (0..1 across and down), between its pixels as a texture
/// sampled linearly is.
fn sample(stamp: &[u8], side: usize, u: f32, v: f32) -> f32 {
    let (x, y) = (u * side as f32 - 0.5, v * side as f32 - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let last = side.saturating_sub(1);
    let at = |i: f32, j: f32| {
        let (i, j) = ((i.max(0.0) as usize).min(last), (j.max(0.0) as usize).min(last));
        stamp.get(j * side + i).map_or(0.0, |&a| f32::from(a) / 255.0)
    };
    let top = at(x0, y0) * (1.0 - fx) + at(x0 + 1.0, y0) * fx;
    let bottom = at(x0, y0 + 1.0) * (1.0 - fx) + at(x0 + 1.0, y0 + 1.0) * fx;
    top * (1.0 - fy) + bottom * fy
}

/// How much of each pixel a line `width` pixels wide from `a` to `b` covers, kept in `cover` where
/// it is more (one per pixel of a `side` x `side` picture): its edges feathered over a pixel, and
/// one thinner than a pixel drawn a pixel wide, fainter, as the frame's lines are.
fn line(cover: &mut [f32], side: usize, a: (f32, f32), b: (f32, f32), width: f32) {
    let half = width.max(1.0) / 2.0;
    let thin = width.clamp(0.0, 1.0);
    let reach = half + 1.0;
    let span = |lo: f32, hi: f32| {
        let from = (lo - reach).floor().max(0.0) as usize;
        let to = ((hi + reach).ceil().max(0.0) as usize).min(side);
        from..to
    };
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx * dx + dy * dy;
    for y in span(a.1.min(b.1), a.1.max(b.1)) {
        for x in span(a.0.min(b.0), a.0.max(b.0)) {
            let p = (x as f32 + 0.5, y as f32 + 0.5);
            let t = if length > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length).clamp(0.0, 1.0) } else { 0.0 };
            let d = (a.0 + t * dx - p.0).hypot(a.1 + t * dy - p.1);
            let c = (half + 0.5 - d).clamp(0.0, 1.0) * thin;
            if let Some(slot) = cover.get_mut(y * side + x) {
                *slot = slot.max(c);
            }
        }
    }
}

/// Whether a picture `reach` points round `at` lies on the canvas (`canvas`, points) with nothing
/// of the interface over it: the system's pointer shows over the bars and panels, where the frame
/// draws the outline under them.
pub fn clear_of_interface(ctx: &egui::Context, canvas: Rect, at: Pos2, reach: f32) -> bool {
    const STEPS: usize = 6;
    let room = Rect::from_center_size(at, Vec2::splat(2.0 * reach));
    canvas.intersect(ctx.content_rect()).contains_rect(room)
        && (0..=STEPS).all(|i| {
            (0..=STEPS).all(|j| {
                let p = room.min + room.size() * vec2(i as f32, j as f32) / STEPS as f32;
                ctx.layer_id_at(p).is_none_or(|l| l.order == egui::Order::Background)
            })
        })
}

/// Things made for the system's pointer, kept by their look's [`Look::key`].
pub struct Made<T> {
    kept: HashMap<u64, T>,
    /// How many were made.
    pub made: usize,
}

impl<T> Default for Made<T> {
    fn default() -> Made<T> {
        Made { kept: HashMap::new(), made: 0 }
    }
}

impl<T: Clone> Made<T> {
    /// The one kept by `key`, or made by `make` (and kept).
    pub fn get(&mut self, key: u64, make: impl FnOnce() -> T) -> T {
        if let Some(kept) = self.kept.get(&key) {
            return kept.clone();
        }
        if self.kept.len() >= MOST_KEPT {
            self.kept.clear();
        }
        self.made += 1;
        let made = make();
        self.kept.insert(key, made.clone());
        made
    }
}

/// The system's pointer showing the brush cursor, while the interface hides its own for it.
#[derive(Default)]
pub struct BrushPointer {
    made: Made<Option<CustomCursor>>,
    shown: bool,
}

impl BrushPointer {
    /// After a frame: the pointer shows `look` if the frame hid the interface's pointer (`icon`)
    /// for it; else what the interface set stays (the pointer hidden, if it says so).
    pub fn show(&mut self, event_loop: &ActiveEventLoop, window: &Window, icon: egui::CursorIcon, look: Option<&Look>) {
        let hidden = icon == egui::CursorIcon::None;
        let cursor = look.filter(|_| hidden).and_then(|look| {
            self.made.get(look.key(), || {
                let p = picture(look)?;
                let (side, hot) = (u16::try_from(p.side).ok()?, u16::try_from(p.hot).ok()?);
                match CustomCursor::from_rgba(p.rgba, side, side, hot, hot) {
                    Ok(source) => Some(event_loop.create_custom_cursor(source)),
                    Err(e) => {
                        log::warn!("the brush cursor's picture: {e}");
                        None
                    }
                }
            })
        });
        match cursor {
            // set again each frame: the interface shows its own pointer again as the pointer comes
            // back into the window
            Some(cursor) => {
                window.set_cursor(cursor);
                window.set_cursor_visible(true);
                self.shown = true;
            }
            None => {
                if std::mem::take(&mut self.shown) && hidden {
                    window.set_cursor_visible(false);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square brush's shape, a brush diameter across, one way round.
    fn square() -> Vec<Vec<f32>> {
        vec![vec![-0.5, -0.5, 0.5, -0.5, 0.5, 0.5, -0.5, 0.5]]
    }

    fn look(shape: Vec<Vec<f32>>, radius: f32, scale: f32) -> Look {
        Look {
            shape,
            radius,
            turn: 0.0,
            lines: 1,
            colour: Color32::from_rgb(200, 30, 30),
            fill: None,
            cross: false,
            scale,
        }
    }

    /// The pixel `x`, `y` pixels from the picture's middle (its hot pixel's corner), RGBA.
    fn at(p: &Picture, x: f32, y: f32) -> [u8; 4] {
        let (i, j) = ((p.hot as f32 + x).round() as usize, (p.hot as f32 + y).round() as usize);
        let k = (j * p.side as usize + i) * 4;
        [p.rgba[k], p.rgba[k + 1], p.rgba[k + 2], p.rgba[k + 3]]
    }

    fn dark(c: [u8; 4]) -> bool {
        c[3] > 120 && c[0] < 90 && c[1] < 90 && c[2] < 90
    }

    fn light(c: [u8; 4]) -> bool {
        c[3] > 120 && c[0] > 180 && c[1] > 180 && c[2] > 180
    }

    /// Whether one of the pixels round `x`, `y` (from the middle) is `what`.
    fn near(p: &Picture, x: f32, y: f32, what: fn([u8; 4]) -> bool) -> bool {
        [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)].iter().any(|(dx, dy)| what(at(p, x + dx, y + dy)))
    }

    /// The outline's dark line runs on the shape's own sides, the light edge just outside it where
    /// `outline_edges` moves them, and nothing light inside it: the picture is the frame's outline.
    #[test]
    fn the_picture_s_lines_lie_where_outline_edges_puts_them() {
        for scale in [1.0, 1.5, 2.0] {
            let l = look(square(), 30.0, scale);
            let p = picture(&l).expect("fits");
            assert_eq!(p.rgba.len(), (p.side * p.side * 4) as usize);
            assert!(p.side <= MOST_SIDE);
            let edges = procraft_core::outline_edges(square());
            let (under, over) = strokes(1, l.colour);
            let out = (under.width + over.width) / 2.0;
            let ring = square()[0].clone();
            for (k, (point, edge)) in ring.chunks(2).zip(edges[0].chunks(2)).enumerate() {
                // along each side, a third of the way from this corner to the next
                let next = &ring[(k * 2 + 2) % ring.len()..][..2];
                let next_edge = &edges[0][(k * 2 + 2) % ring.len()..][..2];
                let mix = |a: f32, b: f32| a + (b - a) / 3.0;
                let (x, y) = (mix(point[0], next[0]) * 60.0, mix(point[1], next[1]) * 60.0);
                let (ex, ey) = (edge[0] + next_edge[0], edge[1] + next_edge[1]);
                // the side's own outward normal: the edges' between two corners
                let len = ex.hypot(ey);
                let (nx, ny) = (ex / len, ey / len);
                let pixel = |d: f32| at(&p, (x + nx * d) * scale, (y + ny * d) * scale);
                assert!(dark(pixel(0.0)), "{scale} side {k}: the line {:?}", pixel(0.0));
                let edge = ((x + nx * out) * scale, (y + ny * out) * scale);
                assert!(near(&p, edge.0, edge.1, light), "{scale} side {k}: the edge {:?}", pixel(out));
                // inside the line, nothing light: the edge runs only outside it
                for d in [-1.0, -1.5, -3.0] {
                    let c = pixel(d);
                    assert!(c[3] < 40 || c[0] < 100, "{scale} side {k} at {d}: {c:?}");
                }
                // beyond the edge, nothing
                assert!(pixel(out + 2.0)[3] < 40, "{scale} side {k}: past the edge {:?}", pixel(out + 2.0));
            }
            // the middle is clear: the canvas shows through
            assert_eq!(at(&p, 0.0, 0.0)[3], 0);
        }
    }

    /// The pointer is at the brush's middle: a round tip's ring runs at its radius every way from
    /// the hot pixel, and a turned shape turns about it.
    #[test]
    fn the_pointer_is_at_the_brush_s_middle() {
        let l = look(Vec::new(), 40.0, 1.0);
        let p = picture(&l).unwrap();
        assert_eq!(p.hot, p.side / 2);
        for k in 0..16 {
            let a = k as f32 / 16.0 * std::f32::consts::TAU;
            let (c, s) = (a.cos(), a.sin());
            assert!(near(&p, c * 40.0, s * 40.0, dark), "ring at {k}");
            assert!(near(&p, c * 41.0, s * 41.0, light), "edge at {k}: {:?}", at(&p, c * 41.0, s * 41.0));
            assert_eq!(at(&p, c * 30.0, s * 30.0)[3], 0, "inside at {k}");
        }
        // a square turned 45°: its corners come round onto the axes, as far out as a corner is
        let mut turned = look(square(), 40.0, 1.0);
        turned.turn = std::f32::consts::FRAC_PI_4;
        let p = picture(&turned).unwrap();
        let corner = 40.0 * std::f32::consts::SQRT_2;
        for (x, y) in [(corner, 0.0), (0.0, corner), (-corner, 0.0), (0.0, -corner)] {
            assert!(near(&p, x, y, |c| c[3] > 100), "corner at {x}, {y}: {:?}", at(&p, x, y));
        }
        // and the sides' middles in between, 40 out along the diagonals
        let d = 40.0 / std::f32::consts::SQRT_2;
        assert!(near(&p, d, d, dark), "{:?}", at(&p, d, d));
        // the fine cross: its arms from the hot pixel
        let p = picture(&Look::cross(1.0)).unwrap();
        for (x, y) in [(5.0, 0.0), (-5.0, 0.0), (0.0, 5.0), (0.0, -5.0)] {
            assert!(dark(at(&p, x, y)), "arm at {x}, {y}");
        }
        assert!(light(at(&p, 5.0, 1.2)) && at(&p, 5.0, 4.0)[3] == 0);
    }

    /// A picture is kept by what makes it: moved, it is the same; another size, zoom, turn, shape
    /// or colour makes another; a round tip's turn and the colour of contrasting lines make none.
    #[test]
    fn a_picture_is_made_once_for_each_look() {
        let base = look(square(), 30.0, 1.5);
        let key = base.key();
        let with = |f: &dyn Fn(&mut Look)| {
            let mut l = base.clone();
            f(&mut l);
            l.key()
        };
        assert_eq!(key, base.clone().key());
        // a turn closer than a step: the same picture
        assert_eq!(with(&|l| l.turn = 0.004), key);
        // contrasting lines don't show the paint colour
        assert_eq!(with(&|l| l.colour = Color32::BLUE), key);
        for (what, other) in [
            ("bigger", with(&|l| l.radius = 31.0)),
            ("zoomed", with(&|l| l.scale = 2.0)),
            ("turned", with(&|l| l.turn = 0.5)),
            ("in colour", with(&|l| l.lines = 2)),
            ("another shape", with(&|l| l.shape = Vec::new())),
            ("crossed", with(&|l| l.cross = true)),
        ] {
            assert_ne!(other, key, "{what}");
        }
        // in colour, each colour its own
        let coloured = with(&|l| l.lines = 2);
        assert_ne!(with(&|l| (l.lines, l.colour) = (2, Color32::BLUE)), coloured);
        // a round tip's circle any way round
        let round = look(Vec::new(), 30.0, 1.5);
        let mut spun = round.clone();
        spun.turn = 1.0;
        assert_eq!(round.key(), spun.key());
        // made once, however often asked for
        let mut made = Made::default();
        for _ in 0..10 {
            for l in [&base, &round, &spun] {
                made.get(l.key(), || picture(l));
            }
        }
        assert_eq!(made.made, 2);
    }

    /// Past what the system's pointer shows, there is no picture (the frame draws the outline, the
    /// pointer the fine cross, which always fits); a big brush fits zoomed out, or on a screen of
    /// fewer pixels a point.
    #[test]
    fn an_outline_too_big_for_the_pointer_has_no_picture() {
        let big = look(Vec::new(), 200.0, 1.0);
        assert!(!big.fits());
        assert_eq!(picture(&big), None);
        let mut shrunk = big.clone();
        shrunk.radius = 120.0;
        assert!(shrunk.fits() && picture(&shrunk).is_some_and(|p| p.side <= MOST_SIDE));
        let mut sharp = shrunk.clone();
        sharp.scale = 2.0;
        assert!(!sharp.fits());
        // the edge of the largest that fits is in the picture whole
        let edge = (MOST_SIDE / 2 - 2) as f32 - 2.0 * EDGE - 1.0;
        let mut most = look(Vec::new(), 0.0, 1.0);
        most.radius = (edge - 0.5).floor();
        let p = picture(&most).unwrap();
        assert!(light(at(&p, most.radius + 1.0, 0.0)));
        for scale in [1.0, 2.0, 3.0] {
            assert!(Look::cross(scale).fits());
        }
        assert!(!look(square(), f32::INFINITY, 1.0).fits());
        assert!(!look(square(), 10.0, 0.0).fits());
    }

    /// The hover fill is in the picture in the paint colour, as strong as the brush paints, under
    /// the outline.
    #[test]
    fn the_hover_fill_is_drawn_under_the_outline() {
        let mut l = look(Vec::new(), 20.0, 1.0);
        l.fill = Some(Fill { stamp: vec![255; 16], side: 4, key: 1, strength: 0.5, size: 1.0 });
        let p = picture(&l).unwrap();
        let middle = at(&p, 0.0, 0.0);
        assert!((120..=135).contains(&middle[3]), "{middle:?}");
        assert!(middle[0] > 190 && middle[1] < 40, "the paint colour: {middle:?}");
        assert!(dark(at(&p, 20.0, 0.0)));
        // the fill alone, with the fine cross over it
        l.lines = 0;
        l.cross = true;
        let p = picture(&l).unwrap();
        assert!(dark(at(&p, 3.0, 0.0)) && at(&p, 12.0, 12.0)[3] > 100);
    }

    /// Hover moves never wait on a frame: the picture says nothing of where the pointer is, so
    /// the one a frame gives the system's pointer is the outline a frame at any later move would
    /// draw, and the system moves it with the pointer however long the next frame is held. The
    /// pointer moves every 4 ms for 400 ms, a frame coming only each 100 ms (each held that long):
    /// no move shows the outline later than itself, the frame draws none of it, and one picture is
    /// made, in less than a frame.
    #[test]
    fn hover_moves_need_no_frame_while_one_is_held() {
        let session = procraft_core::CanvasSession::new(800, 600);
        let mut overlays = crate::overlays::Overlays::default();
        let ctx = egui::Context::default();
        let mut made = Made::default();
        let (mut set, mut framed_at, mut trailed) = (None, 0, 0);
        let mut longest = std::time::Duration::ZERO;
        for k in 0..100u32 {
            let ms = k * 4;
            let at = egui::pos2(150.0 + k as f32 * 4.0, 120.0 + k as f32 * 3.0);
            let (look, drawn) = overlays.hover_frame(&ctx, &session, &session.info(), at);
            let look = look.expect("the system's pointer carries the outline");
            assert_eq!(drawn, 0, "the frame drew {drawn} shapes of the outline at {at:?}");
            if ms % 100 == 0 {
                // a frame: the pointer given its picture (made, or kept)
                let asked = std::time::Instant::now();
                let picture = made.get(look.key(), || picture(&look));
                longest = longest.max(asked.elapsed());
                assert!(picture.is_some_and(|p| p.hot == p.side / 2));
                (set, framed_at) = (Some(look.key()), ms);
            }
            // between frames the pointer shows the picture the last one set, at the move's place
            if set != Some(look.key()) {
                trailed = trailed.max(ms - framed_at);
            }
        }
        println!(
            "100 hover moves 4 ms apart, frames each 100 ms: the outline trailed a move by {trailed} ms at most (drawn by the frame, by up to 96 ms); {} picture made, the longest {:.2} ms to get",
            made.made,
            longest.as_secs_f64() * 1000.0
        );
        assert_eq!(trailed, 0);
        assert_eq!(made.made, 1);
        assert!(longest < std::time::Duration::from_millis(100), "a picture took {longest:?}");
    }
}
