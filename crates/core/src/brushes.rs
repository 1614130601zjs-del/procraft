//! The brush library: its sets and brushes, choosing the brush for the current tool, and preview
//! strokes for the library panel.

use procraft_engine::document::Document;
use procraft_engine::geom::Vec2;
use procraft_engine::input::Pointer;
use procraft_engine::preview;
use procraft_engine::stroke::{InputSettings, LEAST_ROUNDNESS, MOST_ROUNDNESS, Stamp, StrokeBuilder};
use procraft_gpu::{Canvas, StrokeStyle, StrokeTool};

use crate::layers::ThumbnailImage;
use crate::{CanvasSession, State, ToolKind};

/// The brush cursor's fill while the pen hovers ([`CanvasSession::hover_fill`]): how big, a share
/// of the cursor's diameter, and how strong, a share of the opacity painted with.
#[derive(Clone, Copy, Debug, PartialEq, uniffi::Record)]
pub struct HoverFill {
    pub size: f32,
    pub opacity: f32,
}

/// Where a shape's outline is traced: where its paint is a quarter strong.
const OUTLINE_LEVEL: f32 = 0.25;

/// What a brush stamp is pictured from: its shape image, its own image, its hardness, roundness and
/// rotation (their bits), and the picture's side.
type StampKey = (Option<u32>, Option<u64>, [u32; 3], usize);

/// What a brush's outline is traced from: its shape image, its own image, its roundness and
/// rotation (their bits).
type OutlineKey = (Option<u32>, Option<u64>, u32, u32);

/// The last brush stamp pictured, by what it was made from: the size preview asks each frame.
static STAMPS: std::sync::Mutex<Option<(StampKey, Vec<u8>)>> = std::sync::Mutex::new(None);

/// The last brush outline traced, by what it was traced from: a cursor asks each frame.
static OUTLINES: std::sync::Mutex<Option<(OutlineKey, Vec<Vec<f32>>)>> = std::sync::Mutex::new(None);

/// What the brush cursor shows for the current tool's brush ([`CanvasSession::cursor_look`]).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct CursorLook {
    /// The brush's diameter on the screen (window pixels) as it paints now: its size, the brush
    /// scaling and the zoom.
    pub diameter: f32,
    /// The brush's own outline (Cursor outline): 0 none, 1 contrasting lines, 2 the colour.
    pub outline: i32,
    /// Names its shape's loops, to be asked for again only when they change.
    pub shape_key: u64,
    /// Its shape's loops (see [`CanvasSession::brush_outline`]); none when they are the ones the
    /// caller named it has.
    pub shape: Option<Vec<Vec<f32>>>,
    /// The fill while the pen hovers, if its Hover fill fills it (see
    /// [`CanvasSession::hover_fill`]).
    pub fill: Option<HoverFill>,
    /// The stamp the fill shows: its side (pixels), what names it (0 without a fill), and its
    /// coverage (see [`CanvasSession::brush_stamp`]); none without a fill, or when it is the one
    /// the caller named it has.
    pub side: u32,
    pub stamp_key: u64,
    pub stamp: Option<Vec<u8>>,
}

/// A name for `key`, never 0 (0 names nothing).
fn named(key: &impl std::hash::Hash) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault};
    BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::default().hash_one(key).max(1)
}

impl State {
    /// What the current tool's brush's outline is traced from, and its own image if it has one.
    fn outline_source(&self) -> (OutlineKey, Option<procraft_engine::brush::Pixels>) {
        let shape = &self.brush(self.tool).shape;
        let key =
            (shape.image, shape.source.as_ref().map(|s| s.id), shape.roundness.to_bits(), shape.rotation.to_bits());
        (key, shape.source.as_ref().map(|s| s.pixels.clone()))
    }

    /// What the current tool's brush's stamp is pictured from at `side` pixels, and its own image
    /// if it has one.
    fn stamp_source(&self, side: usize) -> (StampKey, Option<procraft_engine::brush::Pixels>) {
        let brush = self.brush(self.tool);
        let shape = &brush.shape;
        let key = (
            shape.image,
            shape.source.as_ref().map(|s| s.id),
            [brush.hardness, shape.roundness, shape.rotation].map(f32::to_bits),
            side,
        );
        (key, shape.source.as_ref().map(|s| s.pixels.clone()))
    }

    /// The brush cursor's fill while the pen hovers (see [`CanvasSession::hover_fill`]).
    fn hover_fill_now(&self) -> Option<HoverFill> {
        // the eraser and the smudge lay no colour: their stamp filled in the colour painted with
        // stood in the way, nothing like what they do
        if self.tool != ToolKind::Paint {
            return None;
        }
        let brush = self.brush(self.tool);
        if brush.setting("hover_fill").round() < 1.0 {
            return None;
        }
        let pressure = brush.setting("hover_pressure");
        let pressure = if pressure.is_finite() { pressure.clamp(0.01, 1.0) } else { 0.44 };
        let [size, opacity, ..] = brush.pressures(pressure);
        let (size, opacity) = brush.factors(size, opacity);
        // the size goes down to the brush's least, not to nothing (as a stroke's stamps do)
        let diameter = brush.diameter(self.shown_sliders().size);
        let least = (brush.min_size.min(brush.biggest()) / diameter.max(0.5)).clamp(0.0, 1.0);
        let size = least + (1.0 - least) * size.clamp(0.0, 1.0);
        let fill = HoverFill { size, opacity: opacity.clamp(0.0, 1.0) };
        (fill.size.is_finite() && fill.opacity.is_finite()).then_some(fill)
    }
}

/// A brush's outline traced from `key` and its own image `own` (see
/// [`CanvasSession::brush_outline`]), the last one kept.
fn traced_outline(key: OutlineKey, own: Option<procraft_engine::brush::Pixels>) -> Vec<Vec<f32>> {
    let (image, source, roundness, rotation) = key;
    if image.is_none() && source.is_none() {
        return Vec::new();
    }
    let mut kept = OUTLINES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((k, loops)) = kept.as_ref()
        && *k == key
    {
        return loops.clone();
    }
    let side = procraft_engine::textures::TEXTURE_SIZE;
    let traced = match (own, image) {
        (Some(own), _) => procraft_engine::outline::shape_outline(&own, side, OUTLINE_LEVEL),
        (None, Some(i)) => procraft_engine::textures::shape_image(i)
            .map(|shape| procraft_engine::outline::shape_outline(&shape.pixels, side, OUTLINE_LEVEL))
            .unwrap_or_default(),
        (None, None) => Vec::new(),
    };
    // as a stamp is drawn: across its full size, squashed across, turned on the screen
    let (roundness, turn) = (f32::from_bits(roundness), f32::from_bits(rotation));
    let roundness = if roundness.is_finite() { roundness.clamp(LEAST_ROUNDNESS, MOST_ROUNDNESS) } else { 1.0 };
    let (sin, cos) = if turn.is_finite() { turn.sin_cos() } else { (0.0, 1.0) };
    let loops: Vec<Vec<f32>> = traced
        .iter()
        .map(|ring| {
            ring.iter()
                .flat_map(|p| {
                    let (x, y) = (p.x - 0.5, (p.y - 0.5) * roundness);
                    [x * cos - y * sin, x * sin + y * cos]
                })
                .collect()
        })
        .collect();
    *kept = Some((key, loops.clone()));
    loops
}

