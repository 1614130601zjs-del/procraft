//! QuickShape: a stroke drawn and held snaps to the shape it looks like, redrawn with the same
//! brush along the shape's outline. It stays open while it is edited (its kind changed, its
//! handles dragged) and is kept as drawn with the next thing done.

use std::f32::consts::{PI, TAU};

use procraft_engine::brush::Brush;
use procraft_engine::document::LayerId;
use procraft_engine::geom::Vec2;
use procraft_engine::input::Sample;
use procraft_engine::quickshape::{Anchor, Shape, ShapeKind, end_hook_reach, fit_round, recognise, without_end_hook};
use procraft_engine::stroke::{Stamp, StrokeBuilder};
use procraft_gpu::{Canvas, SecondStroke, StrokeStyle};

use crate::{CanvasSession, PointerKind, State};

mod provisional;

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum QuickShapeKind {
    Line,
    Polyline,
    Arc,
    Curve,
    Ellipse,
    Circle,
    Triangle,
    EquilateralTriangle,
    Quadrilateral,
    Rectangle,
    Square,
}

impl From<ShapeKind> for QuickShapeKind {
    fn from(k: ShapeKind) -> QuickShapeKind {
        match k {
            ShapeKind::Line => QuickShapeKind::Line,
            ShapeKind::Polyline => QuickShapeKind::Polyline,
            ShapeKind::Arc => QuickShapeKind::Arc,
            ShapeKind::Curve => QuickShapeKind::Curve,
            ShapeKind::Ellipse => QuickShapeKind::Ellipse,
            ShapeKind::Circle => QuickShapeKind::Circle,
            ShapeKind::Triangle => QuickShapeKind::Triangle,
            ShapeKind::EquilateralTriangle => QuickShapeKind::EquilateralTriangle,
            ShapeKind::Quadrilateral => QuickShapeKind::Quadrilateral,
            ShapeKind::Rectangle => QuickShapeKind::Rectangle,
            ShapeKind::Square => QuickShapeKind::Square,
        }
    }
}

impl From<QuickShapeKind> for ShapeKind {
    fn from(k: QuickShapeKind) -> ShapeKind {
        match k {
            QuickShapeKind::Line => ShapeKind::Line,
            QuickShapeKind::Polyline => ShapeKind::Polyline,
            QuickShapeKind::Arc => ShapeKind::Arc,
            QuickShapeKind::Curve => ShapeKind::Curve,
            QuickShapeKind::Ellipse => ShapeKind::Ellipse,
            QuickShapeKind::Circle => ShapeKind::Circle,
            QuickShapeKind::Triangle => ShapeKind::Triangle,
            QuickShapeKind::EquilateralTriangle => ShapeKind::EquilateralTriangle,
            QuickShapeKind::Quadrilateral => ShapeKind::Quadrilateral,
            QuickShapeKind::Rectangle => ShapeKind::Rectangle,
            QuickShapeKind::Square => ShapeKind::Square,
        }
    }
}

/// How a curve's anchor sits: its controls mirrored either side of it, free of each other, or
/// turned along their own spans as a corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum QuickShapeAnchor {
    Smooth,
    Broken,
    Corner,
}

/// The shape a stroke snapped to: its kind, the kinds it can be shown as instead (its own first),
/// its editing handles (window points, x and y in turn), and how each of a curve's anchors sits.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct QuickShapeInfo {
    pub kind: QuickShapeKind,
    pub choices: Vec<QuickShapeKind>,
    pub handles: Vec<f32>,
    pub anchors: Vec<QuickShapeAnchor>,
}

/// A snapped stroke being shown and edited.
pub(crate) struct ShapeEdit {
    shape: Shape,
    /// As it first snapped; as it was before each drag, the latest last; and what undo took back
    /// of those, for redo.
    first: Shape,
    earlier: Vec<Shape>,
    later: Vec<Shape>,
    choices: Vec<ShapeKind>,
    /// The stroke as drawn (canvas points), which other kinds are fitted to.
    drawn: Vec<Vec2>,
    /// What the pen did along it.
    along: StrokeAlong,
    /// How each of a curve's anchors sits, by anchor: kept rather than read off the shape, as a
    /// broken pair can look like a corner.
    modes: Vec<Anchor>,
    /// While the pen that drew it is still down.
    held: Option<Held>,
    /// The stroke it was made of, for undo to go back to.
    stroke: Option<DrawnStroke>,
    /// Moved since its stroke was last drawn: drawn again as the next frame is, or as it is kept.
    /// A drag's moves come faster than frames, and each would lay the whole stroke again.
    stale: bool,
    /// Its stroke being made again elsewhere as it is dragged about (see
    /// [`State::draw_moved_shape`]).
    replot: Option<Replot>,
    /// How many times it has moved, and how many of those moves the stroke laid shows.
    moves: u64,
    laid_moves: u64,
    /// Being dragged by a handle, its outline or itself (see [`ShapeEdit::moving`]).
    dragging: bool,
    /// Its stroke's stamps as last made, which a drag moves along with it (see [`PlotMove`]); and
    /// whether the stroke laid now is those moved, spaced afresh once the shape stops moving.
    plots: Option<ShapePlots>,
    moved_plots: bool,
    /// Its stroke shown from a smaller canvas while it is moved about (see `provisional.rs`), and
    /// whether it couldn't be.
    provisional: Option<Box<provisional::ShapeProvisional>>,
    provisional_refused: bool,
    /// Its stroke not laid yet: the canvas's open stroke is still the stroke as drawn (or nothing),
    /// which its first goes in place of at once (see `Canvas::replace_drawn_with_shape`).
    unlaid: bool,
}

/// A shape's stroke being made again on a thread of its own as the shape is dragged about: the
/// frames go on meanwhile, the stroke shown as it was last laid, and it is laid as a frame finds it
/// made. What it was made for (the shape's moves), and the stroke once made.
struct Replot {
    moves: u64,
    made: std::sync::mpsc::Receiver<Made>,
}

/// A shape's stroke as it is to be made: its builders, a dual brush's second's too, and the
/// samples along the shape (made with [`ShapeBuild::make`]); and the shape's moves it shows.
struct ShapeBuild {
    first: StrokeBuilder,
    second: Option<StrokeBuilder>,
    samples: Vec<Sample>,
    moves: u64,
    shape: Shape,
    scale: f32,
}

/// A shape's stroke made: its builders ended, and their final stamps.
struct Made {
    first: (StrokeBuilder, Vec<Stamp>),
    second: Option<(StrokeBuilder, Vec<Stamp>)>,
    moves: u64,
    shape: Shape,
    scale: f32,
}

impl ShapeBuild {
    /// The stroke made along the shape: only its finished stamps (none made on the way), a dual
    /// brush's second on a thread of its own meanwhile.
    fn make(self) -> Made {
        let ShapeBuild { first, second, samples, moves, shape, scale } = self;
        let along = |mut builder: StrokeBuilder| {
            builder.add_quietly(&samples);
            let stamps = builder.finish();
            (builder, stamps)
        };
        let (first, second) = std::thread::scope(|scope| {
            // (made here after the first where no thread can be had)
            let second = second.map(|b| {
                let spare = b.clone();
                let thread = std::thread::Builder::new().name("procraft-shape-second".to_owned());
                thread.spawn_scoped(scope, || along(b)).map_err(|_| Box::new(spare))
            });
            let first = along(first);
            let second = second.and_then(|made| match made {
                Ok(thread) => thread.join().ok(),
                Err(spare) => Some(along(*spare)),
            });
            (first, second)
        });
        Made { first, second, moves, shape, scale }
    }
}

impl ShapeEdit {
    fn new(
        shape: Shape,
        choices: Vec<ShapeKind>,
        drawn: Vec<Vec2>,
        along: StrokeAlong,
        held: Option<Held>,
        stroke: Option<DrawnStroke>,
    ) -> ShapeEdit {
        let first = shape.clone();
        let modes = initial_curve_modes(&shape);
        let (earlier, later) = (Vec::new(), Vec::new());
        ShapeEdit {
            shape,
            first,
            earlier,
            later,
            choices,
            drawn,
            along,
            modes,
            held,
            stroke,
            stale: false,
            replot: None,
            moves: 0,
            laid_moves: 0,
            dragging: false,
            plots: None,
            moved_plots: false,
            provisional: None,
            provisional_refused: false,
            unlaid: true,
        }
    }

    /// Whether it is being moved about: held by the pen that drew it or on its outline, or dragged.
    fn moving(&self) -> bool {
        self.held.is_some() || self.dragging
    }

    /// It moved: its stroke is to be drawn again.
    fn moved(&mut self) {
        self.stale = true;
        self.moves += 1;
    }

    /// Lets go of the stamps it was last laid with, as a shape opened again has none to move along
    /// (for tests).
    #[cfg(test)]
    pub(crate) fn forget_plots(&mut self) {
        self.plots = None;
    }

    /// How many of its moves the stroke laid trails behind (for tests).
    #[cfg(test)]
    pub(crate) fn moves_behind(&self) -> u64 {
        self.moves.saturating_sub(self.laid_moves)
    }

    /// A drag undone can be done again.
    pub(crate) fn can_redo(&self) -> bool {
        !self.later.is_empty()
    }

    /// Whether it is still held: by the pen that drew it, or by a drag on its outline.
    pub(crate) fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// The samples its stroke is drawn along: its outline, the pen doing as it did along the stroke
    /// it was made of. An ellipse goes where the stroke went, each of its points taken onto it: a
    /// stroke that didn't close stays open there, as drawn, rather than meeting itself in a seam.
    pub(crate) fn samples(&self) -> Vec<Sample> {
        let outline = match self.shape.kind {
            ShapeKind::Ellipse | ShapeKind::Circle => {
                along_ellipse(&self.shape.nodes, &self.drawn).unwrap_or_else(|| self.shape.outline())
            }
            _ => self.shape.outline(),
        };
        resample(&outline, &self.along)
    }

