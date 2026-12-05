//! What the log says of what is being painted, so that a log someone shares explains a lag or a
//! crash without asking them: a canvas's size and dots per inch as it is made, the brush each time
//! another is chosen, and beside a slow frame's time the brush in use (its name, its size on the
//! canvas, whether it is dual and whether it mixes wet paint), the canvas's size, the zoom, the
//! layers visible and the stamps new to the frame; and, where the system tells it, the memory the
//! app holds: beside a slow frame, and each time it grows past another whole gigabyte while frames
//! are drawn, with what the canvas itself holds of it (its textures and work buffers, its undo
//! history on the GPU), so that a log of an app the system closed for its memory says whose that was.
//!
//! A frame notes these as it is drawn, while it holds the canvas anyway, under a lock of their own
//! held only to copy them, and that neither side waits for: a slow frame's line reads them without
//! the canvas's lock (the desktop's after its frame has let go of it), and never waits.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use procraft_engine::document::{Document, LayerId, LayerKind};
use procraft_gpu::RenderNote;

use crate::{CanvasSession, State, ToolKind};

/// The brush and the canvas, unchanged, are told in full again after this long; sooner, a slow
/// frame's line says they are as before, so a run of slow frames doesn't fill the log with them.
const TOLD_AGAIN_AFTER: Duration = Duration::from_secs(10);

/// How often a frame looks at the memory the app holds, and the steps it is told in as it grows
/// (MB): a line each time it passes another.
const MEMORY_LOOK_EVERY: Duration = Duration::from_secs(1);
const MEMORY_STEP_MB: u64 = 1024;

/// The memory the process holds resident (MB), as `/proc/self/status` (`status`) says it.
pub(crate) fn resident_in(status: &str) -> Option<u64> {
    let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
    let kb: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kb / 1024)
}

/// The memory the app holds resident now (MB), where the system says (Android's and Linux's
/// `/proc`); none elsewhere.
fn resident_mb() -> Option<u64> {
    resident_in(&std::fs::read_to_string("/proc/self/status").ok()?)
}

/// The line telling the app's memory grown to `resident` MB, of which the canvas holds `canvas` MB
/// in its textures and work buffers and `history` MB in its undo history on the GPU, while drawing
/// with `painting`.
pub(crate) fn memory_line(resident: u64, canvas: u64, history: u64, painting: &str) -> String {
    format!(
        "the app holds {resident} MB resident: the canvas {canvas} MB in its textures and work buffers, {history} MB \
         in its undo history; {painting}"
    )
}

/// The line telling an artwork's canvas made in `ms` milliseconds: `size` pixels at `dpi` dots per
/// inch, `layers` layers, `parked` of them kept compressed, and `copies_kb` KB of compressed copies
/// kept of the rest.
pub(crate) fn made_line(ms: u128, size: (u32, u32), dpi: f32, layers: usize, parked: usize, copies_kb: u64) -> String {
    let (w, h) = size;
    let dpi = (dpi * 100.0).round() / 100.0;
    format!(
        "canvas made in {ms} ms: {w}×{h} px, {dpi} dpi, {layers} layers, {parked} kept compressed, \
         {copies_kb} KB of copies of the rest"
    )
}

/// The line telling the brush `brush` chosen.
pub(crate) fn chosen_line(brush: &BrushNote) -> String {
    format!("brush chosen: {brush}")
}

/// The brush in use, as the log tells it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BrushNote {
    pub(crate) tool: ToolKind,
    /// Its own name: the stock brush's, or the one it was given.
    pub(crate) name: Arc<str>,
    /// Across, canvas pixels: at its size slider, scaled as it paints.
    pub(crate) size: f32,
    /// Two brushes along one path.
    pub(crate) dual: bool,
    /// It mixes its paint wet with what is under it.
    pub(crate) wet: bool,
    /// How its stamps go down where that is a way of its own (see [`laid_way`]); empty otherwise.
    pub(crate) laid: &'static str,
    /// How much it smooths the pen's path, 0..1: streamline, stabilisation and motion filtering (a
    /// brush that feels stiff or late holds the pen back by these).
    pub(crate) smoothing: [f32; 3],
}

/// How `brush`'s stamps go down, for the log, where that is a way of its own: dry paint laid in
/// place (Uniform Blending, a pass of the GPU's for each lot of stamps), or built up by its rule
/// (the Glazes that cap or ease each pixel's paint, a pass for each part of the canvas a lot
/// reaches); else nothing. On a tablet whose GPU is slow at such passes, it says why a frame was.
pub(crate) fn laid_way(brush: &procraft_engine::brush::Brush) -> &'static str {
    use procraft_engine::brush::Rendering;
    if brush.laid_in_place() {
        "laid in place"
    } else if !brush.mixes_wet() && matches!(brush.rendering, Rendering::Gradual | Rendering::Capped) {
        "built up by its rule"
    } else {
        ""
    }
}

impl BrushNote {
    /// The current tool's brush in `st`, named by `kept` if that is its name already (so a frame
    /// makes nothing new while the brush stays).
    pub(crate) fn of(st: &State, kept: Option<&Arc<str>>) -> BrushNote {
        let brush = st.brush(st.tool);
        let name = match kept {
            Some(kept) if **kept == *brush.name => Arc::clone(kept),
            _ => Arc::from(brush.name.as_str()),
        };
        BrushNote {
            tool: st.tool,
            name,
            size: brush.diameter(st.shown_sliders().size) * st.brush_scale(),
            dual: brush.secondary.is_some(),
            wet: brush.mixes_wet(),
            laid: laid_way(brush),
            smoothing: [brush.streamline, brush.setting("stabilization"), brush.setting("motion_filtering")],
        }
    }
}

impl std::fmt::Display for BrushNote {
    /// `"6B Pencil" (paint) 24 px, dual, wet`: the name quoted as Rust quotes it, so that no name
    /// can break the line.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let tool = match self.tool {
            ToolKind::Paint => "paint",
            ToolKind::Erase => "erase",
            ToolKind::Smudge => "smudge",
        };
        write!(f, "{:?} ({tool}) {} px", &*self.name, short(self.size))?;
        if self.dual {
            f.write_str(", dual")?;
        }
        if self.wet {
            f.write_str(", wet")?;
        }
        if !self.laid.is_empty() {
            write!(f, ", {}", self.laid)?;
        }
        // (the smoothing each brush has, said only where it holds the pen back noticeably)
        let [streamline, stabilisation, filtering] = self.smoothing.map(|s| (s.clamp(0.0, 1.0) * 100.0).round());
        for (amount, what) in
            [(streamline, "streamline"), (stabilisation, "stabilisation"), (filtering, "motion filtering")]
        {
            if amount >= 5.0 {
                write!(f, ", {what} {amount}%")?;
            }
        }
        Ok(())
    }
}

