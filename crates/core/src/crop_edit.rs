//! Crop and Resize as it is edited, the same in every app: the rectangle kept (canvas pixels), its
//! turn, the size it becomes (resampled, or the rectangle's), the DPI, and the rules a drag on the
//! frame follows: which part a press takes, snapping to the canvas's sides and middle (and the
//! picture's), a locked aspect following the width. The turn turns the picture under the frame,
//! which stays as it shows; two fingers move the canvas and the frame on it together (touch.rs).
//! What lies outside the frame shows darkened, and the frame past the canvas's edges shows the
//! background's colour, the canvas as it would grow. The app draws those, the frame, the guides it
//! snapped onto and the settings; Done crops (crop.rs).

use procraft_engine::document::{LayerKind, canvas_edge_most};
use procraft_engine::geom::Vec2;

use crate::CanvasSession;

/// The canvas fitted to the screen and shrunk this much while cropping, so the frame's handles are
/// clear of the edges.
const CROP_SCALE: f32 = 0.597;
/// How near (points) a corner or a side's middle a press takes it, and how near (points) the frame
/// snaps.
const REACH: f32 = 28.0;
const SNAP: f32 = 25.0;
/// How far (points) a guide the frame lies on runs on past the canvas's sides, fading out.
const GUIDE_FADE: f32 = 50.0;
/// What lies outside the frame is covered by black at a third (ARGB).
const VEIL: u32 = 0x5400_0000;
/// The smallest part (square window pixels) of what lies outside the frame, or of the frame past
/// the canvas, that is drawn.
const LEAST_PART: f32 = 0.25;
/// How near (canvas pixels) a line the frame's sides and middles count as lying on it: half a
/// pixel, as the frame is kept to whole pixels and a middle may fall between two.
const ON_LINE: f32 = 0.5;
/// The size readout by the touch while a corner or side is dragged (points): its size, how far
/// above the touch its top is (twice its height), how far beside the touch it starts, as parts of
/// its width (right of the frame's middle, and this far past it, to the touch's right; else to its
/// left), and how near the window's sides it comes.
const CROP_READOUT_WIDTH: f32 = 148.0;
const CROP_READOUT_HEIGHT: f32 = 54.0;
const READOUT_RIGHT: f32 = 0.2;
const READOUT_LEFT: f32 = -1.2;
const READOUT_PAST_MIDDLE: f32 = 37.5;
const READOUT_MARGIN: f32 = 10.0;

/// Which part of the frame a drag takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Grab {
    Move,
    Left,
    Top,
    Right,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Grab {
    /// The sides it moves, as places in left, top, right, bottom: one across (left or right) and
    /// one down (top or bottom), none for a way it leaves; none either way for the whole frame.
    fn sides(self) -> (Option<usize>, Option<usize>) {
        match self {
            Grab::Move => (None, None),
            Grab::Left => (Some(0), None),
            Grab::Right => (Some(2), None),
            Grab::Top => (None, Some(1)),
            Grab::Bottom => (None, Some(3)),
            Grab::TopLeft => (Some(0), Some(1)),
            Grab::TopRight => (Some(2), Some(1)),
            Grab::BottomLeft => (Some(0), Some(3)),
            Grab::BottomRight => (Some(2), Some(3)),
        }
    }

    /// Where its points lie across (x) and down (y) on frame `e` (left, top, right, bottom): a
    /// corner's one point, a side's two ends and middle, the whole frame's corners, sides' middles
    /// and middle.
    fn points(self, e: [f32; 4]) -> (Vec<f32>, Vec<f32>) {
        let [l, t, r, b] = e;
        let (across, down) = (vec![l, (l + r) / 2.0, r], vec![t, (t + b) / 2.0, b]);
        match self.sides() {
            (None, None) => (across, down),
            (Some(x), None) => (vec![side(e, x)], down),
            (None, Some(y)) => (across, vec![side(e, y)]),
            (Some(x), Some(y)) => (vec![side(e, x)], vec![side(e, y)]),
        }
    }
}

/// Side `i` (left, top, right, bottom) of frame `e`.
fn side(e: [f32; 4], i: usize) -> f32 {
    e.get(i).copied().unwrap_or_default()
}