/// A brush's stamp pictured from `key` and its own image `own` (see
/// [`CanvasSession::brush_stamp`]), the last one kept.
fn pictured_stamp(key: StampKey, own: Option<procraft_engine::brush::Pixels>) -> Vec<u8> {
    let mut kept = STAMPS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((k, stamp)) = kept.as_ref()
        && *k == key
    {
        return stamp.clone();
    }
    let (image, _, [hardness, roundness, turn], side) = key;
    let (hardness, roundness, turn) = (f32::from_bits(hardness), f32::from_bits(roundness), f32::from_bits(turn));
    let pixels = match (own, image) {
        (Some(own), _) => Some(own.to_vec()),
        (None, Some(i)) => procraft_engine::textures::shape_image(i).map(|s| s.pixels),
        (None, None) => None,
    };
    let roundness = if roundness.is_finite() { roundness.clamp(LEAST_ROUNDNESS, MOST_ROUNDNESS) } else { 1.0 };
    let (sin, cos) = if turn.is_finite() { turn.sin_cos() } else { (0.0, 1.0) };
    let size = procraft_engine::textures::TEXTURE_SIZE;
    // averaged down to about the picture's size first, so a small picture keeps fine detail's
    // weight rather than catching a few of its pixels
    let (picture, n) = match &pixels {
        Some(p) if p.len() >= size * size => {
            let mut at = (p.clone(), size);
            while at.1 / 2 >= side.max(1) && at.1 > 1 {
                at = (halved(&at.0, at.1), at.1 / 2);
            }
            (Some(at.0), at.1)
        }
        _ => (None, 0),
    };
    let r = side as f32 / 2.0;
    let mut out = vec![0u8; side * side];
    for (i, o) in out.iter_mut().enumerate() {
        let (px, py) = ((i % side) as f32 + 0.5 - r, (i / side) as f32 + 0.5 - r);
        // back into the stamp's own frame: turned back, then unsquashed across
        let (x, y) = (px * cos + py * sin, (-px * sin + py * cos) / roundness);
        let cover = match &picture {
            Some(pic) => {
                let (u, v) = ((x / side as f32 + 0.5) * n as f32 - 0.5, (y / side as f32 + 0.5) * n as f32 - 0.5);
                bilinear(pic, n, u, v)
            }
            None => {
                // the round tip as the stamp shader draws it: a one-pixel rim, softened from
                // its hardness outwards
                let d = x.hypot(y);
                let rim = (r - d + 0.5).clamp(0.0, 1.0);
                let t = ((d - hardness.min(0.999) * r) / (r + 0.5 - hardness.min(0.999) * r)).clamp(0.0, 1.0);
                rim.min(1.0 - t * t * (3.0 - 2.0 * t))
            }
        };
        *o = (cover.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    *kept = Some((key, out.clone()));
    out
}

/// Held while a brush's sample stroke is drawn (see [`CanvasSession::brush_preview`]).
static PREVIEWS: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Held by the brush studio's ask for its sample stroke while it waits for its turn and draws it
/// (see [`CanvasSession::studio_preview`]).
static STUDIO_PREVIEW_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Whether a sample stroke the GPU couldn't draw has been said in the log.
static PREVIEW_FAILURE_SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What the canvas the sample strokes are drawn on may take of the GPU's memory, bytes, at its
/// most (its layers and stroke textures, its brushes' images, and the allocator's blocks for them:
/// a first set's strokes took 132 MB of a downlevel GPU's): with less than that and what the
/// system keeps free left, it isn't kept between strokes.
const PREVIEW_CANVAS_BYTES: u64 = 128 << 20;

/// Whether the sample strokes' canvas let go for want of memory has been said in the log.
static PREVIEW_SHORT_SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How long the canvas the sample strokes are drawn on is kept after the last is drawn: through a
/// set looked through, its rows asking for their strokes a few at a time as they come into sight,
/// and no longer. Kept until the system said it was short (which, from Android 14, it never says to
/// an app in front), a heavy set's left 130 MB and more of the GPU's memory held while the artwork
/// stayed open, and a phone of 4 GB closed the app as its Gouache and Oils opened.
const PREVIEW_CANVAS_KEPT: std::time::Duration = std::time::Duration::from_secs(2);

/// What each buffer the sample strokes' canvas grew for a stroke's work may keep of it for the
/// next, bytes (see `Canvas::let_go_of_work_past`): a light brush's stroke needs no more, and a wet
/// one's left eight lists of tiles of 8 MB.
const PREVIEW_WORK_KEPT: u64 = 1 << 20;

/// Milliseconds into the run (from the first time this is asked).
fn run_ms() -> u64 {
    static STARTED: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);
    u64::try_from(STARTED.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// How often the thread waiting to let go of the sample strokes' canvas looks again while one is
/// waiting for its turn or being drawn.
const PREVIEW_PENDING_LOOK: std::time::Duration = std::time::Duration::from_millis(250);

/// A sample stroke asked for, from its wait for its turn to its end: the canvas the strokes are
/// drawn on stays while any is (another's stroke drawn first took seconds on a weak GPU), and
/// goes [`PREVIEW_CANVAS_KEPT`] after the last has ended (see [`watch_previews`]).
struct PreviewPending<'a>(&'a crate::Shared);

impl<'a> PreviewPending<'a> {
    fn new(shared: &'a crate::Shared) -> PreviewPending<'a> {
        shared.previews_pending.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        PreviewPending(shared)
    }
}

impl Drop for PreviewPending<'_> {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering::SeqCst;
        self.0.preview_drawn_at.store(run_ms(), SeqCst);
        self.0.previews_drawn.fetch_add(1, SeqCst);
        self.0.previews_pending.fetch_sub(1, SeqCst);
    }
}

/// Lets go of the canvas the sample strokes are drawn on, kept for the next, once none has been
/// asked for or drawn for [`PREVIEW_CANVAS_KEPT`]: one thread a session waits for that, as long as
/// strokes are drawn now and then.
fn watch_previews(shared: &std::sync::Arc<crate::Shared>) {
    use std::sync::atomic::Ordering::SeqCst;
    // (counted before the thread is asked for: one ending as this comes sees it, below)
    shared.previews_drawn.fetch_add(1, SeqCst);
    if shared.previews_watched.swap(true, SeqCst) {
        return;
    }
    let weak = std::sync::Arc::downgrade(shared);
    let kept = u64::try_from(PREVIEW_CANVAS_KEPT.as_millis()).unwrap_or(u64::MAX);
    let watch = move || {
        loop {
            let Some(shared) = weak.upgrade() else { return };
            let seen = shared.previews_drawn.load(SeqCst);
            let due = shared.preview_drawn_at.load(SeqCst).saturating_add(kept);
            let now = run_ms();
            let wait = if shared.previews_pending.load(SeqCst) > 0 {
                Some(PREVIEW_PENDING_LOOK)
            } else {
                (now < due).then(|| std::time::Duration::from_millis(due - now))
            };
            if let Some(wait) = wait {
                drop(shared);
                std::thread::sleep(wait);
                continue;
            }
            // none asked for since, as the lock it is kept under says (one drawn holds it till
            // then, and is still asked for as it is kept)
            let canvas = {
                let mut st = shared.lock();
                let idle = shared.previews_drawn.load(SeqCst) == seen && shared.previews_pending.load(SeqCst) == 0;
                if !idle {
                    continue;
                }
                st.preview.take()
            };
            drop(canvas);
            shared.previews_watched.store(false, SeqCst);
            // one kept meanwhile, which found this still watching, is watched on here
            if shared.previews_drawn.load(SeqCst) == seen || shared.previews_watched.swap(true, SeqCst) {
                return;
            }
        }
    };
    let thread = std::thread::Builder::new().name("procraft-previews-kept".to_owned());
    if let Err(e) = thread.spawn(watch) {
        shared.previews_watched.store(false, SeqCst);
        log::warn!("the sample strokes' canvas is kept until the library closes: {e}");
    }
}

/// Draws the pictures `brushes` stand in with that are still to be drawn (each brush's shape and
/// grain, and its second's), on a thread of their own: a brush chosen is ready by its first stroke,
/// which otherwise waits for them (see [`pictures_to_draw`]). What a stroke or preview wants first
/// is drawn once, by whichever gets to it first.
pub(crate) fn warm_pictures<'a>(brushes: impl IntoIterator<Item = &'a procraft_engine::brush::Brush>) {
    let waiting = undrawn(brushes);
    if waiting.is_empty() {
        return;
    }
    let thread = std::thread::Builder::new().name("procraft-brush-pictures".to_owned());
    if let Err(e) = thread.spawn(move || draw_side_by_side(&waiting)) {
        log::warn!("drawing a brush's pictures ahead: {e}");
    }
}

/// `brush` (the library's brush, cloned for its sample stroke) made to draw its shape and grain
/// pictures not yet drawn as twins (see `Pixels::twin`), one for each of the library's own, kept
/// in `st` until the library closes. A sample stroke drew the library's own pictures, and every
/// brush held them for the rest of the run (60 MB once all the stock library's strokes were drawn,
/// the library closed or not); now they go as it closes. The strokes stay kept, so it opens again
/// drawing none; pictures drawn already (a tool's brush's) are drawn with as they are.
fn preview_twins(st: &mut crate::State, brush: &mut procraft_engine::brush::Brush) {
    use procraft_engine::brush::Pixels;
    let twins = &mut st.preview_pictures;
    each_source(brush, &mut |source| {
        if source.pixels.is_drawn() {
            return;
        }
        let twin = match twins.iter().position(|(own, _)| Pixels::same(own, &source.pixels)) {
            // (the most recently wanted last)
            Some(at) => {
                let pair = twins.remove(at);
                let twin = pair.1.clone();
                twins.push(pair);
                twin
            }
            None => {
                let Some(twin) = source.pixels.twin() else { return };
                twins.push((source.pixels.clone(), twin.clone()));
                twin
            }
        };
        source.pixels = twin;
    });
    // past the most, the least recently wanted let go (a brush drawn with them holds its own)
    let over = twins.len().saturating_sub(TWINS_KEPT);
    twins.drain(..over);
}

/// How many of the pictures sample strokes drew as twins are kept while the library is open (see
/// [`preview_twins`]), 64 KB each (16 MB): the stock library's pictures shared by brushes far
/// apart in it drawn once, and many screens of brushes brought in with pictures of their own.
/// Unbounded, thousands of brushes brought in each with pictures of their own held every one of
/// them once the library had been looked through (#415).
const TWINS_KEPT: usize = 256;

/// How many brushes after the one whose sample stroke is drawn have their pictures drawn ahead
/// (see [`CanvasSession::warm_after`]): a screen of rows.
const AHEAD: usize = 8;

/// Brush `at` of the library, just chosen, takes for its own the pictures its sample stroke drew
/// (see [`preview_twins`]): ready for its first stroke, as before they were let go.
fn adopt_preview_pictures(st: &mut crate::State, (set, index): (usize, usize)) {
    use procraft_engine::brush::Pixels;
    let twins = std::mem::take(&mut st.preview_pictures);
    if let Some(brush) = st.library.get_mut(set).and_then(|s| s.brushes.get_mut(index)) {
        each_source(brush, &mut |source| {
            if let Some((_, twin)) =
                twins.iter().find(|(own, twin)| twin.is_drawn() && Pixels::same(own, &source.pixels))
            {
                source.pixels = twin.clone();
            }
        });
    }
    st.preview_pictures = twins;
}

/// Each shape and grain picture of `brush` and of its second.
pub(crate) fn each_source(
    brush: &mut procraft_engine::brush::Brush,
    f: &mut impl FnMut(&mut procraft_engine::brush::Source),
) {
    for source in [&mut brush.shape.source, &mut brush.grain.source].into_iter().flatten() {
        f(source);
    }
    if let Some(second) = brush.secondary.as_deref_mut() {
        each_source(second, f);
    }
}

/// Draws `brush`'s pictures still to be drawn now, side by side (see [`warm_pictures`]).
pub(crate) fn draw_pictures(brush: &procraft_engine::brush::Brush) {
    draw_side_by_side(&undrawn([brush]));
}

/// `brush`'s pictures still to be drawn (its shape and grain, and its second's), to draw with
/// [`draw_these`] before the canvas is held: a stroke begun just after its brush was chosen drew
/// them under the canvas's lock, the frames held up meanwhile (35 to 140 ms for a dual brush's
/// four).
pub(crate) fn pictures_to_draw(brush: &procraft_engine::brush::Brush) -> Vec<procraft_engine::brush::Pixels> {
    undrawn([brush])
}

/// Draws `pictures` now, side by side (each once, whoever else draws it meanwhile).
pub(crate) fn draw_these(pictures: &[procraft_engine::brush::Pixels]) {
    if !pictures.is_empty() {
        draw_side_by_side(pictures);
    }
}

/// The pictures of `brushes` (each one's shape and grain, and its second's) still to be drawn.
fn undrawn<'a>(
    brushes: impl IntoIterator<Item = &'a procraft_engine::brush::Brush>,
) -> Vec<procraft_engine::brush::Pixels> {
    brushes
        .into_iter()
        .flat_map(|b| [Some(b), b.secondary.as_deref()])
        .flatten()
        .flat_map(|b| [&b.shape.source, &b.grain.source])
        .flatten()
        .filter(|s| !s.pixels.is_drawn())
        .map(|s| s.pixels.clone())
        .collect()
}