    /// What its stroke's randomness is seeded with: the stroke's own, so that laid along the shape
    /// (as it snaps, and again as it is edited) each stamp keeps what the stroke's stamp in its
    /// place drew: its turn, size and colour, and the stroke's own turn and colour.
    pub(crate) fn seed(&self) -> u32 {
        self.stroke.as_ref().map_or(SHAPE_SEED, |s| s.seed)
    }

    /// Its kind as a plugin is told it, and its nodes (canvas pixels).
    pub(crate) fn geometry(&self) -> (u8, Vec<Vec2>) {
        (u8::try_from(shape_number(self.shape.kind)).unwrap_or(0), self.shape.nodes.clone())
    }
}

/// The two native stamp plots at the last rebuild, before applying symmetry.
struct ShapePlots {
    shape: Shape,
    scale: f32,
    primary: Vec<Stamp>,
    secondary: Option<Vec<Stamp>>,
}

struct PlotMove {
    from: Vec2,
    to: Vec2,
    basis: PlotBasis,
}

enum PlotBasis {
    Similarity { factor: Vec2, turn: f32 },
    Ellipse { from: [Vec2; 2], to: [Vec2; 2], determinant: f32 },
}

impl PlotMove {
    #[cfg(test)]
    fn between(from: &Shape, to: &Shape) -> Option<Self> {
        Self::between_by(from, to, 1.25)
    }

    /// [`PlotMove::between`], the move grown or shrunk by up to `most` (and down to its inverse).
    fn between_by(from: &Shape, to: &Shape, most: f32) -> Option<Self> {
        if from.kind != to.kind || from.nodes.len() != to.nodes.len() {
            return None;
        }
        let (start, end) = (*from.nodes.first()?, *to.nodes.first()?);
        // Use the longest span from the first node to keep rounding errors small.
        let (a, b) = from
            .nodes
            .iter()
            .zip(&to.nodes)
            .map(|(&a, &b)| (a - start, b - end))
            .max_by(|(a, _), (b, _)| a.dot(*a).total_cmp(&b.dot(*b)))?;
        let length = a.dot(a);
        if length < 1.0 {
            return None;
        }
        let in_range = |square: f32| (most.recip().powi(2)..=most.powi(2)).contains(&square);
        let factor = Vec2::new(a.dot(b) / length, a.cross(b) / length);
        let basis = PlotBasis::Similarity { factor, turn: factor.y.atan2(factor.x) };
        let moved = Self { from: start, to: end, basis };
        if in_range(factor.dot(factor))
            && from.nodes.iter().zip(&to.nodes).all(|(&a, &b)| moved.place_point(a).0.distance(b) <= 0.002)
        {
            return Some(moved);
        }
        // An ellipse's handles can resize its axes independently. Keep the same points around
        // its outline and turn each dab with its local tangent. Large changes refresh spacing.
        if from.kind != ShapeKind::Ellipse {
            return None;
        }
        let axes = |shape: &Shape, center| Some([*shape.nodes.get(1)? - center, *shape.nodes.get(2)? - center]);
        let [a, b] = axes(from, start)?;
        let [c, d] = axes(to, end)?;
        let determinant = a.cross(b);
        if determinant.abs() < 1.0
            || determinant * c.cross(d) <= 0.0
            || !in_range(c.dot(c) / a.dot(a))
            || !in_range(d.dot(d) / b.dot(b))
        {
            return None;
        }
        Some(Self { from: start, to: end, basis: PlotBasis::Ellipse { from: [a, b], to: [c, d], determinant } })
    }

    fn place_point(&self, at: Vec2) -> (Vec2, f32) {
        let p = at - self.from;
        match self.basis {
            PlotBasis::Similarity { factor, turn } => {
                (self.to + Vec2::new(p.x * factor.x - p.y * factor.y, p.x * factor.y + p.y * factor.x), turn)
            }
            PlotBasis::Ellipse { from: [a, b], to: [c, d], determinant } => {
                let u = p.cross(b) / determinant;
                let v = a.cross(p) / determinant;
                let before = b * u - a * v;
                let after = d * u - c * v;
                (self.to + c * u + d * v, before.cross(after).atan2(before.dot(after)))
            }
        }
    }

    fn place(&self, stamps: &[Stamp], builder: &StrokeBuilder) -> Vec<Stamp> {
        let follow = builder.path_angle_share();
        let grain = builder.brush().setting("grain_rotation");
        stamps
            .iter()
            .map(|&stamp| {
                let (center, turn) = self.place_point(stamp.center);
                let turn = turn * follow;
                Stamp { center, angle: stamp.angle + turn, grain_turn: stamp.grain_turn + turn * grain, ..stamp }
            })
            .collect()
    }
}

/// A stroke made a shape, as it can be laid again: where, its builder as it began and its input,
/// and a dual brush's second, which its shape is drawn with too.
pub(crate) struct DrawnStroke {
    layer: LayerId,
    style: StrokeStyle,
    builder: StrokeBuilder,
    samples: Vec<Sample>,
    /// What its randomness was seeded with: a brush engine draws it again the same.
    seed: u32,
    second: Option<SecondAgain>,
}

/// A dual brush's second as its stroke began, to draw it again (along a shape, or the stroke a
/// shape gave way to): how it is laid and combines, and its builder before any input.
#[derive(Clone)]
pub(crate) struct SecondAgain {
    pub(crate) stroke: SecondStroke,
    pub(crate) fresh: StrokeBuilder,
}

/// A shape kept, as it first snapped, or the stroke it gave way to: which stroke the canvas counts
/// what was laid as (see `Canvas::step_of_stroke`) tells if it still stands.
pub(crate) struct KeptShape {
    first: Shape,
    choices: Vec<ShapeKind>,
    drawn: Vec<Vec2>,
    along: StrokeAlong,
    stroke: DrawnStroke,
    laid_as: u64,
    /// The shape as kept.
    shape: Shape,
    /// Kept as it was edited (dragged, or another kind chosen): the shape before its first edit,
    /// which undo takes it back to, all its edits as one step.
    before_edits: Option<Shape>,
    /// Those edits undone: the shape as they left it, which redo puts back as one step.
    edits_undone: Option<Shape>,
}

/// A snapped shape whose pen is still down: shown as worked out afresh from the shape as it
/// snapped, at each move.
struct Held {
    snapped: Shape,
    /// Where the pen was when it snapped, and where it is (canvas points): the shape turns and
    /// grows about its pivot as the one goes to the other.
    from: Vec2,
    at: Vec2,
    /// A finger tapped it (an odd number of times): the kind as [`Shape::snapped`] makes it, the
    /// turn in whole steps.
    finger: bool,
}

/// A stroke as it began (and, once kept, what it drew), so that QuickShape can redraw it as a
/// shape after it has ended.
pub(crate) struct LastStroke {
    pub(crate) layer: LayerId,
    pub(crate) style: StrokeStyle,
    pub(crate) brush: Brush,
    pub(crate) diameter: f32,
    pub(crate) pointer: PointerKind,
    /// What it drew (canvas points) and how fast it went.
    pub(crate) drawn: Vec<Vec2>,
    pub(crate) pace: f32,
    /// Which stroke the canvas counts it as (see `Canvas::step_of_stroke`): once it is laid, its
    /// step is the last made unless something has been done since.
    pub(crate) stroke: u64,
    /// Its builder as it began (none for a brush engine's dual brush), and its input.
    pub(crate) fresh: Option<StrokeBuilder>,
    /// A dual brush's second as it began.
    pub(crate) second: Option<SecondAgain>,
    pub(crate) samples: Vec<Sample>,
    /// Its builder as it began (a dual brush's first), for the line a shape is fitted to.
    pub(crate) line: StrokeBuilder,
    /// What its randomness was seeded with.
    pub(crate) seed: u32,
}

impl LastStroke {
    /// The line a shape is fitted to, from the stroke's input `samples`: smoothed as the stroke
    /// smoothed it, but for streamline and the tapers (see [`StrokeBuilder::shape_line`]); the
    /// points `drawn` if that leaves too little.
    fn shape_line(&self, samples: &[Sample], drawn: &[Vec2]) -> Vec<Vec2> {
        let line = self.line.shape_line(samples);
        if line.len() >= 2 { line } else { drawn.to_vec() }
    }

    /// The stroke as it can be laid again, given its input.
    fn laid_again(&self, samples: Vec<Sample>) -> Option<DrawnStroke> {
        let builder = self.fresh.clone()?;
        let second = self.second.clone();
        Some(DrawnStroke { layer: self.layer, style: self.style, builder, samples, seed: self.seed, second })
    }
}

/// What a shape's stroke's randomness is seeded with where it has no stroke of its own to take it
/// from (see [`ShapeEdit::seed`]).
pub(crate) const SHAPE_SEED: u32 = 0x5eed_1234;

/// What a dual brush's second's randomness is seeded with, for a stroke seeded with `seed` (as a
/// stroke drawn seeds it).
fn second_seed(seed: u32) -> u32 {
    seed ^ 0x5eed_0002
}

/// Whether stroke `number` (see [`Canvas::strokes_ended`]) made the last step: laid, or its end still
/// queued for the frames to lay (an undo queued now takes it back once they have).
fn last_step_is(canvas: &Canvas, number: u64) -> bool {
    canvas.step_of_stroke(number) == Some(canvas.steps_made())
        || (number == canvas.strokes_ended() && canvas.steps_a_queued_stroke(true))
}

