//! What a plugin can do to the app (interface 2): app functions it imports from `procraft`, each
//! under a permission its manifest asks for and the import screen shows. A module may import only
//! what its permissions give, with the types written here, or the file is refused. The functions
//! work only while the plugin runs one of its actions (a tap on its card), never inside a hook,
//! which only answers; what an action changes is one step undo takes back.
//!
//! Besides them, any plugin may import the utilities (interface 4): work on bytes it hands over,
//! done by the app faster than its own code would, at a hook as in an action.

use std::sync::Arc;

use craft_plugin_host::runtime::{self, Caller, Extern, Linker, Memory, Module, ValType};
use procraft_engine::document::{LayerId, LayerKind};
use procraft_engine::geom::IRect;

use crate::CanvasSession;
use crate::plugin_panel::{PluginPanel, read_panel_with};

/// What a plugin may ask to do besides answering hooks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum PluginPermission {
    /// The artwork's size, its layers and their pixels.
    ArtworkRead,
    /// Adding layers, naming them, how they show, and painting on them.
    ArtworkWrite,
    /// The brush's colour, size and opacity.
    Brush,
    /// A short message.
    Notice,
    /// A panel of its own.
    Panel,
    /// The data of a brush its own brush engine made, to read and change: its brush studio's.
    BrushData,
    /// How the canvas is turned on the screen, to read and set (interface 8).
    View,
}

impl PluginPermission {
    /// The permission by its name in a manifest.
    pub(crate) fn named(name: &str) -> Option<PluginPermission> {
        match name {
            "artwork.read" => Some(PluginPermission::ArtworkRead),
            "artwork.write" => Some(PluginPermission::ArtworkWrite),
            "brush" => Some(PluginPermission::Brush),
            "notice" => Some(PluginPermission::Notice),
            "panel" => Some(PluginPermission::Panel),
            "brush.data" => Some(PluginPermission::BrushData),
            "view" => Some(PluginPermission::View),
            _ => None,
        }
    }

    /// What it lets a plugin do, for the screen that asks whether to import one.
    pub(crate) fn sentence(self) -> &'static str {
        match self {
            PluginPermission::ArtworkRead => "It can read your artwork: its size, its layers and their pixels.",
            PluginPermission::ArtworkWrite => {
                "It can change your artwork when you tap one of its actions: add layers, name and mark them, set how they show and paint on them, one step undo takes back."
            }
            PluginPermission::Brush => {
                "It can read and set the brush's colour, size and opacity, read your recent colours and brushes, and choose a brush."
            }
            PluginPermission::Notice => "It can show a short message.",
            PluginPermission::Panel => "It can show a panel of its own when you tap one of its actions.",
            PluginPermission::BrushData => {
                "It can read and change the settings of brushes it draws, in a studio of its own."
            }
            PluginPermission::View => "It can turn the canvas on the screen when you tap one of its actions.",
        }
    }
}

/// What a running plugin has to hand: the caps on its memory, the artwork while it runs an action
/// (a [`CanvasSession`], held unnamed so the plugin list needn't take on all it holds), and the panel
/// it asked to show or to close meanwhile.
pub(crate) struct Host {
    pub(crate) session: Option<Arc<dyn std::any::Any + Send + Sync>>,
    pub(crate) panel: Option<PluginPanel>,
    pub(crate) close_panel: bool,
    /// Its own controls it set while its action ran or its panel was touched, by their place: set
    /// as on its card once that ends.
    pub(crate) set_controls: Vec<(usize, f32)>,
    /// The plugin's id, for what only its own may reach (its brushes' data).
    pub(crate) owner: String,
    /// The id the marks it keeps with layers go by: its own, or that of a plugin it took the place
    /// of whose marks it keeps (interface 16).
    pub(crate) marks: String,
    /// What the last utility made, until the plugin reads it.
    pub(crate) answer: Vec<u8>,
    /// While it makes brushes of a file: set when that is no longer wanted (a long call stops at
    /// its next slice of steps); where the file is in its memory (start, length), and how far into
    /// it the bytes it has handed the utilities reach.
    pub(crate) cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub(crate) file_span: Option<(usize, usize)>,
    pub(crate) read: Option<Arc<std::sync::atomic::AtomicU64>>,
}