/// Draws `pictures` side by side, as many at once as there are cores and memory for (see
/// `procraft_engine::par`), one at a time where the system is short of memory (an old phone's, or
/// a 32-bit build's): each holds a few pictures' worth while it is drawn.
fn draw_side_by_side(pictures: &[procraft_engine::brush::Pixels]) {
    if pictures.len() <= 1 || crate::device::short_of_memory(PICTURES_AT_ONCE) {
        for p in pictures {
            drop(p.shared());
        }
        return;
    }
    procraft_engine::par::side_by_side_within(pictures, PICTURE_WORK, |p| drop(p.shared()));
}

/// About what a brush's picture holds while it is drawn (its pictures in floats, and the image it
/// is made from), bytes; and what drawing a few at once takes, which a system short of it draws
/// one at a time.
const PICTURE_WORK: usize = 16 << 20;
const PICTURES_AT_ONCE: u64 = 64 << 20;

impl crate::State {
    /// The tools' brushes' pictures drawn ahead (see [`warm_pictures`]).
    pub(crate) fn warm_tools_brushes(&self) {
        use crate::ToolKind;
        warm_pictures([ToolKind::Paint, ToolKind::Smudge, ToolKind::Erase].map(|tool| self.brush(tool)));
    }
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct BrushInfo {
    pub set: u32,
    pub index: u32,
    pub name: String,
}

/// A brush in the Recent set: where it is in the library, and whether it is pinned there.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct RecentBrush {
    pub set: u32,
    pub index: u32,
    pub name: String,
    pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct BrushSetInfo {
    pub name: String,
    pub brushes: Vec<BrushInfo>,
    /// Which of the set icons it shows.
    pub icon: u32,
    /// The brush last chosen in it, if one has been.
    pub chosen: Option<u32>,
}

/// How many of the library's sample strokes, each `width` x `height` at four bytes a pixel, the app
/// keeps as pictures on a device of `memory` bytes (its last drawn; a row showing one let go draws
/// it again from the stroke the core keeps packed): a 64th of the memory's worth, at least 48 (a
/// few screens of rows) and at most 400 (more than the stock library). Unbounded, every set looked
/// through held all of them, some 100 MB of pictures on a tablet of 2 or 3 GB.
#[uniffi::export]
pub fn brush_previews_kept(memory: u64, width: u32, height: u32) -> u32 {
    let each = u64::from(width.max(1)) * u64::from(height.max(1)) * 4;
    u32::try_from(memory / 64 / each).unwrap_or(u32::MAX).clamp(48, 400)
}

/// Where the brush library's two lists stood as it closed, in the interface's own measures: the
/// set it showed (-1 for the Recent set), and for the sets' column and the brushes' list each, the
/// first row in sight and how far the list was scrolled past that row's top.
#[derive(Clone, Copy, Debug, PartialEq, uniffi::Record)]
pub struct LibraryScroll {
    pub shown_set: i32,
    pub sets_first: u32,
    pub sets_offset: f32,
    pub brushes_first: u32,
    pub brushes_offset: f32,
}

/// How near a slider value pulls onto a notch, and how many notches a slider holds.
pub const NOTCH_NEAR: f32 = 0.04;
pub const NOTCH_MOST: usize = 4;

#[uniffi::export]
impl CanvasSession {
    pub fn brush_library(&self) -> Vec<BrushSetInfo> {
        let st = self.shared.lock();
        st.library
            .iter()
            .enumerate()
            .map(|(s, set)| BrushSetInfo {
                name: set.name.to_owned(),
                icon: set.icon,
                chosen: st.set_choice(s).map(|i| i as u32),
                brushes: set
                    .brushes
                    .iter()
                    .enumerate()
                    .map(|(i, b)| BrushInfo { set: s as u32, index: i as u32, name: b.name.clone() })
                    .collect(),
            })
            .collect()
    }

    /// The brush the current tool uses.
    pub fn current_brush(&self) -> BrushInfo {
        let st = self.shared.lock();
        let (set, index) = st.brush_ref(st.tool);
        BrushInfo { set: set as u32, index: index as u32, name: st.brush(st.tool).name.clone() }
    }

    /// The brush library closed with its lists as `scroll` says: they stand so again when it next
    /// opens on the same set of the same library (see [`CanvasSession::library_opens`]).
    pub fn library_closed(&self, scroll: LibraryScroll) {
        let mut st = self.shared.lock();
        let held = st.libraries.held().to_owned();
        let offset = |o: f32| if o.is_finite() { o.max(0.0) } else { 0.0 };
        let scroll = LibraryScroll {
            sets_offset: offset(scroll.sets_offset),
            brushes_offset: offset(scroll.brushes_offset),
            ..scroll
        };
        st.library_scroll = Some((held, scroll));
    }

    /// Where the brush library's lists stand as it opens showing set `shown_set` (-1: the Recent
    /// set): as they stood when it last closed, if it closed showing the same set of the library
    /// in use, as the reference brings back the panel it left; else none, and the shown set and
    /// the brush in use in it are scrolled into sight, as little as it takes (as the reference
    /// opens the first time).
    pub fn library_opens(&self, shown_set: i32) -> Option<LibraryScroll> {
        let st = self.shared.lock();
        let (library, scroll) = st.library_scroll.as_ref()?;
        (library == st.libraries.held() && scroll.shown_set == shown_set).then_some(*scroll)
    }

    /// The current tool's brush's own outline, for a brush cursor in its shape: loops of x, y
    /// pairs in brush diameters about its middle (y down, as on the screen), squashed across by
    /// its roundness and turned by its fixed rotation; none for the round tip (a circle).
    pub fn brush_outline(&self) -> Vec<Vec<f32>> {
        let (key, own) = self.shared.lock().outline_source();
        traced_outline(key, own)
    }

    /// What the brush cursor's fill shows while the pen hovers, if the current tool's brush's
    /// Hover fill says to fill it: the stamp as it would paint at the brush's estimated pressure
    /// (its Hover setting), how big (a share of the cursor's diameter) and how strong (a share of
    /// the opacity slider's). A brush whose size or opacity follows the pressure fills smaller or
    /// fainter there; one that follows neither, all of the cursor at the opacity painted with.
    pub fn hover_fill(&self) -> Option<HoverFill> {
        self.shared.lock().hover_fill_now()
    }

    /// The current tool's brush's stamp as it paints, `side` x `side` pixels of coverage (0..255):
    /// its shape image, or the round tip by its hardness, squashed across by its roundness and
    /// turned by its fixed rotation, filling the square as a stamp fills its diameter. For the
    /// size slider's preview.
    pub fn brush_stamp(&self, side: u32) -> Vec<u8> {
        let side = side.clamp(1, 1024) as usize;
        let (key, own) = self.shared.lock().stamp_source(side);
        pictured_stamp(key, own)
    }

    /// What the brush cursor shows for the current tool's brush, read without waiting on the
    /// canvas (a frame laying a stroke holds it, and a pen's moves then stalled behind it): none
    /// while a frame holds it, to be asked again at the next move. Its fill's stamp is pictured
    /// across the brush's diameter on the screen, up to `most` pixels. The shape's loops and the
    /// stamp come back only when they aren't the ones `have_shape` and `have_stamp` name.
    pub fn cursor_look(&self, most: u32, have_shape: u64, have_stamp: u64) -> Option<CursorLook> {
        let (diameter, outline, fill, (shape_key, shape_own), (stamp_key, stamp_own)) = {
            let st = self.shared.try_lock()?;
            let zoom = st.view.map_or(1.0, |v| v.zoom());
            let diameter = st.brush(st.tool).diameter(st.shown_sliders().size) * st.brush_scale() * zoom;
            let diameter = if diameter.is_finite() { diameter.max(0.0) } else { 0.0 };
            let outline = st.brush(st.tool).setting("cursor_outline").round();
            let fill = st.hover_fill_now();
            let side = (diameter.round() as usize).clamp(2, (most as usize).clamp(2, 1024));
            (diameter, outline, fill, st.outline_source(), st.stamp_source(side))
        };
        let outline = if outline.is_finite() { outline.clamp(0.0, 2.0) as i32 } else { 1 };
        let named_shape = named(&shape_key);
        let shape = (named_shape != have_shape).then(|| traced_outline(shape_key, shape_own));
        let side = stamp_key.3 as u32;
        let named_stamp = if fill.is_some() { named(&stamp_key) } else { 0 };
        let stamp = (fill.is_some() && named_stamp != have_stamp).then(|| pictured_stamp(stamp_key, stamp_own));
        Some(CursorLook { diameter, outline, shape_key: named_shape, shape, fill, side, stamp_key: named_stamp, stamp })
    }

    /// The current tool's brush's control `key`, as the studio shows it.
    pub fn current_brush_setting(&self, key: String) -> f32 {
        let st = self.shared.lock();
        st.brush(st.tool).setting(&key)
    }

    /// The current tool's brush's saved sizes (`size`) or opacities: its slider's notches.
    pub fn slider_notches(&self, size: bool) -> Vec<f32> {
        let st = self.shared.lock();
        st.brush(st.tool).notches.list(notch_tool(st.tool), size).to_vec()
    }

    /// Saves `value` on the current tool's size or opacity slider (its brush keeps it); false if
    /// the slider is full or a notch is there already.
    pub fn add_slider_notch(&self, size: bool, value: f32) -> bool {
        let mut st = self.shared.lock();
        let tool = st.tool;
        st.brush_mut(tool).is_some_and(|b| b.notches.add(notch_tool(tool), size, value))
    }

    /// Takes away the notch `value` is on, on the current tool's size or opacity slider.
    pub fn remove_slider_notch(&self, size: bool, value: f32) -> bool {
        let mut st = self.shared.lock();
        let tool = st.tool;
        st.brush_mut(tool).is_some_and(|b| b.notches.remove(notch_tool(tool), size, value))
    }