/// The nearest of `lines` to any of `features` nearer than `reach`: how far the feature moves onto
/// it, and how far that is.
fn pull(features: &[f32], lines: &[f32], reach: f32) -> Option<(f32, f32)> {
    features
        .iter()
        .flat_map(|&f| lines.iter().map(move |&line| (line - f, (line - f).abs())))
        .filter(|&(_, d)| d < reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// The crop as its frame and settings show it.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct CropShown {
    /// The rectangle kept, canvas pixels.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Its turn, radians.
    pub angle: f32,
    pub resample: bool,
    /// The size what is kept becomes, pixels.
    pub size_width: u32,
    pub size_height: u32,
    pub aspect_locked: bool,
    pub snapping: bool,
    pub dpi: f32,
    /// The frame's corners in the window (x, y each: top left, top right, bottom right, bottom
    /// left), turned with the crop.
    pub corners: Vec<f32>,
    /// While a corner or side is dragged: the size readout by the touch.
    pub readout: Option<CropReadout>,
    /// While the frame is dragged with snapping on (and unturned): the lines it snaps onto that
    /// the part dragged lies on, as guides across the canvas from side to side (x0, y0, x1, y1 in
    /// turn, window pixels); each runs on `snap_fade` window pixels past both ends, fading out.
    pub snap_lines: Vec<f32>,
    pub snap_fade: f32,
    /// The window outside the frame, as convex polygons (x, y in turn, window pixels), covered by
    /// `veil_colour` (ARGB, black at a third).
    pub veil: Vec<Vec<f32>>,
    pub veil_colour: u32,
    /// The frame where it reaches past the canvas, as convex polygons (window pixels), filled with
    /// `surround_colour` (ARGB, the background's colour) under the frame: the canvas as it would
    /// grow. None while the background is hidden.
    pub surround: Vec<Vec<f32>>,
    pub surround_colour: u32,
}

/// What convex polygon `poly` keeps where the line from `a` to `b` has `side` (positive: to its
/// left as the cross product goes).
fn clip_convex(poly: &[Vec2], a: Vec2, b: Vec2, side: f32) -> Vec<Vec2> {
    let value = |p: Vec2| (b - a).cross(p - a) * side;
    let mut kept = Vec::with_capacity(poly.len() + 1);
    for (&p, &q) in poly.iter().zip(poly.iter().cycle().skip(1)) {
        let (vp, vq) = (value(p), value(q));
        if vp >= 0.0 {
            kept.push(p);
        }
        if (vp >= 0.0) != (vq >= 0.0) {
            kept.push(p.lerp(q, vp / (vp - vq)));
        }
    }
    kept
}

/// The area of polygon `poly`.
fn area(poly: &[Vec2]) -> f32 {
    poly.iter().zip(poly.iter().cycle().skip(1)).map(|(&p, &q)| p.cross(q)).sum::<f32>().abs() / 2.0
}

/// The parts of convex polygon `region` outside convex quad `hole`, each convex: the region cut
/// along each of the hole's sides in turn.
fn outside_of(region: &[Vec2], hole: &[Vec2; 4]) -> Vec<Vec<Vec2>> {
    let middle = hole.iter().fold(Vec2::ZERO, |m, &p| m + p * 0.25);
    let mut inside = region.to_vec();
    let mut parts = Vec::new();
    for (&a, &b) in hole.iter().zip(hole.iter().cycle().skip(1)) {
        let side = (b - a).cross(middle - a);
        if side == 0.0 || !side.is_finite() {
            continue;
        }
        let out = clip_convex(&inside, a, b, -side.signum());
        if out.len() >= 3 && area(&out) >= LEAST_PART {
            parts.push(out);
        }
        inside = clip_convex(&inside, a, b, side.signum());
        if inside.len() < 3 {
            break;
        }
    }
    parts
}

/// Polygons as the app takes them: x, y in turn.
fn flat(parts: Vec<Vec<Vec2>>) -> Vec<Vec<f32>> {
    parts.into_iter().map(|p| p.into_iter().flat_map(|v| [v.x, v.y]).collect()).collect()
}

/// `p` turned by `angle` radians about `about`.
fn turned(p: Vec2, about: Vec2, angle: f32) -> Vec2 {
    let (s, k) = angle.sin_cos();
    let d = p - about;
    Vec2::new(about.x + d.x * k - d.y * s, about.y + d.x * s + d.y * k)
}

/// The size a corner or side being dragged frames, as it lies on the screen (the frame's width and
/// height in canvas pixels, whole, swapped on a canvas shown a quarter turn round), and where the
/// readout showing it goes: its top left corner, window pixels.
#[derive(Clone, Copy, Debug, PartialEq, uniffi::Record)]
pub struct CropReadout {
    pub width: u32,
    pub height: u32,
    pub x: f32,
    pub y: f32,
}

#[derive(Default)]
pub(crate) struct CropEdit {
    /// Left, top, right, bottom; none outside Crop and Resize.
    rect: Option<[f32; 4]>,
    angle: f32,
    resample: bool,
    size: (u32, u32),
    aspect_locked: bool,
    /// Snapping: off each time Crop and Resize starts, kept through Reset.
    snapping: bool,
    /// The box round everything painted on the layers shown (left, top, right, bottom), which the
    /// frame snaps onto besides the canvas: found once snapping comes on (none if nothing is
    /// painted, or the whole canvas is); none yet before.
    picture: Option<Option<[f32; 4]>>,
    dpi: f32,
    /// A drag on the frame: what it took, the rectangle then, where it began (canvas pixels) and
    /// how far (canvas pixels) the frame snaps; and where the touch is now (window pixels).
    drag: Option<(Grab, [f32; 4], Vec2, f32)>,
    touch: Vec2,
    /// Why the last crop couldn't be made, until the app takes it to tell, and whether the GPU's
    /// device being lost was told.
    pub(crate) failure: Option<String>,
    pub(crate) lost_told: bool,
}

impl CropEdit {
    /// The frame's corners in canvas pixels, turned with the crop.
    fn corners(&self, [l, t, r, b]: [f32; 4]) -> [Vec2; 4] {
        let c = Vec2::new((l + r) / 2.0, (t + b) / 2.0);
        let (s, k) = self.angle.sin_cos();
        [Vec2::new(l, t), Vec2::new(r, t), Vec2::new(r, b), Vec2::new(l, b)].map(|p| {
            let d = p - c;
            Vec2::new(c.x + d.x * k - d.y * s, c.y + d.x * s + d.y * k)
        })
    }

    /// The lines the frame snaps onto (canvas pixels) across (x) and down (y): the canvas's sides
    /// and middle, and the picture's on a canvas `canvas` big.
    fn lines(&self, canvas: (f32, f32)) -> (Vec<f32>, Vec<f32>) {
        let (mut xs, mut ys) = (vec![0.0, canvas.0 / 2.0, canvas.0], vec![0.0, canvas.1 / 2.0, canvas.1]);
        if let Some(Some([l, t, r, b])) = self.picture {
            xs.extend([l, (l + r) / 2.0, r]);
            ys.extend([t, (t + b) / 2.0, b]);
        }
        (xs, ys)
    }

    /// Whether the frame snaps now: snapping on, and the crop unturned.
    fn snaps(&self) -> bool {
        self.snapping && self.angle == 0.0
    }

    /// The guides to show (canvas pixels, x0, y0, x1, y1 each) on a canvas `canvas` big: while the
    /// frame is dragged and the part dragged has snapped (lies on a line the way it moves), every
    /// line it snaps onto that the part lies on (a corner's point, a side's ends and middle, the
    /// whole frame's sides and middles).
    fn guides(&self, canvas: (f32, f32)) -> Vec<[f32; 4]> {
        let (Some((grab, ..)), Some(rect)) = (self.drag, self.rect) else { return Vec::new() };
        if !self.snaps() {
            return Vec::new();
        }
        let (px, py) = grab.points(rect);
        let (xs, ys) = self.lines(canvas);
        let on = |points: &[f32], lines: Vec<f32>| {
            let mut on: Vec<f32> =
                lines.into_iter().filter(|line| points.iter().any(|p| (p - line).abs() <= ON_LINE)).collect();
            on.sort_by(f32::total_cmp);
            on.dedup();
            on
        };
        let (across, down) = (on(&px, xs), on(&py, ys));
        // a side moves one way only: across, for the left or right
        let snapped = match grab.sides() {
            (Some(_), None) => !across.is_empty(),
            (None, Some(_)) => !down.is_empty(),
            _ => !across.is_empty() || !down.is_empty(),
        };
        if !snapped {
            return Vec::new();
        }
        let across = across.into_iter().map(|x| [x, 0.0, x, canvas.1]);
        let down = down.into_iter().map(|y| [0.0, y, canvas.0, y]);
        across.chain(down).collect()
    }

    /// Where the frame goes when the drag reaches `at` (canvas pixels) on a canvas `canvas` big.
    fn dragged(&self, at: Vec2, canvas: (f32, f32)) -> Option<[f32; 4]> {
        let (grab, start, from, snap) = self.drag?;
        // turned, it goes along the frame's own sides: the touch as the frame unturned about its
        // middle has it, and the frame turned back about its new middle after
        let middle = Vec2::new((start[0] + start[2]) / 2.0, (start[1] + start[3]) / 2.0);
        let d = if self.angle == 0.0 {
            at - from
        } else {
            turned(at, middle, -self.angle) - turned(from, middle, -self.angle)
        };
        let [mut l, mut t, mut r, mut b] = start;
        match grab {
            Grab::Move => {
                l += d.x;
                r += d.x;
                t += d.y;
                b += d.y;
            }
            Grab::Left => l += d.x,
            Grab::Right => r += d.x,
            Grab::Top => t += d.y,
            Grab::Bottom => b += d.y,
            Grab::TopLeft => {
                l += d.x;
                t += d.y;
            }
            Grab::TopRight => {
                r += d.x;
                t += d.y;
            }
            Grab::BottomLeft => {
                l += d.x;
                b += d.y;
            }
            Grab::BottomRight => {
                r += d.x;
                b += d.y;
            }
        }
        let (sw, sh) = (start[2] - start[0], start[3] - start[1]);
        let locked = self.aspect_locked && grab != Grab::Move && sw > 0.0 && sh > 0.0;
        // a locked aspect follows the width (the top moves, if taken, else the bottom)
        let top_taken = matches!(grab, Grab::Top | Grab::TopLeft | Grab::TopRight);
        let follow_width = |[l, t, r, b]: [f32; 4]| {
            let h = (r - l) * sh / sw;
            if top_taken { [l, b - h, r, b] } else { [l, t, r, t + h] }
        };
        let mut e = [l, t, r, b];
        if locked {
            e = follow_width(e);
        }
        // snapping, unturned: the part dragged onto the nearest line of the canvas's (or the
        // picture's) sides and middles within reach; moved whole, the frame's sides or middle
        if self.snaps() {
            let (xs, ys) = self.lines(canvas);
            match grab.sides() {
                (None, None) => {
                    let [l, t, r, b] = e;
                    let dx = pull(&[l, (l + r) / 2.0, r], &xs, snap).map_or(0.0, |p| p.0);
                    let dy = pull(&[t, (t + b) / 2.0, b], &ys, snap).map_or(0.0, |p| p.0);
                    e = [l + dx, t + dy, r + dx, b + dy];
                }
                (x, y) => {
                    // each side moved: (which, (how far onto its line, how far that is))
                    let px = x.and_then(|x| pull(&[side(e, x)], &xs, snap).map(|p| (x, p)));
                    let py = y.and_then(|y| pull(&[side(e, y)], &ys, snap).map(|p| (y, p)));
                    // a locked aspect keeps one: the nearer, the other side following
                    let (px, py) = match (px, py) {
                        (Some(a), Some(b)) if locked => {
                            let ((_, (_, across)), (_, (_, down))) = (a, b);
                            if across <= down { (Some(a), None) } else { (None, Some(b)) }
                        }
                        pulls => pulls,
                    };
                    for (i, (by, _)) in px.into_iter().chain(py) {
                        if let Some(v) = e.get_mut(i) {
                            *v += by;
                        }
                    }
                    if locked {
                        e = match (py, x) {
                            // pulled down onto a line: the width follows the height
                            (Some(_), Some(x)) => {
                                let [l, t, r, b] = e;
                                let w = (b - t) * sw / sh;
                                if x == 0 { [r - w, t, r, b] } else { [l, t, l + w, b] }
                            }
                            _ => follow_width(e),
                        };
                    }
                }
            }
        }
        let [mut l, mut t, mut r, mut b] = e;
        // unturned and not resampled, the sides are whole canvas pixels: what is kept is a plain
        // copy (moved, the frame keeps its size)
        if self.whole_pixels() {
            if grab == Grab::Move {
                let (w, h) = ((r - l).round(), (b - t).round());
                (l, t) = (l.round(), t.round());
                (r, b) = (l + w, t + h);
            } else {
                (l, t, r, b) = (l.round(), t.round(), r.round(), b.round());
            }
        }
        if self.angle != 0.0 {
            let now = Vec2::new((l + r) / 2.0, (t + b) / 2.0);
            let shift = turned(now, middle, self.angle) - now;
            (l, t, r, b) = (l + shift.x, t + shift.y, r + shift.x, b + shift.y);
        }
        (r - l >= 1.0 && b - t >= 1.0).then_some([l, t, r, b])
    }

    /// Whether the frame's sides are kept to whole canvas pixels: while it is unturned and what
    /// it keeps isn't resampled.
    fn whole_pixels(&self) -> bool {
        self.angle == 0.0 && !self.resample
    }

    /// The readout while a corner or side is dragged: the frame's size as `turns` (quarter turns
    /// the canvas shows at) lays it on the screen, placed above the touch and beside it, away from
    /// the frame's middle (`middle`, window pixels), within a window `window_width` wide; `scale`
    /// window pixels a point.
    fn readout(&self, middle: Vec2, turns: u8, window_width: f32, scale: f32) -> Option<CropReadout> {
        let (grab, ..) = self.drag?;
        let [l, t, r, b] = self.rect?;
        if grab == Grab::Move {
            return None;
        }
        let (w, h) = ((r - l).max(0.0) as u32, (b - t).max(0.0) as u32);
        let (width, height) = if turns % 2 == 1 { (h, w) } else { (w, h) };
        let (box_w, box_h) = (CROP_READOUT_WIDTH * scale, CROP_READOUT_HEIGHT * scale);
        let at = self.touch;
        let right = at.x - middle.x - READOUT_PAST_MIDDLE * scale > 0.0;
        let x = at.x + box_w * if right { READOUT_RIGHT } else { READOUT_LEFT };
        let margin = READOUT_MARGIN * scale;
        let x = x.max(margin).min((window_width - box_w - margin).max(margin));
        let y = at.y - 2.0 * box_h;
        (x.is_finite() && y.is_finite()).then_some(CropReadout { width, height, x, y })
    }

    fn set_rect(&mut self, [l, t, r, b]: [f32; 4]) {
        let (w, h) = ((r - l).max(1.0), (b - t).max(1.0));
        self.rect = Some([l, t, l + w, t + h]);
        if !self.resample {
            self.size = (w.round() as u32, h.round() as u32);
        }
    }
}

impl crate::State {
    /// Turns the view by `by` radians on the screen about canvas point `about`, which keeps its
    /// place there; and so where a move of the view under way goes, and goes from.
    fn turn_view_about(&mut self, about: Vec2, by: f32) {
        let turn = |v: &mut procraft_engine::view::View| {
            let pivot = v.to_screen().apply(about);
            v.gesture(pivot, Vec2::ZERO, 1.0, by);
        };
        if let Some(v) = self.view.as_mut() {
            turn(v);
        }
        if let Some(m) = self.view_motion.as_mut() {
            turn(&mut m.from);
            turn(&mut m.to);
        }
        if let Some(c) = self.canvas.as_mut() {
            c.invalidate();
        }
    }

    /// The quarter turns the frame, turned by `angle` on the canvas, shows at, as
    /// [`crate::State::shown_turns`] counts the canvas's: its own down axis, with the view's turn.
    fn turns_shown_by(&self, angle: f32) -> u8 {
        match self.view {
            Some(v) if angle != 0.0 && self.turns_follow_view && self.scene.is_none() => {
                let m = v.to_screen();
                let (s, k) = angle.sin_cos();
                let (x, y) = (m.c * k - m.a * s, m.d * k - m.b * s);
                crate::nearest_quarter_turns((-x).atan2(y) - self.screen_follow).unwrap_or(self.turns)
            }
            _ => self.shown_turns(),
        }
    }

    /// The box round everything painted on the layers shown (left, top, right, bottom, canvas
    /// pixels); none if nothing is, it takes in the whole canvas, or the GPU can't tell.
    fn painted_bounds(&mut self) -> Option<[f32; 4]> {
        self.flush();
        let (Some(canvas), Some(gpu)) = (self.canvas.as_ref(), self.gpu.as_ref()) else { return None };
        let layers: Vec<_> = self
            .doc
            .layers()
            .iter()
            .filter(|l| l.kind == LayerKind::Paint && crate::transform::shown(&self.doc, l))
            .map(|l| l.id)
            .collect();
        let all = canvas.painted_boxes(gpu, &layers).into_iter().flatten().reduce(|a, b| a.union(b))?;
        let (w, h) = (i32::try_from(self.doc.width()).ok()?, i32::try_from(self.doc.height()).ok()?);
        let whole = all.x0 <= 0 && all.y0 <= 0 && all.x1 >= w && all.y1 >= h;
        (!all.is_empty() && !whole).then_some([all.x0 as f32, all.y0 as f32, all.x1 as f32, all.y1 as f32])
    }
}

#[uniffi::export]
impl CanvasSession {
    /// Starts Crop and Resize: the whole canvas kept, unturned, at its size, the canvas fitted to
    /// the window and shrunk so the frame's handles are clear, snapping off. Aspect lock stays as
    /// it was.
    pub fn crop_begin(&self) {
        self.crop_reset();
        let e = &mut self.shared.lock().crop_edit;
        e.snapping = false;
        e.picture = None;
    }

    /// Reset in Crop and Resize: as it starts, but snapping stays as it is.
    pub fn crop_reset(&self) {
        self.fit_canvas_scaled(CROP_SCALE);
        let mut st = self.shared.lock();
        let (w, h, dpi) = (st.doc.width(), st.doc.height(), st.doc.dpi);
        let e = &mut st.crop_edit;
        e.rect = Some([0.0, 0.0, w as f32, h as f32]);
        e.angle = 0.0;
        e.resample = false;
        e.size = (w, h);
        e.dpi = dpi;
        e.drag = None;
    }

    /// The crop as it stands; none outside Crop and Resize.
    pub fn crop_shown(&self) -> Option<CropShown> {
        let st = self.shared.lock();
        let e = &st.crop_edit;
        let [l, t, r, b] = e.rect?;
        let corners = st.view.map_or_else(Vec::new, |v| {
            e.corners([l, t, r, b])
                .into_iter()
                .flat_map(|p| {
                    let w = v.to_screen().apply(p);
                    [w.x, w.y]
                })
                .collect()
        });
        let middle =
            corners.as_chunks::<2>().0.iter().fold(Vec2::new(0.0, 0.0), |m, &[x, y]| m + Vec2::new(x, y) * 0.25);
        // the size as the frame lies on the screen, turned with the crop
        let readout = e.readout(middle, st.turns_shown_by(e.angle), st.window_size.0 as f32, st.interface_scale());
        let canvas = (st.doc.width() as f32, st.doc.height() as f32);
        // what lies outside the frame, and the frame past the canvas's edges
        let (mut veil, mut surround) = (Vec::new(), Vec::new());
        if let (Some(v), [x0, y0, x1, y1, x2, y2, x3, y3]) = (st.view, corners.as_slice()) {
            let frame = [Vec2::new(*x0, *y0), Vec2::new(*x1, *y1), Vec2::new(*x2, *y2), Vec2::new(*x3, *y3)];
            let (ww, wh) = (st.window_size.0 as f32, st.window_size.1 as f32);
            let window = [Vec2::ZERO, Vec2::new(ww, 0.0), Vec2::new(ww, wh), Vec2::new(0.0, wh)];
            veil = flat(outside_of(&window, &frame));
            if st.doc.background_visible {
                let m = v.to_screen();
                let edge =
                    [(0.0, 0.0), (canvas.0, 0.0), canvas, (0.0, canvas.1)].map(|(x, y)| m.apply(Vec2::new(x, y)));
                surround = flat(outside_of(&frame, &edge));
            }
        }
        let [br, bg, bb] = st.doc.background.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u32);
        let snap_lines = st.view.map_or_else(Vec::new, |v| {
            e.guides(canvas)
                .into_iter()
                .flat_map(|[x0, y0, x1, y1]| {
                    let (a, b) = (v.to_screen().apply(Vec2::new(x0, y0)), v.to_screen().apply(Vec2::new(x1, y1)));
                    [a.x, a.y, b.x, b.y]
                })
                .collect()
        });
        Some(CropShown {
            x: l,
            y: t,
            width: r - l,
            height: b - t,
            angle: e.angle,
            resample: e.resample,
            size_width: e.size.0,
            size_height: e.size.1,
            aspect_locked: e.aspect_locked,
            snapping: e.snapping,
            dpi: e.dpi,
            corners,
            readout,
            snap_lines,
            snap_fade: GUIDE_FADE * st.display_scale,
            veil,
            veil_colour: VEIL,
            surround,
            surround_colour: 0xFF00_0000 | (br << 16) | (bg << 8) | bb,
        })
    }

    /// A press on the frame at window point (`x`, `y`): near a corner or a side's middle it takes
    /// that, anywhere else the whole frame.
    pub fn crop_press(&self, x: f32, y: f32) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let Some(rect) = st.crop_edit.rect else { return };
        let (Some(view), Some(from)) = (st.view, st.window_to_canvas(x, y)) else { return };
        let reach = REACH * st.interface_scale();
        let at = Vec2::new(x, y);
        let cs = st.crop_edit.corners(rect).map(|p| view.to_screen().apply(p));
        let mid = |a: Vec2, b: Vec2| Vec2::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        let near = |p: Vec2| (p - at).length() < reach;
        let [tl, tr, br, bl] = cs;
        let grab = if near(tl) {
            Grab::TopLeft
        } else if near(tr) {
            Grab::TopRight
        } else if near(br) {
            Grab::BottomRight
        } else if near(bl) {
            Grab::BottomLeft
        } else if near(mid(tl, bl)) {
            Grab::Left
        } else if near(mid(tl, tr)) {
            Grab::Top
        } else if near(mid(tr, br)) {
            Grab::Right
        } else if near(mid(br, bl)) {
            Grab::Bottom
        } else {
            Grab::Move
        };
        // canvas pixels a few window points cover, for snapping
        let snap = st.window_to_canvas(x + SNAP * st.display_scale, y).map_or(0.0, |p| (p - from).length());
        st.crop_edit.drag = Some((grab, rect, from, snap));
        st.crop_edit.touch = at;
    }

    /// The drag on the frame reached window point (`x`, `y`).
    pub fn crop_drag(&self, x: f32, y: f32) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let Some(at) = st.window_to_canvas(x, y) else { return };
        if x.is_finite() && y.is_finite() {
            st.crop_edit.touch = Vec2::new(x, y);
        }
        let canvas = (st.doc.width() as f32, st.doc.height() as f32);
        if let Some(rect) = st.crop_edit.dragged(at, canvas) {
            st.crop_edit.set_rect(rect);
        }
    }

    pub fn crop_release(&self) {
        self.shared.lock().crop_edit.drag = None;
    }

    /// The drag on the frame taken back (a second finger came down, to move the canvas): the
    /// frame is where the press found it.
    pub fn crop_cancel_drag(&self) {
        let mut st = self.shared.lock();
        let e = &mut st.crop_edit;
        if let Some((_, start, ..)) = e.drag.take() {
            e.set_rect(start);
        }
    }

    /// A width or height typed in: resampling, it is the new size; otherwise the kept
    /// rectangle's. A locked aspect keeps the other in step.
    pub fn crop_set_size(&self, width: Option<u32>, height: Option<u32>) {
        let mut st = self.shared.lock();
        let e = &mut st.crop_edit;
        let Some([l, t, _, _]) = e.rect else { return };
        let (w0, h0) = e.size;
        let most = canvas_edge_most();
        let mut w = width.unwrap_or(w0).clamp(1, most);
        let mut h = height.unwrap_or(h0).clamp(1, most);
        if e.aspect_locked && w0 > 0 && h0 > 0 {
            if width.is_some() {
                h = ((w as f32 * h0 as f32 / w0 as f32).round() as u32).clamp(1, most);
            } else if height.is_some() {
                w = ((h as f32 * w0 as f32 / h0 as f32).round() as u32).clamp(1, most);
            }
        }
        e.size = (w, h);
        if !e.resample {
            e.rect = Some([l, t, l + w as f32, t + h as f32]);
        }
    }

    pub fn crop_set_dpi(&self, dpi: f32) {
        if dpi.is_finite() && dpi >= 1.0 {
            self.shared.lock().crop_edit.dpi = dpi.min(9999.0);
        }
    }

    /// The crop's turn, radians: the picture turns under the frame, which stays as it shows (the
    /// canvas turns the other way on the screen, about the frame's middle).
    pub fn crop_set_angle(&self, radians: f32) {
        if !radians.is_finite() {
            return;
        }
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let by = radians - st.crop_edit.angle;
        st.crop_edit.angle = radians;
        let Some([l, t, r, b]) = st.crop_edit.rect else { return };
        // (a canvas shown mirrored turns the other way)
        let mirrored = st.view.is_some_and(|v| v.to_screen().determinant() < 0.0);
        st.turn_view_about(Vec2::new((l + r) / 2.0, (t + b) / 2.0), if mirrored { by } else { -by });
        self.shared.frame(st);
    }

    /// Resampling on: what is kept is scaled to the size; off, the canvas is the rectangle's size.
    pub fn crop_set_resample(&self, on: bool) {
        let mut st = self.shared.lock();
        let e = &mut st.crop_edit;
        e.resample = on;
        if let Some([l, t, r, b]) = e.rect {
            e.size = ((r - l).round() as u32, (b - t).round() as u32);
        }
    }

    /// Snapping on or off; on, the frame snaps onto the canvas's sides and middle and those of
    /// what is painted on the layers shown (found now, once each time Crop and Resize starts).
    pub fn crop_set_snapping(&self, on: bool) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        st.crop_edit.snapping = on;
        if on && st.crop_edit.rect.is_some() && st.crop_edit.picture.is_none() {
            st.crop_edit.picture = Some(st.painted_bounds());
        }
    }

    pub fn crop_set_aspect_locked(&self, on: bool) {
        self.shared.lock().crop_edit.aspect_locked = on;
    }

    /// Ends Crop and Resize: `keep` crops as set (and sets the DPI), else the canvas goes back as
    /// it was; either way it is fitted to the window again (cancelled, easing back). True if the
    /// canvas changed; false too if it couldn't be cropped ([`CanvasSession::take_failure`]).
    pub fn crop_end(&self, keep: bool) -> bool {
        let (rect, angle, resample, size, dpi) = {
            let mut st = self.shared.lock();
            let e = &mut st.crop_edit;
            let Some(rect) = e.rect.take() else { return false };
            e.drag = None;
            (rect, e.angle, e.resample, e.size, e.dpi)
        };
        if !keep {
            self.ease_to_fit();
            return false;
        }
        self.fit_view();
        let (canvas_dpi, cw, ch) = {
            let st = self.shared.lock();
            (st.doc.dpi, st.doc.width(), st.doc.height())
        };
        let [l, t, r, b] = rect;
        let (w, h) = (r - l, b - t);
        // unturned and not resampled: a plain copy of whole pixels (turned back or resampled
        // and back since the last drag)
        let (l, t, w, h) =
            if angle == 0.0 && !resample { (l.round(), t.round(), w.round(), h.round()) } else { (l, t, w, h) };
        // nothing to crop: the whole canvas, unturned, at its size
        let same = l == 0.0
            && t == 0.0
            && w.round() as u32 == cw
            && h.round() as u32 == ch
            && angle == 0.0
            && size == (cw, ch);
        let cropped = !same && self.crop_canvas(l, t, w, h, angle, resample, size.0, size.1);
        // the DPI too, unless a crop was wanted and couldn't be made: then nothing changes
        if (same || cropped) && (dpi - canvas_dpi).abs() > 0.01 {
            self.set_dpi(dpi);
        }
        cropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(rect: [f32; 4], grab: Grab, from: (f32, f32)) -> CropEdit {
        CropEdit { rect: Some(rect), drag: Some((grab, rect, Vec2::new(from.0, from.1), 10.0)), ..CropEdit::default() }
    }

    #[test]
    fn a_drag_moves_the_part_it_took() {
        let canvas = (1000.0, 800.0);
        let e = edit([100.0, 100.0, 500.0, 400.0], Grab::Move, (300.0, 250.0));
        assert_eq!(e.dragged(Vec2::new(350.0, 270.0), canvas), Some([150.0, 120.0, 550.0, 420.0]));
        let e = edit([100.0, 100.0, 500.0, 400.0], Grab::TopLeft, (100.0, 100.0));
        assert_eq!(e.dragged(Vec2::new(80.0, 130.0), canvas), Some([80.0, 130.0, 500.0, 400.0]));
        // never inside out
        let e = edit([100.0, 100.0, 500.0, 400.0], Grab::Right, (500.0, 250.0));
        assert_eq!(e.dragged(Vec2::new(50.0, 250.0), canvas), None);
    }

    #[test]
    fn unturned_the_frame_keeps_to_whole_pixels() {
        let canvas = (1000.0, 800.0);
        let e = edit([100.0, 100.0, 500.0, 400.0], Grab::Left, (100.0, 250.0));
        assert_eq!(e.dragged(Vec2::new(110.4, 250.0), canvas), Some([110.0, 100.0, 500.0, 400.0]));
        let e = edit([100.0, 100.0, 500.0, 400.0], Grab::Move, (300.0, 250.0));
        assert_eq!(e.dragged(Vec2::new(310.6, 249.3), canvas), Some([111.0, 99.0, 511.0, 399.0]));
        // turned, it follows the drag along its own sides, not to whole pixels, the side across
        // staying where it is
        let mut e = edit([100.0, 100.0, 500.0, 400.0], Grab::Left, (100.0, 250.0));
        e.angle = 0.1;
        let before = e.corners([100.0, 100.0, 500.0, 400.0]);
        let (s, k) = 0.1f32.sin_cos();
        let r = e.dragged(Vec2::new(100.0 + 10.4 * k, 250.0 + 10.4 * s), canvas).unwrap();
        assert!((r[2] - r[0] - 389.6).abs() < 1e-3 && (r[3] - r[1] - 300.0).abs() < 1e-3, "{r:?}");
        let after = e.corners(r);
        for i in [1, 2] {
            assert!(after[i].distance(before[i]) < 1e-3, "the right side stays: {before:?} {after:?}");
        }
        // moved whole, it follows the touch
        let mut e = edit([100.0, 100.0, 500.0, 400.0], Grab::Move, (300.0, 250.0));
        e.angle = 0.7;
        let r = e.dragged(Vec2::new(310.0, 270.0), canvas).unwrap();
        assert!(
            (r[0] - 110.0).abs() < 1e-3 && (r[1] - 120.0).abs() < 1e-3 && (r[2] - r[0] - 400.0).abs() < 1e-3,
            "{r:?}"
        );
        // resampled, it follows the drag as it is
        let mut e = edit([100.0, 100.0, 500.0, 400.0], Grab::Left, (100.0, 250.0));
        e.resample = true;
        assert_eq!(e.dragged(Vec2::new(110.4, 250.0), canvas), Some([110.4, 100.0, 500.0, 400.0]));
    }

    #[test]
    fn a_corner_or_side_dragged_shows_its_size_above_the_touch_away_from_the_middle() {
        // 2 window pixels a point: the readout 296 x 108, 20 from the window's sides
        let middle = Vec2::new(1000.0, 700.0);
        let mut e = edit([0.0, 0.0, 1979.6, 2048.0], Grab::Right, (2048.0, 1024.0));
        e.touch = Vec2::new(1600.0, 800.0);
        // right of the middle: to the touch's right, its top two heights above it
        let r = e.readout(middle, 0, 2400.0, 2.0).unwrap();
        assert_eq!((r.width, r.height), (1979, 2048));
        assert!((r.x - (1600.0 + 0.2 * 296.0)).abs() < 1e-3 && (r.y - (800.0 - 216.0)).abs() < 1e-3, "{r:?}");
        // within the window
        e.touch = Vec2::new(2350.0, 800.0);
        assert_eq!(e.readout(middle, 0, 2400.0, 2.0).unwrap().x, 2400.0 - 296.0 - 20.0);
        // left of the middle (or not 37.5 points past it): to its left, kept off the window's edge
        e.touch = Vec2::new(1070.0, 800.0);
        assert!((e.readout(middle, 0, 2400.0, 2.0).unwrap().x - (1070.0 - 1.2 * 296.0)).abs() < 1e-3);
        e.touch = Vec2::new(100.0, 800.0);
        assert_eq!(e.readout(middle, 0, 2400.0, 2.0).unwrap().x, 20.0);
        // a quarter turn round, the width is what lies across the screen
        let r = e.readout(middle, 1, 2400.0, 2.0).unwrap();
        assert_eq!((r.width, r.height), (2048, 1979));
        // moving the whole frame, or not dragging, shows none
        assert!(edit([0.0, 0.0, 10.0, 10.0], Grab::Move, (5.0, 5.0)).readout(middle, 0, 2400.0, 2.0).is_none());
        assert!(
            CropEdit { rect: Some([0.0, 0.0, 10.0, 10.0]), ..CropEdit::default() }
                .readout(middle, 0, 2400.0, 2.0)
                .is_none()
        );
    }

    #[test]
    fn snapping_and_a_locked_aspect() {
        let canvas = (1000.0, 800.0);
        let mut e = edit([100.0, 100.0, 500.0, 400.0], Grab::Right, (500.0, 250.0));
        e.snapping = true;
        // near the canvas's middle (500): there
        assert_eq!(e.dragged(Vec2::new(505.0, 250.0), canvas), Some([100.0, 100.0, 500.0, 400.0]));
        // moved, the nearest side snaps and the other follows
        let mut e = edit([100.0, 100.0, 500.0, 400.0], Grab::Move, (300.0, 250.0));
        e.snapping = true;
        assert_eq!(e.dragged(Vec2::new(205.0, 250.0), canvas), Some([0.0, 100.0, 400.0, 400.0]));
        // a locked aspect follows the width, from the bottom (or the top, taken by it)
        let mut e = edit([0.0, 0.0, 400.0, 300.0], Grab::Right, (400.0, 150.0));
        e.aspect_locked = true;
        assert_eq!(e.dragged(Vec2::new(800.0, 150.0), canvas), Some([0.0, 0.0, 800.0, 600.0]));
        let mut e = edit([0.0, 100.0, 400.0, 400.0], Grab::TopRight, (400.0, 100.0));
        e.aspect_locked = true;
        assert_eq!(e.dragged(Vec2::new(200.0, 100.0), canvas), Some([0.0, 250.0, 200.0, 400.0]));
    }

    /// A drag on `grab` from `from` with snapping on, reaching `reach` canvas pixels.
    fn snapping(rect: [f32; 4], grab: Grab, from: (f32, f32), reach: f32) -> CropEdit {
        CropEdit {
            rect: Some(rect),
            drag: Some((grab, rect, Vec2::new(from.0, from.1), reach)),
            snapping: true,
            ..CropEdit::default()
        }
    }

    const SQUARE: (f32, f32) = (2048.0, 2048.0);

    #[test]
    fn a_side_snaps_onto_a_line_nearer_than_the_reach_and_not_past_it() {
        let whole = [0.0, 0.0, 2048.0, 2048.0];
        let right_to = |e: &CropEdit, x: f32| e.dragged(Vec2::new(x, 1024.0), SQUARE).map(|r| r[2]);
        // 50 canvas pixels' reach: 49 either side of the canvas's middle snaps there, 51 doesn't
        let e = snapping(whole, Grab::Right, (2048.0, 1024.0), 50.0);
        assert_eq!(right_to(&e, 1024.0 + 49.0), Some(1024.0));
        assert_eq!(right_to(&e, 1024.0 - 49.0), Some(1024.0));
        assert_eq!(right_to(&e, 1024.0 + 51.0), Some(1075.0));
        assert_eq!(right_to(&e, 1024.0 - 51.0), Some(973.0));
        // the canvas's side too
        assert_eq!(right_to(&e, 2048.0 - 30.0), Some(2048.0));
        // snapping off: where it is dragged
        let mut off = snapping(whole, Grab::Right, (2048.0, 1024.0), 50.0);
        off.snapping = false;
        assert_eq!(right_to(&off, 1024.0 + 10.0), Some(1034.0));
        // turned: no snapping (and no whole pixels), the side going along the frame's own way
        let mut turned = snapping(whole, Grab::Right, (2048.0, 1024.0), 50.0);
        turned.angle = 0.1;
        let r = turned.dragged(Vec2::new(1024.0 + 10.5, 1024.0), SQUARE).unwrap();
        let width = 2048.0 - 1013.5 * 0.1f32.cos();
        assert!((r[2] - r[0] - width).abs() < 1e-2, "{r:?} {width}");
        // a corner snaps each way on its own
        let e = snapping(whole, Grab::TopLeft, (0.0, 0.0), 50.0);
        assert_eq!(e.dragged(Vec2::new(1000.0, 30.0), SQUARE), Some([1024.0, 0.0, 2048.0, 2048.0]));
        assert_eq!(e.dragged(Vec2::new(1000.0, 1060.0), SQUARE), Some([1024.0, 1024.0, 2048.0, 2048.0]));
    }

    #[test]
    fn moved_whole_the_frame_snaps_by_its_nearest_side_or_middle() {
        // its middle onto the canvas's
        let e = snapping([0.0, 1024.0, 1024.0, 2048.0], Grab::Move, (512.0, 1536.0), 50.0);
        assert_eq!(e.dragged(Vec2::new(1012.0, 1536.0), SQUARE), Some([512.0, 1024.0, 1536.0, 2048.0]));
        // its right side onto the canvas's
        let e = snapping([0.0, 1024.0, 600.0, 2048.0], Grab::Move, (300.0, 1536.0), 50.0);
        assert_eq!(e.dragged(Vec2::new(1730.0, 1536.0), SQUARE), Some([1448.0, 1024.0, 2048.0, 2048.0]));
        // the left 10 off the canvas's side, the right 6 off its middle: the right, nearer, wins
        let e = snapping([0.0, 0.0, 1040.0, 500.0], Grab::Move, (0.0, 0.0), 50.0);
        assert_eq!(e.dragged(Vec2::new(-10.0, 300.0), SQUARE), Some([-16.0, 300.0, 1024.0, 800.0]));
    }

    #[test]
    fn the_picture_s_sides_and_middle_are_snapped_onto_too() {
        let mut e = snapping([0.0, 0.0, 2048.0, 2048.0], Grab::Left, (0.0, 1024.0), 50.0);
        e.picture = Some(Some([300.0, 400.0, 900.0, 1000.0]));
        let left_to = |e: &CropEdit, x: f32| e.dragged(Vec2::new(x, 1024.0), SQUARE).map(|r| r[0]);
        assert_eq!(left_to(&e, 330.0), Some(300.0));
        assert_eq!(left_to(&e, 620.0), Some(600.0), "its middle");
        assert_eq!(left_to(&e, 860.0), Some(900.0));
        // nothing painted (or all of it): the canvas's lines alone
        e.picture = Some(None);
        assert_eq!(left_to(&e, 330.0), Some(330.0));
    }

    #[test]
    fn a_locked_corner_snaps_by_the_nearer_line_the_other_side_following() {
        // 3:2 from the top left, the bottom right corner dragged across
        let mut e = snapping([0.0, 0.0, 900.0, 600.0], Grab::BottomRight, (900.0, 600.0), 50.0);
        e.aspect_locked = true;
        // the right side 14 from the canvas's middle (the bottom near nothing): it snaps there
        assert_eq!(e.dragged(Vec2::new(1010.0, 0.0), SQUARE), Some([0.0, 0.0, 1024.0, 683.0]));
        // the bottom 4 from the canvas's middle (the right near nothing): it snaps, the width follows
        assert_eq!(e.dragged(Vec2::new(1530.0, 0.0), SQUARE), Some([0.0, 0.0, 1536.0, 1024.0]));
    }

    #[test]
    fn guides_show_the_lines_the_part_dragged_lies_on() {
        // the right side on the canvas's middle: that line, and those through its ends and middle
        // (the left side lies on the canvas's too, but isn't dragged)
        let mut e = snapping([0.0, 0.0, 2048.0, 2048.0], Grab::Right, (2048.0, 1024.0), 50.0);
        e.rect = Some([0.0, 0.0, 1024.0, 2048.0]);
        assert_eq!(
            e.guides(SQUARE),
            [
                [1024.0, 0.0, 1024.0, 2048.0],
                [0.0, 0.0, 2048.0, 0.0],
                [0.0, 1024.0, 2048.0, 1024.0],
                [0.0, 2048.0, 2048.0, 2048.0]
            ]
        );
        // not snapped the way it moves: none, though its ends and middle lie on the canvas's lines
        e.rect = Some([0.0, 0.0, 1075.0, 2048.0]);
        assert!(e.guides(SQUARE).is_empty());
        // a corner: the two through it
        let mut e = snapping([0.0, 0.0, 2048.0, 2048.0], Grab::TopLeft, (0.0, 0.0), 50.0);
        e.rect = Some([0.0, 1024.0, 1024.0, 2048.0]);
        assert_eq!(e.guides(SQUARE), [[0.0, 0.0, 0.0, 2048.0], [0.0, 1024.0, 2048.0, 1024.0]]);
        // moved whole: those its sides and middles lie on
        let mut e = snapping([0.0, 1024.0, 1024.0, 2048.0], Grab::Move, (512.0, 1536.0), 50.0);
        e.rect = Some([512.0, 1024.0, 1536.0, 2048.0]);
        assert_eq!(
            e.guides(SQUARE),
            [[1024.0, 0.0, 1024.0, 2048.0], [0.0, 1024.0, 2048.0, 1024.0], [0.0, 2048.0, 2048.0, 2048.0]]
        );
        // half a pixel off a line (an odd canvas's middle) is on it; more is not
        let mut e = snapping([0.0, 0.0, 99.0, 99.0], Grab::TopLeft, (0.0, 0.0), 10.0);
        e.rect = Some([50.0, 51.0, 99.0, 99.0]);
        assert_eq!(e.guides((99.0, 99.0)), [[49.5, 0.0, 49.5, 99.0]]);
        // snapping off, turned, or not dragging: none
        let mut e = snapping([0.0, 0.0, 2048.0, 2048.0], Grab::Right, (2048.0, 1024.0), 50.0);
        e.rect = Some([0.0, 0.0, 1024.0, 2048.0]);
        e.snapping = false;
        assert!(e.guides(SQUARE).is_empty());
        e.snapping = true;
        e.angle = 0.2;
        assert!(e.guides(SQUARE).is_empty());
        e.angle = 0.0;
        e.drag = None;
        assert!(e.guides(SQUARE).is_empty());
    }

    #[test]
    fn snapping_is_off_each_time_crop_starts_and_kept_through_reset() {
        let s = CanvasSession::new(100, 100);
        s.crop_begin();
        assert!(!s.crop_shown().unwrap().snapping);
        s.crop_set_snapping(true);
        s.crop_reset();
        assert!(s.crop_shown().unwrap().snapping, "Reset keeps it");
        s.crop_end(false);
        s.crop_begin();
        assert!(!s.crop_shown().unwrap().snapping, "off again");
    }

    #[test]
    fn the_frame_snaps_within_25_points_whatever_the_zoom_and_shows_its_guides() {
        use procraft_engine::geom::Affine;
        use procraft_engine::view::View;
        // (window pixels a point, window pixels a canvas pixel)
        for (display, zoom) in [(2.0, 1.0), (2.0, 0.25), (3.0, 0.5)] {
            let s = CanvasSession::new(2048, 2048);
            s.set_display_scale(display);
            s.crop_begin();
            s.crop_set_snapping(true);
            let reach = 25.0 * display / zoom;
            // the whole canvas framed again, shown at `zoom`; the right side's middle taken and
            // dragged to `x` (canvas pixels), still held
            let drag_right_to = |x: f32| {
                s.crop_reset();
                {
                    let mut st = s.shared.lock();
                    st.view_motion = None;
                    st.view = Some(View::from_affine(Affine::scale(zoom)));
                }
                s.crop_press(2048.0 * zoom, 1024.0 * zoom);
                s.crop_drag(x * zoom, 1024.0 * zoom);
                s.crop_shown().unwrap()
            };
            let c = drag_right_to(1024.0 + reach - 1.0);
            assert_eq!(c.width, 1024.0, "{display} {zoom}");
            // its guides in the window: the line it is on, and those through its ends and middle,
            // running on 50 points past the canvas
            let z = 2048.0 * zoom;
            assert_eq!(c.snap_lines[..4], [z / 2.0, 0.0, z / 2.0, z], "{display} {zoom}");
            assert_eq!(c.snap_lines.len(), 16);
            assert_eq!(c.snap_fade, 50.0 * display);
            s.crop_release();
            assert!(s.crop_shown().unwrap().snap_lines.is_empty(), "gone when let go");
            let c = drag_right_to(1024.0 + reach + 1.0);
            assert_eq!(c.width, (1024.0 + reach + 1.0).round(), "{display} {zoom}");
            assert!(c.snap_lines.is_empty());
            s.crop_release();
            // off: no snapping, no guides
            s.crop_set_snapping(false);
            let c = drag_right_to(1024.0 + 3.0);
            assert_eq!((c.width, c.snap_lines.len()), (1027.0, 0));
            s.crop_release();
            s.crop_set_snapping(true);
        }
    }

    /// A session cropping a 400 x 300 canvas shown at `zoom` with its top left corner at window
    /// point (`x`, `y`), in a 1000 x 800 window.
    fn cropping(zoom: f32, x: f32, y: f32) -> std::sync::Arc<CanvasSession> {
        use procraft_engine::geom::Affine;
        use procraft_engine::view::View;
        let s = CanvasSession::new(400, 300);
        s.crop_begin();
        let mut st = s.shared.lock();
        st.window_size = (1000, 800);
        st.view_motion = None;
        st.view = Some(View::from_affine(Affine::scale(zoom).then(Affine::translate(Vec2::new(x, y)))));
        drop(st);
        s
    }

    fn near(a: &[f32], b: &[f32], by: f32) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(p, q)| (p - q).abs() <= by)
    }

    #[test]
    fn the_turn_turns_the_picture_under_the_frame_which_stays_where_it_shows() {
        let s = cropping(2.0, 100.0, 50.0);
        let before = s.crop_shown().unwrap();
        s.crop_set_angle(0.3);
        let after = s.crop_shown().unwrap();
        assert_eq!(after.angle, 0.3);
        // the frame's corners in the window stay put, upright
        assert!(near(&before.corners, &after.corners, 0.01), "{:?} {:?}", before.corners, after.corners);
        // the canvas turned the other way on the screen, about the frame's middle (canvas 200, 150)
        let view = s.shared.lock().view.unwrap();
        assert!((view.rotation() + 0.3).abs() < 1e-4, "{}", view.rotation());
        assert!(view.to_screen().apply(Vec2::new(200.0, 150.0)).distance(Vec2::new(500.0, 350.0)) < 0.01);
        assert!((view.zoom() - 2.0).abs() < 1e-4, "no zoom");
        // what is kept is turned the same way: Done crops the frame turned on the canvas
        assert_eq!((after.x, after.y, after.width, after.height), (0.0, 0.0, 400.0, 300.0));
        // back to none: the canvas upright again, where it was
        s.crop_set_angle(0.0);
        let view = s.shared.lock().view.unwrap();
        assert!(view.rotation().abs() < 1e-4);
        assert!(view.to_screen().apply(Vec2::ZERO).distance(Vec2::new(100.0, 50.0)) < 0.01);
        // a frame moved first turns about its own middle; a move of the view under way turns too
        s.crop_press(500.0, 350.0);
        s.crop_drag(540.0, 350.0);
        s.crop_release();
        let moved = s.crop_shown().unwrap();
        assert_eq!((moved.x, moved.y), (20.0, 0.0));
        s.fit_canvas_scaled(CROP_SCALE);
        s.crop_set_angle(-0.5);
        let st = s.shared.lock();
        let view = st.view.unwrap();
        assert!(view.to_screen().apply(Vec2::new(220.0, 150.0)).distance(Vec2::new(540.0, 350.0)) < 0.01);
        let to = st.view_motion.as_ref().map(|m| m.to).unwrap();
        assert!((to.rotation() - 0.5).abs() < 1e-4, "where the view goes turns too: {}", to.rotation());
    }

    #[test]
    fn a_turned_frame_shows_its_size_as_it_lies_on_the_screen() {
        let s = cropping(1.0, 300.0, 250.0);
        s.shared.lock().turns_follow_view = true;
        s.crop_set_angle(1.5);
        // the frame upright on the screen: the right side's middle dragged in 30 is still the width
        s.crop_press(700.0, 400.0);
        s.crop_drag(670.0, 400.0);
        let r = s.crop_shown().unwrap().readout.unwrap();
        assert!(r.width.abs_diff(370) <= 1 && r.height.abs_diff(300) <= 1, "{r:?}");
    }

    /// The area of the polygons `parts` (x, y in turn).
    fn covered(parts: &[Vec<f32>]) -> f32 {
        parts
            .iter()
            .map(|p| {
                let v: Vec<Vec2> = p.chunks(2).map(|c| Vec2::new(c[0], c[1])).collect();
                area(&v)
            })
            .sum()
    }

    /// Whether polygon `p` (x, y in turn) is convex.
    fn convex(p: &[f32]) -> bool {
        let v: Vec<Vec2> = p.chunks(2).map(|c| Vec2::new(c[0], c[1])).collect();
        let n = v.len();
        let turns: Vec<f32> = (0..n).map(|i| (v[(i + 1) % n] - v[i]).cross(v[(i + 2) % n] - v[(i + 1) % n])).collect();
        turns.iter().all(|&t| t >= -1e-2) || turns.iter().all(|&t| t <= 1e-2)
    }

    #[test]
    fn outside_the_frame_shows_darkened_and_the_frame_past_the_canvas_shows_the_background() {
        // the canvas at window 300..700 x 250..550
        let s = cropping(1.0, 300.0, 250.0);
        let window = 1000.0 * 800.0;
        let c = s.crop_shown().unwrap();
        assert_eq!(c.veil_colour, 0x5400_0000, "black at a third");
        assert_eq!(c.surround_colour, 0xFFFF_FFFF, "the background's white");
        // the frame is the canvas: the rest of the window darkened, nothing past the canvas
        assert!((covered(&c.veil) - (window - 400.0 * 300.0)).abs() < 1.0, "{}", covered(&c.veil));
        assert!(c.surround.is_empty(), "{:?}", c.surround);
        // grown 100 right and 50 down: that much past the canvas, in the background's colour
        s.crop_press(700.0, 550.0);
        s.crop_drag(800.0, 600.0);
        s.crop_release();
        let c = s.crop_shown().unwrap();
        assert_eq!((c.width, c.height), (500.0, 350.0));
        assert!((covered(&c.surround) - (500.0 * 350.0 - 400.0 * 300.0)).abs() < 1.0, "{}", covered(&c.surround));
        assert!((covered(&c.veil) - (window - 500.0 * 350.0)).abs() < 1.0, "{}", covered(&c.veil));
        // turned, the parts are still convex and cover as much (the canvas turning under the frame)
        s.crop_set_angle(0.4);
        let c = s.crop_shown().unwrap();
        assert!(c.veil.iter().chain(&c.surround).all(|p| convex(p)), "{:?} {:?}", c.veil, c.surround);
        assert!((covered(&c.veil) - (window - 500.0 * 350.0)).abs() < 1.0, "{}", covered(&c.veil));
        let past = covered(&c.surround);
        assert!(past > 500.0 * 350.0 - 400.0 * 300.0, "more of the turned frame is past the canvas: {past}");
        // a coloured background shows its colour; hidden, nothing shows past the canvas
        s.shared.lock().doc.background = [1.0, 0.5, 0.0];
        assert_eq!(s.crop_shown().unwrap().surround_colour, 0xFFFF_8000);
        s.shared.lock().doc.background_visible = false;
        assert!(s.crop_shown().unwrap().surround.is_empty());
        // within the canvas: none past it, and the rest of the window darkened
        s.crop_reset();
        {
            let mut st = s.shared.lock();
            st.view_motion = None;
            st.view = Some(procraft_engine::view::View::from_affine(procraft_engine::geom::Affine::translate(
                Vec2::new(300.0, 250.0),
            )));
            st.doc.background_visible = true;
        }
        s.crop_press(300.0, 250.0);
        s.crop_drag(400.0, 300.0);
        s.crop_release();
        let c = s.crop_shown().unwrap();
        assert!(c.surround.is_empty());
        assert!((covered(&c.veil) - (window - 300.0 * 250.0)).abs() < 1.0, "{}", covered(&c.veil));
    }

    #[test]
    fn a_drag_taken_back_puts_the_frame_where_the_press_found_it() {
        let s = cropping(1.0, 300.0, 250.0);
        s.crop_press(700.0, 400.0);
        s.crop_drag(600.0, 400.0);
        assert_eq!(s.crop_shown().unwrap().width, 300.0);
        s.crop_cancel_drag();
        let c = s.crop_shown().unwrap();
        assert_eq!((c.width, c.size_width), (400.0, 400));
        assert!(c.readout.is_none());
        // a later drag goes nowhere until pressed again
        s.crop_drag(500.0, 400.0);
        assert_eq!(s.crop_shown().unwrap().width, 400.0);
    }
}