/// What a frame was drawn with.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Painting {
    pub(crate) brush: BrushNote,
    /// The canvas, pixels.
    pub(crate) canvas: (u32, u32),
    /// Screen pixels to a canvas pixel.
    pub(crate) zoom: f32,
    /// The layers holding pixels that show (see [`layers_shown`]), and all that hold pixels.
    pub(crate) layers: (usize, usize),
}

impl Painting {
    /// What `st` draws with (the brush named by `kept` if that is its name already).
    fn of(st: &State, kept: Option<&Arc<str>>) -> Painting {
        Painting {
            brush: BrushNote::of(st, kept),
            canvas: (st.doc.width(), st.doc.height()),
            zoom: st.view.map_or(1.0, |v| v.zoom()),
            layers: layers_shown(&st.doc),
        }
    }
}

impl std::fmt::Display for Painting {
    /// `brush "6B Pencil" (paint) 24 px, dual, wet; canvas 4096×4096, zoom 37%, 12 of 14 layers
    /// visible`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (w, h) = self.canvas;
        let (shown, all) = self.layers;
        write!(
            f,
            "brush {}; canvas {w}×{h}, zoom {}%, {shown} of {all} layers visible",
            self.brush,
            short(self.zoom * 100.0)
        )
    }
}

/// `x` for the log: to a tenth under 10, whole from there.
fn short(x: f32) -> String {
    if x.abs() < 10.0 { format!("{:.1}", x) } else { format!("{:.0}", x) }
}

/// How many of `doc`'s layers holding pixels show (their own eye on, and every group they are in
/// shown; groups and masks aren't counted), and how many there are. One pass, from the top: a
/// group is above the layers in it, so whether it shows is known before they are met.
pub(crate) fn layers_shown(doc: &Document) -> (usize, usize) {
    let mut groups: Vec<(LayerId, bool)> = Vec::new();
    let (mut shown, mut all) = (0, 0);
    for layer in doc.layers().iter().rev() {
        let group_shows = layer.parent.and_then(|p| groups.iter().find(|(g, _)| *g == p)).is_none_or(|(_, s)| *s);
        let shows = layer.visible && group_shows;
        match layer.kind {
            LayerKind::Group => groups.push((layer.id, shows)),
            LayerKind::Paint => {
                all += 1;
                shown += usize::from(shows);
            }
            LayerKind::Mask => {}
        }
    }
    (shown, all)
}

/// What a slow frame's line says after its time (see [`FrameNotes::said`]): what it was drawn
/// with, `painting` (or that it is as last told, if `again`), the stamps new to it, what its
/// render laid of a stroke's stamps (where it laid or left any), and the memory the app held
/// resident when last looked at (MB), where known.
fn slow_note(painting: &str, stamps: u64, again: bool, laid: Option<&RenderNote>, resident: Option<u64>) -> String {
    let held = resident.map_or_else(String::new, |mb| format!("; {mb} MB resident"));
    let laid = laid.filter(|n| n.in_place > 0 || n.dry > 0 || n.left).map_or_else(String::new, |n| format!("; {n}"));
    if again {
        format!("; brush and canvas as before; {stamps} new stamps{laid}{held}")
    } else {
        format!("; {painting}; {stamps} new stamps{laid}{held}")
    }
}

/// What the frames were last drawn with, for a slow frame's line (see the module's doc).
#[derive(Default)]
pub(crate) struct FrameNotes(parking_lot::Mutex<Notes>);

#[derive(Default)]
struct Notes {
    /// What the last frame noted was drawn with, and the stamps new to it; and what its render laid
    /// of strokes' stamps (none without a canvas).
    last: Option<(Painting, u64)>,
    laid: Option<RenderNote>,
    /// The canvas's stamps queued so far, as the last frame was noted.
    queued: u64,
    /// What a slow frame's line last told in full, and when.
    told: Option<(String, Instant)>,
    /// The filters the last frame noted ran, and the time each took (see
    /// `procraft_gpu::take_filter_times`); when the frame before it and it were noted.
    filters: Vec<(String, Duration)>,
    noted: [Option<Instant>; 2],
    /// When the memory the app holds was last looked at, what it was (MB), and the step it was
    /// last told past (see [`MEMORY_STEP_MB`]).
    memory_looked: Option<Instant>,
    resident: Option<u64>,
    memory_told: u64,
}

impl FrameNotes {
    /// Notes what the frame just drawn from `st` was drawn with. (Never waits: should a line be
    /// reading the notes just then, this frame goes unnoted, its stamps counted in the next.)
    pub(crate) fn note(&self, st: &State) {
        let Some(mut notes) = self.0.try_lock() else { return };
        notes.filters = procraft_gpu::take_filter_times();
        notes.noted = [notes.noted[1], Some(Instant::now())];
        let queued = st.canvas.as_deref().map_or(0, procraft_gpu::Canvas::stamps_queued);
        let painting = Painting::of(st, notes.last.as_ref().map(|(p, _)| &p.brush.name));
        // (a canvas made anew counts from nought)
        let stamps = queued.checked_sub(notes.queued).unwrap_or(queued);
        notes.queued = queued;
        // the memory the app holds, a second apart: a line each step it grows past
        let now = Instant::now();
        if notes.memory_looked.is_none_or(|at| now.saturating_duration_since(at) >= MEMORY_LOOK_EVERY) {
            notes.memory_looked = Some(now);
            notes.resident = resident_mb();
            // what the canvas holds, for a warning of memory from the system (see
            // [`log_memory_warning`])
            let canvas = st.canvas.as_deref();
            let held = canvas.map_or(0, |c| c.texture_bytes().saturating_add(c.work_buffer_bytes()) >> 20);
            CANVAS_HELD_MB.store(held, Ordering::Relaxed);
            HISTORY_MB.store(canvas.map_or(0, |c| c.history_bytes() >> 20), Ordering::Relaxed);
            // a new peak of what the canvas holds on the GPU, a step at a time
            let peak = GPU_PEAK_MB.load(Ordering::Relaxed);
            if held >= peak.saturating_add(GPU_PEAK_STEP_MB) {
                GPU_PEAK_MB.store(held, Ordering::Relaxed);
                log::info!("{}", gpu_peak_line(held, GPU_BUDGET_MB.load(Ordering::Relaxed)));
            }
            if let Some(mb) = notes.resident.filter(|&mb| mb >= notes.memory_told.saturating_add(MEMORY_STEP_MB)) {
                notes.memory_told = mb / MEMORY_STEP_MB * MEMORY_STEP_MB;
                let canvas = st.canvas.as_deref();
                let held = canvas.map_or(0, |c| c.texture_bytes().saturating_add(c.work_buffer_bytes()) >> 20);
                let history = canvas.map_or(0, |c| c.history_bytes() >> 20);
                log::warn!("{}", memory_line(mb, held, history, &painting.to_string()));
            }
        }
        notes.last = Some((painting, stamps));
        notes.laid = st.canvas.as_deref().map(procraft_gpu::Canvas::last_render);
    }