/// Begins the canvas's stroke for `stroke` again, as it began: a dual brush's with its second.
fn begin_again(canvas: &mut Canvas, stroke: &DrawnStroke) {
    match &stroke.second {
        Some(second) => canvas.begin_dual_stroke(stroke.layer, stroke.style, second.stroke),
        None => canvas.begin_stroke(stroke.layer, stroke.style),
    }
}

/// The outline is redrawn with samples this far apart (canvas pixels), at the pace its stroke was
/// drawn: this if that isn't known (canvas pixels a millisecond).
const SAMPLE_STEP: f32 = 2.0;
pub(crate) const SAMPLE_PACE: f32 = 1.0;
/// A stroke counts as moving between two of its samples this far apart (canvas pixels), and a
/// step of it takes no longer than this (milliseconds): a pause, or the hold that snaps it, is no
/// part of how fast it was drawn.
const PACE_MOVED: f32 = 0.5;
const PACE_MOST_MS: f64 = 50.0;
/// A step of a shape's stroke goes no slower or faster than this many times its usual pace: a
/// crawl of a few pixels is no reason for a shape to stop there.
const PACE_MOST_OFF: f32 = 8.0;

/// How near a stroke's end, at most, a hook is looked for: points on the screen.
const END_HOOK_POINTS: f32 = 30.0;

impl State {
    /// `line` (canvas pixels) without a hook at its end, as a shape is fitted to.
    fn without_end_hook(&self, line: Vec<Vec2>) -> Vec<Vec2> {
        let zoom = self.view.map_or(1.0, |v| v.zoom()).max(1e-6);
        let reach = end_hook_reach(&line, END_HOOK_POINTS * self.display_scale / zoom);
        without_end_hook(&line, reach).to_vec()
    }

    /// Notes a stroke's input, for QuickShape.
    pub(crate) fn remember_input(&mut self, samples: &[Sample]) {
        if !samples.is_empty() {
            // when the stroke was last heard from, for its sound (a plugin's)
            self.sound_heard = Some(std::time::Instant::now());
        }
        for s in samples.iter().filter(|s| s.is_finite()) {
            if self.drawn.last().is_some_and(|last| last.distance(s.pos) >= PACE_MOVED) {
                self.drawn_moving += (s.time_ms - self.drawn_at).clamp(0.0, PACE_MOST_MS);
            }
            self.drawn_at = s.time_ms;
            self.drawn.push(s.pos);
        }
        self.drawn_samples.extend_from_slice(samples);
    }

    /// `edit`'s shape was just kept: undo can take back its edits, all at once, then give back the
    /// stroke it was made of.
    pub(crate) fn note_kept_shape(&mut self, edit: Option<Box<ShapeEdit>>) {
        let Some(ShapeEdit { shape, first, earlier, choices, drawn, along, stroke: Some(stroke), .. }) =
            edit.map(|e| *e)
        else {
            return;
        };
        // (its step made by the frames as they lay it: made here, by a render that shows nothing,
        // all of a heavy brush's shape still to lay went at once, holding the canvas for seconds)
        let Some(canvas) = self.canvas.as_ref() else { return };
        let laid_as = canvas.strokes_ended();
        let before_edits = earlier.into_iter().next();
        self.kept_shape = Some(Box::new(KeptShape {
            first,
            choices,
            drawn,
            along,
            stroke,
            laid_as,
            shape,
            before_edits,
            edits_undone: None,
        }));
    }

    /// Whether `kept` is still the last thing done, with nothing undone after it: its step is the last
    /// made (once it has been laid).
    fn still_stands(&self, kept: &KeptShape) -> bool {
        self.canvas.as_ref().is_some_and(|c| last_step_is(c, kept.laid_as) && !c.can_redo())
    }

    /// There is a shape for redo to put back: in place of the stroke it gave way to, or as it was
    /// edited, in place of it as it was before.
    pub(crate) fn shape_to_redo(&self) -> bool {
        self.unkept_stands()
            || self.kept_shape.as_ref().is_some_and(|kept| kept.edits_undone.is_some() && self.still_stands(kept))
    }

    /// The stroke a shape gave way to is the last thing done.
    fn unkept_stands(&self) -> bool {
        self.unkept_shape.as_ref().is_some_and(|kept| self.still_stands(kept))
    }

    /// The shape last kept, if it is the last thing done and was edited, goes back to how it was
    /// before its first edit: all its edits (each drag) one step.
    fn undo_edits(&mut self) -> bool {
        if !self.frames_lay_elsewhere() {
            self.flush();
        }
        let edited =
            self.kept_shape.as_ref().is_some_and(|kept| kept.before_edits.is_some() && self.still_stands(kept));
        let Some(mut kept) = self.kept_shape.take_if(|_| edited) else { return false };
        let Some(before) = kept.before_edits.take() else { return false };
        let edited = kept.shape.clone();
        self.lay_kept(kept, before, None, Some(edited))
    }

    /// The edits [`State::undo_edits`] took back, if nothing has been done since, made again: the
    /// shape as they left it, one step.
    fn redo_edits(&mut self) -> bool {
        if !self.frames_lay_elsewhere() {
            self.flush();
        }
        let undone =
            self.kept_shape.as_ref().is_some_and(|kept| kept.edits_undone.is_some() && self.still_stands(kept));
        let Some(mut kept) = self.kept_shape.take_if(|_| undone) else { return false };
        let Some(edited) = kept.edits_undone.take() else { return false };
        let before = kept.shape.clone();
        self.lay_kept(kept, edited, Some(before), None)
    }

    /// The shape `kept` stands for, its step the last made, laid again as `shape` in place of that
    /// step, and kept: undo then takes it back to `before_edits` (if any), and redo puts
    /// `edits_undone` (if any) in its place.
    fn lay_kept(
        &mut self,
        kept: Box<KeptShape>,
        shape: Shape,
        before_edits: Option<Shape>,
        edits_undone: Option<Shape>,
    ) -> bool {
        let Some(canvas) = self.canvas.as_mut() else { return false };
        canvas.undo();
        begin_again(canvas, &kept.stroke);
        let KeptShape { first, choices, drawn, along, stroke, .. } = *kept;
        self.stroke = Some(Box::new(stroke.builder.clone()));
        self.second = None;
        let mut edit = ShapeEdit::new(first, choices, drawn, along, None, Some(stroke));
        edit.shape = shape;
        self.shape = Some(Box::new(edit));
        self.draw_shape();
        self.finish_stroke();
        if let Some(kept) = self.kept_shape.as_mut() {
            kept.before_edits = before_edits;
            kept.edits_undone = edits_undone;
        }
        true
    }

    /// The shape last kept, if it is the last thing done, gives way to the stroke it was made of.
    fn back_to_stroke(&mut self) -> bool {
        // (a shape whose stroke the frames are still laying is undone behind it, as they lay it)
        if !self.frames_lay_elsewhere() {
            self.flush();
        }
        let Some(mut kept) = self.kept_shape.take().filter(|kept| self.still_stands(kept)) else { return false };
        let Some(canvas) = self.canvas.as_mut() else { return false };
        canvas.undo();
        begin_again(canvas, &kept.stroke);
        // a brush engine's stroke drawn by it again, as it was
        let mut builder = self.engine_again(kept.stroke.builder.clone(), kept.stroke.layer, kept.stroke.seed);
        let mut second = kept.stroke.second.as_ref().map(|s| s.fresh.clone());
        let guide = self.doc.stroke_guide();
        let Some(canvas) = self.canvas.as_mut() else { return false };
        crate::draw_samples(canvas, &mut builder, second.as_mut(), &kept.stroke.samples, &guide, false);
        crate::close_stroke(canvas, builder, second, &guide);
        // (laid by the frames, as a stroke drawn is: redo lays what is left first)
        kept.laid_as = canvas.strokes_ended();
        self.unkept_shape = Some(kept);
        true
    }

    /// The stroke a shape gave way to, if it is the last thing done, is that shape again, as it was
    /// when it gave way (its edits, if undone, still there for redo).
    fn back_to_shape(&mut self) -> bool {
        if !self.frames_lay_elsewhere() {
            self.flush();
        }
        if !self.unkept_stands() {
            return false;
        }
        let Some(mut kept) = self.unkept_shape.take() else { return false };
        let (before, undone) = (kept.before_edits.take(), kept.edits_undone.take());
        let shape = kept.shape.clone();
        self.lay_kept(kept, shape, before, undone)
    }

    /// Redraws the open stroke along the shape's outline, here and now (a stroke still being made
    /// for it elsewhere is let go, and one shown from a smaller canvas laid here instead).
    fn draw_shape(&mut self) {
        self.end_provisional_shape();
        if let Some(build) = self.shape_build() {
            let made = build.make();
            self.lay_made(made);
        }
    }

    /// The stroke along the shape's outline as it is to be made (see [`ShapeBuild`]); none without
    /// a shape or a stroke. A stroke still being made for it elsewhere is let go.
    fn shape_build(&mut self) -> Option<ShapeBuild> {
        if let Some(edit) = self.shape.as_mut() {
            edit.stale = false;
            edit.replot = None;
        }
        let (Some(edit), Some(old)) = (self.shape.as_ref(), self.stroke.as_ref()) else { return None };
        let (moves, shape, seed) = (edit.moves, edit.shape.clone(), edit.seed());
        // (the brush scaled as the stroke was, the canvas zoomed since or not)
        let scale = old.scale();
        // the outline is the path: nothing smooths it, or round its corners
        let builder = StrokeBuilder::with_seed(old.brush().clone(), old.diameter(), old.pointer(), seed)
            .scaled(scale)
            .exact_path()
            .drawn_like(old);
        let builder = crate::pressure::pressed_like(builder, old);
        let samples = edit.samples();
        // a dual brush's second drawn along it too, as the stroke drew it
        let second = edit.stroke.as_ref().and_then(|s| s.second.as_ref()).map(|s| {
            let fresh = &s.fresh;
            let builder =
                StrokeBuilder::with_seed(fresh.brush().clone(), fresh.diameter(), fresh.pointer(), second_seed(seed))
                    .scaled(scale)
                    .exact_path()
                    .drawn_like(fresh);
            crate::pressure::pressed_like(builder, fresh)
        });
        // a brush engine's stroke drawn by it along the shape
        let first = self.engine_again(builder, self.doc.current(), seed);
        Some(ShapeBuild { first, second, samples, moves, shape, scale })
    }