    /// The notch `value` is on (within [`NOTCH_NEAR`]), of the size or opacity slider, if any: a
    /// slider dragged there is pulled onto it.
    pub fn slider_notch_at(&self, size: bool, value: f32) -> Option<f32> {
        self.slider_notches(size)
            .into_iter()
            .filter(|n| (n - value).abs() < NOTCH_NEAR)
            .min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs()))
    }

    /// Whether the slider's panel offers to save its value: not when it is on a notch or the
    /// slider holds [`NOTCH_MOST`] already.
    pub fn can_save_slider_notch(&self, size: bool) -> bool {
        let info = self.info();
        let value = if size { info.size } else { info.opacity };
        self.slider_notch_at(size, value).is_none() && self.slider_notches(size).len() < NOTCH_MOST
    }

    /// The slider panel's button: saves the slider's value as a notch, or takes away the notch it
    /// is on.
    pub fn toggle_slider_notch(&self, size: bool) {
        let info = self.info();
        let value = if size { info.size } else { info.opacity };
        match self.slider_notch_at(size, value) {
            Some(n) => self.remove_slider_notch(size, n),
            None => self.add_slider_notch(size, value),
        };
    }

    /// Chooses the brush the current tool uses.
    pub fn select_brush(&self, set: u32, index: u32) -> bool {
        let mut st = self.shared.lock();
        let (set, index) = (set as usize, index as usize);
        if st.library.get(set).and_then(|s| s.brushes.get(index)).is_none() {
            return false;
        }
        // the set left keeps showing the brush it had, the new one this
        let before = st.brush_ref(st.tool);
        st.note_choice(before);
        match st.tool {
            crate::ToolKind::Paint => st.paint_brush = (set, index),
            crate::ToolKind::Erase => st.erase_brush = (set, index),
            crate::ToolKind::Smudge => st.smudge_brush = (set, index),
        }
        st.note_choice((set, index));
        // another brush: the log says which (one line a choice, none as its sliders move)
        if (set, index) != before {
            log::info!("{}", crate::log_notes::chosen_line(&crate::log_notes::BrushNote::of(&st, None)));
        }
        adopt_preview_pictures(&mut st, (set, index));
        warm_pictures([st.brush(st.tool)]);
        st.load_brush_pictures();
        // a brush a plugin's brush engine draws: its look made now, on a thread of its own, for its
        // first stroke
        if let Some(hooks) = st.hooks.clone() {
            crate::plugin_brushes::look_of(&hooks, st.brush(st.tool), false);
        }
        true
    }

    /// The brush last chosen in `set`, or its first brush if none has been or that one is gone;
    /// none for a set with no brushes. A set opened in the library, tapped or rested on by a dragged
    /// brush, makes it the current tool's brush at once, so the brush shown highlighted is always
    /// the one in use (as the original keeps one brush per set, the first until one is chosen).
    pub fn brush_set_choice(&self, set: u32) -> Option<BrushInfo> {
        let st = self.shared.lock();
        let brushes = &st.library.get(set as usize)?.brushes;
        let index = st.set_choice(set as usize).filter(|&i| i < brushes.len()).unwrap_or(0);
        let brush = brushes.get(index)?;
        Some(BrushInfo { set, index: index as u32, name: brush.name.clone() })
    }

    /// The colour (0xRRGGBB) the brush library shows its sample strokes in, if a plugin gives one by
    /// the current colour: for the brush in use (`chosen`, its row on the accent) or any other. None:
    /// as the app shows them (white, or black on the light interface's rows). The strokes stay
    /// white, so the library tints them with it as it draws them, and draws none again.
    pub fn brush_preview_colour(&self, chosen: bool) -> Option<u32> {
        let (hooks, colour) = {
            let st = self.shared.lock();
            (st.hooks.clone()?, st.color)
        };
        let byte = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u32;
        let [r, g, b] = colour.map(byte);
        hooks.brush_preview_colour((r << 16) | (g << 8) | b, chosen)
    }

    /// A sample stroke drawn with the brush, white on transparent, fitted into `width` × `height`
    /// pixels.
    pub fn brush_preview(&self, set: u32, index: u32, width: u32, height: u32) -> Option<ThumbnailImage> {
        let brush = self.library_brush_to_preview(set, index)?;
        self.sample_stroke(brush, width, height, true, Some((set, index)))
    }

    /// Brush `index` of `set`'s sample stroke for a file being written: the one the library drew,
    /// if it is kept, else drawn but not kept (a file of a whole library would push out every
    /// stroke the library keeps, as it has none of them yet, one by one).
    pub(crate) fn brush_preview_for_file(
        &self,
        set: u32,
        index: u32,
        width: u32,
        height: u32,
    ) -> Option<ThumbnailImage> {
        let brush = self.library_brush_to_preview(set, index)?;
        self.sample_stroke(brush, width, height, false, None)
    }

    /// The sample stroke of the brush open in the studio (a dual brush's whole), as
    /// [`CanvasSession::brush_preview`] draws one, for the studio to show as its controls change.
    /// A slider being dragged asks again at every step: only the newest ask is drawn, and one still
    /// waiting for its turn when a newer comes gives up (none), so the strokes drawn never pile up
    /// behind the slider (on a slow GPU they took the frames' place, then its memory).
    pub fn studio_preview(&self, width: u32, height: u32) -> Option<ThumbnailImage> {
        use std::sync::atomic::Ordering::SeqCst;
        let ask = self.shared.studio_previews.fetch_add(1, SeqCst).wrapping_add(1);
        let _turn = STUDIO_PREVIEW_TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.shared.studio_previews.load(SeqCst) != ask {
            return None;
        }
        let brush = {
            let st = self.shared.lock();
            let (set, index) = st.studio.as_ref()?.0;
            st.library.get(set)?.brushes.get(index)?.clone()
        };
        self.sample_stroke(brush, width, height, false, None)
    }

    /// The same of the first or `second` part alone of the dual brush open in the studio, the
    /// newest ask for each part drawn as for the whole: asked for again as a slider rests, each was
    /// drawn, one after another, a weak GPU's seconds each, and the strokes asked for after waited
    /// behind them.
    pub fn studio_part_preview(&self, second: bool, width: u32, height: u32) -> Option<ThumbnailImage> {
        use std::sync::atomic::Ordering::SeqCst;
        let (first_asks, second_asks) = &self.shared.studio_part_previews;
        let asks = if second { second_asks } else { first_asks };
        let ask = asks.fetch_add(1, SeqCst).wrapping_add(1);
        let _turn = STUDIO_PREVIEW_TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if asks.load(SeqCst) != ask {
            return None;
        }
        let brush = self.shared.lock().studio_part(second)?;
        self.sample_stroke(brush, width, height, false, None)
    }

    /// Lets go of the canvas the brushes' sample strokes are drawn on, with all it holds (100 MB
    /// and more of the GPU's memory after a heavy set's): for when the brush library closes. The
    /// strokes drawn stay kept; the next one drawn makes another canvas. It goes by itself a
    /// moment after the last stroke drawn on it as well, and with the artwork's canvas. The shape
    /// and grain pictures drawn for the strokes go too (see `preview_twins`).
    pub fn let_go_of_previews(&self) {
        let gone = {
            let mut st = self.shared.lock();
            (st.preview.take(), std::mem::take(&mut st.preview_pictures))
        };
        // (64 KB a picture, let go of with the lock let go)
        drop(gone);
    }
}

impl CanvasSession {
    /// Brush `index` of `set`, to draw its sample stroke with (see [`preview_twins`]): as it is now,
    /// one open in the studio with its changes (the studio's Preview card follows them; the
    /// picture a brush came with is put back if the studio is cancelled, or closed with the brush
    /// looking as it did, see `keep_studio_thumbnail`).
    fn library_brush_to_preview(&self, set: u32, index: u32) -> Option<procraft_engine::brush::Brush> {
        let mut brush = {
            let mut st = self.shared.lock();
            let mut brush = st.library.get(set as usize)?.brushes.get(index as usize)?.clone();
            preview_twins(&mut st, &mut brush);
            brush
        };
        if brush.thumbnail.is_none() && brush.engine.is_none() {
            brush.thumbnail = crate::drawn_previews::stock_png(crate::drawn_previews::look_key(&brush)).map(Into::into);
        }
        Some(brush)
    }

    /// The stock brush's Quick Look PNG for the release archive.
    #[doc(hidden)]
    pub fn stock_quick_look_png(&self, set: u32, index: u32) -> Option<Vec<u8>> {
        let brush = self.library_brush_to_preview(set, index)?;
        if let Some(png) = brush.thumbnail.as_deref().filter(|png| png.starts_with(b"\x89PNG")) {
            return Some(png.to_vec());
        }
        let (w, h) = (preview::CANVAS.0 as u32, preview::CANVAS.1 as u32);
        let shown = self.sample_stroke(brush, w, h, false, None)?;
        Some(crate::project::rgba_png(w, h, &shown.rgba))
    }

    /// What the canvas the sample strokes are drawn on holds, while it is kept: its textures, the
    /// buffers made for its strokes' work, and of those its lists of tiles, bytes. For tests.
    #[doc(hidden)]
    pub fn preview_canvas_bytes(&self) -> Option<[u64; 3]> {
        let st = self.shared.lock();
        let (canvas, _) = st.preview.as_ref()?;
        Some([canvas.texture_bytes(), canvas.work_buffer_bytes(), canvas.rule_list_bytes()])
    }
}

/// Where a tool's notches are kept on a brush.
pub(crate) fn notch_tool(tool: crate::ToolKind) -> usize {
    procraft_engine::brush::Notches::tool(tool == crate::ToolKind::Paint, tool == crate::ToolKind::Smudge)
}

/// A square grey picture `n` pixels a side averaged down to half that.
fn halved(pixels: &[u8], n: usize) -> Vec<u8> {
    let h = n / 2;
    let at = |x: usize, y: usize| u32::from(pixels.get(y * n + x).copied().unwrap_or(0));
    (0..h * h)
        .map(|i| {
            let (x, y) = (i % h * 2, i / h * 2);
            ((at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1) + 2) / 4) as u8
        })
        .collect()
}

/// A square grey picture `n` pixels a side read between its pixels at (`u`, `v`) (pixel centres
/// on whole numbers), 0..1; nothing outside it.
fn bilinear(pixels: &[u8], n: usize, u: f32, v: f32) -> f32 {
    let at = |x: i64, y: i64| {
        if x < 0 || y < 0 || x >= n as i64 || y >= n as i64 {
            0.0
        } else {
            f32::from(pixels.get(y as usize * n + x as usize).copied().unwrap_or(0)) / 255.0
        }
    };
    let (x0, y0) = (u.floor(), v.floor());
    let (fx, fy) = (u - x0, v - y0);
    let (x0, y0) = (x0 as i64, y0 as i64);
    let top = at(x0, y0) * (1.0 - fx) + at(x0 + 1, y0) * fx;
    let bottom = at(x0, y0 + 1) * (1.0 - fx) + at(x0 + 1, y0 + 1) * fx;
    top * (1.0 - fy) + bottom * fy
}

/// The key a plugin knows a brush by (interface 11): where it is in the library, its set's place
/// (past 0) in the high half and its own in the low. It holds while the library stays as it is.
pub(crate) fn plugin_brush_key(set: u32, index: u32) -> i64 {
    ((i64::from(set) + 1) << 32) | i64::from(index)
}