    /// What a slow frame's line says after its time at `now`: what the last frame noted was drawn
    /// with (or, told already less than [`TOLD_AGAIN_AFTER`] ago, that it is as before) and the
    /// stamps new to it. Nothing before a frame is noted (or, never so far, while one is).
    pub(crate) fn said(&self, now: Instant) -> String {
        let Some(mut notes) = self.0.try_lock() else { return String::new() };
        let Some((painting, stamps)) = notes.last.as_ref() else { return String::new() };
        let (painting, stamps) = (painting.to_string(), *stamps);
        let again = notes
            .told
            .as_ref()
            .is_some_and(|(told, at)| *told == painting && now.saturating_duration_since(*at) < TOLD_AGAIN_AFTER);
        let mut line = slow_note(&painting, stamps, again, notes.laid.as_ref(), notes.resident);
        if !again {
            notes.told = Some((painting, now));
        }
        // what else took its time: the filters it ran, the plugins' calls since the frame before
        line.push_str(&crate::frame_costs::filters_said(&notes.filters));
        let from = notes.noted[0].unwrap_or_else(|| now.checked_sub(Duration::from_secs(1)).unwrap_or(now));
        line.push_str(&crate::frame_costs::calls_during(from, now));
        // and how hot the device is
        line.push_str(&crate::watch_notes::heat_said());
        line
    }
}

impl FrameNotes {
    /// What the app was drawing with as the last frame noted was drawn, in full (never "as
    /// before"), for the worst moments (see `worst.rs`); nothing before a frame is noted.
    pub(crate) fn about(&self) -> String {
        let Some(notes) = self.0.try_lock() else { return String::new() };
        let Some((painting, stamps)) = notes.last.as_ref() else { return String::new() };
        let mut said = slow_note(&painting.to_string(), *stamps, false, notes.laid.as_ref(), notes.resident);
        said.push_str(&crate::frame_costs::filters_said(&notes.filters));
        said.push_str(&crate::watch_notes::heat_said());
        said
    }
}

impl CanvasSession {
    /// What a slow frame's line in the log says after its time (`; brush "6B Pencil" (paint)
    /// 24 px; canvas 4096×4096, zoom 37%, 12 of 14 layers visible; 380 new stamps`), from the last
    /// frame drawn: read without the canvas's lock, so it never waits on a frame or a stroke
    /// holding it. Nothing before a frame is drawn.
    pub fn slow_frame_note(&self) -> String {
        self.shared.frame_notes.said(Instant::now())
    }

    /// What the last frame drawn was drawn with, and what its render gave the GPU, in full (`;
    /// brush … ; laid … in 3 submissions; the tips given up to 24M; …`): for the log as the GPU is
    /// lost. Read as [`CanvasSession::slow_frame_note`] is; nothing before a frame is drawn.
    pub fn last_frame_note(&self) -> String {
        self.shared.frame_notes.about()
    }
}

/// The canvas made last (its size and layers; none once its artwork is left), and what it held
/// when the frames last looked (MB): its textures and work buffers, its undo history on the GPU.
static CANVAS_MADE: std::sync::Mutex<Option<(u32, u32, usize)>> = std::sync::Mutex::new(None);
static CANVAS_HELD_MB: AtomicU64 = AtomicU64::new(0);
static HISTORY_MB: AtomicU64 = AtomicU64::new(0);

/// The peak of what the canvas holds on the GPU (MB), told each time it passes another
/// [`GPU_PEAK_STEP_MB`]; and the budget the canvas made last has for its layers (MB, 0: none).
static GPU_PEAK_MB: AtomicU64 = AtomicU64::new(0);
static GPU_BUDGET_MB: AtomicU64 = AtomicU64::new(0);
const GPU_PEAK_STEP_MB: u64 = 256;

/// The line telling what a canvas just made holds on the GPU: `textures` MB of its layers'
/// `budget` (MB; 0: every layer kept on the GPU), and the most its undo history may take.
pub(crate) fn gpu_budget_line(textures: u64, budget: u64, history_most: u64) -> String {
    let budget = if budget == 0 {
        "no budget: every layer kept on the GPU".to_owned()
    } else {
        format!("a budget of {budget} MB")
    };
    format!("the canvas holds {textures} MB on the GPU, of {budget}; its undo history may take {history_most} MB")
}

/// The line telling a new peak of what the canvas holds on the GPU (MB), of its `budget` (MB).
pub(crate) fn gpu_peak_line(held: u64, budget: u64) -> String {
    let of = if budget == 0 { String::new() } else { format!(" (the layers' budget {budget} MB)") };
    format!("the canvas holds {held} MB on the GPU in its textures and work buffers, its most so far{of}")
}

/// What the canvas held on the GPU when the frames last looked, at its peak, and its budget, for a
/// lost device's line.
pub(crate) fn gpu_held_said() -> String {
    format!(
        "the canvas held {} MB on the GPU (at most {} MB), its layers' budget {} MB",
        CANVAS_HELD_MB.load(Ordering::Relaxed),
        GPU_PEAK_MB.load(Ordering::Relaxed),
        GPU_BUDGET_MB.load(Ordering::Relaxed)
    )
}

/// A canvas made: what it holds on the GPU, and its budget (see [`gpu_budget_line`]); the peak
/// counts from it.
pub(crate) fn canvas_on_gpu(canvas: &procraft_gpu::Canvas) {
    let (textures, budget) = (canvas.texture_bytes() >> 20, canvas.resident_budget() >> 20);
    GPU_BUDGET_MB.store(budget, Ordering::Relaxed);
    GPU_PEAK_MB.store(textures, Ordering::Relaxed);
    log::info!("{}", gpu_budget_line(textures, budget, canvas.history_most() >> 20));
}

/// A canvas `size` with `layers` was made (`None`: the artwork was left).
pub(crate) fn canvas_made(made: Option<((u32, u32), usize)>) {
    *CANVAS_MADE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = made.map(|((w, h), l)| (w, h, l));
    if made.is_none() {
        CANVAS_HELD_MB.store(0, Ordering::Relaxed);
        HISTORY_MB.store(0, Ordering::Relaxed);
    }
}

/// The least time between two lines telling the system's warnings of memory of one kind.
const MEMORY_WARNING_EVERY: Duration = Duration::from_secs(30);

/// The warnings of memory told, and held back since (see [`MEMORY_WARNING_EVERY`]).
#[derive(Default)]
pub(crate) struct MemoryWarnings {
    last: Option<(String, Instant)>,
    held: u32,
}

