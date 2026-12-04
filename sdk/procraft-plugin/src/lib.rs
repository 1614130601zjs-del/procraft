//! Write ProCraft plugins in Rust.
//!
//! A plugin is a WebAssembly module built against the `procraft@1` interface. This crate is the safe
//! side of it: every API method as a Rust function, the messages the app sends as an enum, and one
//! macro that exports what the app calls. See `docs/plugins/v2.md` in the ProCraft repository for
//! the whole design.
//!
//! ```ignore
//! use procraft_plugin::{commands, layers, ui, Message, Plugin};
//!
//! #[derive(Default)]
//! struct Hello;
//!
//! impl Plugin for Hello {
//!     fn start(&mut self) -> procraft_plugin::Result<()> {
//!         commands::register("hello", "Add a Hello layer")?;
//!         ui::menu_item("hello", "Add a Hello layer", "hello", ui::Place::Layers)?;
//!         Ok(())
//!     }
//!
//!     fn command(&mut self, name: &str, _args: serde_json::Value) {
//!         if name == "hello" {
//!             let _ = layers::add(Some("Hello"));
//!         }
//!     }
//! }
//!
//! procraft_plugin::export!(Hello);
//! ```
//!
//! **Updates don't break plugins.** A plugin built with this crate keeps working on every later
//! ProCraft: the interface it imports (`procraft@1`) is kept for good, its methods, events and
//! command names are only ever added to, renamed ones keep their old names, and deprecated ones go
//! on working. A newer app's replies may carry fields this crate doesn't know; they are passed over.

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

pub use serde_json;

/// The interface this crate is built against: the app's `procraft@1`.
pub const API: u32 = 1;

/// What went wrong with a call: a code to act on (`unknown_method`, `bad_arguments`,
/// `no_document`, `not_found`, `refused`, `unsupported`, `too_big`, `busy`: try again before long,
/// `unreachable`: a granted folder can't be reached) and words for a person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for Error {}