    /// Lays the stroke `made` along the shape as the open stroke.
    fn lay_made(&mut self, made: Made) {
        let Made { first: (builder, stamps), second, moves, shape, scale } = made;
        if let Some(edit) = self.shape.as_mut() {
            edit.laid_moves = moves;
            edit.moved_plots = false;
        }
        let (second, second_stamps) = match second {
            Some((builder, stamps)) => (Some(builder), Some(stamps)),
            None => (None, None),
        };
        // (kept to be moved along with a drag; not a brush engine's, nor a plugin layer's)
        let plots = (!builder.is_outside() && self.recording.is_none()).then(|| ShapePlots {
            shape,
            scale,
            primary: stamps.clone(),
            secondary: second_stamps.clone(),
        });
        self.lay_shape_stamps(stamps, second_stamps);
        if let Some(edit) = self.shape.as_mut() {
            edit.plots = plots;
        }
        self.stroke = Some(Box::new(builder));
        self.second = second.map(Box::new);
    }

    /// The stamps last made for the shape moved along with it as it has moved since (see
    /// [`PlotMove`]), its first's and a dual brush's second's: none where they can't be (no stamps
    /// kept, the brush's size changed, or a move that isn't one).
    fn moved_shape_stamps(&self) -> Option<(Vec<Stamp>, Option<Vec<Stamp>>)> {
        self.moved_shape_stamps_by(1.25)
    }

    /// [`State::moved_shape_stamps`], the move grown or shrunk by up to `most`.
    fn moved_shape_stamps_by(&self, most: f32) -> Option<(Vec<Stamp>, Option<Vec<Stamp>>)> {
        let edit = self.shape.as_ref()?;
        let plots =
            edit.plots.as_ref().filter(|plots| plots.scale == self.stroke.as_ref().map_or(1.0, |s| s.scale()))?;
        let moved = PlotMove::between_by(&plots.shape, &edit.shape, most)?;
        let first = moved.place(&plots.primary, self.stroke.as_ref()?);
        let second = match &plots.secondary {
            Some(plot) => Some(moved.place(plot, self.second.as_ref()?)),
            None => None,
        };
        Some((first, second))
    }

    /// Lays the shape's stroke as its stamps `first` and a dual brush's second's `second` make it, as
    /// itself: a brush painting in place or with a second too, however long it takes to lay (the
    /// frames lay it a share at a time, the picture held until it is laid, see [`State::draw_moved_shape`]).
    fn lay_shape_stamps(&mut self, first: Vec<Stamp>, second: Option<Vec<Stamp>>) {
        // with a symmetry guide on, its copies too, as the stroke had them and as it is kept
        let guide = self.doc.stroke_guide();
        let Some(canvas) = self.canvas.as_mut() else { return };
        // nothing drawn ahead of the pen before it snapped stays over the shape
        canvas.set_prediction(&[]);
        canvas.set_tip(&[]);
        // (a brush engine's dual brush goes on as its first alone)
        let second_copies = second.as_ref().map(|second| crate::guide::mirrored(&guide, second));
        let first = crate::guide::mirrored(&guide, &first);
        // the shape's first stroke goes in place of the stroke as drawn, which no longer shows
        // while it is laid
        if self.shape.as_mut().is_some_and(|e| std::mem::replace(&mut e.unlaid, false)) {
            canvas.replace_drawn_with_shape(&first, second_copies.as_deref());
        } else {
            canvas.replace_shape_stamps(&first, second_copies.as_deref());
        }
        // (all of it shown: nothing more is to come of its last display frame)
        canvas.lay_held();
    }

    /// The shape stops moving (see [`ShapeEdit::moving`]): stamps moved along with the drag are made
    /// afresh for where it stopped, and a move still to be laid is laid, by the next frames.
    fn stopped_moving(&mut self) {
        let Some(edit) = self.shape.as_ref() else { return };
        if !edit.moving() && (edit.stale || edit.replot.is_some() || edit.moved_plots) {
            self.needs_frame = true;
        }
    }

    /// Redraws the open stroke along the shape if it moved since it was last drawn, as a frame is
    /// drawn (see [`ShapeEdit::stale`]). The stroke is made on a thread of its own, the frames going
    /// on meanwhile, and laid by the first frame to find it made; one moved since is made again then.
    /// Made in the frame, a big shape held each frame of its drag for as long as its stroke took to
    /// make (a third of a second for a wet brush round a whole canvas). A brush engine's (a plugin's)
    /// is made here.
    pub(crate) fn draw_moved_shape(&mut self) {
        // a heavy shape moved about: shown from a smaller canvas (see `provisional.rs`)
        if self.provisional_frame() {
            return;
        }
        let busy = self.canvas.as_ref().is_some_and(|canvas| canvas.relaying() || canvas.catching_up());
        // stamps moved along with a drag now over are made afresh for where it stopped
        if let Some(edit) = self.shape.as_mut()
            && edit.moved_plots
            && !edit.moving()
        {
            edit.stale = true;
        }
        // while it is moved about, its stroke still being laid is laid to its end before the next is
        // given, the latest move then: begun again at each move, a heavy brush's shape (wet paint, a
        // second, big) that takes a slow GPU longer than a frame to lay never showed where it was
        // dragged. So it shows as itself, at the pace the GPU lays it. What is made meanwhile waits.
        let wait = busy && self.shape.as_ref().is_some_and(|edit| edit.moving());
        if wait && self.shape.as_ref().is_some_and(|edit| edit.replot.is_some()) {
            self.needs_frame = true;
            return;
        }
        let waited = self.shape.as_ref().and_then(|e| e.replot.as_ref()).map(|r| r.made.try_recv());
        match waited {
            // (made for a move gone past once the shape has stopped: made again at once below, not
            // laid only to be laid again)
            Some(Ok(made)) if self.shape.as_ref().is_some_and(|e| !e.moving() && e.moves != made.moves) => {}
            Some(Ok(made)) => self.lay_made(made),
            // (still being made: the stamps made before moved along meanwhile, where they can be)
            Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {
                if !self.shape.as_ref().is_some_and(|e| e.stale && e.moving()) || !self.lay_moved_shape() {
                    self.needs_frame = true;
                    return;
                }
            }
            // (made nowhere: made here)
            Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                if let Some(edit) = self.shape.as_mut() {
                    edit.stale = true;
                }
            }
            None => {}
        }
        if let Some(edit) = self.shape.as_mut() {
            edit.replot = None;
        }
        let Some(edit) = self.shape.as_ref().filter(|edit| edit.stale) else { return };
        // moved about, the stamps made before moved along with it rather than made again (laid once
        // the canvas has laid what it was given before)
        if edit.moving() && self.moved_shape_stamps().is_some() {
            if wait {
                self.needs_frame = true;
            } else {
                self.lay_moved_shape();
            }
            return;
        }
        if let Some(made) = self.make_shape_elsewhere() {
            self.lay_made(made);
        }
    }

    /// The stroke along the shape's outline made on a thread of its own, laid by the first frame to
    /// find it made (see [`State::draw_moved_shape`]); made here, and given, where it can't be (a brush
    /// engine's, which draws it here, or no thread to be had).
    fn make_shape_elsewhere(&mut self) -> Option<Made> {
        let build = self.shape_build()?;
        if build.first.is_outside() {
            return Some(build.make());
        }
        let moves = build.moves;
        let (send, made) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new().name("procraft-shape-stroke".to_owned());
        match thread.spawn(move || {
            // (nothing waits for it once the shape is gone, or drawn here since)
            let _ = send.send(build.make());
        }) {
            Ok(_) => {
                if let Some(edit) = self.shape.as_mut() {
                    edit.replot = Some(Replot { moves, made });
                }
                self.needs_frame = true;
                None
            }
            Err(e) => {
                log::warn!("making a shape's stroke elsewhere: {e}");
                self.shape_build().map(ShapeBuild::make)
            }
        }
    }

    /// Lays the stamps last made for the shape moved along with it (see
    /// [`State::moved_shape_stamps`]), a stroke still being made for it let go. Whether it could.
    fn lay_moved_shape(&mut self) -> bool {
        let Some((first, second)) = self.moved_shape_stamps() else { return false };
        self.lay_shape_stamps(first, second);
        if let Some(edit) = self.shape.as_mut() {
            edit.stale = false;
            edit.replot = None;
            edit.laid_moves = edit.moves;
            edit.moved_plots = true;
        }
        true
    }

    /// The open stroke along the shape as it is now, laid before this returns: the stroke being made
    /// for it elsewhere waited for, or one made here if it has moved since (before it is kept).
    pub(crate) fn draw_shape_now(&mut self) {
        // (shown from a smaller canvas: laid as itself, here)
        let ended = self.end_provisional_shape();
        let pending = self.shape.as_mut().and_then(|e| e.replot.take().map(|r| (r, e.moves, e.stale)));
        let waited = pending.is_some();
        if let Some((replot, moves, stale)) = pending
            && replot.moves == moves
            && !stale
        {
            match replot.made.recv() {
                Ok(made) => self.lay_made(made),
                Err(_) => self.draw_shape(),
            }
            return;
        }
        if ended || waited || self.shape.as_ref().is_some_and(|edit| edit.stale || edit.moved_plots) {
            self.draw_shape();
        }
    }

    /// The pen still down after a snap moved to `to` (canvas point): the shape turns and grows
    /// with it, about its start (open shapes) or centre (closed ones). Whether it changed.
    pub(crate) fn follow_shape(&mut self, to: Vec2) -> bool {
        let Some(held) = self.shape.as_mut().and_then(|e| e.held.as_mut()) else { return false };
        held.at = to;
        self.reshape_held()
    }

    /// Works the held shape out again from the shape as it snapped. Whether it changed.
    fn reshape_held(&mut self) -> bool {
        let Some(edit) = self.shape.as_mut() else { return false };
        let Some(held) = edit.held.as_ref() else { return false };
        let base = if held.finger { held.snapped.snapped(&edit.drawn) } else { held.snapped.clone() };
        let mut shape = base.moved_with(base.pivot(), held.from, held.at);
        if held.finger {
            shape = shape.turned_to_step();
        }
        if shape == edit.shape {
            return false;
        }
        edit.shape = shape;
        edit.moved();
        true
    }

    /// The pen that drew the snapped shape lifted, or a drag on its outline was let go: it stays
    /// where it is, open to be edited.
    pub(crate) fn let_go_shape(&mut self) {
        if let Some(edit) = self.shape.as_mut() {
            edit.held = None;
            edit.dragging = false;
        }
        self.stopped_moving();
    }

    /// The stroke just kept is remembered, for QuickShape on the last stroke. It is laid by the next
    /// render, not here: laying it at once held the pen's lift (and the next stroke) up for as long
    /// as the canvas took to lay it.
    pub(crate) fn remember_last_stroke(&mut self) {
        let Some(mut last) = self.began.take() else { return };
        let Some(canvas) = self.canvas.as_ref() else { return };
        last.drawn = self.drawn.clone();
        last.pace = self.pace();
        last.stroke = canvas.strokes_ended();
        last.samples = std::mem::take(&mut self.drawn_samples);
        self.last_stroke = Some(last);
    }

    /// How fast the stroke went while it moved (canvas pixels a millisecond).
    fn pace(&self) -> f32 {
        let way: f32 = self.drawn.windows(2).filter_map(|w| Some(w.first()?.distance(*w.get(1)?))).sum();
        if self.drawn_moving > 0.0 && way > 0.0 { way / self.drawn_moving as f32 } else { SAMPLE_PACE }
    }

    pub(crate) fn shape_info(&self) -> Option<QuickShapeInfo> {
        let edit = self.shape.as_ref()?;
        let view = self.view?;
        let to_screen = view.to_screen();
        Some(QuickShapeInfo {
            kind: edit.shape.kind.into(),
            choices: edit.choices.iter().map(|&k| k.into()).collect(),
            handles: edit
                .shape
                .handles()
                .into_iter()
                .flat_map(|p| {
                    let w = to_screen.apply(p);
                    [w.x, w.y]
                })
                .collect(),
            anchors: anchor_list(&edit.shape, &edit.modes),
        })
    }

    /// What a stroke snapped to: the shapes it looks like, a curve first where a plugin offers one.
    fn recognised(&self, line: &[Vec2]) -> Vec<Shape> {
        let mut found = recognise(line);
        let best = found.first().map_or(-1, |s| shape_number(s.kind));
        if let Some(curve) = self.plugin_curve(line, best) {
            found.insert(0, curve);
        }
        found
    }

    /// The curve a plugin offers for the stroke `line`, QuickShape having found `best` first (-1:
    /// a curve asked for by name), if one does.
    fn plugin_curve(&self, line: &[Vec2], best: i32) -> Option<Shape> {
        let points: Vec<(f32, f32)> = line.iter().filter(|p| p.is_finite()).map(|p| (p.x, p.y)).collect();
        let nodes = self.hooks.as_ref()?.quickshape_curve(&points, best)?;
        Some(Shape { kind: ShapeKind::Curve, nodes: nodes.into_iter().map(|(x, y)| Vec2::new(x, y)).collect() })
    }
}