impl MemoryWarnings {
    /// Whether warning `what` at `now` is told: if so, how many were held back before it.
    pub(crate) fn tell(&mut self, what: &str, now: Instant) -> Option<u32> {
        let due = self
            .last
            .as_ref()
            .is_none_or(|(last, at)| last != what || now.saturating_duration_since(*at) >= MEMORY_WARNING_EVERY);
        if !due {
            self.held += 1;
            return None;
        }
        self.last = Some((what.to_owned(), now));
        Some(std::mem::take(&mut self.held))
    }
}

static MEMORY_WARNINGS: std::sync::Mutex<MemoryWarnings> =
    std::sync::Mutex::new(MemoryWarnings { last: None, held: 0 });

/// What the app holds as a warning of memory comes: what the system says is there for it and
/// what it holds resident (MB, where told), the canvas sessions alive, the canvas made last and
/// what that holds (MB: its textures and work buffers, its undo history).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) available: Option<u64>,
    pub(crate) resident: Option<u64>,
    pub(crate) sessions: u64,
    pub(crate) canvas: Option<(u32, u32, usize)>,
    pub(crate) canvas_mb: u64,
    pub(crate) history_mb: u64,
}

/// The line telling the system's warning of memory `what`, with what the app holds, and `held`
/// warnings held back since the last line.
pub(crate) fn memory_warning_line(what: &str, app: &Held, held: u32) -> String {
    let mut line = format!("the system warns of memory: {what}");
    if let Some(mb) = app.available {
        line += &format!("; {mb} MB available");
    }
    if let Some(mb) = app.resident {
        line += &format!("; the app holds {mb} MB resident");
    }
    line += &format!("; {} canvas sessions alive", app.sessions);
    match app.canvas {
        Some((w, h, layers)) => {
            line += &format!(
                ", the last canvas made {w}×{h} px with {layers} layers, holding {} MB in its textures and work \
                 buffers and {} MB in its undo history",
                app.canvas_mb, app.history_mb
            )
        }
        None => line += ", no artwork open",
    }
    if held > 0 {
        line += &format!(" ({held} more warnings since the last line)");
    }
    line
}

/// Tells a warning of memory from the system in the log (`what`: the system's words for it, as the
/// app has them; `available_mb`: what the system says is still there for the app, 0 if it doesn't
/// say), with what the app and its canvas hold; at most once each [`MEMORY_WARNING_EVERY`] for the
/// same warning. The actions trail goes in with it: the system may end the app next.
#[uniffi::export]
pub fn log_memory_warning(what: String, available_mb: u64) {
    let held = MEMORY_WARNINGS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).tell(&what, Instant::now());
    let Some(held) = held else { return };
    let app = Held {
        available: (available_mb > 0).then_some(available_mb),
        resident: resident_mb(),
        sessions: crate::live_sessions(),
        canvas: *CANVAS_MADE.lock().unwrap_or_else(std::sync::PoisonError::into_inner),
        canvas_mb: CANVAS_HELD_MB.load(Ordering::Relaxed),
        history_mb: HISTORY_MB.load(Ordering::Relaxed),
    };
    log::warn!(target: "memory", "{}", memory_warning_line(&what, &app, held));
    tell_what_waits("as the system warns of memory");
}

/// Writes into the log what waits to be told (`why`: what for): the odd strokes, the pace of the
/// drawing and the actions trail. Called as the log is shared, as the app crashes or goes away;
/// never waits on what it reads.
#[uniffi::export]
pub fn log_action_trail(why: String) {
    tell_what_waits(&why);
}

pub(crate) fn tell_what_waits(why: &str) {
    crate::watch_notes::tell_states_now();
    crate::watch_notes::tell_waits_now();
    crate::odd_strokes::tell_now();
    tell_pace(true);
    crate::worst::tell(why);
    crate::trail::write_unwritten(why);
}

/// How many of the last actions a crash's part of the log says, written before or not (with any
/// older not yet written).
pub(crate) const CRASH_ACTIONS: usize = 30;

/// Writes into the log what waits to be told as the app crashes, with the last [`CRASH_ACTIONS`]
/// actions whether or not they were written before, and any older not yet written: the crash's
/// part of the log says what led up to it on its own. Never waits on what it reads (the platforms' crash handlers call it).
#[uniffi::export]
pub fn log_crash_trail() {
    let why = "as the app crashed";
    crate::watch_notes::tell_states_now();
    crate::watch_notes::tell_waits_now();
    crate::odd_strokes::tell_now();
    tell_pace(true);
    crate::worst::tell(why);
    crate::trail::write_recent(why, CRASH_ACTIONS);
}

/// Writes into the log what waits to be told as the app goes to the background (see
/// [`log_action_trail`]), with the worst moments of the run so far (see `worst.rs`).
#[uniffi::export]
pub fn log_app_in_background() {
    tell_what_waits("as the app went to the background");
}

/// How the drawing keeps pace, from the input to the frame that shows it, and from one frame to
/// the next while input comes: told in a line at most once each [`PACE_EVERY`], once
/// [`PACE_FRAMES_LEAST`] frames have been counted.
const PACE_EVERY: Duration = Duration::from_secs(60);
const PACE_FRAMES_LEAST: u32 = 30;

/// Input this far apart is a pause: the frames either side of it aren't counted as apart.
const PACE_PAUSE: Duration = Duration::from_millis(250);

/// The widest a [`Spread`] counts each millisecond in; longer goes in its last count.
const SPREAD_MS: usize = 250;

/// How times (ms) spread: a count for each whole millisecond up to [`SPREAD_MS`], and the longest.
#[derive(Clone)]
pub(crate) struct Spread {
    counts: [u32; SPREAD_MS + 1],
    all: u32,
    most: f32,
}

impl Spread {
    pub(crate) const fn new() -> Spread {
        Spread { counts: [0; SPREAD_MS + 1], all: 0, most: 0.0 }
    }

    pub(crate) fn add(&mut self, ms: f32) {
        if !ms.is_finite() || ms < 0.0 {
            return;
        }
        let at = (ms as usize).min(SPREAD_MS);
        if let Some(count) = self.counts.get_mut(at) {
            *count = count.saturating_add(1);
        }
        self.all = self.all.saturating_add(1);
        self.most = self.most.max(ms);
    }

    /// The time (whole ms, rounded up) that `share` (0..1) of the times are within; none for none.
    pub(crate) fn within(&self, share: f32) -> Option<u32> {
        if self.all == 0 {
            return None;
        }
        let want = ((self.all as f32 * share).ceil() as u32).max(1);
        let mut seen = 0u32;
        for (ms, &count) in self.counts.iter().enumerate() {
            seen = seen.saturating_add(count);
            if seen >= want {
                // (past the widest: the longest seen)
                return Some(if ms == SPREAD_MS { self.most.ceil() as u32 } else { ms as u32 + 1 });
            }
        }
        Some(self.most.ceil() as u32)
    }