impl Error {
    fn local(code: &str, message: impl Into<String>) -> Error {
        Error { code: code.to_owned(), message: message.into() }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// The functions the app gives, from `procraft@1` (`craft@1` with the `craft` feature).
#[cfg(target_arch = "wasm32")]
mod sys {
    #[cfg_attr(feature = "craft", link(wasm_import_module = "craft@1"))]
    #[cfg_attr(not(feature = "craft"), link(wasm_import_module = "procraft@1"))]
    unsafe extern "C" {
        pub fn call(method: *const u8, method_len: i32, args: *const u8, args_len: i32) -> i32;
        pub fn reply(to: *mut u8) -> i32;
        pub fn read_pixels(layer: i64, x: i32, y: i32, w: i32, h: i32, to: *mut u8) -> i32;
        pub fn write_pixels(layer: i64, x: i32, y: i32, w: i32, h: i32, from: *const u8) -> i32;
        pub fn read_mask(x: i32, y: i32, w: i32, h: i32, to: *mut u8) -> i32;
        pub fn write_mask(x: i32, y: i32, w: i32, h: i32, from: *const u8) -> i32;
        pub fn log(level: i32, at: *const u8, len: i32);
    }
}

/// Runs API method `method` with `args`, and reads its reply.
pub fn call(method: &str, args: &Value) -> Result<Value> {
    let args = if args.is_null() { Vec::new() } else { serde_json::to_vec(args).unwrap_or_default() };
    let (ok, reply) = raw_call(method, &args)?;
    let value: Value =
        if reply.is_empty() { Value::Null } else { serde_json::from_slice(&reply).unwrap_or(Value::Null) };
    if ok {
        Ok(value)
    } else {
        let field = |name: &str| value.get(name).and_then(Value::as_str).unwrap_or_default().to_owned();
        Err(Error { code: field("error"), message: field("message") })
    }
}

/// [`call`], its reply read as `T`.
pub fn call_as<T: DeserializeOwned>(method: &str, args: &Value) -> Result<T> {
    let value = call(method, args)?;
    serde_json::from_value(value).map_err(|e| Error::local("bad_reply", e.to_string()))
}

#[cfg(target_arch = "wasm32")]
fn raw_call(method: &str, args: &[u8]) -> Result<(bool, Vec<u8>)> {
    // SAFETY: the app reads `method` and `args` within their lengths, and writes the reply's
    // length of bytes into the buffer it is handed.
    unsafe {
        let n = sys::call(method.as_ptr(), method.len() as i32, args.as_ptr(), args.len() as i32);
        let (ok, len) = if n >= 0 { (true, n as usize) } else { (false, (-(n + 1)) as usize) };
        let mut reply = vec![0_u8; len];
        if len > 0 && sys::reply(reply.as_mut_ptr()) != 1 {
            return Err(Error::local("no_reply", "the reply couldn't be read"));
        }
        Ok((ok, reply))
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn raw_call(_method: &str, _args: &[u8]) -> Result<(bool, Vec<u8>)> {
    Err(Error::local("unsupported", "a plugin runs as WebAssembly inside ProCraft"))
}

/// A line in the app's log.
pub fn log(level: LogLevel, text: &str) {
    #[cfg(target_arch = "wasm32")]
    // SAFETY: the app reads `text` within its length.
    unsafe {
        sys::log(level as i32, text.as_ptr(), text.len() as i32);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (level, text);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Info = 0,
    Warning = 1,
    Error = 2,
}

/// The app itself.
pub mod app {
    use super::*;

    #[derive(Clone, Debug, serde::Deserialize)]
    pub struct Info {
        /// The app's version, as `0.1.0` or `0.1.0-beta`.
        pub version: String,
        /// The plugin interfaces it gives.
        pub api: Vec<u32>,
        /// `android`, `ios`, `windows`, `macos` or `linux`.
        pub platform: String,
    }

    pub fn info() -> Result<Info> {
        call_as("app.info", &Value::Null)
    }

    /// A value of the app's own features a plugin may hold.
    #[derive(Clone, Debug, serde::Deserialize)]
    pub struct AppValue {
        pub key: String,
        pub words: String,
        /// `switch` or `whole`.
        pub kind: String,
        #[serde(default)]
        pub least: Option<i64>,
        #[serde(default)]
        pub most: Option<i64>,
        /// The app's own value, without any plugin.
        pub usual: Value,
        /// Whether this plugin holds it, and at what.
        pub held: bool,
        #[serde(default)]
        pub value: Option<Value>,
    }

    /// Every value of the app's own features a plugin may hold (`guide.radial_segments`,
    /// `view.smooth`, …), and whether this one holds each.
    pub fn values() -> Result<Vec<AppValue>> {
        call_as("app.values", &Value::Null)
    }

    /// Holds the app's value `key` at `value` while this plugin runs: the app's own features use it
    /// as they would their usual one, which comes back when the plugin lets go or stops.
    pub fn hold(key: &str, value: Value) -> Result<()> {
        call("app.hold", &json!({ "key": key, "value": value })).map(|_| ())
    }

    /// Lets go of the app's value `key`: the app's usual comes back.
    pub fn release(key: &str) -> Result<()> {
        call("app.release", &json!({ "key": key })).map(|_| ())
    }
}

/// Doors: where the app asks the plugin's code directly, on its own paths (each sample of a stroke,
/// a key, a fill), through a copy of the code of its own (`docs/plugins/v2.md`). A door calls the
/// exports version 1's hook of the same name calls (`docs/plugins.md`), written with
/// `#[unsafe(no_mangle)] pub extern "C" fn procraft_position(x: f32, y: f32) -> i64 { … }` and so on.
/// That copy is told the plugin's settings by their place, through [`door_settings!`]; it calls
/// nothing of the app's.
pub mod doors {
    use super::*;
    use core::sync::atomic::{AtomicU32, Ordering};

    /// Opens door `door` (`position`, `pressure`, `fill_mask`, …).
    pub fn open(door: &str) -> Result<()> {
        call("doors.open", &json!({ "door": door })).map(|_| ())
    }

    pub fn close(door: &str) -> Result<()> {
        call("doors.close", &json!({ "door": door })).map(|_| ())
    }

    /// The doors open.
    pub fn list() -> Result<Vec<String>> {
        call_as("doors.list", &Value::Null)
    }

    /// The plugin's settings as the copy behind its doors is told them, by their place in
    /// `ui::settings` (a switch is 1 or 0): `static SETTINGS: Settings<2> = Settings::new([0.0, 1.0]);`
    pub struct Settings<const N: usize> {
        values: [AtomicU32; N],
    }

    impl<const N: usize> Settings<N> {
        pub const fn new(starts: [f32; N]) -> Settings<N> {
            let mut values = [const { AtomicU32::new(0) }; N];
            let mut i = 0;
            while i < N {
                values[i] = AtomicU32::new(starts[i].to_bits());
                i += 1;
            }
            Settings { values }
        }

        pub fn get(&self, at: usize) -> f32 {
            self.values.get(at).map_or(0.0, |v| f32::from_bits(v.load(Ordering::Relaxed)))
        }

        pub fn on(&self, at: usize) -> bool {
            self.get(at) != 0.0
        }

        pub fn set(&self, at: i32, value: f32) {
            if let Some(v) = usize::try_from(at).ok().and_then(|at| self.values.get(at)) {
                v.store(value.to_bits(), Ordering::Relaxed);
            }
        }
    }

    /// A point as a door answers one (`procraft_position`, a picker's): `x` in the low half.
    pub fn point(x: f32, y: f32) -> i64 {
        (u64::from(x.to_bits()) | (u64::from(y.to_bits()) << 32)) as i64
    }
}

/// Exports `procraft_control`, by which the copy behind a plugin's doors is told its settings, into
/// the [`doors::Settings`] `$settings`.
#[macro_export]
macro_rules! door_settings {
    ($settings:path) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn procraft_control(index: i32, value: f32) {
            $settings.set(index, value);
        }
    };
}

/// How the canvas shows on the screen.
pub mod view {
    use super::*;

    /// How far the canvas is turned on the screen, radians (anticlockwise from upright).
    pub fn turn() -> Result<f32> {
        let reply = call("view.get", &Value::Null)?;
        Ok(reply.get("turn").and_then(Value::as_f64).unwrap_or(0.0) as f32)
    }

    /// Turns the canvas to `radians` on the screen, about the window's middle.
    pub fn set_turn(radians: f32) -> Result<()> {
        call("view.set", &json!({ "turn": radians })).map(|_| ())
    }
}

/// Every app action by name, and commands of the plugin's own.
pub mod commands {
    use super::*;

    #[derive(Clone, Debug, serde::Deserialize)]
    pub struct Command {
        pub name: String,
        pub label: String,
        pub group: String,
        #[serde(default)]
        pub args: Vec<String>,
    }

    /// Every command: the app's (`layer.new`, `view.fit`, …) and the plugins'.
    pub fn list() -> Result<Vec<Command>> {
        call_as("commands.list", &Value::Null)
    }

    /// Runs a command, as if the person had tapped it. The app's run on the interface's next turn;
    /// a plugin's (`<id>:<name>`) go to that plugin.
    pub fn run(name: &str, args: Value) -> Result<()> {
        call("commands.run", &json!({ "name": name, "args": args })).map(|_| ())
    }

    /// Adds a command of this plugin's, run by name as `<plugin id>:<name>`: running it sends this
    /// plugin [`crate::Plugin::command`] with `name`. Its full name.
    pub fn register(name: &str, label: &str) -> Result<String> {
        let reply = call("commands.register", &json!({ "name": name, "label": label }))?;
        Ok(reply.get("name").and_then(Value::as_str).unwrap_or(name).to_owned())
    }
}

/// The artwork open.
pub mod document {
    use super::*;

    #[derive(Clone, Debug, Default, serde::Deserialize)]
    pub struct Info {
        pub open: bool,
        #[serde(default)]
        pub width: u32,
        #[serde(default)]
        pub height: u32,
        #[serde(default)]
        pub dpi: f32,
        /// Changes whenever the layers or their settings change.
        #[serde(default)]
        pub revision: u64,
    }

    pub fn info() -> Result<Info> {
        call_as("document.info", &Value::Null)
    }

    /// What [`export`] wrote: where (`name`, `size`, and `modified` in a granted folder), what the
    /// document held as it was written (its revision, read before), and the extension Share gives
    /// such a file.
    #[derive(Clone, Debug, Default, serde::Deserialize)]
    pub struct Exported {
        #[serde(default)]
        pub name: String,
        #[serde(default)]
        pub size: u64,
        #[serde(default)]
        pub modified: i64,
        #[serde(default)]
        pub revision: String,
        #[serde(default)]
        pub extension: String,
    }

    /// Document `document` (the app's id for it, as [`crate::gallery::list`] gives it; none: the
    /// one open) written out as the app's own file, the file Share makes, to `to`, whole. `busy`
    /// while something under way on it keeps it from being written: try again before long.
    pub fn export(document: Option<&str>, to: &crate::files::Place) -> Result<Exported> {
        call_as("document.export", &json!({ "document": document, "format": "document", "to": to.to_json() }))
    }
}

/// The documents in the gallery (artworks, projects: the app's word for them is `app.info`'s).
pub mod gallery {
    use super::*;

    /// A document, as the gallery has it.
    #[derive(Clone, Debug, Default, serde::Deserialize)]
    pub struct Document {
        /// The app's id for it: the same while it is there.
        pub document: String,
        pub name: String,
        /// What Share names its file, without the extension, and the extension.
        #[serde(default)]
        pub file_name: String,
        #[serde(default)]
        pub extension: String,
        /// Another whenever what it holds changes, and only then: compare it, never read it.
        #[serde(default)]
        pub revision: String,
        #[serde(default)]
        pub open: bool,
        /// The stack it is in, by the app's id for it.
        #[serde(default)]
        pub stack: Option<String>,
        #[serde(default)]
        pub modified: i64,
    }

    /// Every document, the stacks' too, in the gallery's order.
    pub fn list() -> Result<Vec<Document>> {
        call_as("gallery.list", &Value::Null)
    }

    /// Document `document`, if it is there.
    pub fn get(document: &str) -> Result<Option<Document>> {
        let found: Vec<Document> = call_as("gallery.list", &json!({ "document": document }))?;
        Ok(found.into_iter().next())
    }

    /// Where a document brought in goes.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Placing<'a> {
        New,
        /// Beside this document, in its stack.
        Beside(&'a str),
        /// In this document's place, which goes (`busy` while it is open).
        Replace(&'a str),
    }

    /// The file at `from` brought in as a document, `placing` it, named as it came or, with
    /// `suffix`, with that after its name in brackets: the new document.
    pub fn import(from: &crate::files::Place, placing: Placing<'_>, suffix: Option<&str>) -> Result<Document> {
        let mut args = from.to_json();
        match placing {
            Placing::New => {}
            Placing::Beside(id) => args["beside"] = json!(id),
            Placing::Replace(id) => args["replace"] = json!(id),
        }
        if let Some(suffix) = suffix {
            args["suffix"] = json!(suffix);
        }
        call_as("gallery.import", &args)
    }
}

/// The artwork's layers.
pub mod layers {
    use super::*;

    /// A layer, by the id the app gives it (never 0).
    pub type LayerId = u64;

    #[derive(Clone, Debug, serde::Deserialize)]
    pub struct Layer {
        pub id: LayerId,
        pub name: String,
        /// `paint`, `text`, `plugin`, `group` or `mask`.
        pub kind: String,
        pub visible: bool,
        pub opacity: f32,
        pub blend: u32,
        pub alpha_lock: bool,
        pub clipped: bool,
        pub locked: bool,
        pub current: bool,
        pub parent: Option<LayerId>,
        pub depth: u32,
        #[serde(default)]
        pub reference: bool,
    }

    /// Every layer, top first.
    pub fn list() -> Result<Vec<Layer>> {
        call_as("layers.list", &Value::Null)
    }

    /// The current layer, if there is one.
    pub fn current() -> Result<Option<Layer>> {
        Ok(list()?.into_iter().find(|l| l.current))
    }

    /// A new pixel layer above the current one.
    pub fn add(name: Option<&str>) -> Result<LayerId> {
        let reply = call("layers.add", &json!({ "name": name }))?;
        reply.get("id").and_then(Value::as_u64).ok_or_else(|| Error::local("bad_reply", "no id"))
    }

    pub fn delete(id: LayerId) -> Result<()> {
        call("layers.delete", &json!({ "id": id })).map(|_| ())
    }

    pub fn duplicate(id: LayerId) -> Result<LayerId> {
        let reply = call("layers.duplicate", &json!({ "id": id }))?;
        reply.get("id").and_then(Value::as_u64).ok_or_else(|| Error::local("bad_reply", "no id"))
    }

    /// Moves it to place `to` in the stack, 0 the bottom.
    pub fn move_to(id: LayerId, to: u32) -> Result<()> {
        call("layers.move", &json!({ "id": id, "to": to })).map(|_| ())
    }

    /// Makes it current.
    pub fn select(id: LayerId) -> Result<()> {
        call("layers.select", &json!({ "id": id })).map(|_| ())
    }

    /// What to change of a layer: only what is set.
    #[derive(Clone, Debug, Default, serde::Serialize)]
    pub struct Change {
        #[serde(skip_serializing_if = "Option::is_none")]
        pub name: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub opacity: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub visible: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub blend: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub alpha_lock: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub clipped: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub locked: Option<bool>,
    }

    pub fn set(id: LayerId, change: &Change) -> Result<()> {
        let mut args = serde_json::to_value(change).unwrap_or_else(|_| json!({}));
        if let Some(map) = args.as_object_mut() {
            map.insert("id".into(), json!(id));
        }
        call("layers.set", &args).map(|_| ())
    }
}

/// A layer's pixels: premultiplied RGBA8, rows from the top, in canvas pixels.
pub mod pixels {
    use super::*;
    use crate::layers::LayerId;

    /// `w` × `h` pixels of `layer` from (`x`, `y`): the rectangle must be on the canvas.
    pub fn read(layer: LayerId, x: i32, y: i32, w: u32, h: u32) -> Result<Vec<u8>> {
        let mut pixels = vec![0_u8; w as usize * h as usize * 4];
        #[cfg(target_arch = "wasm32")]
        // SAFETY: the app writes `w` × `h` × 4 bytes, the buffer's size.
        let ok = unsafe { sys::read_pixels(layer as i64, x, y, w as i32, h as i32, pixels.as_mut_ptr()) == 1 };
        #[cfg(not(target_arch = "wasm32"))]
        let ok = {
            let _ = (layer, x, y);
            false
        };
        if ok { Ok(pixels) } else { Err(Error::local("refused", "those pixels can't be read")) }
    }

    /// Writes `pixels` (`w` × `h`) over `layer` from (`x`, `y`). A locked layer, or one that isn't a
    /// pixel layer, refuses.
    pub fn write(layer: LayerId, x: i32, y: i32, w: u32, h: u32, pixels: &[u8]) -> Result<()> {
        if pixels.len() != w as usize * h as usize * 4 {
            return Err(Error::local("bad_arguments", "the pixels aren't the rectangle's size"));
        }
        #[cfg(target_arch = "wasm32")]
        // SAFETY: the app reads `w` × `h` × 4 bytes, the slice's length.
        let ok = unsafe { sys::write_pixels(layer as i64, x, y, w as i32, h as i32, pixels.as_ptr()) == 1 };
        #[cfg(not(target_arch = "wasm32"))]
        let ok = {
            let _ = (layer, x, y);
            false
        };
        if ok { Ok(()) } else { Err(Error::local("refused", "those pixels can't be written")) }
    }
}

/// The selection.
pub mod selection {
    use super::*;

    #[derive(Clone, Debug, serde::Deserialize)]
    pub struct Selection {
        pub active: bool,
        /// x, y, width, height.
        pub bounds: Option<[u32; 4]>,
    }

    pub fn get() -> Result<Selection> {
        call_as("selection.get", &Value::Null)
    }

    /// Selects a rectangle (or the ellipse in it), in canvas pixels, in place of what was.
    pub fn set_rect(x: f32, y: f32, w: f32, h: f32, ellipse: bool) -> Result<()> {
        call("selection.set_rect", &json!({ "x": x, "y": y, "w": w, "h": h, "ellipse": ellipse })).map(|_| ())
    }

    pub fn clear() -> Result<()> {
        call("selection.clear", &Value::Null).map(|_| ())
    }

    pub fn invert() -> Result<()> {
        call("selection.invert", &Value::Null).map(|_| ())
    }

    /// A rectangle of the selection, a byte a pixel (0 out, 255 in).
    pub fn read_mask(x: i32, y: i32, w: u32, h: u32) -> Result<Vec<u8>> {
        let mut mask = vec![0_u8; w as usize * h as usize];
        #[cfg(target_arch = "wasm32")]
        // SAFETY: the app writes `w` × `h` bytes, the buffer's size.
        let ok = unsafe { sys::read_mask(x, y, w as i32, h as i32, mask.as_mut_ptr()) == 1 };
        #[cfg(not(target_arch = "wasm32"))]
        let ok = {
            let _ = (x, y);
            false
        };
        if ok { Ok(mask) } else { Err(Error::local("refused", "the selection can't be read there")) }
    }

    /// Sets a rectangle of the selection.
    pub fn write_mask(x: i32, y: i32, w: u32, h: u32, mask: &[u8]) -> Result<()> {
        if mask.len() != w as usize * h as usize {
            return Err(Error::local("bad_arguments", "the mask isn't the rectangle's size"));
        }
        #[cfg(target_arch = "wasm32")]
        // SAFETY: the app reads `w` × `h` bytes, the slice's length.
        let ok = unsafe { sys::write_mask(x, y, w as i32, h as i32, mask.as_ptr()) == 1 };
        #[cfg(not(target_arch = "wasm32"))]
        let ok = {
            let _ = (x, y);
            false
        };
        if ok { Ok(()) } else { Err(Error::local("refused", "the selection can't be set there")) }
    }
}

/// The brush, the colour and the tool.
pub mod brush {
    use super::*;

    #[derive(Clone, Debug, serde::Deserialize)]
    pub struct Brush {
        pub name: String,
        pub set: u32,
        pub index: u32,
        /// The size and opacity sliders, 0 to 1.
        pub size: f32,
        pub opacity: f32,
        pub tool: String,
    }

    pub fn get() -> Result<Brush> {
        call_as("brush.get", &Value::Null)
    }

    pub fn set_size(size: f32) -> Result<()> {
        call("brush.set", &json!({ "size": size })).map(|_| ())
    }

    pub fn set_opacity(opacity: f32) -> Result<()> {
        call("brush.set", &json!({ "opacity": opacity })).map(|_| ())
    }

    /// The paint colour, `0xRRGGBB`.
    pub fn colour() -> Result<u32> {
        let reply = call("colour.get", &Value::Null)?;
        Ok(reply.get("rgb").and_then(Value::as_u64).unwrap_or(0) as u32)
    }

    pub fn set_colour(rgb: u32) -> Result<()> {
        call("colour.set", &json!({ "rgb": rgb & 0xFF_FFFF })).map(|_| ())
    }

    /// `paint`, `erase` or `smudge`.
    pub fn tool() -> Result<String> {
        let reply = call("tool.get", &Value::Null)?;
        Ok(reply.get("tool").and_then(Value::as_str).unwrap_or_default().to_owned())
    }

    pub fn set_tool(tool: &str) -> Result<()> {
        call("tool.set", &json!({ "tool": tool })).map(|_| ())
    }
}

/// What the plugin shows: menu items, panels, notices, settings.
pub mod ui {
    use super::*;

    /// Where a menu item shows.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Place {
        /// On the plugin's card, on the Plugins page.
        Card,
        /// In the current layer's options.
        Layer,
        /// A row in the Layers panel.
        Layers,
        /// The Actions panel's Canvas tab.
        Canvas,
        /// The Adjustments menu.
        Adjustments,
        /// Animation Assist's frame options.
        Frame,
        /// A choice for a pen's buttons, in Prefs › Pen buttons.
        Pen,
    }

    impl Place {
        fn name(self) -> &'static str {
            match self {
                Place::Card => "card",
                Place::Layer => "layer",
                Place::Layers => "layers",
                Place::Canvas => "canvas",
                Place::Adjustments => "adjustments",
                Place::Frame => "frame",
                Place::Pen => "pen",
            }
        }
    }

    /// A row at `place` that runs `command` (one of this plugin's names, or an app command).
    pub fn menu_item(id: &str, label: &str, command: &str, place: Place) -> Result<()> {
        let args = json!({ "id": id, "label": label, "command": command, "place": place.name() });
        call("ui.menu_item", &args).map(|_| ())
    }

    pub fn remove_menu_item(id: &str) -> Result<()> {
        call("ui.remove_menu_item", &json!({ "id": id })).map(|_| ())
    }

    /// A short notice, as the app's own.
    pub fn notice(text: &str) -> Result<()> {
        call("ui.notice", &json!({ "text": text })).map(|_| ())
    }

    /// A panel, drawn as the app's own panels are. Touches come back as
    /// [`crate::Plugin::panel`], by the row's key.
    #[derive(Clone, Debug)]
    pub struct Panel {
        id: String,
        title: String,
        rows: Vec<Value>,
        ring: bool,
    }

    impl Panel {
        pub fn new(id: &str, title: &str) -> Panel {
            Panel { id: id.to_owned(), title: title.to_owned(), rows: Vec::new(), ring: false }
        }

        fn row(mut self, row: Value) -> Panel {
            self.rows.push(row);
            self
        }

        pub fn text(self, text: &str) -> Panel {
            self.row(json!({ "type": "text", "text": text }))
        }

        pub fn slider(self, key: &str, label: &str, least: f32, most: f32, step: f32, value: f32, unit: &str) -> Panel {
            self.row(json!({ "type": "slider", "key": key, "label": label, "least": least, "most": most,
                "step": step, "value": value, "unit": unit }))
        }

        pub fn switch(self, key: &str, label: &str, on: bool) -> Panel {
            self.row(json!({ "type": "switch", "key": key, "label": label, "on": on }))
        }

        pub fn choice(self, key: &str, label: &str, options: &[&str], chosen: u32) -> Panel {
            self.row(json!({ "type": "choice", "key": key, "label": label, "options": options, "chosen": chosen }))
        }

        pub fn button(self, key: &str, label: &str) -> Panel {
            self.row(json!({ "type": "button", "key": key, "label": label }))
        }

        /// Colours to tap (`0xRRGGBB` each), the one at `chosen` ringed.
        pub fn colours(self, key: &str, label: &str, colours: &[u32], chosen: Option<u32>) -> Panel {
            self.row(json!({ "type": "colours", "key": key, "label": label, "colours": colours, "chosen": chosen }))
        }

        /// Shown as a ring round where its menu item came from (a pen's button): rows of colours alone.
        pub fn ring(mut self) -> Panel {
            self.ring = true;
            self
        }

        pub fn show(&self) -> Result<()> {
            let args = json!({ "id": self.id, "title": self.title, "rows": self.rows, "ring": self.ring });
            call("ui.show_panel", &args).map(|_| ())
        }
    }

    pub fn close_panel() -> Result<()> {
        call("ui.close_panel", &Value::Null).map(|_| ())
    }

    /// One of the plugin's settings, shown on its card and kept by the app.
    #[derive(Clone, Debug)]
    pub struct Setting(Value);

    impl Setting {
        pub fn switch(key: &str, label: &str, value: bool) -> Setting {
            Setting(json!({ "type": "switch", "key": key, "label": label, "value": value }))
        }

        pub fn slider(key: &str, label: &str, least: f32, most: f32, step: f32, value: f32, unit: &str) -> Setting {
            Setting(json!({ "type": "slider", "key": key, "label": label, "least": least, "most": most,
                "step": step, "value": value, "unit": unit }))
        }

        /// A slider shown as its value times `times` (a share as a percentage: 100).
        pub fn shown_times(mut self, times: f32) -> Setting {
            self.0["shown_times"] = json!(times);
            self
        }

        /// A slider with a word shown in place of its least value ("None").
        pub fn least_label(mut self, words: &str) -> Setting {
            self.0["least_label"] = json!(words);
            self
        }
    }

    /// The plugin's settings. Their values are kept by the app; changes come as
    /// [`crate::Plugin::setting`].
    pub fn settings(rows: &[Setting]) -> Result<()> {
        let rows: Vec<&Value> = rows.iter().map(|s| &s.0).collect();
        call("ui.settings", &json!({ "rows": rows })).map(|_| ())
    }

    /// Each setting's value now, by key.
    pub fn setting_values() -> Result<serde_json::Map<String, Value>> {
        call_as("settings.get", &Value::Null)
    }
}

/// What the plugin is told as it happens.
pub mod events {
    use super::*;

    /// The events there are to subscribe to.
    pub const STROKE_END: &str = "stroke.end";
    pub const LAYER_ADD: &str = "layer.add";
    pub const LAYER_CHANGE: &str = "layer.change";
    pub const DOCUMENT_OPEN: &str = "document.open";
    pub const DOCUMENT_SAVE: &str = "document.save";
    pub const COLOUR_CHANGE: &str = "colour.change";
    pub const TOOL_CHANGE: &str = "tool.change";
    pub const FRAME_CHANGE: &str = "frame.change";
    /// `kind`, `name`, `file_name`, `extension`, and `file`: a copy of what was exported in the
    /// plugin's own folder, for it to take and delete.
    pub const EXPORT_DONE: &str = "export.done";
    pub const GALLERY_OPEN: &str = "gallery.open";
    /// `document`: the document open was left, saved.
    pub const DOCUMENT_CLOSE: &str = "document.close";

    pub fn subscribe(events: &[&str]) -> Result<()> {
        call("events.subscribe", &json!({ "events": events })).map(|_| ())
    }

    pub fn unsubscribe(events: &[&str]) -> Result<()> {
        call("events.unsubscribe", &json!({ "events": events })).map(|_| ())
    }
}

/// What the plugin keeps between starts: any JSON value by key, 1 MiB in all.
pub mod storage {
    use super::*;

    pub fn get(key: &str) -> Result<Option<Value>> {
        let reply = call("storage.get", &json!({ "key": key }))?;
        Ok(reply.get("value").filter(|v| !v.is_null()).cloned())
    }

    pub fn set(key: &str, value: Value) -> Result<()> {
        call("storage.set", &json!({ "key": key, "value": value })).map(|_| ())
    }

    pub fn delete(key: &str) -> Result<()> {
        call("storage.delete", &json!({ "key": key })).map(|_| ())
    }

    pub fn keys() -> Result<Vec<String>> {
        call_as("storage.keys", &Value::Null)
    }
}

/// The plugin's own folder, files it ships with, and files the person picks.
pub mod files {
    use super::*;

    fn data(reply: &Value) -> Result<Vec<u8>> {
        let text = reply.get("data").and_then(Value::as_str).unwrap_or_default();
        crate::base64::decode(text).ok_or_else(|| Error::local("bad_reply", "the data isn't base64"))
    }

    /// A file of its own folder, by a path inside it (`notes/today.txt`).
    pub fn read(path: &str) -> Result<Vec<u8>> {
        data(&call("files.read", &json!({ "path": path }))?)
    }

    pub fn write(path: &str, bytes: &[u8]) -> Result<()> {
        call("files.write", &json!({ "path": path, "data": crate::base64::encode(bytes) })).map(|_| ())
    }

    pub fn delete(path: &str) -> Result<()> {
        call("files.delete", &json!({ "path": path })).map(|_| ())
    }

    #[derive(Clone, Debug, serde::Deserialize)]
    pub struct Entry {
        pub name: String,
        pub folder: bool,
        pub size: u64,
    }

    pub fn list(path: Option<&str>) -> Result<Vec<Entry>> {
        call_as("files.list", &json!({ "path": path }))
    }

    /// A file from the package's `assets/` folder.
    pub fn asset(path: &str) -> Result<Vec<u8>> {
        data(&call("assets.read", &json!({ "path": path }))?)
    }

    /// Asks the person to pick a file (of `accept` MIME types; none: any). It comes back as
    /// [`crate::Message::Picked`] with this request's number.
    pub fn pick(accept: &[&str]) -> Result<u64> {
        let reply = call("files.pick", &json!({ "accept": accept }))?;
        Ok(reply.get("request").and_then(Value::as_u64).unwrap_or(0))
    }

    /// Where a file is: in its own folder, or in one granted to it (a `folder` control on its
    /// card, by its key) by the name of one file there.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Place {
        Own(String),
        Folder(String, String),
    }

    impl Place {
        pub fn to_json(&self) -> Value {
            match self {
                Place::Own(path) => json!({ "path": path }),
                Place::Folder(folder, path) => json!({ "folder": folder, "path": path }),
            }
        }
    }

    /// A folder granted to it: its handle, and what its card calls it.
    #[derive(Clone, Debug, serde::Deserialize)]
    pub struct Granted {
        pub folder: String,
        #[serde(default)]
        pub label: String,
    }

    /// The folders granted to it.
    pub fn folders() -> Result<Vec<Granted>> {
        call_as("files.folders", &Value::Null)
    }

    /// A file in a granted folder: its name, size, and when it last changed (milliseconds since
    /// 1970).
    #[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
    pub struct FolderFile {
        pub name: String,
        pub size: u64,
        #[serde(default)]
        pub modified: i64,
    }

    /// The files in granted folder `folder` (its folders and hidden files left out).
    pub fn folder_list(folder: &str) -> Result<Vec<FolderFile>> {
        call_as("files.list", &json!({ "folder": folder }))
    }

    /// Granted folder `folder`'s file `from` named `to`, never over a file there.
    pub fn folder_rename(folder: &str, from: &str, to: &str) -> Result<FolderFile> {
        call_as("files.rename", &json!({ "folder": folder, "path": from, "to": to }))
    }

    /// A file copied whole from `from` to `to`, never through the plugin's memory: what it is
    /// there now.
    pub fn copy(from: &Place, to: &Place) -> Result<FolderFile> {
        call_as("files.copy", &json!({ "from": from.to_json(), "to": to.to_json() }))
    }

    /// What it keeps of granted folder `folder` (null if nothing): gone when another folder takes
    /// its place.
    pub fn note(folder: &str) -> Result<Value> {
        let reply = call("files.note", &json!({ "folder": folder }))?;
        Ok(reply.get("note").cloned().unwrap_or(Value::Null))
    }

    pub fn set_note(folder: &str, note: &Value) -> Result<()> {
        call("files.set_note", &json!({ "folder": folder, "note": note })).map(|_| ())
    }
}

/// Timers: a [`crate::Plugin::timer`] once, or every so often.
pub mod timers {
    use super::*;

    pub fn after(ms: u32) -> Result<u64> {
        let reply = call("timers.after", &json!({ "ms": ms }))?;
        Ok(reply.get("timer").and_then(Value::as_u64).unwrap_or(0))
    }

    pub fn every(ms: u32) -> Result<u64> {
        let reply = call("timers.every", &json!({ "ms": ms }))?;
        Ok(reply.get("timer").and_then(Value::as_u64).unwrap_or(0))
    }

    pub fn cancel(timer: u64) -> Result<bool> {
        let reply = call("timers.cancel", &json!({ "timer": timer }))?;
        Ok(reply.get("cancelled").and_then(Value::as_bool).unwrap_or(false))
    }
}

/// The network.
pub mod http {
    use super::*;

    /// Makes a request: its number at once, its answer later as [`crate::Message::Http`].
    pub fn request(method: &str, url: &str, headers: &[(&str, &str)], body: Option<&[u8]>) -> Result<u64> {
        let headers: serde_json::Map<String, Value> =
            headers.iter().map(|(k, v)| ((*k).to_owned(), Value::String((*v).to_owned()))).collect();
        let body = body.map(crate::base64::encode);
        let reply = call("http.request", &json!({ "method": method, "url": url, "headers": headers, "body": body }))?;
        Ok(reply.get("request").and_then(Value::as_u64).unwrap_or(0))
    }

    pub fn get(url: &str) -> Result<u64> {
        request("GET", url, &[], None)
    }
}

/// Base64, as files and bodies cross as.
pub mod base64 {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn encode(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let get = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
            let n = (get(0) << 16) | (get(1) << 8) | get(2);
            for i in 0..4 {
                let digit = ALPHABET.get(((n >> (18 - 6 * i)) & 63) as usize).copied().unwrap_or(b'A');
                out.push(if i <= chunk.len() { char::from(digit) } else { '=' });
            }
        }
        out
    }

    pub fn decode(text: &str) -> Option<Vec<u8>> {
        let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=').collect();
        let mut out = Vec::with_capacity(digits.len() * 3 / 4);
        let (mut acc, mut bits) = (0_u32, 0_u32);
        for d in digits {
            acc = (acc << 6) | ALPHABET.iter().position(|&a| a == d)? as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
                acc &= (1 << bits) - 1;
            }
        }
        Some(out)
    }
}