/// A shape's kind as a plugin is told it: its place among the kinds.
fn shape_number(kind: ShapeKind) -> i32 {
    match kind {
        ShapeKind::Line => 0,
        ShapeKind::Polyline => 1,
        ShapeKind::Arc => 2,
        ShapeKind::Curve => 3,
        ShapeKind::Ellipse => 4,
        ShapeKind::Circle => 5,
        ShapeKind::Triangle => 6,
        ShapeKind::EquilateralTriangle => 7,
        ShapeKind::Quadrilateral => 8,
        ShapeKind::Rectangle => 9,
        ShapeKind::Square => 10,
    }
}

/// The place in a curve's anchors' modes of its `k`th anchor: a closed curve's last is its first.
fn mode_of(shape: &Shape, k: usize) -> usize {
    if shape.closed_curve() && k == shape.nodes.len().saturating_sub(1) / 3 { 0 } else { k }
}

/// How a curve's anchors start, as it is fitted: broken where the controls either side turn (by
/// some 16 degrees or more), so a drag of one leaves the other and the turn stays; smooth elsewhere.
/// The ends and a closed curve's join start smooth.
fn initial_curve_modes(shape: &Shape) -> Vec<Anchor> {
    if shape.kind != ShapeKind::Curve {
        return Vec::new();
    }
    let n = shape.nodes.len().saturating_sub(1) / 3 + 1;
    (0..n)
        .map(|k| {
            let i = k * 3;
            if i == 0 || i + 1 >= shape.nodes.len() {
                return Anchor::Smooth;
            }
            let (Some(&point), Some(&prior), Some(&next)) =
                (shape.nodes.get(i), shape.nodes.get(i - 1), shape.nodes.get(i + 1))
            else {
                return Anchor::Smooth;
            };
            let (incoming, outgoing) = (point - prior, next - point);
            let lengths = incoming.length() * outgoing.length();
            if lengths > 1e-5 && incoming.dot(outgoing) < 0.96 * lengths { Anchor::Broken } else { Anchor::Smooth }
        })
        .collect()
}

/// How each of a curve's anchors sits, for its handles to be drawn as.
fn anchor_list(shape: &Shape, modes: &[Anchor]) -> Vec<QuickShapeAnchor> {
    if shape.kind != ShapeKind::Curve {
        return Vec::new();
    }
    (0..shape.nodes.len().saturating_sub(1) / 3 + 1)
        .map(|k| match modes.get(mode_of(shape, k)).copied().unwrap_or(Anchor::Smooth) {
            Anchor::Smooth => QuickShapeAnchor::Smooth,
            Anchor::Broken => QuickShapeAnchor::Broken,
            Anchor::Corner => QuickShapeAnchor::Corner,
        })
        .collect()
}

/// Every corner's controls put back, pointing at the anchors either side: the shape around them
/// may have moved, and a corner's controls are worked out rather than dragged.
fn refresh_corners(shape: &mut Shape, modes: &[Anchor]) {
    if shape.kind != ShapeKind::Curve {
        return;
    }
    for (k, mode) in modes.iter().enumerate() {
        if *mode == Anchor::Corner {
            shape.set_anchor(3 * k, Anchor::Corner);
        }
    }
}

/// The way along the ellipse `nodes` (its centre, then the ends of its two axes) that the stroke
/// `drawn` went: each of its points taken onto the ellipse at the same turn about the centre in the
/// ellipse's own frame, joined along the ellipse. A stroke that stopped short stays open, and one
/// that ran on past its start lies over it, its end clear of the start's taper. The turns are those
/// about the ellipse the stroke fitted, so a shape moved, turned or sized since goes as it did.
/// None for a flat ellipse or no stroke.
fn along_ellipse(nodes: &[Vec2], drawn: &[Vec2]) -> Option<Vec<Vec2>> {
    let frame = |n: &[Vec2]| Some((*n.first()?, *n.get(1)? - *n.first()?, *n.get(2)? - *n.first()?));
    let (c, a, b) = frame(nodes)?;
    let (fc, fa, fb) = frame(&fit_round(drawn).nodes)?;
    let det = fa.x * fb.y - fa.y * fb.x;
    if det.abs() < 1e-6 || a.x * b.y - a.y * b.x == 0.0 || drawn.len() < 2 {
        return None;
    }
    // the turn of a point in the fitted ellipse's frame: (cos, sin) are its coordinates along the
    // axes
    let turn = |p: Vec2| {
        let d = p - fc;
        let (u, v) = ((d.x * fb.y - d.y * fb.x) / det, (fa.x * d.y - fa.y * d.x) / det);
        v.atan2(u)
    };
    let on = |t: f32| c + a * t.cos() + b * t.sin();
    use std::f32::consts::{PI, TAU};
    let step = TAU / ELLIPSE_STEPS;
    let mut t = turn(*drawn.first()?);
    let mut out = vec![on(t)];
    for p in drawn.iter().skip(1).filter(|p| p.is_finite()) {
        // the shorter way round
        let d = (turn(*p) - t + PI).rem_euclid(TAU) - PI;
        let n = (d.abs() / step).ceil().max(1.0) as usize;
        for k in 1..=n {
            out.push(on(t + d * k as f32 / n as f32));
        }
        t += d;
    }
    Some(out)
}

/// Steps once round an ellipse followed from one of the stroke's points to the next.
const ELLIPSE_STEPS: f32 = 128.0;

/// The pen at a point of a stroke.
#[derive(Clone, Copy)]
struct PenThere {
    /// How far through the stroke it is, 0..1.
    way: f32,
    pressure: f32,
    tilt: f32,
    azimuth: f32,
    roll: f32,
    /// How fast it was going (canvas pixels a millisecond).
    pace: f32,
}