impl CanvasSession {
    /// The brush plugin key `key` stands for (see [`plugin_brush_key`]), if one is there now.
    pub(crate) fn plugin_brush(&self, key: i64) -> Option<crate::PanelBrush> {
        let set = u32::try_from((key >> 32) - 1).ok()?;
        let index = u32::try_from(key & 0xFFFF_FFFF).ok()?;
        let st = self.shared.lock();
        let brush = st.library.get(set as usize)?.brushes.get(index as usize)?;
        Some(crate::PanelBrush { set, index, name: brush.name.clone() })
    }

    /// The key of the brush at `at` of the Recent set (its pinned brushes first, then the latest
    /// painted with), 0 past its end.
    pub(crate) fn plugin_recent_brush(&self, at: usize) -> i64 {
        self.recent_brushes().get(at).map_or(0, |b| plugin_brush_key(b.set, b.index))
    }

    /// The key of the brush the current tool uses.
    pub(crate) fn plugin_current_brush(&self) -> i64 {
        let st = self.shared.lock();
        let (set, index) = st.brush_ref(st.tool);
        u32::try_from(set).ok().zip(u32::try_from(index).ok()).map_or(0, |(s, i)| plugin_brush_key(s, i))
    }

    /// The brush plugin key `key` stands for chosen for the current tool, as a tap in the library
    /// chooses it; false if there is none there.
    pub(crate) fn plugin_choose_brush(&self, key: i64) -> bool {
        let Some(brush) = self.plugin_brush(key) else { return false };
        self.select_brush(brush.set, brush.index)
    }

    /// The colour at `at` of the colour history (0 the latest), 0xRRGGBB; none past its end.
    pub(crate) fn plugin_recent_colour(&self, at: usize) -> Option<u32> {
        let history = self.shared.lock().colour_history.clone()?;
        history.colours().get(at).map(|c| c & 0xFF_FFFF)
    }

    /// `brush`'s sample stroke (see [`CanvasSession::brush_preview`]).
    /// `style` reads `brush`'s grain and shape from its file's images at their own size, as a
    /// stroke does (they are read out first: nothing is drawn under the lock).
    fn use_full_sources(
        &self,
        gpu: &procraft_gpu::Gpu,
        canvas: &mut Canvas,
        style: &mut StrokeStyle,
        brush: &procraft_engine::brush::Brush,
    ) {
        if let Some(full) = brush.grain_file_now().and_then(|f| f.full.as_ref()) {
            let pixels = self.shared.lock().grain_store.pixels(full);
            if let Some(pixels) = pixels {
                canvas.use_full_grain(gpu, style, full.id, full.side, &pixels);
            }
        }
        if let Some(full) = brush.shape_file_now().map(|f| &f.full) {
            let pixels = self.shared.lock().grain_store.pixels(full);
            if let Some(pixels) = pixels {
                canvas.use_full_shape(gpu, style, full.id, full.side, &pixels);
            }
        }
    }

    pub(crate) fn drawn_preview(
        &self,
        brush: procraft_engine::brush::Brush,
        width: u32,
        height: u32,
    ) -> Option<ThumbnailImage> {
        self.sample_stroke(brush, width, height, true, None)
    }