/// A file the person picked: its name, and where it was put in the plugin's folder.
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Picked {
    pub name: String,
    pub path: String,
}

/// What the app sends a plugin.
#[derive(Clone, Debug)]
pub enum Message {
    /// One of its commands was run (a menu item tapped, a key, another plugin).
    Command {
        command: String,
        args: Value,
    },
    /// An event it subscribed to: its name and fields.
    Event {
        event: String,
        fields: Value,
    },
    /// A row of its panel touched: the row's place and key, and the value (a slider's, a switch's
    /// 1 or 0, a choice's place, 1 for a button).
    Panel {
        panel: String,
        row: u32,
        key: Option<String>,
        value: f64,
    },
    /// Its panel was closed by the person.
    PanelClosed {
        panel: String,
    },
    /// One of its settings was changed on its card.
    Setting {
        key: String,
        value: Value,
    },
    Timer {
        timer: u64,
    },
    /// The answer to a request: status 0 and `error` if it couldn't be made.
    Http {
        request: u64,
        status: u16,
        headers: Value,
        body: Vec<u8>,
        error: Option<String>,
    },
    /// The files picked for a request (none: cancelled).
    Picked {
        request: u64,
        files: Vec<Picked>,
    },
    /// A message this crate doesn't know yet, from a newer app.
    Other(Value),
}