impl PenThere {
    /// Part of the way from this to `next`; its angles the short way round.
    fn towards(self, next: PenThere, part: f32) -> PenThere {
        let mix = |a: f32, b: f32| a + (b - a) * part;
        let turn = |a: f32, b: f32| a + ((b - a + PI).rem_euclid(TAU) - PI) * part;
        PenThere {
            way: mix(self.way, next.way),
            pressure: mix(self.pressure, next.pressure),
            tilt: mix(self.tilt, next.tilt),
            azimuth: turn(self.azimuth, next.azimuth),
            roll: turn(self.roll, next.roll),
            pace: mix(self.pace, next.pace),
        }
    }

    /// As a stroke's sample at `pos`, `time_ms` into it.
    fn sample(self, pos: Vec2, time_ms: f64) -> Sample {
        let PenThere { pressure, tilt, azimuth, roll, .. } = self;
        Sample { pos, pressure, tilt, azimuth, roll, time_ms }
    }
}

/// What the pen did along a stroke, for the shape it is redrawn as to do the same: a shape keeps
/// the stroke's pressure and lean where it had them, and the pace its tapers go by.
#[derive(Clone)]
pub(crate) struct StrokeAlong {
    points: Vec<PenThere>,
}

impl StrokeAlong {
    /// From the stroke's input; `usual` how fast it went overall.
    fn of(samples: &[Sample], usual: f32) -> StrokeAlong {
        let usual = if usual.is_finite() && usual > 1e-3 { usual } else { SAMPLE_PACE };
        let mut points: Vec<PenThere> = Vec::with_capacity(samples.len());
        let (mut gone, mut pace, mut last) = (0.0f32, usual, None::<Sample>);
        for s in samples.iter().filter(|s| s.is_finite()) {
            if let Some(before) = last {
                let step = before.pos.distance(s.pos);
                gone += step;
                // a pause, or the hold that snaps it, is no part of how fast it went
                let took = (s.time_ms - before.time_ms).clamp(0.0, PACE_MOST_MS);
                if step >= PACE_MOVED && took > 0.0 {
                    pace = (step / took as f32).clamp(usual / PACE_MOST_OFF, usual * PACE_MOST_OFF);
                }
            }
            let (pressure, roll) = (s.pressure.clamp(0.0, 1.0), if s.roll.is_finite() { s.roll } else { 0.0 });
            points.push(PenThere { way: gone, pressure, tilt: s.tilt, azimuth: s.azimuth, roll, pace });
            last = Some(*s);
        }
        if gone > 0.0 {
            for point in &mut points {
                point.way /= gone;
            }
        }
        StrokeAlong { points }
    }

    /// The pen `way` through the stroke (0..1), looking on from point `from`, as the way only
    /// grows; none for a stroke with no input.
    fn at(&self, way: f32, from: &mut usize) -> Option<PenThere> {
        while self.points.get(*from + 1).is_some_and(|next| next.way < way) {
            *from += 1;
        }
        let here = *self.points.get(*from)?;
        let Some(&next) = self.points.get(*from + 1) else { return Some(here) };
        let span = next.way - here.way;
        Some(here.towards(next, if span > 0.0 { ((way - here.way) / span).clamp(0.0, 1.0) } else { 0.0 }))
    }
}

/// Points [`SAMPLE_STEP`] apart along `outline`, as stroke samples with the pen as it was at that
/// share of the way along its stroke, taking as long as it did there.
fn resample(outline: &[Vec2], along: &StrokeAlong) -> Vec<Sample> {
    let Some(&first) = outline.first() else { return Vec::new() };
    let whole: f32 = outline.windows(2).filter_map(|w| Some(w.first()?.distance(*w.get(1)?))).sum();
    let plain = PenThere { way: 0.0, pressure: 1.0, tilt: 0.0, azimuth: 0.0, roll: 0.0, pace: SAMPLE_PACE };
    let mut from = 0;
    let mut out = vec![along.at(0.0, &mut from).unwrap_or(plain).sample(first, 0.0)];
    let (mut t, mut gone) = (0.0f64, 0.0f32);
    for w in outline.windows(2) {
        let [a, b] = w else { continue };
        let step = a.distance(*b);
        let n = (step / SAMPLE_STEP).ceil().max(1.0) as usize;
        for k in 1..=n {
            let part = k as f32 / n as f32;
            let pen = along.at((gone + step * part) / whole.max(1e-6), &mut from).unwrap_or(plain);
            t += f64::from(step / n as f32 / pen.pace.max(1e-3));
            out.push(pen.sample(a.lerp(*b, part), t));
        }
        gone += step;
    }
    out
}

#[uniffi::export]
impl CanvasSession {
    /// The stroke being drawn has been held still: it snaps to the shape it looks like, if any.
    pub fn quickshape_hold(&self) -> Option<QuickShapeInfo> {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        // the pen's input that came while a frame held the canvas is the stroke's too: fitted
        // without it, a heavy brush's loop (whose frames hold the canvas long) snapped to a part
        // of itself, or to nothing
        self.shared.take_queued_input(st);
        if st.stroke.is_none() || st.shape.is_some() {
            return None;
        }
        // fitted to the stroke's line as stabilisation and motion filtering smoothed it
        let line = st.began.as_ref().map_or_else(|| st.drawn.clone(), |b| b.shape_line(&st.drawn_samples, &st.drawn));
        let line = st.without_end_hook(line);
        let found = st.recognised(&line);
        let first = found.first()?.clone();
        let choices = found.iter().map(|s| s.kind).collect();
        let held = st.drawn.last().map(|&at| Held { snapped: first.clone(), from: at, at, finger: false });
        let (drawn, along) = (line, StrokeAlong::of(&st.drawn_samples, st.pace()));
        let stroke = st.began.take().and_then(|began| began.laid_again(st.drawn_samples.clone()));
        st.shape = Some(Box::new(ShapeEdit::new(first, choices, drawn, along, held, stroke)));
        st.draw_shape();
        self.shared.frame(st);
        st.shape_info()
    }

    /// The last stroke, if nothing has been done since it was kept, snaps to the shape it looks
    /// like: it comes off its layer and is redrawn along the shape, open to be edited as a held
    /// stroke is.
    pub fn quickshape_last(&self) -> Option<QuickShapeInfo> {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        if st.stroke.is_some() || st.shape.is_some() {
            return None;
        }
        // (a stroke the frames are still laying is undone behind it, as they lay it)
        if !st.frames_lay_elsewhere() {
            st.flush();
        }
        let last = st.last_stroke.take()?;
        if st.plugin_layer_kind(last.layer).is_some() {
            return None;
        }
        let line = st.without_end_hook(last.shape_line(&last.samples, &last.drawn));
        let canvas = st.canvas.as_mut()?;
        if !last_step_is(canvas, last.stroke) || canvas.can_redo() {
            return None;
        }
        let found = st.recognised(&line);
        let first = found.first()?.clone();
        let choices = found.iter().map(|s| s.kind).collect();
        let canvas = st.canvas.as_mut()?;
        canvas.undo();
        match &last.second {
            Some(second) => canvas.begin_dual_stroke(last.layer, last.style, second.stroke),
            None => canvas.begin_stroke(last.layer, last.style),
        }
        // (the brush scaled as the stroke was)
        let scale = last.line.scale();
        let stroke = last.laid_again(last.samples.clone());
        let along = StrokeAlong::of(&last.samples, last.pace);
        let builder = StrokeBuilder::with_seed(last.brush, last.diameter, last.pointer.into(), last.seed)
            .scaled(scale)
            .drawn_like(&last.line);
        st.stroke = Some(Box::new(crate::pressure::pressed_like(builder, &last.line)));
        st.second = None;
        st.shape = Some(Box::new(ShapeEdit::new(first, choices, line, along, None, stroke)));
        st.draw_shape();
        self.shared.frame(st);
        st.shape_info()
    }

    /// The snapped shape, while there is one.
    ///
    /// Asked each frame while the view settles, it never waits long on the canvas (see
    /// [`crate::Shared::read_seen`]).
    pub fn quickshape_info(&self) -> Option<QuickShapeInfo> {
        self.shared.read_seen(crate::State::shape_info, |seen| &mut seen.shape)
    }

    /// Shows the snapped shape as `kind` instead.
    pub fn quickshape_choose(&self, kind: QuickShapeKind) -> Option<QuickShapeInfo> {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let edit = st.shape.as_mut()?;
        // a kind chosen is kept: the pen, if still down, no longer moves it
        edit.held = None;
        let current = edit.shape.kind;
        let before = edit.shape.clone();
        // a kind already shown keeps its edits; another is fitted to the stroke as drawn (a curve by
        // the plugin that offers them)
        let to: ShapeKind = kind.into();
        let curve = (to == ShapeKind::Curve && current != to).then(|| edit.drawn.clone());
        edit.shape = edit.shape.as_kind(to, &edit.drawn);
        if let Some(drawn) = curve {
            drop(guard);
            let offered = self.shared.lock().plugin_curve(&drawn, -1);
            guard = self.shared.lock();
            let st = &mut *guard;
            let edit = st.shape.as_mut()?;
            match offered {
                Some(curve) => edit.shape = curve,
                None => return st.shape_info(),
            }
        }
        let st = &mut *guard;
        let edit = st.shape.as_mut()?;
        if edit.shape.kind == current && ShapeKind::from(kind) != current {
            return st.shape_info();
        }
        edit.earlier.push(before);
        edit.later.clear();
        // fitted afresh: the anchors it had are no guide
        edit.modes = initial_curve_modes(&edit.shape);
        st.draw_shape();
        self.shared.frame(st);
        st.shape_info()
    }