    /// `brush`'s sample stroke (see [`CanvasSession::brush_preview`]): the one drawn already from
    /// a brush looking as it does, if it is kept, else drawn now, and kept if `keep` says (the
    /// library's are; the studio's, a new one at every step of a slider, aren't). Drawn for the
    /// library's brush at `at`, the pictures of the brushes after it are drawn meanwhile (see
    /// [`CanvasSession::warm_after`]).
    fn sample_stroke(
        &self,
        brush: procraft_engine::brush::Brush,
        width: u32,
        height: u32,
        keep: bool,
        at: Option<(u32, u32)>,
    ) -> Option<ThumbnailImage> {
        use crate::drawn_previews::{
            disk_key, forget_on_disk, keep_on_disk_soon, kept_on_disk, look_key, packed, unpacked,
        };
        use std::sync::Arc;

        let (w, h) = (width.clamp(16, 2048), height.clamp(16, 1024));
        let (cw, ch) = (preview::CANVAS.0 as u32, preview::CANVAS.1 as u32);
        if let Some((tw, th, rgba)) = brush.thumbnail.as_deref().and_then(crate::brush_files::own_thumbnail_pixels) {
            let rgba = if (tw, th) == (w, h) { rgba } else { preview::fit_image(&rgba, (tw, th), w, h) };
            return Some(ThumbnailImage { width: w, height: h, rgba });
        }
        // a brush a plugin's brush engine draws, while that is on, is drawn by it; the brushes'
        // folder keeps the strokes drawn between runs, and the GPU draws them
        let (hooks, brushes, gpu) = {
            let st = self.shared.lock();
            let hooks =
                st.hooks.clone().filter(|h| brush.engine.as_ref().is_some_and(|e| h.engine(&e.engine).is_some()));
            (hooks, st.brushes_dir.clone(), st.gpu.clone())
        };
        let look = look_key(&brush);
        // Keep plugin previews for the current plugin state. That state only identifies this run.
        let key = hooks.as_ref().map_or(look, |hooks| {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut hash = DefaultHasher::new();
            (look, Arc::as_ptr(hooks), hooks.generation()).hash(&mut hash);
            hash.finish()
        });
        let kept_stroke = || {
            let png = self.shared.lock().drawn_previews.find(key)?;
            let rgba = unpacked(cw, ch, &png)?;
            Some(ThumbnailImage { width: w, height: h, rgba: preview::fit(&rgba, w, h) })
        };
        if let Some(kept) = kept_stroke() {
            return Some(kept);
        }
        // drawn in an earlier run (or by another session) on this GPU: kept on disk, and from now
        // on in memory too (one that can't be unpacked is drawn again)
        let on_disk = brushes.filter(|_| hooks.is_none()).zip(gpu.as_ref()).map(|(dir, gpu)| (dir, disk_key(key, gpu)));
        if let Some((dir, disk)) = &on_disk
            && let Some(png) = kept_on_disk(dir, *disk)
        {
            match unpacked(cw, ch, &png) {
                Some(rgba) => {
                    let mut st = self.shared.lock();
                    st.drawn_previews.from_disk += 1;
                    if keep {
                        st.drawn_previews.keep(key, png);
                    }
                    drop(st);
                    return Some(ThumbnailImage { width: w, height: h, rgba: preview::fit(&rgba, w, h) });
                }
                None => forget_on_disk(dir, *disk),
            }
        }
        // one at a time, on the canvas kept for them: drawn side by side, each took a canvas of its
        // own, its shape and grain arrays made again with it (a library's card asks for a dozen
        // strokes at once); the canvas staying while it waits
        let _pending = PreviewPending::new(&self.shared);
        let _drawing = PREVIEWS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // (drawn meanwhile, by an ask for it made before this one)
        if let Some(kept) = kept_stroke() {
            return Some(kept);
        }
        self.shared.lock().drawn_previews.missed += 1;
        if let Some(at) = at {
            self.warm_after(at, on_disk.as_ref().map(|(dir, _)| dir.as_path()));
        }
        // what it needs taken under the lock; drawn without it, so painting goes on meanwhile
        let (gpu, kept) = {
            let mut st = self.shared.lock();
            (st.gpu.clone()?, st.preview.take())
        };
        // a device lost draws nothing (and what it draws with can't be made there)
        if gpu.is_lost() {
            return None;
        }
        // a device short of memory (an old tablet's, the canvas open) lets go of what draws them
        // after each, rather than hold it while the library is looked through and be closed by
        // the system; each stroke still comes out (one at a time, as ever)
        let short = crate::device::short_of_memory(PREVIEW_CANVAS_BYTES);
        if short && !PREVIEW_SHORT_SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
            log::info!(
                "the brushes' sample strokes are drawn on a canvas let go after each: the device is short of memory"
            );
        }
        // drawn on a canvas of the sample stroke's own, then fitted into the preview; what the GPU
        // couldn't do (no memory for it, the device lost meanwhile) costs this preview, never the
        // app: none is shown, the canvas goes, and the first such is said
        let drawn = gpu.checked(|| {
            let (mut canvas, mut doc) = match kept {
                Some(kept) => kept,
                None => {
                    let mut doc = Document::new(cw, ch);
                    doc.background_visible = false;
                    let mut canvas = Box::new(Canvas::new(&gpu, &doc).ok()?);
                    // drawn beside the window's frames: its work goes to the GPU a short piece at
                    // a time, each waited for (a weak GPU took seconds over a wet brush's stroke,
                    // and the frame that queued behind it held the canvas all that while)
                    canvas.pace(true);
                    (canvas, doc)
                }
            };
            let rgba = self.draw_preview(&brush, hooks.as_ref(), &gpu, &mut canvas, &mut doc);
            let whole = !canvas.take_work_left_out();
            Some((rgba, whole, canvas, doc))
        });
        let failed = |why: &str| {
            if !PREVIEW_FAILURE_SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                log::error!("a brush's sample stroke couldn't be drawn: {why}");
            }
            None
        };
        let (rgba, whole, mut canvas, doc) = match drawn {
            Ok(drawn) => drawn?,
            Err(e) => return failed(&e.to_string()),
        };
        // kept for the next (one drawn meanwhile elsewhere already is), unless memory is short or
        // the artwork's canvas has gone meanwhile; with no more of what its work grew to than a
        // light stroke wants, none of this brush's own images at their size (the next is another
        // brush's, with its own), and only for a moment after the last
        if !short {
            canvas.let_go_of_work_past(&gpu, PREVIEW_WORK_KEPT);
            canvas.let_go_of_full_images();
            let kept = {
                let mut st = self.shared.lock();
                let open = !st.closed;
                if open {
                    st.preview.get_or_insert((canvas, doc));
                }
                open
            };
            if kept {
                watch_previews(&self.shared);
            }
        }
        if !whole {
            return failed("part of it was left out");
        }
        let mut rgba = rgba?;
        // kept, it shows as it will when taken again (a white stroke as its coverage): in memory,
        // and on disk for the next run; kept before the next is drawn, so an ask for it that waited
        // its turn finds it rather than drawing it again (the GPU can lay the same work a level
        // apart here and there when other programs work it hard: one brush, two strokes)
        if keep {
            let (png, shown) = packed(cw, ch, rgba);
            rgba = shown;
            if let Some(png) = png {
                if let Some((dir, disk)) = &on_disk {
                    keep_on_disk_soon(dir, *disk, Arc::clone(&png));
                }
                self.shared.lock().drawn_previews.keep(key, png);
            }
        }
        drop(_drawing);
        Some(ThumbnailImage { width: w, height: h, rgba: preview::fit(&rgba, w, h) })
    }

    /// The pictures of the brushes after `at` in its set ([`AHEAD`] of them) whose strokes aren't
    /// kept (in memory, or on disk in the brushes' folder `brushes`) drawn ahead, one after another
    /// on a thread of their own, as twins (see [`preview_twins`]): the library's rows ask for their
    /// strokes one after another, and each waited for its pictures (a quarter of the first
    /// strokes' time) after the one before it was drawn. One such thread at a time.
    fn warm_after(&self, (set, index): (u32, u32), brushes: Option<&std::path::Path>) {
        use std::sync::atomic::Ordering::SeqCst;
        static WARMING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if WARMING.swap(true, SeqCst) {
            return;
        }
        let (next, gpu) = {
            let st = self.shared.lock();
            let next: Vec<procraft_engine::brush::Brush> = st.library.get(set as usize).map_or_else(Vec::new, |s| {
                s.brushes.iter().skip(index as usize + 1).take(AHEAD).filter(|b| b.engine.is_none()).cloned().collect()
            });
            (next, st.gpu.clone())
        };
        // (their looks told without the lock: a few brushes take a millisecond)
        let looks: Vec<u64> = next.iter().map(crate::drawn_previews::look_key).collect();
        let on_disk = |look: u64| {
            brushes.zip(gpu.as_ref()).is_some_and(|(dir, gpu)| {
                crate::drawn_previews::is_on_disk(dir, crate::drawn_previews::disk_key(look, gpu))
            })
        };
        let waiting: Vec<bool> = looks.iter().map(|&look| !on_disk(look)).collect();
        let pictures = {
            let mut st = self.shared.lock();
            let mut pictures = Vec::new();
            for ((mut brush, look), waiting) in next.into_iter().zip(looks).zip(waiting) {
                let shows_own = brush.thumbnail.as_deref().and_then(crate::brush_files::own_thumbnail_pixels).is_some();
                if !waiting || shows_own || st.drawn_previews.holds(look) || crate::drawn_previews::has_stock_png(look)
                {
                    continue;
                }
                preview_twins(&mut st, &mut brush);
                pictures.extend(undrawn([&brush]));
            }
            pictures
        };
        if pictures.is_empty() {
            WARMING.store(false, SeqCst);
            return;
        }
        // one at a time: beside the stroke being drawn, a few drawn side by side held more of the
        // heap at once than a library's first set may (the GPU's drawing is what they hide behind)
        let warm = move || {
            for p in &pictures {
                drop(p.shared());
            }
            WARMING.store(false, SeqCst);
        };
        if let Err(e) = std::thread::Builder::new().name("procraft-previews-ahead".to_owned()).spawn(warm) {
            WARMING.store(false, SeqCst);
            log::warn!("the next brushes' pictures aren't drawn ahead: {e}");
        }
    }

    /// `brush`'s sample stroke drawn on `canvas` (its layer wiped first), white: the canvas's pixels
    /// (by the brush engine that made it, while that is on and `hooks` has it).
    fn draw_preview(
        &self,
        brush: &procraft_engine::brush::Brush,
        hooks: Option<&std::sync::Arc<crate::hooks::Hooks>>,
        gpu: &procraft_gpu::Gpu,
        canvas: &mut Canvas,
        doc: &mut Document,
    ) -> Option<Vec<u8>> {
        let (cw, ch) = (preview::CANVAS.0 as u32, preview::CANVAS.1 as u32);
        let layer = doc.current();
        canvas.wipe_layer(layer);
        if let Some(hooks) = hooks
            && let Some(drawn) = self.engine_preview(hooks, brush, gpu, canvas, doc)
        {
            return Some(drawn);
        }
        let mut style = StrokeStyle::for_brush(brush, StrokeTool::Paint, [1.0, 1.0, 1.0], 1.0, false);
        // it mixes wet only where the brush's preview says to
        if brush.setting("preview_wet_mix") < 0.5 {
            style = style.dry();
        }
        style.preview = true;
        // its wet edges pooling as on the canvas, where the pad shows them only as a firmer rim
        style.sample = true;
        draw_pictures(brush);
        canvas.use_sources(gpu, &mut style, brush);
        self.use_full_sources(gpu, canvas, &mut style, brush);
        // a dual brush's second, drawn along the same sample stroke at its size beside the first's
        let stamp_only = brush.setting("preview_stamp") >= 0.5;
        let second = brush.secondary.as_deref().filter(|_| !stamp_only && style.takes_second()).and_then(|second| {
            let second = second.clone().as_second();
            let mut second_style =
                StrokeStyle::for_brush(&second, StrokeTool::Paint, [1.0, 1.0, 1.0], 1.0, false).as_second();
            second_style.preview = true;
            second_style.sample = true;
            canvas.use_sources(gpu, &mut second_style, &second);
            self.use_full_sources(gpu, canvas, &mut second_style, &second);
            let mode = brush.setting("dual_blend").round().max(0.0) as u32;
            let classic = brush.setting("classic_combine") >= 0.5;
            (!second_style.in_place()).then(|| {
                let threshold = second_style.alpha_threshold;
                let dual = procraft_gpu::SecondStroke { style: second_style, mode, threshold, classic };
                let diameter = preview::second_diameter(brush, &second);
                (second, dual, diameter)
            })
        });
        match &second {
            Some((_, dual, _)) => canvas.begin_dual_stroke(layer, style, *dual),
            None => canvas.begin_stroke(layer, style),
        }
        if stamp_only {
            // the brush's stamp on its own in the middle, its preview size of the way from its
            // least size to its most (a big one reaching past the preview, as there)
            let (most, share) = (brush.biggest(), brush.setting("preview_size").clamp(0.0, 1.0));
            let least = brush.min_size.clamp(0.0, most);
            let side = (least + (most - least) * share).max(1.0);
            canvas.add_stamps(&[Stamp::round(Vec2::new(cw as f32 / 2.0, ch as f32 / 2.0), side / 2.0, 1.0)]);
        } else {
            let samples = preview::samples(brush);
            // drawn as the pad draws: the tilt acting only if the brush previews it, the lean moving
            // no stamps; by a pen that tells its pressure and how it is turned (a brush turned as
            // the pen is held turns its stamps so, not with the stroke) but not how far it leans,
            // so no lean shades or sizes the stamps and the tilt switches are out of the way; its
            // pressure taken as it comes, as its path is (no streamline holds either back)
            let tilts = brush.setting("preview_tilt") >= 0.5;
            let pen = InputSettings { tilt_known: false, ..InputSettings::default() };
            let sample_stroke = |part: procraft_engine::brush::Brush, diameter: f32| {
                let part = procraft_engine::brush::Brush { pressure_smoothing: 0.0, ..part };
                StrokeBuilder::new(part, diameter, Pointer::Stylus).with_input(pen.clone()).steady().on_pad(tilts)
            };
            if let Some((second, _, diameter)) = second {
                let mut stroke = sample_stroke(second, diameter);
                canvas.add_second_stamps(&stroke.add(&samples));
                canvas.replace_second_stamps(&stroke.finish());
            }
            let mut stroke = sample_stroke(brush.clone(), preview::diameter(brush));
            // (its first stamps as they turned to the way it goes, so its end lays only the rest)
            let added = stroke.add(&samples);
            canvas.add_stamps(&if stroke.take_turned() { stroke.placed_stamps() } else { added });
            canvas.replace_stamps(&stroke.finish());
        }
        canvas.end_stroke();
        canvas.render(gpu, doc, None);
        canvas.forget_history();
        canvas.read_composite(gpu).ok()
    }

    /// `brush`'s sample stroke drawn by the brush engine that made it, white, at its preview size,
    /// on the preview's canvas (its layer wiped): the canvas's pixels; none if the engine doesn't
    /// draw it.
    fn engine_preview(
        &self,
        hooks: &std::sync::Arc<crate::hooks::Hooks>,
        brush: &procraft_engine::brush::Brush,
        gpu: &procraft_gpu::Gpu,
        canvas: &mut Canvas,
        doc: &mut Document,
    ) -> Option<Vec<u8>> {
        let diameter = preview::diameter(brush);
        let curve = procraft_engine::brush::SIZE_CURVE;
        let start = brush.diameter(brush.setting("preview_size").clamp(0.0, 1.0).powf(1.0 / curve));
        let starting = crate::plugin_brushes::Starting {
            colour: [1.0; 3],
            secondary: [0.0; 3],
            diameter,
            start_diameter: start,
            opacity: 1.0,
            tool: 0,
            pointer: 1,
            seed: PREVIEW_SEED,
            under_at: None,
            turn: 0.0,
        };
        // (drawn off the interface's threads, it waits for the look being made, showing none
        // meanwhile)
        let o = crate::plugin_brushes::engine_stroke(
            hooks,
            brush,
            StrokeTool::Paint,
            starting,
            (false, true),
            canvas,
            gpu,
            true,
        )?;
        let layer = doc.current();
        match o.second {
            Some(second) => canvas.begin_dual_stroke(layer, o.style, second),
            None => canvas.begin_stroke(layer, o.style),
        }
        let samples = preview::samples(brush);
        let make =
            |half| StrokeBuilder::new(brush.clone(), diameter, Pointer::Stylus).steady().with_engine(Box::new(half));
        let mut first = make(o.first);
        if o.second.is_some() {
            let mut second = make(o.second_half);
            canvas.add_second_stamps(&second.add(&samples));
            canvas.replace_second_stamps(&second.finish());
        }
        canvas.add_stamps(&first.add(&samples));
        canvas.replace_stamps(&first.finish());
        canvas.end_stroke();
        canvas.render(gpu, doc, None);
        canvas.forget_history();
        canvas.read_composite(gpu).ok()
    }
}