impl Message {
    /// `text` read as a message.
    pub fn parse(text: &str) -> Message {
        let value: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        let s = |name: &str| value.get(name).and_then(Value::as_str).unwrap_or_default().to_owned();
        let n = |name: &str| value.get(name).and_then(Value::as_u64).unwrap_or(0);
        match value.get("type").and_then(Value::as_str) {
            Some("command") => {
                // the plugin's own name, without its id
                let full = s("command");
                let command = full.split_once(':').map_or(full.clone(), |(_, name)| name.to_owned());
                Message::Command { command, args: value.get("args").cloned().unwrap_or(Value::Null) }
            }
            Some("event") => {
                let mut fields = value.clone();
                if let Some(map) = fields.as_object_mut() {
                    map.remove("type");
                    map.remove("event");
                }
                Message::Event { event: s("event"), fields }
            }
            Some("panel") => Message::Panel {
                panel: s("panel"),
                row: n("row") as u32,
                key: value.get("key").and_then(Value::as_str).map(str::to_owned),
                value: value.get("value").and_then(Value::as_f64).unwrap_or(0.0),
            },
            Some("panel_closed") => Message::PanelClosed { panel: s("panel") },
            Some("setting") => {
                Message::Setting { key: s("key"), value: value.get("value").cloned().unwrap_or(Value::Null) }
            }
            Some("timer") => Message::Timer { timer: n("timer") },
            Some("http") => Message::Http {
                request: n("request"),
                status: n("status") as u16,
                headers: value.get("headers").cloned().unwrap_or(Value::Null),
                body: base64::decode(&s("body")).unwrap_or_default(),
                error: value.get("error").and_then(Value::as_str).map(str::to_owned),
            },
            Some("picked") => Message::Picked {
                request: n("request"),
                files: value.get("files").cloned().and_then(|f| serde_json::from_value(f).ok()).unwrap_or_default(),
            },
            _ => Message::Other(value),
        }
    }
}