    /// `median 21 ms, 95% within 38 ms, at worst 120 ms`.
    fn said(&self) -> String {
        match (self.within(0.5), self.within(0.95)) {
            (Some(median), Some(most)) => {
                format!("median {median} ms, 95% within {most} ms, at worst {} ms", self.most.ceil() as u32)
            }
            _ => "none counted".to_owned(),
        }
    }
}

/// The drawing's pace (see [`PACE_EVERY`]).
pub(crate) struct Pace {
    /// From the input taken to the frame showing it shown; between frames each showing input.
    latency: Spread,
    apart: Spread,
    frames: u32,
    /// When counting began, when the last line was, and when the last frame showing input was.
    since: Option<Instant>,
    told: Option<Instant>,
    last_inked: Option<Instant>,
}

impl Pace {
    pub(crate) const fn new() -> Pace {
        Pace { latency: Spread::new(), apart: Spread::new(), frames: 0, since: None, told: None, last_inked: None }
    }

    /// A frame shown at `now`, showing input that came `ms` before it. Frames showing input one
    /// after another count how far apart they were; a pause in the input (more than
    /// [`PACE_PAUSE`]) begins that again.
    pub(crate) fn shown(&mut self, now: Instant, ms: f32) {
        self.since.get_or_insert(now);
        self.latency.add(ms);
        self.frames = self.frames.saturating_add(1);
        if let Some(last) = self.last_inked {
            let gap = now.saturating_duration_since(last);
            if gap <= PACE_PAUSE {
                self.apart.add(gap.as_secs_f32() * 1000.0);
            }
        }
        self.last_inked = Some(now);
    }

    /// The line to log at `now`, if [`PACE_FRAMES_LEAST`] frames are counted and none was told in
    /// the last [`PACE_EVERY`] (or `now_anyway`); counting starts again.
    pub(crate) fn told(&mut self, now: Instant, now_anyway: bool) -> Option<String> {
        if self.frames < PACE_FRAMES_LEAST {
            return None;
        }
        if !now_anyway && self.told.is_some_and(|t| now.saturating_duration_since(t) < PACE_EVERY) {
            return None;
        }
        let over = self.since.map_or(0, |s| now.saturating_duration_since(s).as_secs());
        let line = format!(
            "drawing's pace over {over} s, {} frames showing new input: from the input to its frame shown {}; \
             frames apart while input came {}",
            self.frames,
            self.latency.said(),
            self.apart.said()
        );
        *self = Pace { told: Some(now), ..Pace::new() };
        Some(line)
    }
}

static PACE: std::sync::Mutex<Pace> = std::sync::Mutex::new(Pace::new());

/// When input for the canvas to show first came that no frame has shown yet: ns after [`epoch`],
/// 0 for none.
static INK_AT: AtomicU64 = AtomicU64::new(0);

fn epoch() -> Instant {
    static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
}

fn now_ns() -> u64 {
    u64::try_from(epoch().elapsed().as_nanos()).unwrap_or(u64::MAX).max(1)
}

/// Input came for the canvas to show (a stroke's, or kept for later while the canvas is held):
/// the first since the last frame counts.
pub(crate) fn ink_arrived() {
    // (the clock read only when no input is waiting yet: at most once a frame)
    if INK_AT.load(Ordering::Relaxed) == 0 {
        let _ = INK_AT.compare_exchange(0, now_ns(), Ordering::Relaxed, Ordering::Relaxed);
    }
}

/// The input a frame being drawn shows: when it came (ns after [`epoch`]), if any came.
pub(crate) fn ink_taken() -> Option<u64> {
    Some(INK_AT.swap(0, Ordering::Relaxed)).filter(|&t| t > 0)
}

/// A frame was shown now, showing the input taken for it (see [`ink_taken`]); a line, at most once
/// a while (see [`PACE_EVERY`]).
pub(crate) fn frame_shown(inked: Option<u64>) {
    let Some(at) = inked else { return };
    let ms = now_ns().saturating_sub(at) as f32 / 1e6;
    if let Ok(mut pace) = PACE.try_lock() {
        pace.shown(Instant::now(), ms);
    }
}