    /// A drag of the snapped shape begins: undo takes it back as a step of its own.
    pub(crate) fn quickshape_step(&self) {
        if let Some(edit) = self.shared.lock().shape.as_mut() {
            edit.earlier.push(edit.shape.clone());
            edit.later.clear();
            edit.dragging = true;
        }
    }

    /// The drag of the snapped shape begun with [`CanvasSession::quickshape_step`] ends: stamps moved
    /// along with it are made afresh for where it stopped (see [`State::stopped_moving`]).
    pub(crate) fn quickshape_drag_end(&self) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let Some(edit) = st.shape.as_mut() else { return };
        edit.dragging = false;
        st.stopped_moving();
        self.shared.frame(st);
    }

    /// Undo where a shape is the last thing done: one still edited goes back a drag; with none
    /// left it gives way to the stroke it was made of, which the next undo takes. Once kept, its
    /// edits go back first, all of them one step (each drag a step only while it is edited).
    /// True if that was the step.
    pub(crate) fn quickshape_undo(&self) -> bool {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        if let Some(edit) = st.shape.as_mut() {
            if edit.held.is_none()
                && let Some(before) = edit.earlier.pop()
            {
                edit.later.push(std::mem::replace(&mut edit.shape, before));
                st.draw_shape();
                st.revision += 1;
                self.shared.frame(st);
                return true;
            }
            st.finish_stroke();
        }
        let back = st.undo_edits() || st.back_to_stroke();
        if back {
            st.revision += 1;
            self.shared.frame(st);
        }
        drop(guard);
        self.set_shape_editing(false);
        back
    }

    /// Redo where a shape was undone: a drag still open to it; or, kept, the shape back in place of
    /// its stroke (as it was before its edits), then its edits back, all of them one step. A shape
    /// open has nothing else to redo. True if there is no more to it.
    pub(crate) fn quickshape_redo(&self) -> bool {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        if let Some(edit) = st.shape.as_mut() {
            if let Some(after) = edit.later.pop() {
                edit.earlier.push(std::mem::replace(&mut edit.shape, after));
                st.draw_shape();
                st.revision += 1;
                self.shared.frame(st);
            }
            return true;
        }
        let back = st.redo_edits() || st.back_to_shape();
        if back {
            st.revision += 1;
            self.shared.frame(st);
        }
        back
    }

    /// Drags handle `index` of the snapped shape to window point (`x`, `y`).
    pub fn quickshape_move_handle(&self, index: u32, x: f32, y: f32) -> Option<QuickShapeInfo> {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let to = st.view?.screen_to_canvas(Vec2::new(x, y))?;
        let edit = st.shape.as_mut()?;
        edit.held = None;
        let index = index as usize;
        // a control of an anchor set broken moves on its own; otherwise its pair follows it
        let anchor = match index % 3 {
            1 => (index - 1) / 3,
            2 => mode_of(&edit.shape, (index + 1) / 3),
            _ => usize::MAX,
        };
        if edit.shape.kind == ShapeKind::Curve && edit.modes.get(anchor) == Some(&Anchor::Broken) {
            edit.shape.move_handle_free(index, to);
        } else {
            edit.shape.move_handle(index, to);
        }
        refresh_corners(&mut edit.shape, &edit.modes);
        edit.moved();
        self.shared.frame(st);
        st.shape_info()
    }

    /// The curve's anchor at handle `index` tapped on to its next state: smooth, then broken (its
    /// controls free of each other), then a corner. A step of undo, as a drag is. None for what
    /// is no curve's anchor.
    pub fn quickshape_cycle_anchor(&self, index: u32) -> Option<QuickShapeInfo> {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let edit = st.shape.as_mut()?;
        let at = index as usize;
        if edit.shape.kind != ShapeKind::Curve || !at.is_multiple_of(3) || at >= edit.shape.nodes.len() {
            return None;
        }
        // a closed curve's last anchor is its first
        let k = mode_of(&edit.shape, at / 3);
        let at = 3 * k;
        edit.held = None;
        edit.earlier.push(edit.shape.clone());
        edit.later.clear();
        if edit.modes.len() <= k {
            edit.modes.resize(k + 1, Anchor::Smooth);
        }
        let next = match edit.modes.get(k).copied().unwrap_or(Anchor::Smooth) {
            Anchor::Smooth => Anchor::Broken,
            Anchor::Broken => Anchor::Corner,
            Anchor::Corner => Anchor::Smooth,
        };
        if let Some(mode) = edit.modes.get_mut(k) {
            *mode = next;
        }
        edit.shape.set_anchor(at, next);
        refresh_corners(&mut edit.shape, &edit.modes);
        st.draw_shape();
        self.shared.frame(st);
        st.shape_info()
    }

    /// A finger put down (`down`) or lifted while the pen still holds the snapped shape: each one
    /// put down switches the shape between as it was snapped and as [`Shape::snapped`] makes it
    /// (an ellipse a circle, a rectangle a square, a line's turn in whole steps), and it stays so
    /// as the finger lifts, until the next. Whatever shows when the pen lifts is kept.
    pub fn quickshape_finger(&self, down: bool) -> Option<QuickShapeInfo> {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let changed = match st.shape.as_mut()?.held.as_mut() {
            Some(held) if down => {
                held.finger = !held.finger;
                true
            }
            _ => false,
        };
        if changed && st.reshape_held() {
            self.shared.frame(st);
        }
        st.shape_info()
    }

    /// Whether window point (`x`, `y`) is within `reach` (window pixels) of the snapped shape's
    /// outline, where a drag turns and resizes it while it is edited.
    pub fn quickshape_near_edge(&self, x: f32, y: f32, reach: f32) -> bool {
        let st = self.shared.lock();
        let (Some(edit), Some(view)) = (st.shape.as_ref(), st.view) else { return false };
        let Some(p) = view.screen_to_canvas(Vec2::new(x, y)) else { return false };
        edit.shape.turns_from_edge() && edit.shape.edge_distance(p) * view.zoom() <= reach
    }

    /// A drag on the edited shape's outline, from window point (`x`, `y`) (`begin`) or on to it:
    /// the shape turns and resizes about its pivot as a held pen turns it.
    pub fn quickshape_pin(&self, x: f32, y: f32, begin: bool) -> Option<QuickShapeInfo> {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let at = st.view?.screen_to_canvas(Vec2::new(x, y))?;
        let edit = st.shape.as_mut()?;
        if begin {
            edit.held = Some(Held { snapped: edit.shape.clone(), from: at, at, finger: false });
        } else if st.follow_shape(at) {
            self.shared.frame(st);
        }
        st.shape_info()
    }

    /// The drag on the outline (or the pen) let go: the shape stays as it shows.
    pub fn quickshape_unpin(&self) -> Option<QuickShapeInfo> {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        st.let_go_shape();
        // (stamps moved along with the drag made afresh, by the frames)
        self.shared.frame(st);
        st.shape_info()
    }

    /// The edited shape dragged from window point (`fx`, `fy`) to (`tx`, `ty`): it moves along.
    pub fn quickshape_move(&self, fx: f32, fy: f32, tx: f32, ty: f32) -> Option<QuickShapeInfo> {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let view = st.view?;
        let by = view.screen_to_canvas(Vec2::new(tx, ty))? - view.screen_to_canvas(Vec2::new(fx, fy))?;
        let edit = st.shape.as_mut()?;
        edit.held = None;
        edit.shape = edit.shape.translated(by);
        edit.moved();
        self.shared.frame(st);
        st.shape_info()
    }

    /// Keeps the snapped shape as drawn.
    pub fn quickshape_done(&self) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        if st.shape.is_some() {
            st.finish_stroke();
            self.shared.frame(st);
            drop(guard);
            // the shape's stroke kept: plugins told
            self.tell_plugins(crate::plugin_run::Hook::StrokeKept);
        }
    }
}

#[cfg(test)]
mod tests {
    use procraft_engine::input::Pointer;
    use procraft_engine::quickshape::fit_ellipse;

    use super::*;

    #[test]
    fn a_shape_move_places_both_stamp_plots_with_their_own_tip_dynamics() {
        let from = Shape { kind: ShapeKind::Line, nodes: vec![Vec2::ZERO, Vec2::new(100.0, 0.0)] };
        let to = Shape { kind: ShapeKind::Line, nodes: vec![Vec2::new(10.0, 20.0), Vec2::new(10.0, 130.0)] };
        let moved = PlotMove::between(&from, &to).unwrap();
        let mut follows = Brush::round_pen();
        follows.set_setting("shape_rotation", 1.0);
        let primary = StrokeBuilder::new(follows, 12.0, Pointer::Finger);
        let secondary = StrokeBuilder::new(Brush::round_pen(), 5.0, Pointer::Finger);
        for (x, y, builder, turn) in [(20.0, 42.0, &primary, PI / 2.0), (40.0, 64.0, &secondary, 0.0)] {
            let stamp =
                Stamp { time_ms: 70.0, distance: x, ..Stamp::round(Vec2::new(x, 0.0), builder.diameter() * 0.5, 0.4) };
            let placed = moved.place(&[stamp], builder);
            assert_eq!(placed, [Stamp { center: Vec2::new(10.0, y), angle: turn, ..stamp }]);
        }
        let stretched = Shape { kind: ShapeKind::Line, nodes: vec![Vec2::ZERO, Vec2::new(150.0, 0.0)] };
        assert!(PlotMove::between(&from, &stretched).is_none());
    }