/// A plugin. Each method has a default that does nothing, so a plugin writes only what it needs.
pub trait Plugin {
    /// Called once as the plugin is turned on: register commands, menu items and settings, and
    /// subscribe to events here. An error keeps it from starting.
    fn start(&mut self) -> Result<()> {
        Ok(())
    }

    /// Called before it is turned off.
    fn stop(&mut self) {}

    /// Each message, as it comes. The default hands each to the methods below.
    fn message(&mut self, message: Message) {
        match message {
            Message::Command { command, args } => self.command(&command, args),
            Message::Event { event, fields } => self.event(&event, fields),
            Message::Panel { panel, key, value, .. } => self.panel(&panel, key.as_deref(), value),
            Message::PanelClosed { panel } => self.panel_closed(&panel),
            Message::Setting { key, value } => self.setting(&key, value),
            Message::Timer { timer } => self.timer(timer),
            other => self.other(other),
        }
    }

    /// One of its commands was run, by its name (without the plugin's id).
    fn command(&mut self, _name: &str, _args: Value) {}
    fn event(&mut self, _event: &str, _fields: Value) {}
    fn panel(&mut self, _panel: &str, _key: Option<&str>, _value: f64) {}
    fn panel_closed(&mut self, _panel: &str) {}
    fn setting(&mut self, _key: &str, _value: Value) {}
    fn timer(&mut self, _timer: u64) {}
    /// Answers to requests, picked files, and messages from a newer app.
    fn other(&mut self, _message: Message) {}
}