/// What an engine's preview strokes are seeded with: the same each time.
const PREVIEW_SEED: u32 = 0x5eed_7e57;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use procraft_engine::brush::Brush;

    use crate::CanvasSession;

    /// A 2 GB tablet keeps 97 of the library's 530 x 162 strokes (32 MB), a 3 GB one 146, an 8 GB
    /// one 390; a 1 GB one still a few screens' worth (48), and none past 400.
    #[test]
    fn the_library_keeps_strokes_by_the_device_s_memory() {
        const GB: u64 = 1 << 30;
        let kept = |gb: f64| super::brush_previews_kept((gb * GB as f64) as u64, 530, 162);
        assert_eq!([kept(1.0), kept(2.0), kept(3.0), kept(8.0), kept(64.0)], [48, 97, 146, 390, 400]);
        let held = |n: u32| u64::from(n) * 530 * 162 * 4;
        assert!(held(kept(2.0)) <= 2 * GB / 64, "{} MB", held(kept(2.0)) >> 20);
        assert_eq!(super::brush_previews_kept(0, 0, 0), 48);
    }

    /// Hovering, the cursor fills as the brush would paint at its estimated pressure: a brush whose
    /// opacity follows the pressure fills faintly at 44% and the picture shows through (#332),
    /// one whose size does fills less of the cursor, one that follows neither fills it all at the
    /// opacity painted with; a brush whose Hover fill is None fills nothing.
    #[test]
    fn the_hover_fill_is_the_stamp_at_the_brushs_estimated_pressure() {
        let s = CanvasSession::new(64, 64);
        let set = |settings: &[(&str, f32)]| {
            s.studio_begin();
            for &(key, value) in settings {
                s.set_studio_setting(key.into(), value);
            }
            s.studio_end(true);
            s.hover_fill()
        };
        assert_eq!(set(&[("hover_fill", 0.0)]), None);
        let plain =
            set(&[("hover_fill", 1.0), ("hover_pressure", 0.44), ("pressure_size", 0.0), ("pressure_opacity", 0.0)]);
        assert_eq!(plain, Some(super::HoverFill { size: 1.0, opacity: 1.0 }));
        let fading = set(&[("pressure_opacity", 1.0)]).unwrap_or(super::HoverFill { size: 0.0, opacity: 1.0 });
        assert!(fading.opacity < 0.6 && fading.opacity > 0.1 && fading.size == 1.0, "{fading:?}");
        // pressed harder in the estimate, stronger
        let harder = set(&[("hover_pressure", 0.9)]).unwrap_or(fading);
        assert!(harder.opacity > fading.opacity + 0.2, "{harder:?} against {fading:?}");
        let thinning = set(&[("pressure_opacity", 0.0), ("pressure_size", 1.0), ("hover_pressure", 0.44)])
            .unwrap_or(super::HoverFill { size: 1.0, opacity: 0.0 });
        assert!(thinning.size < 0.7 && thinning.opacity == 1.0, "{thinning:?}");
        eprintln!("hover fill: plain {plain:?}, by opacity {fading:?} (at 90% {harder:?}), by size {thinning:?}");
    }

    /// The eraser and the smudge lay no colour: their hovering cursor isn't filled with the colour
    /// painted with (a black disc stood over the picture as the eraser hovered, #424), though their
    /// brush's Hover fill says All; the brush painting with it is.
    #[test]
    fn the_eraser_and_the_smudge_hover_with_no_fill_of_the_colour() {
        let s = CanvasSession::new(64, 64);
        for tool in [crate::ToolKind::Paint, crate::ToolKind::Erase, crate::ToolKind::Smudge] {
            s.set_tool(tool);
            s.studio_begin();
            s.set_studio_setting("hover_fill".into(), 2.0);
            s.studio_end(true);
            let painting = tool == crate::ToolKind::Paint;
            assert_eq!(s.hover_fill().is_some(), painting, "{tool:?}");
            let look = s.cursor_look(64, 0, 0).expect("the canvas is free");
            assert_eq!(look.fill.is_some(), painting, "{tool:?}");
            assert_eq!(look.stamp.is_some(), painting, "{tool:?}");
            assert_eq!(look.stamp_key != 0, painting, "{tool:?}");
        }
    }

    /// The brush cursor's look is read without waiting on the canvas: while a frame holds it (a
    /// stroke being laid), the read gives way at once and the pen's moves go on (they stalled
    /// behind each frame, five reads every tenth of a second, and the cursor and the strokes
    /// stuttered, #424); free, it is what the reads that wait give, its shape and stamp sent again
    /// only when they change.
    #[test]
    fn the_cursor_look_never_waits_on_a_frame_holding_the_canvas() {
        use std::time::{Duration, Instant};
        let s = CanvasSession::new(64, 64);
        s.set_tool(crate::ToolKind::Paint);
        s.studio_begin();
        s.set_studio_setting("hover_fill".into(), 2.0);
        s.studio_end(true);
        let look = s.cursor_look(256, 0, 0).expect("the canvas is free");
        let info = s.info();
        assert!((look.diameter - info.brush_diameter * info.zoom).abs() < 1e-3, "{} {info:?}", look.diameter);
        assert_eq!(look.outline, s.current_brush_setting("cursor_outline".into()).round() as i32);
        assert_eq!(look.shape.clone().unwrap_or_default(), s.brush_outline());
        assert_eq!(look.fill, s.hover_fill());
        assert!(look.side >= 2 && look.side <= 256, "{}", look.side);
        assert_eq!(look.stamp.as_deref(), Some(&s.brush_stamp(look.side)[..]));
        // named as had: nothing sent again
        let again = s.cursor_look(256, look.shape_key, look.stamp_key).expect("the canvas is free");
        assert_eq!((again.shape, again.stamp), (None, None));
        assert_eq!((again.shape_key, again.stamp_key), (look.shape_key, look.stamp_key));
        // what it costs each move, at the cursor's every move as it rereads
        let t = Instant::now();
        for _ in 0..200 {
            let _ = s.cursor_look(256, look.shape_key, look.stamp_key);
        }
        let each = t.elapsed() / 200;
        assert!(each < Duration::from_millis(2), "{each:?} a read");
        // a frame holding the canvas
        let (held, go) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let holder = {
            let (s, held) = (Arc::clone(&s), held.0);
            std::thread::spawn(move || {
                let _st = s.shared.lock();
                let _ = held.send(());
                let _ = go.1.recv_timeout(Duration::from_secs(5));
            })
        };
        held.1.recv_timeout(Duration::from_secs(5)).expect("the frame holds the canvas");
        let t = Instant::now();
        let busy = s.cursor_look(256, 0, 0);
        let quick = t.elapsed();
        assert!(busy.is_none());
        assert!(quick < Duration::from_millis(20), "{quick:?}");
        // the reads it stands for each waited out the frame
        let waiter = {
            let s = Arc::clone(&s);
            std::thread::spawn(move || {
                let t = Instant::now();
                let _ = s.info();
                t.elapsed()
            })
        };
        std::thread::sleep(Duration::from_millis(100));
        let _ = go.0.send(());
        holder.join().expect("the frame ends");
        let waited = waiter.join().expect("the read ends");
        assert!(waited >= Duration::from_millis(90), "{waited:?}");
        // and free again, read again
        assert!(s.cursor_look(256, look.shape_key, look.stamp_key).is_some());
        eprintln!(
            "cursor look: {each:?} a read free; {quick:?} while a frame held the canvas, where a read that waits took {waited:?}"
        );
    }

    #[test]
    fn a_supplied_quick_look_is_kept_until_a_studio_edit_is_saved() {
        let s = CanvasSession::new(64, 64);
        let rgba = [10, 50, 90, 255].repeat(16 * 16);
        use procraft_engine::brushfile::{Pictures, write_set};
        let brush = Brush::round_pen();
        let original = crate::project::rgba_png(16, 16, &rgba);
        let pictures = Pictures {
            shape_png: &[],
            grain_png: None,
            metallic_png: None,
            roughness_png: None,
            thumbnail_png: &original,
            author_png: None,
            signature_png: None,
            secondary: None,
        };
        let bytes = write_set("Quick Look test", &[(&brush, "Sample", pictures)], |i| format!("brush-{i}"));
        let set = s.import_brushes(bytes).unwrap();
        let index = 0;
        assert!(s.select_brush(set, index));
        let png = || s.brush_preview(set, index, 16, 16).map(|preview| preview.rgba);
        let size = || s.set_studio_setting("preview_size".into(), 0.81);
        assert_eq!(png().as_ref(), Some(&rgba));

        // changed in the studio, its preview follows the change (the studio's Preview card shows
        // it on the desktop and the iPad), and cancelled, it shows its own picture again
        s.studio_begin();
        assert_eq!(png().as_ref(), Some(&rgba));
        size();
        assert_ne!(png().as_ref(), Some(&rgba));
        s.studio_end(false);
        assert_eq!(png().as_ref(), Some(&rgba));

        s.studio_begin();
        size();
        s.studio_reset();
        s.studio_end(true);
        assert_eq!(png().as_ref(), Some(&rgba));

        s.studio_begin();
        size();
        s.studio_end(true);
        assert!(s.shared.lock().library[set as usize].brushes[index as usize].thumbnail.is_none());
        assert_ne!(png().as_ref(), Some(&rgba));
        if s.prepare_offscreen() {
            assert!(png().is_some(), "saving a change draws a new preview");
        }
    }

    /// The studio's Preview card (the desktop and the iPad draw it with `brush_preview`) follows the
    /// brush open in the studio as it changes, and shows it as it was once the studio is cancelled.
    /// (For a while it showed the brush as it was when the studio opened, whatever was changed.)
    #[test]
    fn the_studio_s_preview_card_follows_its_brush_s_changes() {
        let s = CanvasSession::new(64, 64);
        if !s.prepare_offscreen() {
            return;
        }
        let b = s.current_brush();
        let png = || s.brush_preview(b.set, b.index, 265, 81).map(|p| p.rgba);
        let before = png();
        assert!(before.is_some());
        s.studio_begin();
        s.set_studio_setting("preview_size".into(), 0.1);
        let small = png();
        s.set_studio_setting("preview_size".into(), 0.9);
        let big = png();
        assert!(small.is_some() && big.is_some());
        assert_ne!(small, big, "the card follows the change");
        s.studio_end(false);
        assert_eq!(png(), before, "cancelled, as it was");
    }

    /// Bundled pictures for every brush of the library as it ships, in an archive put together as
    /// the release's (the `stock_quick_looks` example) is, by each brush's place: each a colour of
    /// its own (its place in the library), drawn by `drawn_by`.
    fn quick_look_archive(s: &CanvasSession, drawn_by: &str) -> (&'static [u8], usize) {
        use procraft_engine::zip::{Ready, ZipWriter};
        let mut archive = ZipWriter::new();
        archive.add("preview-key", drawn_by.as_bytes());
        let mut count = 0;
        for set in s.brush_library() {
            for brush in set.brushes {
                let png = crate::project::rgba_png(16, 16, &quick_look_colour(count).repeat(16 * 16));
                let name = format!("{}/{}/QuickLook/Thumbnail.png", brush.set, brush.index);
                archive.add_ready(&name, Ready::of(&png, false));
                count += 1;
            }
        }
        let bytes: &'static [u8] = Vec::leak(archive.finish());
        (bytes, count)
    }

    /// The colour of the `n`th brush's picture in [`quick_look_archive`].
    fn quick_look_colour(n: usize) -> [u8; 4] {
        [(n % 251) as u8, (n / 251) as u8, 77, 255]
    }

    /// The library's stock brushes open with the pictures bundled for them, none drawn, each its
    /// own: an archive put together as the release's is (drawn by the release's own code just
    /// before it is built, so by this build). Tests never use the archive kept beside the code:
    /// that is the build's it was drawn by, and stops being this build's at any change to the code
    /// (see `drawn_previews::drawn_here`).
    #[test]
    fn bundled_quick_looks_open_without_drawing() {
        let s = CanvasSession::new(64, 64);
        let (bytes, count) = quick_look_archive(&s, env!("PROCRAFT_PREVIEW_KEY"));
        let archive = crate::drawn_previews::drawn_here(bytes).expect("this build's archive");
        crate::drawn_previews::TEST_ARCHIVE.set(Some(Box::leak(Box::new(archive))));
        let mut n = 0;
        for set in s.brush_library() {
            for brush in set.brushes {
                let shown = s.brush_preview(brush.set, brush.index, 16, 16).map(|p| p.rgba);
                assert_eq!(shown, Some(quick_look_colour(n).repeat(16 * 16)), "{}", brush.name);
                n += 1;
            }
        }
        crate::drawn_previews::TEST_ARCHIVE.set(None);
        assert_eq!((n, count), (598, 598), "the library as it ships");
        assert_eq!(s.shared.lock().drawn_previews.missed, 0);
    }

    /// Pictures another build drew (the archive kept beside the code, once that code has changed)
    /// aren't shown: the brushes draw their own, as this build draws them.
    #[test]
    fn quick_looks_drawn_by_another_build_are_drawn_anew() {
        let s = CanvasSession::new(64, 64);
        let (bytes, _) = quick_look_archive(&s, "0123456789abcdef");
        assert!(crate::drawn_previews::drawn_here(bytes).is_none(), "another build's archive");
        assert!(crate::drawn_previews::drawn_here(b"not an archive").is_none());
        assert!(crate::drawn_previews::drawn_here(&[]).is_none());
        let b = s.current_brush();
        if s.prepare_offscreen() {
            assert!(s.brush_preview(b.set, b.index, 16, 16).is_some());
            assert_eq!(s.shared.lock().drawn_previews.missed, 1, "drawn");
        }
    }

    /// The clear 1 × 1 stand-in for a preview a set file holds where none could be drawn as it was
    /// written (Lasso fill's set, written with no GPU: Discord, 12-04) shows the brush's stroke, not
    /// nothing; read from a set file, the brush has no preview of its own.
    #[test]
    fn a_set_file_s_stand_in_preview_shows_the_stroke_drawn() {
        let stand_in = crate::project::rgba_png(1, 1, &[0, 0, 0, 0]);
        assert!(crate::brush_files::own_thumbnail_pixels(&stand_in).is_none());
        // a picture of its own, clear or a single pixel of colour, stays
        assert!(crate::brush_files::own_thumbnail_pixels(&crate::project::rgba_png(16, 16, &[0; 1024])).is_some());
        assert!(crate::brush_files::own_thumbnail_pixels(&crate::project::rgba_png(1, 1, &[9, 9, 9, 255])).is_some());
        let set = crate::plugin_file::tests::fill_brushes_file();
        let (_, read) = procraft_engine::brushfile::read_set(&set).unwrap();
        let brushes: Vec<Brush> = read.iter().map(crate::brush_files::brush_from).collect();
        assert_eq!(brushes.len(), 6);
        assert!(brushes.iter().all(|b| b.thumbnail.is_none()), "a stand-in kept as the brush's own preview");
        let mut brush = Brush::round_pen();
        brush.thumbnail = Some(Arc::from(stand_in));
        let s = CanvasSession::new(64, 64);
        if s.prepare_offscreen() {
            let shown = s.drawn_preview(brush, 106, 32).unwrap();
            assert!(shown.rgba.chunks(4).any(|p| p.get(3).is_some_and(|&a| a > 0)), "a blank preview");
        }
    }

    #[test]
    fn a_transparent_quick_look_is_used_as_supplied() {
        let s = CanvasSession::new(64, 64);
        let mut brush = Brush::round_pen();
        let transparent = vec![0; 16 * 16 * 4];
        brush.thumbnail = Some(Arc::from(crate::project::rgba_png(16, 16, &transparent)));
        assert_eq!(s.drawn_preview(brush, 16, 16).unwrap().rgba, transparent);
    }

    /// The canvas the sample strokes are drawn on stays while a stroke waits for its turn behind
    /// another's (another artwork's here, held longer than the canvas is kept with none asked for),
    /// and goes a moment after the last has ended: let go of while one waited, the next was drawn
    /// on a canvas made again.
    #[test]
    fn the_strokes_canvas_stays_while_a_stroke_waits_its_turn() {
        use std::time::{Duration, Instant};
        let s = CanvasSession::new(64, 64);
        if !s.prepare_offscreen() {
            return;
        }
        let kept = |s: &CanvasSession| s.shared.lock().preview.is_some();
        assert!(s.drawn_preview(Brush::round_pen(), 106, 32).is_some());
        assert!(kept(&s), "kept for the next");
        let (stayed, drawn) = {
            let turn = super::PREVIEWS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let asking = std::thread::spawn({
                let s = Arc::clone(&s);
                // (another look: drawn, not found kept)
                move || s.drawn_preview(Brush { hardness: 0.5, ..Brush::round_pen() }, 106, 32).is_some()
            });
            std::thread::sleep(super::PREVIEW_CANVAS_KEPT + Duration::from_secs(1));
            let stayed = kept(&s);
            drop(turn);
            (stayed, asking.join().unwrap_or(false))
        };
        let ended = Instant::now();
        assert!(stayed, "let go of while a stroke waited its turn");
        assert!(drawn, "drawn once its turn came");
        while kept(&s) {
            assert!(ended.elapsed() < Duration::from_secs(30), "still kept after {:?}", ended.elapsed());
            std::thread::sleep(Duration::from_millis(20));
        }
        // (from its end, a moment after the turn came)
        assert!(ended.elapsed() >= Duration::from_millis(1500), "let go of after {:?}", ended.elapsed());
    }

    /// Where the time of each stock brush's sample stroke goes, drawn for the first time: its
    /// pictures drawn, the GPU's drawing and reading back, packing it to be kept, unpacking it and
    /// fitting it into the row. Prints each part and the slowest strokes; `PACE=0` draws unpaced.
    /// Bound: what is done round the GPU's drawing (packing, unpacking, fitting) under half of it.
    /// `cargo test -p procraft-core --lib --release where_a_sample_stroke_s_time_goes -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn where_a_sample_stroke_s_time_goes() {
        use std::time::{Duration, Instant};
        let Some(s) = crate::tests::session(64, 64) else { return };
        let all: Vec<(u32, u32)> =
            s.brush_library().iter().flat_map(|set| set.brushes.iter().map(|b| (b.set, b.index))).collect();
        let (cw, ch) = (procraft_engine::preview::CANVAS.0 as u32, procraft_engine::preview::CANVAS.1 as u32);
        let gpu = s.shared.lock().gpu.clone().unwrap();
        let mut doc = procraft_engine::document::Document::new(cw, ch);
        doc.background_visible = false;
        let pace = std::env::var("PACE").map_or(true, |v| v != "0");
        let mut canvas = procraft_gpu::Canvas::new(&gpu, &doc).unwrap();
        canvas.pace(pace);
        let mut parts = [Duration::ZERO; 7];
        let mut png_bytes = 0usize;
        let mut slow: Vec<(f64, String)> = Vec::new();
        let whole = Instant::now();
        for &(set, index) in &all {
            let mut timed = |part: usize, at: Instant| parts[part] += at.elapsed();
            let at = Instant::now();
            let brush = s.library_brush_to_preview(set, index).unwrap();
            let _ = crate::drawn_previews::look_key(&brush);
            timed(0, at);
            let at = Instant::now();
            super::draw_pictures(&brush);
            timed(1, at);
            let at = Instant::now();
            let rgba = s.draw_preview(&brush, None, &gpu, &mut canvas, &mut doc).unwrap();
            slow.push((at.elapsed().as_secs_f64() * 1000.0, brush.name.clone()));
            canvas.let_go_of_work_past(&gpu, super::PREVIEW_WORK_KEPT);
            canvas.let_go_of_full_images();
            timed(2, at);
            let at = Instant::now();
            let (png, shown) = crate::drawn_previews::packed(cw, ch, rgba);
            let png = png.unwrap();
            png_bytes += png.len();
            timed(3, at);
            let at = Instant::now();
            assert!(crate::drawn_previews::unpacked(cw, ch, &png).as_deref() == Some(&shown[..]));
            timed(4, at);
            let at = Instant::now();
            let _ = procraft_engine::preview::fit(&shown, 530, 162);
            timed(5, at);
        }
        let n = all.len() as f64;
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        println!("{} stock brushes' strokes in {:.0} ms (paced {pace}):", all.len(), ms(whole.elapsed()));
        for (name, d) in
            ["the brush and its look", "its pictures", "drawn and read back", "packed", "unpacked", "fitted"]
                .iter()
                .zip(parts)
        {
            println!("  {name:24} {:7.0} ms, {:6.2} ms each", ms(d), ms(d) / n);
        }
        println!("  packed {} KB, {:.1} KB each", png_bytes >> 10, png_bytes as f64 / n / 1024.0);
        slow.sort_by(|a, b| b.0.total_cmp(&a.0));
        let median = slow.get(slow.len() / 2).map_or(0.0, |s| s.0);
        println!("  drawing: median {median:.1} ms; slowest {:?}", slow.iter().take(6).collect::<Vec<_>>());
        let round = parts[3] + parts[4] + parts[5];
        assert!(round < parts[2] / 2, "round the drawing {:.0} ms, the drawing {:.0} ms", ms(round), ms(parts[2]));
    }
}