/// Logs the drawing's pace if it is due (`now_anyway`: whatever the time since the last line).
pub(crate) fn tell_pace(now_anyway: bool) {
    let line = match PACE.try_lock() {
        Ok(mut pace) => pace.told(Instant::now(), now_anyway),
        Err(_) => None,
    };
    if let Some(line) = line {
        log::info!(target: "pace", "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pencil() -> BrushNote {
        BrushNote {
            tool: ToolKind::Paint,
            name: Arc::from("6B Pencil"),
            size: 24.4,
            dual: true,
            wet: true,
            laid: "",
            smoothing: [0.0; 3],
        }
    }

    /// An artwork's canvas made says how big it is and its dots per inch, beside what it said
    /// before.
    #[test]
    fn a_canvas_made_says_its_size_and_dots_per_inch() {
        assert_eq!(
            made_line(812, (4096, 3072), 300.0, 14, 2, 1536),
            "canvas made in 812 ms: 4096×3072 px, 300 dpi, 14 layers, 2 kept compressed, 1536 KB of copies of the rest"
        );
        assert_eq!(
            made_line(5, (64, 64), 72.0001, 1, 0, 0),
            "canvas made in 5 ms: 64×64 px, 72 dpi, 1 layers, 0 kept compressed, 0 KB of copies of the rest"
        );
        assert!(made_line(5, (64, 64), 132.5, 1, 0, 0).contains(", 132.5 dpi,"));
    }

    /// A brush chosen says its name, its tool, its size on the canvas and whether it is dual or
    /// wet; a name with quotes or a line break in it stays on its line.
    #[test]
    fn a_brush_chosen_says_its_name_size_and_whether_it_is_dual_or_wet() {
        assert_eq!(chosen_line(&pencil()), r#"brush chosen: "6B Pencil" (paint) 24 px, dual, wet"#);
        let dry = BrushNote { tool: ToolKind::Erase, size: 2.34, dual: false, wet: false, ..pencil() };
        assert_eq!(chosen_line(&dry), r#"brush chosen: "6B Pencil" (erase) 2.3 px"#);
        let odd = BrushNote { tool: ToolKind::Smudge, name: Arc::from("say \"hi\"\nthere"), wet: false, ..pencil() };
        assert_eq!(chosen_line(&odd), r#"brush chosen: "say \"hi\"\nthere" (smudge) 24 px, dual"#);
    }

    /// A brush whose stamps go down a way of their own says so as it is chosen and beside a slow
    /// frame: dry paint in Uniform Blending is laid in place, a dry Glaze that caps or eases each
    /// pixel is built up by its rule; and a slow frame's line says what its render laid of a
    /// stroke's work, in how many submissions, and how fast the GPU was last seen to get through
    /// it (a tester's frames of 2 to 5 s with brushes brought in from elsewhere said none of it).
    #[test]
    fn a_slow_frame_says_how_its_brush_lays_and_what_its_render_laid() {
        let mut brush = procraft_engine::brush::Brush::round_pen();
        assert_eq!(laid_way(&brush), "");
        brush.set_setting("rendering_mode", 4.0);
        brush.set_setting("blend_mode", 0.0);
        assert_eq!(laid_way(&brush), "laid in place");
        brush.set_setting("rendering_mode", 3.0);
        assert_eq!(laid_way(&brush), "built up by its rule");
        brush.set_setting("rendering_mode", 1.0);
        assert_eq!(laid_way(&brush), "built up by its rule");
        let chisel = BrushNote {
            name: Arc::from("72 Chisel"),
            size: 17.0,
            dual: false,
            wet: false,
            laid: "laid in place",
            ..pencil()
        };
        assert_eq!(chosen_line(&chisel), r#"brush chosen: "72 Chisel" (paint) 17 px, laid in place"#);
        let laid = RenderNote {
            in_place: 53_500_000,
            dry: 1_200,
            sent: 3,
            in_place_rate: Some(10_000.0),
            dry_rate: None,
            left: true,
            tips: 0,
        };
        assert_eq!(
            slow_note("brush x", 197, true, Some(&laid), Some(812)),
            "; brush and canvas as before; 197 new stamps; laid 53.5M work in place and 1k in the stroke's \
             textures in 3 submissions, more left; the GPU seen at 10k a ms in place, unseen; 812 MB resident"
        );
        // the tips' work, where the canvas gave it: tips given more than the GPU can take show
        let tips = RenderNote { tips: 3 << 30, ..laid };
        assert_eq!(
            slow_note("brush x", 197, true, Some(&tips), None),
            "; brush and canvas as before; 197 new stamps; laid 53.5M work in place and 1k in the stroke's \
             textures in 3 submissions, more left; the tips given up to 3.2G; the GPU seen at 10k a ms in place, \
             unseen"
        );
        // a render that laid none of a stroke's work and left none says nothing of it
        assert_eq!(
            slow_note("brush x", 0, true, Some(&RenderNote::default()), None),
            "; brush and canvas as before; 0 new stamps"
        );
    }

    /// A slow frame's line says the brush, the canvas, the zoom, the layers visible and the stamps
    /// new to it; within a while of saying them, an unchanged brush and canvas are as before, and
    /// said again once they change or the while is out.
    #[test]
    fn a_slow_frame_says_the_brush_canvas_zoom_layers_and_stamps_once_a_while() {
        let painting = Painting { brush: pencil(), canvas: (4096, 4096), zoom: 0.372, layers: (12, 14) };
        assert_eq!(
            painting.to_string(),
            r#"brush "6B Pencil" (paint) 24 px, dual, wet; canvas 4096×4096, zoom 37%, 12 of 14 layers visible"#
        );
        let far = Painting { zoom: 0.045, ..painting.clone() };
        assert!(far.to_string().contains(", zoom 4.5%, "), "{far}");
        let notes = FrameNotes::default();
        assert_eq!(notes.said(Instant::now()), "", "no frame noted");
        notes.0.lock().last = Some((painting.clone(), 380));
        let t = Instant::now();
        let full = r#"; brush "6B Pencil" (paint) 24 px, dual, wet; canvas 4096×4096, zoom 37%, 12 of 14 layers visible; 380 new stamps"#;
        assert_eq!(notes.said(t), full);
        notes.0.lock().last = Some((painting.clone(), 7));
        assert_eq!(notes.said(t + Duration::from_secs(3)), "; brush and canvas as before; 7 new stamps");
        // changed: said again
        let zoomed = Painting { zoom: 1.0, ..painting.clone() };
        notes.0.lock().last = Some((zoomed, 0));
        assert_eq!(
            notes.said(t + Duration::from_secs(4)),
            r#"; brush "6B Pencil" (paint) 24 px, dual, wet; canvas 4096×4096, zoom 100%, 12 of 14 layers visible; 0 new stamps"#
        );
        // (a zoom that rounds to the same isn't a change)
        notes.0.lock().last = Some((Painting { zoom: 1.0004, ..painting.clone() }, 1));
        assert_eq!(notes.said(t + Duration::from_secs(5)), "; brush and canvas as before; 1 new stamps");
        // the while out: said again, unchanged
        notes.0.lock().last = Some((Painting { zoom: 1.0, ..painting }, 2));
        assert!(notes.said(t + Duration::from_secs(5) + TOLD_AGAIN_AFTER).starts_with("; brush \"6B Pencil\""));
    }

    /// The memory the app holds is read from the system's status file; a slow frame's line says it
    /// where it is known, and a line tells it grown with what the canvas holds of it.
    #[test]
    fn the_memory_the_app_holds_is_read_and_told_with_the_canvas_s_share() {
        let status = "Name:\tprocraft\nVmPeak:\t 9999999 kB\nVmRSS:\t 10114872 kB\nRssAnon:\t 812 kB\n";
        assert_eq!(resident_in(status), Some(9877));
        assert_eq!(resident_in("Name:\tprocraft\n"), None);
        assert_eq!(resident_in("VmRSS:\t lots kB\n"), None);
        assert_eq!(
            slow_note("brush x", 345, true, None, Some(2048)),
            "; brush and canvas as before; 345 new stamps; 2048 MB resident"
        );
        assert_eq!(slow_note("brush x", 345, false, None, None), "; brush x; 345 new stamps");
        assert_eq!(
            memory_line(3072, 274, 14, "brush x"),
            "the app holds 3072 MB resident: the canvas 274 MB in its textures and work buffers, 14 MB in its undo \
             history; brush x"
        );
    }

    /// The layers counted visible are those holding pixels with their own eye on, in no hidden
    /// group (however deep); groups and masks aren't counted.
    #[test]
    fn the_layers_visible_leave_out_those_hidden_and_those_in_a_hidden_group() {
        // `ids` put in a group of their own
        let grouped = |doc: &mut Document, ids: &[LayerId]| {
            let (first, rest) = ids.split_first().expect("a layer");
            doc.set_current(*first);
            doc.clear_picks();
            for id in rest {
                doc.toggle_pick(*id);
            }
            doc.group_chosen().expect("a group")
        };
        let mut doc = Document::new(16, 16);
        let first = doc.current();
        let hidden = doc.add_layer();
        doc.set_visible(hidden, false);
        let inner = doc.add_layer();
        let deep = doc.add_layer();
        assert_eq!(layers_shown(&doc), (3, 4));
        let group = grouped(&mut doc, &[inner, deep]);
        assert_eq!(layers_shown(&doc), (3, 4), "a group shown");
        doc.set_visible(group, false);
        assert_eq!(layers_shown(&doc), (1, 4), "{:?}", doc.layers());
        let outer = grouped(&mut doc, &[group]);
        doc.set_visible(group, true);
        doc.set_visible(outer, false);
        assert_eq!(layers_shown(&doc), (1, 4), "the group round it hidden");
        doc.set_visible(outer, true);
        assert_eq!(layers_shown(&doc), (3, 4));
        assert!(doc.add_mask(first).is_some());
        assert_eq!(doc.layers().iter().filter(|l| l.kind == LayerKind::Mask).count(), 1);
        assert_eq!(layers_shown(&doc), (3, 4), "a mask not counted");
    }

    /// A session's frame notes what it draws with: the current tool's brush at its size, the
    /// canvas, the zoom and its layers, as the session itself says them.
    #[test]
    fn a_frame_notes_the_brush_and_canvas_the_session_has() {
        let s = CanvasSession::new(300, 200);
        s.set_tool(ToolKind::Erase);
        s.set_brush_size(0.5);
        let _ = s.add_layer();
        s.shared.frame_notes.note(&s.shared.lock());
        let info = s.info();
        let brush = s.current_brush();
        let dual = s.shared.lock().brush(ToolKind::Erase).secondary.is_some();
        let wet = s.shared.lock().brush(ToolKind::Erase).mixes_wet();
        let mut want = format!("; brush {:?} (erase) {} px", brush.name, short(info.brush_diameter));
        if dual {
            want += ", dual";
        }
        if wet {
            want += ", wet";
        }
        let laid = laid_way(s.shared.lock().brush(ToolKind::Erase));
        if !laid.is_empty() {
            want += &format!(", {laid}");
        }
        let brush = s.shared.lock().brush(ToolKind::Erase).clone();
        let smoothing = [
            (brush.streamline, "streamline"),
            (brush.setting("stabilization"), "stabilisation"),
            (brush.setting("motion_filtering"), "motion filtering"),
        ];
        for (amount, what) in smoothing {
            let amount = (amount.clamp(0.0, 1.0) * 100.0).round();
            if amount >= 5.0 {
                want += &format!(", {what} {amount}%");
            }
        }
        want += &format!("; canvas 300×200, zoom {}%, 2 of 2 layers visible; 0 new stamps", short(info.zoom * 100.0));
        assert_eq!(without_resident(&s.slow_frame_note()), want);
        // the brush chosen line says the same of the brush
        let chosen = chosen_line(&BrushNote::of(&s.shared.lock(), None));
        let said = chosen.strip_prefix("brush chosen: ").expect("the line's start");
        assert!(want.starts_with(&format!("; brush {said}; canvas ")), "{chosen} {want}");
    }

    /// A slow frame's line is told while another thread holds the canvas (a stroke laid, a frame
    /// drawn), at once: its note takes no lock of the canvas's.
    #[test]
    fn a_slow_frames_note_is_read_while_another_thread_holds_the_canvas() {
        let s = CanvasSession::new(64, 64);
        s.shared.frame_notes.note(&s.shared.lock());
        let free = s.slow_frame_note();
        assert!(free.starts_with("; brush "), "{free}");
        let (held, go) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let holder = {
            let (s, held) = (Arc::clone(&s), held.0);
            std::thread::spawn(move || {
                let _st = s.shared.lock();
                let _ = held.send(());
                let _ = go.1.recv_timeout(Duration::from_secs(5));
            })
        };
        held.1.recv_timeout(Duration::from_secs(5)).expect("the other thread holds the canvas");
        assert!(s.shared.try_lock().is_none(), "the canvas is held");
        let t = Instant::now();
        let busy = s.slow_frame_note();
        let quick = t.elapsed();
        let _ = go.0.send(());
        holder.join().expect("the holder ends");
        assert_eq!(without_resident(&busy), "; brush and canvas as before; 0 new stamps");
        assert!(quick < Duration::from_millis(20), "{quick:?}");
    }

    /// A slow frame's note without the memory the app holds at its end, which only systems that
    /// tell it (Android, Linux) add: what the two tests above compare.
    fn without_resident(note: &str) -> &str {
        match note.rsplit_once("; ") {
            Some((rest, last)) if last.ends_with(" MB resident") => rest,
            _ => note,
        }
    }

    /// The tests above hold on every system: the memory part (Android's and Linux's) is what is
    /// left out, and a note without it is compared whole.
    #[test]
    fn a_slow_frames_note_is_compared_without_the_memory_some_systems_add() {
        let told = slow_note("brush \"Pen\" (paint) 4 px", 3, false, None, Some(526));
        assert_eq!(told, "; brush \"Pen\" (paint) 4 px; 3 new stamps; 526 MB resident");
        assert_eq!(without_resident(&told), "; brush \"Pen\" (paint) 4 px; 3 new stamps");
        let plain = slow_note("brush \"Pen\" (paint) 4 px", 3, true, None, None);
        assert_eq!(without_resident(&plain), plain);
    }

    /// Noting a frame costs next to nothing beside the frame, with many layers in groups too: a
    /// few microseconds (in a debug build, where it is slowest), each frame.
    #[test]
    fn noting_a_frame_with_many_layers_in_groups_is_quick() {
        let s = CanvasSession::new(64, 64);
        {
            let mut st = s.shared.lock();
            let doc = &mut st.doc;
            // 40 groups of 6 layers, every other one hidden
            for i in 0..40 {
                let ids: Vec<LayerId> = (0..6).map(|_| doc.add_layer()).collect();
                let (first, rest) = ids.split_first().expect("layers");
                doc.set_current(*first);
                doc.clear_picks();
                for id in rest {
                    doc.toggle_pick(*id);
                }
                let group = doc.group_chosen().expect("a group");
                doc.set_visible(group, i % 2 == 0);
                doc.set_current(group);
            }
            assert_eq!(layers_shown(doc), (1 + 20 * 6, 241), "the layers made");
        }
        let st = s.shared.lock();
        let notes = FrameNotes::default();
        notes.note(&st);
        const FRAMES: u32 = 2000;
        let t = Instant::now();
        for _ in 0..FRAMES {
            notes.note(&st);
        }
        let each = t.elapsed() / FRAMES;
        eprintln!("a frame noted in {each:?} with {} layers in 40 groups", st.doc.layers().len());
        assert!(each < Duration::from_micros(200), "{each:?} a frame");
    }
}

#[cfg(test)]
mod warning_and_pace_tests {
    use super::*;

    /// A warning of memory says what the system said, what is there for the app and what the app
    /// and its canvas hold; the same warning again within a while is held back and counted into
    /// the next line, another kind is told at once.
    #[test]
    fn a_warning_of_memory_says_what_the_app_holds_at_most_once_a_while() {
        let app = Held {
            available: Some(412),
            resident: Some(1830),
            sessions: 2,
            canvas: Some((3000, 2000, 14)),
            canvas_mb: 274,
            history_mb: 96,
        };
        assert_eq!(
            memory_warning_line("trim level 15 (running critical)", &app, 3),
            "the system warns of memory: trim level 15 (running critical); 412 MB available; the app holds 1830 MB \
             resident; 2 canvas sessions alive, the last canvas made 3000×2000 px with 14 layers, holding 274 MB in \
             its textures and work buffers and 96 MB in its undo history (3 more warnings since the last line)"
        );
        let none = Held { sessions: 0, ..Held::default() };
        assert_eq!(
            memory_warning_line("the system's memory warning", &none, 0),
            "the system warns of memory: the system's memory warning; 0 canvas sessions alive, no artwork open"
        );
        let mut warnings = MemoryWarnings::default();
        let t0 = Instant::now();
        assert_eq!(warnings.tell("level 10", t0), Some(0));
        for i in 1..=50 {
            assert_eq!(warnings.tell("level 10", t0 + Duration::from_millis(i * 500)), None);
        }
        assert_eq!(warnings.tell("level 15", t0 + Duration::from_secs(26)), Some(50), "another kind: at once");
        assert_eq!(warnings.tell("level 15", t0 + Duration::from_secs(27)), None);
        assert_eq!(warnings.tell("level 15", t0 + Duration::from_secs(26) + MEMORY_WARNING_EVERY), Some(1));
    }

    /// What a canvas holds on the GPU is told as it is made, against its budget, and as it passes
    /// a new peak.
    #[test]
    fn the_gpu_s_memory_is_told_against_its_budget() {
        assert_eq!(
            gpu_budget_line(96, 1536, 768),
            "the canvas holds 96 MB on the GPU, of a budget of 1536 MB; its undo history may take 768 MB"
        );
        assert_eq!(
            gpu_budget_line(96, 0, 768),
            "the canvas holds 96 MB on the GPU, of no budget: every layer kept on the GPU; its undo history may take 768 MB"
        );
        assert_eq!(
            gpu_peak_line(1300, 1536),
            "the canvas holds 1300 MB on the GPU in its textures and work buffers, its most so far (the layers' budget 1536 MB)"
        );
    }

    /// The spread of times tells its median, the time 95% are within and the longest, to the
    /// millisecond, past its widest count too.
    #[test]
    fn a_spread_of_times_tells_its_median_and_95_percent() {
        let mut spread = Spread::new();
        assert_eq!(spread.within(0.5), None);
        for i in 0..100 {
            spread.add(i as f32 + 0.5);
        }
        assert_eq!((spread.within(0.5), spread.within(0.95)), (Some(50), Some(95)));
        spread.add(f32::NAN);
        spread.add(-3.0);
        assert_eq!(spread.all, 100, "nothing that isn't a time counts");
        for _ in 0..100 {
            spread.add(900.4);
        }
        assert_eq!(spread.within(0.95), Some(901), "past the widest: the longest seen");
        assert_eq!(spread.said(), "median 100 ms, 95% within 901 ms, at worst 901 ms");
    }

    /// The drawing's pace is told once enough frames are counted, at most once a minute, from the
    /// input to the frame shown and how far apart the frames came; a pause in the input isn't
    /// counted as a frame late.
    #[test]
    fn the_drawing_s_pace_is_told_at_most_once_a_minute() {
        let mut pace = Pace::new();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        // 20 ms from input to frame, frames 16 ms apart, a pause of two seconds in the middle
        for i in 0..20 {
            pace.shown(at(i * 16), 20.0);
        }
        assert!(pace.told(at(400), false).is_none(), "too few frames");
        for i in 0..20 {
            pace.shown(at(2400 + i * 16), 20.0);
        }
        let line = pace.told(at(3000), false).unwrap();
        assert_eq!(
            line,
            "drawing's pace over 3 s, 40 frames showing new input: from the input to its frame shown median 21 ms, \
             95% within 21 ms, at worst 20 ms; frames apart while input came median 17 ms, 95% within 17 ms, at \
             worst 16 ms"
        );
        for i in 0..100 {
            pace.shown(at(3100 + i * 33), 80.0);
        }
        assert!(pace.told(at(30_000), false).is_none(), "within the minute");
        assert!(pace.told(at(30_000), true).is_some(), "the log shared: now");
        for i in 0..40 {
            pace.shown(at(31_000 + i * 16), 30.0);
        }
        assert!(pace.told(at(62_000), false).is_none(), "a minute from the last told");
        assert!(pace.told(at(91_000), false).is_some());
    }

    /// Timing the input costs next to nothing on the pen's path: an atomic look per input event,
    /// the clock read once a frame; measured, with the times printed.
    #[test]
    fn timing_the_input_costs_next_to_nothing() {
        const N: u32 = 200_000;
        let t = Instant::now();
        for _ in 0..N {
            ink_arrived();
        }
        let waiting = t.elapsed() / N;
        let t = Instant::now();
        for _ in 0..N / 100 {
            let _ = ink_taken();
            ink_arrived();
        }
        let first = t.elapsed() / (N / 100);
        eprintln!("input timed in {waiting:?} an event, {first:?} the first of a frame");
        assert!(waiting < Duration::from_nanos(200), "{waiting:?}");
        assert!(first < Duration::from_micros(2), "{first:?}");
    }

    /// A brush that smooths the pen's path noticeably says by how much, as it is chosen and beside a
    /// slow frame (a stroke that feels stiff or late is often this).
    #[test]
    fn a_brush_chosen_says_how_much_it_smooths() {
        let note = BrushNote {
            tool: ToolKind::Paint,
            name: Arc::from("Ink"),
            size: 12.0,
            dual: false,
            wet: false,
            laid: "",
            smoothing: [0.3, 0.02, 0.551],
        };
        assert_eq!(chosen_line(&note), r#"brush chosen: "Ink" (paint) 12 px, streamline 30%, motion filtering 55%"#);
        let mut brush = procraft_engine::brush::Brush::round_pen();
        brush.streamline = 0.42;
        brush.set_setting("stabilization", 0.25);
        let s = crate::CanvasSession::new(32, 32);
        s.set_tool(ToolKind::Paint);
        {
            let mut st = s.shared.lock();
            if let Some(b) = st.brush_mut(ToolKind::Paint) {
                *b = brush;
            }
        }
        let line = chosen_line(&BrushNote::of(&s.shared.lock(), None));
        assert!(line.contains(", streamline 42%, stabilisation 25%"), "{line}");
    }
}