/// What [`export!`] keeps between calls: the message buffer the app writes into.
#[doc(hidden)]
pub mod exported {
    use std::cell::RefCell;

    std::thread_local! {
        static BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    /// Where the app may write `len` bytes.
    pub fn alloc(len: i32) -> i32 {
        BUFFER.with(|b| {
            let mut b = b.borrow_mut();
            *b = vec![0_u8; usize::try_from(len).unwrap_or(0)];
            b.as_mut_ptr() as usize as i32
        })
    }

    /// The message written there, as text.
    pub fn take(at: i32, len: i32) -> Option<String> {
        BUFFER.with(|b| {
            let bytes = std::mem::take(&mut *b.borrow_mut());
            let ours =
                bytes.as_ptr() as usize as i32 == at && bytes.len() == usize::try_from(len).unwrap_or(usize::MAX);
            if ours { String::from_utf8(bytes).ok() } else { None }
        })
    }
}

/// Exports what the app calls, for a plugin type that is [`Plugin`] and [`Default`]:
/// `procraft_plugin::export!(MyPlugin);`. Their names carry the interface's prefix: `procraft_`, or
/// `craft_` with the `craft` feature.
#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        std::thread_local! {
            static PROCRAFT_PLUGIN: std::cell::RefCell<Option<$plugin>> = const { std::cell::RefCell::new(None) };
        }
        $crate::__exports!(PROCRAFT_PLUGIN, $plugin);
    };
}