impl Host {
    pub(crate) fn new() -> Host {
        Host {
            session: None,
            panel: None,
            close_panel: false,
            set_controls: Vec::new(),
            owner: String::new(),
            marks: String::new(),
            answer: Vec::new(),
            cancel: None,
            file_span: None,
            read: None,
        }
    }

    /// Whether what it is doing is no longer wanted.
    pub(crate) fn cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// The `len` bytes at `from` were handed a utility: how far into the file it makes brushes of
    /// they reach, if they are of it.
    pub(crate) fn reads(&self, from: i32, len: i32) {
        let (Some((start, size)), Some(read)) = (self.file_span, self.read.as_ref()) else { return };
        let (Ok(from), Ok(len)) = (usize::try_from(from), usize::try_from(len)) else { return };
        let end = from.saturating_add(len);
        if from >= start && end <= start.saturating_add(size) {
            read.fetch_max((end - start) as u64, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// The module plugins import the app's functions from.
const FROM: &str = "procraft";
/// The most pixels one read or write moves, and the most bytes of text.
const MOST_PIXELS: u64 = 4096 * 4096;
const MOST_TEXT: usize = 200;
/// The most bytes of a panel's description.
const MOST_PANEL: usize = 16 * 1024;
/// Past the most controls a plugin may have, of every kind.
const MOST_CONTROL: usize = 64;

use ValType::{F32, I32, I64};

/// Each function a plugin may import: its name, the permission it needs, its parameters and results.
const COMMANDS: &[(&str, PluginPermission, &[ValType], &[ValType])] = &[
    ("canvas_size", PluginPermission::ArtworkRead, &[], &[I64]),
    ("layer_count", PluginPermission::ArtworkRead, &[], &[I32]),
    ("layer_at", PluginPermission::ArtworkRead, &[I32], &[I64]),
    ("current_layer", PluginPermission::ArtworkRead, &[], &[I64]),
    ("read_pixels", PluginPermission::ArtworkRead, &[I64, I32, I32, I32, I32, I32], &[I32]),
    ("add_layer", PluginPermission::ArtworkWrite, &[], &[I64]),
    ("write_pixels", PluginPermission::ArtworkWrite, &[I64, I32, I32, I32, I32, I32], &[I32]),
    ("set_layer_name", PluginPermission::ArtworkWrite, &[I64, I32, I32], &[I32]),
    ("set_layer_opacity", PluginPermission::ArtworkWrite, &[I64, F32], &[I32]),
    ("set_layer_visible", PluginPermission::ArtworkWrite, &[I64, I32], &[I32]),
    ("layer_mark", PluginPermission::ArtworkRead, &[I64], &[I64]),
    ("set_layer_mark", PluginPermission::ArtworkWrite, &[I64, I64], &[I32]),
    ("brush_colour", PluginPermission::Brush, &[], &[I32]),
    ("set_brush_colour", PluginPermission::Brush, &[I32], &[]),
    ("brush_size", PluginPermission::Brush, &[], &[F32]),
    ("set_brush_size", PluginPermission::Brush, &[F32], &[]),
    ("brush_opacity", PluginPermission::Brush, &[], &[F32]),
    ("set_brush_opacity", PluginPermission::Brush, &[F32], &[]),
    ("recent_colour", PluginPermission::Brush, &[I32], &[I32]),
    ("recent_brush", PluginPermission::Brush, &[I32], &[I64]),
    ("current_brush", PluginPermission::Brush, &[], &[I64]),
    ("choose_brush", PluginPermission::Brush, &[I64], &[I32]),
    ("notice", PluginPermission::Notice, &[I32, I32], &[]),
    ("show_panel", PluginPermission::Panel, &[I32, I32], &[I32]),
    ("close_panel", PluginPermission::Panel, &[], &[]),
    ("set_control", PluginPermission::Panel, &[I32, F32], &[I32]),
    ("brush_data_len", PluginPermission::BrushData, &[], &[I32]),
    ("read_brush_data", PluginPermission::BrushData, &[I32], &[I32]),
    ("write_brush_data", PluginPermission::BrushData, &[I32, I32], &[I32]),
    ("view_turn", PluginPermission::View, &[], &[F32]),
    ("turn_view", PluginPermission::View, &[F32], &[]),
];

/// The most bytes of a brush's data a plugin may hand back.
const MOST_BRUSH_DATA: usize = 64 << 20;

/// The utilities, which need no permission: their names, parameters and results.
const UTILITIES: &[(&str, &[ValType], &[ValType])] =
    &[("inflate", &[I32, I32, I32], &[I32]), ("decode_image", &[I32, I32], &[I64]), ("read_answer", &[I32], &[I32])];

/// The most bytes a utility makes (what unpacks to more, or a larger picture, is refused), and
/// the most a plugin may hand one.
const MOST_ANSWER: usize = 256 << 20;
const MOST_HANDED: usize = 256 << 20;

/// Whether everything `module` imports is a utility or one of the app's functions `granted` gives,
/// with its types.
pub(crate) fn imports_fit(module: &Module, granted: &[PluginPermission]) -> bool {
    module.imports().all(|import| {
        let typed = |params: &[ValType], results: &[ValType]| {
            import.ty().func().is_some_and(|func| func.params() == params && func.results() == results)
        };
        if import.module() != FROM {
            return false;
        }
        if let Some((_, params, results)) = UTILITIES.iter().find(|(name, ..)| import.name() == *name) {
            return typed(params, results);
        }
        let found = COMMANDS.iter().find(|(name, ..)| import.name() == *name);
        found.is_some_and(|(_, needs, params, results)| granted.contains(needs) && typed(params, results))
    })
}

/// `bytes` unpacked: raw deflate (`kind` 0) or zlib (1); none if they don't unpack, or unpack to
/// more than a utility makes.
pub(crate) fn inflated(bytes: &[u8], kind: i32) -> Option<Vec<u8>> {
    use miniz_oxide::inflate::{decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};
    match kind {
        0 => decompress_to_vec_with_limit(bytes, MOST_ANSWER).ok(),
        1 => decompress_to_vec_zlib_with_limit(bytes, MOST_ANSWER).ok(),
        _ => None,
    }
}

/// A PNG or JPEG decoded: its width, height and pixels, straight RGBA8, rows from the top.
pub(crate) fn decoded_image(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h, channels, picture) = crate::brush_files::decode_picture(bytes)?;
    if w.checked_mul(h)?.checked_mul(4)? > MOST_ANSWER {
        return None;
    }
    let rgba = match channels {
        1 => picture.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        2 => picture.as_chunks::<2>().0.iter().flat_map(|&[g, a]| [g, g, g, a]).collect(),
        3 => picture.as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [r, g, b, 255]).collect(),
        4 => picture,
        _ => return None,
    };
    let (width, height) = (u32::try_from(w).ok()?, u32::try_from(h).ok()?);
    (rgba.len() == w * h * 4).then_some((width, height, rgba))
}

/// The app's picture decoder given to the shared host's utilities (version 2's `decode_image`),
/// once.
pub(crate) fn give_decoder() {
    craft_plugin_host::utilities::set_decoder(decoded_image);
}

/// The utilities, put in `linker` for any plugin's module to import.
fn link_utilities(linker: &mut Linker<Host>) -> Result<(), runtime::Error> {
    fn handed(caller: &Caller<'_, Host>, from: i32, len: i32) -> Option<Vec<u8>> {
        let len = usize::try_from(len).ok().filter(|&n| n <= MOST_HANDED)?;
        read_bytes(caller, from, len)
    }
    linker.func_wrap(FROM, "inflate", |mut caller: Caller<'_, Host>, from: i32, len: i32, kind: i32| -> i32 {
        caller.data().reads(from, len);
        let made = handed(&caller, from, len).and_then(|bytes| inflated(&bytes, kind));
        let length = made.as_ref().map_or(-1, |m| i32::try_from(m.len()).unwrap_or(-1));
        caller.data_mut().answer = made.unwrap_or_default();
        length
    })?;
    linker.func_wrap(FROM, "decode_image", |mut caller: Caller<'_, Host>, from: i32, len: i32| -> i64 {
        caller.data().reads(from, len);
        let made = handed(&caller, from, len).and_then(|bytes| decoded_image(&bytes));
        let size = made.as_ref().map_or(0, |(w, h, _)| (u64::from(*w) | (u64::from(*h) << 32)) as i64);
        caller.data_mut().answer = made.map(|(_, _, pixels)| pixels).unwrap_or_default();
        size
    })?;
    linker.func_wrap(FROM, "read_answer", |mut caller: Caller<'_, Host>, to: i32| -> i32 {
        let answer = std::mem::take(&mut caller.data_mut().answer);
        let (Some(memory), Ok(at)) = (memory(&caller), usize::try_from(to)) else { return 0 };
        i32::from(memory.write(&mut caller, at, &answer).is_ok())
    })?;
    Ok(())
}