    #[test]
    fn an_ellipse_axis_edit_reuses_dabs_and_follows_the_new_tangent() {
        let ellipse =
            |x, y| Shape { kind: ShapeKind::Ellipse, nodes: vec![Vec2::ZERO, Vec2::new(x, 0.0), Vec2::new(0.0, y)] };
        let moved = PlotMove::between(&ellipse(100.0, 80.0), &ellipse(120.0, 68.0)).unwrap();
        let mut brush = Brush::round_pen();
        brush.set_setting("shape_rotation", 1.0);
        let builder = StrokeBuilder::new(brush, 10.0, Pointer::Finger);
        let original = Stamp::round(Vec2::new(60.0, 64.0), 5.0, 0.7);
        let placed = moved.place(&[original], &builder);
        let stamp = placed.first().unwrap();
        let turn = Vec2::new(-80.0, 48.0);
        let next = Vec2::new(-96.0, 40.8);
        let expected =
            Stamp { center: Vec2::new(72.0, 54.4), angle: turn.cross(next).atan2(turn.dot(next)), ..original };
        assert!(stamp.center.distance(expected.center) < 0.0001);
        assert!((stamp.angle - expected.angle).abs() < 0.0001);
        assert_eq!(Stamp { center: expected.center, angle: expected.angle, ..*stamp }, expected);
    }

    /// A hand's circle about (500, 400) from its right: `round` times round, a little off true.
    fn circle(round: f32, step_ms: f64) -> Vec<Sample> {
        let n = (round * 120.0) as usize;
        (0..=n)
            .map(|i| {
                let t = i as f32 / 120.0 * std::f32::consts::TAU;
                let wobble = 1.0 + 0.01 * (t * 3.0).sin();
                let at = Vec2::new(500.0 + 200.0 * wobble * t.cos(), 400.0 + 200.0 * wobble * t.sin());
                Sample::at(at, 0.5, f64::from(i as u32) * step_ms)
            })
            .collect()
    }

    fn positions(samples: &[Sample]) -> Vec<Vec2> {
        samples.iter().map(|s| s.pos).collect()
    }

    #[test]
    fn an_ellipse_moved_or_sized_goes_round_as_its_stroke_did() {
        let drawn = positions(&circle(1.0, 8.0));
        let shape = fit_ellipse(&drawn);
        let by = Vec2::new(900.0, -300.0);
        // moved clear of the stroke, and then its first axis drawn out
        let mut moved = shape.translated(by);
        let mut sized = moved.clone();
        sized.move_handle(0, moved.nodes[0] + (moved.nodes[1] - moved.nodes[0]) * 2.0);
        for shape in [&mut moved, &mut sized] {
            let way = along_ellipse(&shape.nodes, &drawn).unwrap();
            let (first, last) = (way[0], way[way.len() - 1]);
            assert!(first.distance(last) < 1.0, "left open from {first:?} to {last:?}");
            let centre = shape.nodes[0];
            // it reaches every side of the ellipse
            for side in [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(-1.0, 0.0), Vec2::new(0.0, -1.0)] {
                assert!(way.iter().any(|p| (*p - centre).dot(side) > 150.0), "{side:?} of {centre:?} not reached");
            }
        }
    }

    #[test]
    fn an_ellipse_goes_as_far_round_as_its_stroke_did() {
        let short = positions(&circle(0.9, 8.0));
        let shape = fit_ellipse(&short);
        let way = along_ellipse(&shape.nodes, &short).unwrap();
        assert!(way[0].distance(way[way.len() - 1]) > 100.0, "a stroke that stopped short stays open");
        // run on past its start it lies over it, ending as far on as the stroke did
        let over = positions(&circle(1.1, 8.0));
        let shape = fit_ellipse(&over);
        let way = along_ellipse(&shape.nodes, &over).unwrap();
        let (start, end) = (way[0], way[way.len() - 1]);
        let (want, got) = (over[0].distance(over[over.len() - 1]), start.distance(end));
        assert!((want - got).abs() < 25.0, "ended {got} from its start, as drawn {want}");
        assert!(way.iter().skip(way.len() / 2).any(|p| p.distance(start) < 4.0), "it never passed its start");
    }

    /// The session's stroke through `samples` with `brush`, held until it snapped: its stamps.
    fn snapped(brush: procraft_engine::brush::Brush, samples: &[Sample]) -> Vec<procraft_engine::stroke::Stamp> {
        let s = CanvasSession::new(1000, 800);
        {
            let mut st = s.shared.lock();
            st.view = Some(procraft_engine::view::View::fit((1000, 800), (1000, 800)));
            st.stroke = Some(Box::new(StrokeBuilder::new(brush, 8.0, Pointer::Stylus)));
            st.remember_input(samples);
        }
        assert!(s.quickshape_hold().is_some());
        let st = s.shared.lock();
        st.stroke.as_ref().unwrap().stamps()
    }

    #[test]
    fn a_shape_redrawn_is_not_smoothed_whatever_the_brush_does_to_a_stroke() {
        let mut brush = procraft_engine::brush::Brush::round_pen();
        brush.pen_taper = procraft_engine::brush::Taper::NONE;
        brush.set_setting("motion_filtering", 1.0);
        let stamps = snapped(brush, &circle(1.0, 4.0));
        let radius = |p: Vec2| p.distance(Vec2::new(500.0, 400.0));
        assert!(stamps.iter().all(|s| (radius(s.center) - 200.0).abs() < 6.0), "off the circle");
        let (first, last) = (stamps[0].center, stamps[stamps.len() - 1].center);
        assert!(first.distance(last) < 4.0, "{first:?} {last:?}");
    }

    #[test]
    fn a_shape_is_redrawn_as_fast_as_its_stroke_went_leaving_out_the_hold() {
        let s = CanvasSession::new(1000, 800);
        let mut st = s.shared.lock();
        // a second round, then the pen held still: wobbling on the spot, heard from every 8 ms
        let drawn = circle(1.0, 1000.0 / 120.0);
        st.remember_input(&drawn);
        let end = drawn[drawn.len() - 1];
        let held: Vec<Sample> = (1..80)
            .map(|i| {
                let wobble = Vec2::new(0.2 * (i % 2) as f32, 0.0);
                Sample { pos: end.pos + wobble, time_ms: end.time_ms + f64::from(i) * 8.0, ..end }
            })
            .collect();
        st.remember_input(&held);
        // about 1270 pixels round in a second
        let pace = st.pace();
        assert!((pace - 1.27).abs() < 0.05, "{pace}");
        // and the outline takes as long, the hold in its input or not
        let whole: Vec<Sample> = drawn.iter().chain(&held).copied().collect();
        let outline = resample(&positions(&drawn), &StrokeAlong::of(&whole, pace));
        let took = outline[outline.len() - 1].time_ms;
        assert!((took - 1000.0).abs() < 30.0, "{took}");
    }

    /// A line of ten steps of 100 pixels, each sample as `pen` makes it from its number.
    fn straight(pen: impl Fn(usize, Sample) -> Sample) -> Vec<Sample> {
        (0..=10).map(|i| pen(i, Sample::at(Vec2::new(100.0 * i as f32, 0.0), 1.0, i as f64 * 20.0))).collect()
    }

    #[test]
    fn a_shape_carries_the_pressure_and_the_lean_its_stroke_had_along_it() {
        // pressed harder and harder, and leaning round past straight up
        let stroke = straight(|i, s| Sample {
            pressure: 0.2 + 0.08 * i as f32,
            tilt: 0.1 * i as f32,
            azimuth: (6.0 + 0.1 * i as f32).rem_euclid(TAU),
            ..s
        });
        let shape: Vec<Vec2> = (0..=20).map(|i| Vec2::new(i as f32 * 5.0, 50.0)).collect();
        let samples = resample(&shape, &StrokeAlong::of(&stroke, 5.0));
        let (first, last) = (samples[0], samples[samples.len() - 1]);
        assert!((first.pressure - 0.2).abs() < 0.01 && (last.pressure - 1.0).abs() < 0.01, "{first:?} {last:?}");
        assert!((first.tilt - 0.0).abs() < 0.01 && (last.tilt - 1.0).abs() < 0.01, "{first:?} {last:?}");
        // the lean goes on round the short way, not back through all the others
        let way = samples
            .windows(2)
            .map(|w| (w[1].azimuth - w[0].azimuth).abs().min(TAU - (w[1].azimuth - w[0].azimuth).abs()));
        assert!(way.fold(0.0f32, f32::max) < 0.2);
    }

    #[test]
    fn a_shape_keeps_the_pace_of_its_stroke_but_no_pause_in_it() {
        // slowly at first, quickly at the end
        let times = |i: usize| if i <= 5 { i as f64 * 40.0 } else { 200.0 + (i - 5) as f64 * 10.0 };
        let stroke = straight(|i, s| Sample { time_ms: times(i), ..s });
        let shape: Vec<Vec2> = (0..=500).map(|i| Vec2::new(i as f32 * 2.0, 0.0)).collect();
        let samples = resample(&shape, &StrokeAlong::of(&stroke, 4.0));
        let half = samples[samples.len() / 2].time_ms;
        let end = samples[samples.len() - 1].time_ms;
        assert!(half > 3.0 * (end - half), "{half} of {end}");
        // a long pause and a crawl on from it: no step of the shape stops there
        let stroke = straight(|i, s| {
            let pos = if i == 6 { Vec2::new(500.6, 0.0) } else { s.pos };
            Sample { pos, time_ms: if i >= 6 { s.time_ms + 900.0 } else { s.time_ms }, ..s }
        });
        let samples = resample(&shape, &StrokeAlong::of(&stroke, 5.0));
        let longest = samples.windows(2).map(|w| w[1].time_ms - w[0].time_ms).fold(0.0f64, f64::max);
        assert!(longest <= 2.0 / (5.0 / f64::from(PACE_MOST_OFF)) + 0.1, "{longest}");
    }
}