/// [`export!`]'s functions under the neutral names.
#[cfg(feature = "craft")]
#[doc(hidden)]
#[macro_export]
macro_rules! __exports {
    ($state:ident, $plugin:ty) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn craft_alloc(len: i32) -> i32 {
            $crate::exported::alloc(len)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn craft_start() -> i32 {
            $state.with(|p| {
                let mut plugin = <$plugin as ::core::default::Default>::default();
                let started = $crate::Plugin::start(&mut plugin);
                *p.borrow_mut() = Some(plugin);
                match started {
                    Ok(()) => 0,
                    Err(e) => {
                        $crate::log($crate::LogLevel::Error, &e.to_string());
                        1
                    }
                }
            })
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn craft_message(at: i32, len: i32) -> i32 {
            let Some(text) = $crate::exported::take(at, len) else { return 1 };
            let message = $crate::Message::parse(&text);
            $state.with(|p| {
                if let Some(plugin) = p.borrow_mut().as_mut() {
                    $crate::Plugin::message(plugin, message);
                }
            });
            0
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn craft_stop() {
            $state.with(|p| {
                if let Some(plugin) = p.borrow_mut().as_mut() {
                    $crate::Plugin::stop(plugin);
                }
            });
        }
    };
}

/// [`export!`]'s functions under ProCraft's names.
#[cfg(not(feature = "craft"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __exports {
    ($state:ident, $plugin:ty) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn procraft_alloc(len: i32) -> i32 {
            $crate::exported::alloc(len)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn procraft_start() -> i32 {
            $state.with(|p| {
                let mut plugin = <$plugin as ::core::default::Default>::default();
                let started = $crate::Plugin::start(&mut plugin);
                *p.borrow_mut() = Some(plugin);
                match started {
                    Ok(()) => 0,
                    Err(e) => {
                        $crate::log($crate::LogLevel::Error, &e.to_string());
                        1
                    }
                }
            })
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn procraft_message(at: i32, len: i32) -> i32 {
            let Some(text) = $crate::exported::take(at, len) else { return 1 };
            let message = $crate::Message::parse(&text);
            $state.with(|p| {
                if let Some(plugin) = p.borrow_mut().as_mut() {
                    $crate::Plugin::message(plugin, message);
                }
            });
            0
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn procraft_stop() {
            $state.with(|p| {
                if let Some(plugin) = p.borrow_mut().as_mut() {
                    $crate::Plugin::stop(plugin);
                }
            });
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_read_as_what_they_are_and_unknown_ones_are_kept() {
        let command = Message::parse(r#"{"type":"command","command":"jane.grid:add","args":{"n":2}}"#);
        assert!(matches!(command, Message::Command { ref command, ref args } if command == "add" && args["n"] == 2));
        let event = Message::parse(r#"{"type":"event","event":"colour.change","rgb":255}"#);
        assert!(
            matches!(event, Message::Event { ref event, ref fields } if event == "colour.change" && fields["rgb"] == 255)
        );
        let panel = Message::parse(r#"{"type":"panel","panel":"p","row":1,"key":"size","value":8}"#);
        assert!(
            matches!(panel, Message::Panel { row: 1, ref key, value, .. } if key.as_deref() == Some("size") && value == 8.0)
        );
        let http = Message::parse(r#"{"type":"http","request":3,"status":200,"headers":{},"body":"aGk="}"#);
        assert!(matches!(http, Message::Http { request: 3, status: 200, ref body, .. } if body == b"hi"));
        assert!(matches!(Message::parse(r#"{"type":"from-the-future"}"#), Message::Other(_)));
    }

    #[test]
    fn base64_goes_there_and_back() {
        for bytes in [&b""[..], b"a", b"ab", b"abc", b"abcd", &[0, 255, 7]] {
            assert_eq!(base64::decode(&base64::encode(bytes)).unwrap(), bytes);
        }
    }

    #[test]
    fn off_the_app_calls_say_unsupported() {
        assert_eq!(layers::list().unwrap_err().code, "unsupported");
    }
}