/// The artwork the running action works on, if one is running.
fn session(caller: &Caller<'_, Host>) -> Option<Arc<CanvasSession>> {
    caller.data().session.clone()?.downcast::<CanvasSession>().ok()
}

fn memory(caller: &Caller<'_, Host>) -> Option<Memory> {
    caller.get_export("memory").and_then(Extern::into_memory)
}

/// `len` bytes of the module's memory from `at`.
fn read_bytes(caller: &Caller<'_, Host>, at: i32, len: usize) -> Option<Vec<u8>> {
    let memory = memory(caller)?;
    let mut bytes = vec![0_u8; len];
    memory.read(caller, usize::try_from(at).ok()?, &mut bytes).ok()?;
    Some(bytes)
}

/// `len` bytes of text from `at`, if they are some (and not too many).
fn read_text(caller: &Caller<'_, Host>, at: i32, len: i32) -> Option<String> {
    let len = usize::try_from(len).ok().filter(|&n| n <= MOST_TEXT * 4)?;
    let text = String::from_utf8(read_bytes(caller, at, len)?).ok()?;
    let text: String = text.chars().filter(|c| !c.is_control()).take(MOST_TEXT).collect();
    (!text.trim().is_empty()).then_some(text)
}

/// The rectangle (`x`, `y`, `w` × `h`) if it is wholly on a canvas `size` big and not too many
/// pixels; with its size in bytes.
pub(crate) fn rect_on(size: (u32, u32), x: i32, y: i32, w: i32, h: i32) -> Option<(IRect, usize)> {
    let (w, h) = (u32::try_from(w).ok().filter(|&w| w > 0)?, u32::try_from(h).ok().filter(|&h| h > 0)?);
    if u64::from(w) * u64::from(h) > MOST_PIXELS {
        return None;
    }
    let (x1, y1) = (x.checked_add(i32::try_from(w).ok()?)?, y.checked_add(i32::try_from(h).ok()?)?);
    let rect = IRect::new(x, y, x1, y1);
    let whole = IRect::from_size(size.0, size.1);
    (rect.intersect(whole) == rect).then_some((rect, w as usize * h as usize * 4))
}

/// A layer that can be painted on: a pixel layer, not locked.
fn paintable(session: &CanvasSession, id: u64) -> bool {
    // (a plugin's layer is its own plugin's: its pixels are drawn from its items)
    session
        .layers()
        .iter()
        .any(|l| l.id == id && !l.locked && l.kind == crate::layers::LayerType::Paint && l.plugin_kind.is_none())
}

/// A plugin's change of the artwork in progress (see [`CanvasSession::plugin_step`]): what it
/// changed becomes one step when this goes, however the plugin finished.
pub(crate) struct PluginStep<'a>(&'a CanvasSession);

impl Drop for PluginStep<'_> {
    fn drop(&mut self) {
        self.0.end_plugin_step();
    }
}

/// [`PluginStep`] holding its artwork, for a version 2 plugin's message (see `plugin_host.rs`): begun
/// as the message first changes the artwork, and one step once the message is done.
pub(crate) struct OwnedPluginStep(Arc<CanvasSession>);

impl OwnedPluginStep {
    /// Begun once no stroke is being drawn (waiting at most `most`, or until `stop` says to stop
    /// waiting), so it never ends a stroke before the pen lifts; and how long it waited. From the
    /// plugin's own thread, never the interface's.
    pub(crate) fn begin_after_pen(
        session: Arc<CanvasSession>,
        most: std::time::Duration,
        stop: impl Fn() -> bool,
    ) -> (OwnedPluginStep, std::time::Duration) {
        let started = std::time::Instant::now();
        loop {
            let mut st = session.shared.lock();
            // (looked at and marked under one hold of the canvas: no stroke begins in between)
            if st.stroke.is_none() || stop() || started.elapsed() >= most {
                session.mark_plugin_step(&mut st);
                drop(st);
                return (OwnedPluginStep(session), started.elapsed());
            }
            drop(st);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    pub(crate) fn session(&self) -> &Arc<CanvasSession> {
        &self.0
    }
}

impl Drop for OwnedPluginStep {
    fn drop(&mut self) {
        self.0.end_plugin_step();
    }
}

impl CanvasSession {
    /// Marks the history before a plugin's action or panel touch: until what this gives goes, no
    /// stroke begins and undo and redo wait (they would join the plugin's step).
    pub(crate) fn plugin_step(&self) -> PluginStep<'_> {
        let mut st = self.shared.lock();
        self.mark_plugin_step(&mut st);
        drop(st);
        PluginStep(self)
    }

    /// [`CanvasSession::plugin_step`]'s mark, the canvas held.
    fn mark_plugin_step(&self, st: &mut crate::State) {
        st.finish_stroke();
        // (one inside another, an event told during an action, joins its step)
        if st.plugin_stepping == 0
            && let Some(canvas) = st.canvas.as_mut()
        {
            canvas.mark_steps();
        }
        st.plugin_stepping += 1;
    }

    /// What a plugin's action changed becomes one step undo takes back.
    fn end_plugin_step(&self) {
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        st.plugin_stepping = st.plugin_stepping.saturating_sub(1);
        if st.plugin_stepping == 0
            && let Some(canvas) = st.canvas.as_mut()
        {
            canvas.collapse_steps();
        }
        // what a plugin changed tells no plugin (version 2's `layer.change`), so none sets another off
        if st.plugin_stepping == 0 {
            st.v2_told_revision = st.revision;
        }
        self.shared.frame(st);
    }

    /// `part` (premultiplied RGBA8, its rows) written over layer `id` inside `rect`.
    pub(crate) fn plugin_write(&self, id: u64, rect: IRect, part: Vec<u8>) -> bool {
        if !paintable(self, id) {
            return false;
        }
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        if st.doc.layer(LayerId(id)).is_none_or(|l| l.kind != LayerKind::Paint) {
            return false;
        }
        st.rewrite_layer(LayerId(id), rect, part);
        self.shared.frame(st);
        true
    }
}

/// The utilities and the app's functions `granted` gives, put in `linker` for a plugin's module
/// to import.
pub(crate) fn link(linker: &mut Linker<Host>, granted: &[PluginPermission]) -> Result<(), runtime::Error> {
    link_utilities(linker)?;
    if granted.contains(&PluginPermission::View) {
        // how far the canvas is turned on the screen, clockwise, in radians (-pi to pi)
        linker.func_wrap(FROM, "view_turn", |caller: Caller<'_, Host>| -> f32 {
            session(&caller).map_or(0.0, |s| s.view_turn())
        })?;
        // turned to `radians` about the window's middle, its zoom and the canvas there kept
        linker.func_wrap(FROM, "turn_view", |caller: Caller<'_, Host>, radians: f32| {
            if let Some(s) = session(&caller)
                && radians.is_finite()
            {
                s.turn_view_to(radians);
            }
        })?;
    }
    let read = granted.contains(&PluginPermission::ArtworkRead);
    let write = granted.contains(&PluginPermission::ArtworkWrite);
    if read {
        linker.func_wrap(FROM, "canvas_size", |caller: Caller<'_, Host>| -> i64 {
            session(&caller).map_or(0, |s| {
                let info = s.info();
                (u64::from(info.width) | (u64::from(info.height) << 32)) as i64
            })
        })?;
        linker.func_wrap(FROM, "layer_count", |caller: Caller<'_, Host>| -> i32 {
            session(&caller).map_or(0, |s| i32::try_from(s.layers().len()).unwrap_or(i32::MAX))
        })?;
        linker.func_wrap(FROM, "layer_at", |caller: Caller<'_, Host>, index: i32| -> i64 {
            let found = session(&caller).and_then(|s| s.layers().get(usize::try_from(index).ok()?).map(|l| l.id));
            found.map_or(0, |id| id as i64)
        })?;
        // the number the plugin keeps with a layer, 0 for none (interface 10)
        linker.func_wrap(FROM, "layer_mark", |caller: Caller<'_, Host>, layer: i64| -> i64 {
            session(&caller).map_or(0, |s| s.layer_mark(&caller.data().marks, layer as u64))
        })?;
        linker.func_wrap(FROM, "current_layer", |caller: Caller<'_, Host>| -> i64 {
            let found = session(&caller).and_then(|s| s.layers().iter().find(|l| l.current).map(|l| l.id));
            found.map_or(0, |id| id as i64)
        })?;
        linker.func_wrap(
            FROM,
            "read_pixels",
            |mut caller: Caller<'_, Host>, layer: i64, x: i32, y: i32, w: i32, h: i32, to: i32| -> i32 {
                let Some(s) = session(&caller) else { return 0 };
                let info = s.info();
                let Some((rect, _)) = rect_on((info.width, info.height), x, y, w, h) else { return 0 };
                let Some(pixels) = s.shared.lock().layer_part(LayerId(layer as u64), rect) else { return 0 };
                let (Some(memory), Ok(at)) = (memory(&caller), usize::try_from(to)) else { return 0 };
                i32::from(memory.write(&mut caller, at, &pixels).is_ok())
            },
        )?;
    }
    if write {
        linker.func_wrap(FROM, "add_layer", |caller: Caller<'_, Host>| -> i64 {
            session(&caller).map_or(0, |s| s.add_layer_quietly() as i64)
        })?;
        linker.func_wrap(
            FROM,
            "write_pixels",
            |caller: Caller<'_, Host>, layer: i64, x: i32, y: i32, w: i32, h: i32, from: i32| -> i32 {
                let Some(s) = session(&caller) else { return 0 };
                let info = s.info();
                let Some((rect, bytes)) = rect_on((info.width, info.height), x, y, w, h) else { return 0 };
                let Some(part) = read_bytes(&caller, from, bytes) else { return 0 };
                i32::from(s.plugin_write(layer as u64, rect, part))
            },
        )?;
        linker.func_wrap(FROM, "set_layer_name", |caller: Caller<'_, Host>, layer: i64, at: i32, len: i32| -> i32 {
            let (Some(s), Some(name)) = (session(&caller), read_text(&caller, at, len)) else { return 0 };
            i32::from(s.rename_layer(layer as u64, name))
        })?;
        linker.func_wrap(FROM, "set_layer_opacity", |caller: Caller<'_, Host>, layer: i64, opacity: f32| -> i32 {
            let Some(s) = session(&caller).filter(|_| opacity.is_finite()) else { return 0 };
            i32::from(s.set_layer_opacity(layer as u64, opacity.clamp(0.0, 1.0), true))
        })?;
        linker.func_wrap(FROM, "set_layer_visible", |caller: Caller<'_, Host>, layer: i64, on: i32| -> i32 {
            session(&caller).map_or(0, |s| i32::from(s.set_layer_visible(layer as u64, on != 0)))
        })?;
        // a number kept with a layer for the plugin, saved with the artwork, 0 taking it off
        linker.func_wrap(FROM, "set_layer_mark", |caller: Caller<'_, Host>, layer: i64, mark: i64| -> i32 {
            session(&caller).map_or(0, |s| i32::from(s.set_layer_mark(&caller.data().marks, layer as u64, mark)))
        })?;
    }
    if granted.contains(&PluginPermission::Brush) {
        linker.func_wrap(FROM, "brush_colour", |caller: Caller<'_, Host>| -> i32 {
            session(&caller).map_or(0, |s| {
                let c = s.color();
                let byte = |i: usize| (c.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0) * 255.0).round() as i32;
                (byte(0) << 16) | (byte(1) << 8) | byte(2)
            })
        })?;
        linker.func_wrap(FROM, "set_brush_colour", |caller: Caller<'_, Host>, rgb: i32| {
            if let Some(s) = session(&caller) {
                let part = |shift: i32| ((rgb >> shift) & 0xFF) as f32 / 255.0;
                s.set_color(part(16), part(8), part(0));
            }
        })?;
        linker.func_wrap(FROM, "brush_size", |caller: Caller<'_, Host>| -> f32 {
            session(&caller).map_or(0.0, |s| s.info().size)
        })?;
        linker.func_wrap(FROM, "set_brush_size", |caller: Caller<'_, Host>, size: f32| {
            if let Some(s) = session(&caller) {
                s.set_brush_size(size);
            }
        })?;
        linker.func_wrap(FROM, "brush_opacity", |caller: Caller<'_, Host>| -> f32 {
            session(&caller).map_or(0.0, |s| s.info().opacity)
        })?;
        linker.func_wrap(FROM, "set_brush_opacity", |caller: Caller<'_, Host>, opacity: f32| {
            if let Some(s) = session(&caller) {
                s.set_brush_opacity(opacity);
            }
        })?;
        // the colour history's colour at `at` (0 the latest), -1 past its end (interface 11)
        linker.func_wrap(FROM, "recent_colour", |caller: Caller<'_, Host>, at: i32| -> i32 {
            let found = session(&caller).zip(usize::try_from(at).ok()).and_then(|(s, at)| s.plugin_recent_colour(at));
            found.map_or(-1, |rgb| rgb as i32)
        })?;
        // the key of the Recent set's brush at `at` (pinned first), 0 past its end
        linker.func_wrap(FROM, "recent_brush", |caller: Caller<'_, Host>, at: i32| -> i64 {
            session(&caller).zip(usize::try_from(at).ok()).map_or(0, |(s, at)| s.plugin_recent_brush(at))
        })?;
        linker.func_wrap(FROM, "current_brush", |caller: Caller<'_, Host>| -> i64 {
            session(&caller).map_or(0, |s| s.plugin_current_brush())
        })?;
        linker.func_wrap(FROM, "choose_brush", |caller: Caller<'_, Host>, key: i64| -> i32 {
            session(&caller).map_or(0, |s| i32::from(s.plugin_choose_brush(key)))
        })?;
    }
    if granted.contains(&PluginPermission::Panel) {
        // shown once the action or the touch ends (one that doesn't hold up shows nothing: 0)
        linker.func_wrap(FROM, "show_panel", |mut caller: Caller<'_, Host>, at: i32, len: i32| -> i32 {
            let Some(len) = usize::try_from(len).ok().filter(|&n| n <= MOST_PANEL) else { return 0 };
            let read = read_bytes(&caller, at, len).and_then(|b| String::from_utf8(b).ok());
            // its brushes found by their keys, as the library is now
            let s = session(&caller);
            let brush = |key: i64| s.as_ref().and_then(|s| s.plugin_brush(key));
            // its own controls by their keys, under its id (interface 15)
            let owner = caller.data().owner.clone();
            let control = |key: &str| crate::plugin_file::valid_key(key).then(|| format!("{owner}.{key}"));
            let Some(panel) = read.as_deref().and_then(|json| read_panel_with(json, &brush, &control)) else {
                return 0;
            };
            // one that asks for a key press has somewhere for it to go
            let takes = |name: &str| caller.get_export(name).and_then(Extern::into_func).is_some();
            if panel.key_press && !(takes(crate::plugin_run::PANEL_KEY) && takes(crate::plugin_run::KEY_BUFFER)) {
                return 0;
            }
            let host = caller.data_mut();
            host.panel = Some(panel);
            host.close_panel = false;
            1
        })?;
        linker.func_wrap(FROM, "close_panel", |mut caller: Caller<'_, Host>| {
            let host = caller.data_mut();
            host.panel = None;
            host.close_panel = true;
        })?;
        // one of its own switches or sliders, set as on its card once the action or touch ends
        linker.func_wrap(FROM, "set_control", |mut caller: Caller<'_, Host>, at: i32, value: f32| -> i32 {
            let Some(at) = usize::try_from(at).ok().filter(|&at| at < MOST_CONTROL && value.is_finite()) else {
                return 0;
            };
            let set = &mut caller.data_mut().set_controls;
            set.retain(|(was, _)| *was != at);
            set.push((at, value));
            1
        })?;
    }
    if granted.contains(&PluginPermission::BrushData) {
        linker.func_wrap(FROM, "brush_data_len", |caller: Caller<'_, Host>| -> i32 {
            let Some(s) = session(&caller) else { return -1 };
            s.edited_brush_data(&caller.data().owner).map_or(-1, |d| i32::try_from(d.len()).unwrap_or(-1))
        })?;
        linker.func_wrap(FROM, "read_brush_data", |mut caller: Caller<'_, Host>, to: i32| -> i32 {
            let Some(s) = session(&caller) else { return 0 };
            let Some(data) = s.edited_brush_data(&caller.data().owner) else { return 0 };
            let (Some(memory), Ok(at)) = (memory(&caller), usize::try_from(to)) else { return 0 };
            i32::from(memory.write(&mut caller, at, &data).is_ok())
        })?;
        linker.func_wrap(FROM, "write_brush_data", |caller: Caller<'_, Host>, from: i32, len: i32| -> i32 {
            let Some(s) = session(&caller) else { return 0 };
            let Some(len) = usize::try_from(len).ok().filter(|&n| n > 0 && n <= MOST_BRUSH_DATA) else { return 0 };
            let Some(data) = read_bytes(&caller, from, len) else { return 0 };
            i32::from(s.set_edited_brush_data(&caller.data().owner, data))
        })?;
    }
    if granted.contains(&PluginPermission::Notice) {
        linker.func_wrap(FROM, "notice", |caller: Caller<'_, Host>, at: i32, len: i32| {
            if let (Some(s), Some(text)) = (session(&caller), read_text(&caller, at, len)) {
                let hooks = s.shared.lock().hooks.clone();
                if let Some(hooks) = hooks {
                    hooks.say(&text);
                }
            }
        })?;
    }
    Ok(())
}
