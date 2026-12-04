//! The API a version 2 plugin calls through `procraft@1`'s `call(method, args)`, JSON in and JSON
//! out (`docs/plugins/v2.md`, section 5). Methods are only ever added: none is taken away or changes
//! what it does, a reply may gain fields but never loses one, and an argument added is optional.
//! An unknown method answers `unknown_method`, so a plugin can tell what a newer app offers.
//!
//! Each method that changes the artwork begins the message's step ([`HostState::changing`]): what
//! one message changes is one step undo takes back.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::plugin_file::{safe_path, shows_plainly, valid_key};
use crate::plugin_host::{HostShared, HostState, MenuItem, OwnCommand, PluginEvent, ShownPanel};
use crate::plugins::{PluginAction, PluginControl, PluginPlace, PluginSlider, PluginSwitch};
use crate::{CanvasSession, ToolKind};

/// What went wrong with a call: a code a plugin can act on, and words for a person.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ApiError {
    code: &'static str,
    message: String,
}

impl ApiError {
    fn new(code: &'static str, message: impl Into<String>) -> ApiError {
        ApiError { code, message: message.into() }
    }

    pub(crate) fn bad(message: impl Into<String>) -> ApiError {
        ApiError::new("bad_arguments", message)
    }

    pub(crate) fn too_big() -> ApiError {
        ApiError::new("too_big", "the reply is too big")
    }

    fn no_document() -> ApiError {
        ApiError::new("no_document", "no artwork is open")
    }

    fn not_found(what: impl Into<String>) -> ApiError {
        ApiError::new("not_found", what)
    }

    fn refused(what: impl Into<String>) -> ApiError {
        ApiError::new("refused", what)
    }

    fn unsupported(what: impl Into<String>) -> ApiError {
        ApiError::new("unsupported", what)
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({ "error": self.code, "message": self.message })
    }
}

type Answer = Result<Value, ApiError>;

/// What a plugin stores and its settings' values, kept whole in `storage.json` beside its versions,
/// with its settings' rows as it last gave them (`ui.settings`), so its card shows them while it is
/// off and a value set then is kept for it.
#[derive(Debug, Default)]
pub(crate) struct Kept {
    pub settings: Map<String, Value>,
    pub storage: Map<String, Value>,
    pub rows: Vec<Value>,
}

/// The most bytes of all a plugin stores.
const MOST_KEPT: usize = 1 << 20;
/// The most bytes of a file a plugin reads or writes through the API, and of a request's body.
const MOST_FILE: usize = 32 << 20;
/// The most files and folders deep a plugin's folder holds, as listed.
const MOST_LISTED: usize = 10_000;
/// The shortest time a timer waits.
const LEAST_TIMER: Duration = Duration::from_millis(10);

fn storage_path(store: &Path, id: &str) -> PathBuf {
    store.join(id).join(crate::plugin_v2::STORAGE)
}

pub(crate) fn data_folder(store: &Path, id: &str) -> PathBuf {
    store.join(id).join(crate::plugin_v2::DATA)
}

/// `bytes` written to `path` whole: beside it first (a name starting with a dot, which a start
/// clears if it is left), then moved into place.
pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use craft_plugin_host::app::Storage as _;
    AppStorage.write_whole(path, bytes)
}

/// Files the plugin host writes, written as the app writes its own (a full storage noted).
pub(crate) struct AppStorage;

impl craft_plugin_host::app::Storage for AppStorage {
    fn write(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        crate::storage::write(path, bytes)
    }
}

impl Kept {
    /// What plugin `id` kept in `store`; nothing if there is nothing, or it doesn't read.
    pub(crate) fn read(store: Option<&Path>, id: &str) -> Kept {
        let read = store.and_then(|store| crate::plugin_file::read_capped(&storage_path(store, id), MOST_KEPT * 2));
        let value: Value = read.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or(Value::Null);
        let part = |name: &str| value.get(name).and_then(Value::as_object).cloned().unwrap_or_default();
        let rows = value.get("rows").and_then(Value::as_array).cloned().unwrap_or_default();
        Kept { settings: part("settings"), storage: part("storage"), rows }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut all = Map::new();
        all.insert("settings".into(), Value::Object(self.settings.clone()));
        all.insert("storage".into(), Value::Object(self.storage.clone()));
        if !self.rows.is_empty() {
            all.insert("rows".into(), Value::Array(self.rows.clone()));
        }
        serde_json::to_vec(&Value::Object(all)).unwrap_or_default()
    }

    /// Plugin `id`'s settings as its card shows them, of the rows it last gave, at the values kept.
    pub(crate) fn controls(&self, id: &str) -> Vec<PluginControl> {
        self.rows.iter().filter_map(|row| setting_control(id, row, &self.settings).ok()).collect()
    }

    /// Kept whole in `store` for `id`; false if it couldn't be.
    pub(crate) fn write(&self, store: Option<&Path>, id: &str) -> bool {
        let Some(store) = store else { return true };
        write_whole(&storage_path(store, id), &self.bytes())
            .map_err(|e| log::warn!("a plugin's storage couldn't be kept: {id}: {e}"))
            .is_ok()
    }
}

// ---- arguments

fn arg<'a>(args: &'a Value, name: &str) -> Option<&'a Value> {
    args.get(name).filter(|v| !v.is_null())
}

fn text<'a>(args: &'a Value, name: &str) -> Result<&'a str, ApiError> {
    arg(args, name).and_then(Value::as_str).ok_or_else(|| ApiError::bad(format!("`{name}` must be text")))
}

fn opt_text<'a>(args: &'a Value, name: &str) -> Result<Option<&'a str>, ApiError> {
    arg(args, name).map(|v| v.as_str().ok_or_else(|| ApiError::bad(format!("`{name}` must be text")))).transpose()
}

fn number(args: &Value, name: &str) -> Result<f64, ApiError> {
    opt_number(args, name)?.ok_or_else(|| ApiError::bad(format!("`{name}` must be a number")))
}

fn opt_number(args: &Value, name: &str) -> Result<Option<f64>, ApiError> {
    arg(args, name)
        .map(|v| {
            v.as_f64().filter(|n| n.is_finite()).ok_or_else(|| ApiError::bad(format!("`{name}` must be a number")))
        })
        .transpose()
}

fn whole(args: &Value, name: &str) -> Result<u64, ApiError> {
    arg(args, name).and_then(Value::as_u64).ok_or_else(|| ApiError::bad(format!("`{name}` must be a whole number")))
}

fn flag(args: &Value, name: &str) -> Result<Option<bool>, ApiError> {
    arg(args, name)
        .map(|v| v.as_bool().ok_or_else(|| ApiError::bad(format!("`{name}` must be true or false"))))
        .transpose()
}

/// Words fit to show: some, at most `most` characters, nothing hidden or reordering.
fn plain(words: &str, most: usize) -> bool {
    !words.trim().is_empty() && shows_plainly(words, most)
}

fn labelled(args: &Value, name: &str, most: usize) -> Result<String, ApiError> {
    let words = text(args, name)?;
    plain(words, most).then(|| words.to_owned()).ok_or_else(|| ApiError::bad(format!("`{name}` isn't plain words")))
}

/// A name a plugin gives one of its own (a command, a menu item, a panel, a setting): lowercase
/// letters, digits, `-` and `_`, starting with a letter, at most 40.
fn own_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= 40
        && bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

// ---- base64, for files and bodies

pub(crate) use craft_plugin_host::text::{base64_decode as unbase64, base64_encode as base64};

// ---- the methods

/// Runs `method` with `args` for the plugin `state` is.
pub(crate) fn call(state: &mut HostState, method: &str, args: Value) -> Answer {
    match method {
        "app.info" => {
            let app = crate::plugin_v2::app();
            Ok(json!({
                "id": app.id,
                "version": crate::plugin_v2::APP_VERSION,
                "api": [crate::plugin_v2::API],
                "platform": std::env::consts::OS,
                "documents": app.documents,
                "document_extensions": crate::folders::BROUGHT_EXTENSIONS,
            }))
        }
        "app.values" => {
            let registry = state.shared.registry();
            let values: Vec<Value> =
                crate::app_values::VALUES.iter().map(|v| v.described(registry.held.get(v.key))).collect();
            Ok(json!(values))
        }
        "app.hold" | "app.release" => app_hold(state, method, &args),
        "doors.open" | "doors.close" => doors_change(state, method, &args),
        "doors.list" => {
            let names: Vec<&str> = state.shared.registry().doors.iter().filter_map(|d| d.door_name()).collect();
            Ok(json!(names))
        }
        "commands.list" => commands_list(state),
        "commands.run" => commands_run(state, &args),
        "commands.register" => commands_register(state, &args),
        "document.info" => document_info(state),
        "layers.list" => layers_list(state),
        "layers.add" => layers_add(state, &args),
        "layers.delete" => with_layer(state, &args, |s, id| s.delete_layer(id)),
        "layers.duplicate" => {
            let id = whole(&args, "id")?;
            let session = state.changing().ok_or_else(ApiError::no_document)?;
            let copy =
                session.duplicate_layer(id).ok_or_else(|| ApiError::refused("that layer can't be duplicated"))?;
            Ok(json!({ "id": copy }))
        }
        "layers.move" => {
            let to = u32::try_from(whole(&args, "to")?).map_err(|_| ApiError::bad("`to` is too far"))?;
            with_layer(state, &args, |s, id| s.move_layer(id, to))
        }
        "layers.select" => with_layer(state, &args, |s, id| s.select_layer(id)),
        "layers.set" => layers_set(state, &args),
        "selection.get" => {
            let session = state.reading().ok_or_else(ApiError::no_document)?;
            let bounds = session.plugin_selection_bounds();
            Ok(json!({ "active": bounds.is_some(), "bounds": bounds }))
        }
        "selection.set_rect" => selection_set_rect(state, &args),
        "selection.clear" => {
            state.changing().ok_or_else(ApiError::no_document)?.select_none();
            Ok(json!({}))
        }
        "selection.invert" => {
            state.changing().ok_or_else(ApiError::no_document)?.select_invert();
            Ok(json!({}))
        }
        "brush.get" => {
            let session = state.reading().ok_or_else(ApiError::no_document)?;
            let (info, brush) = (session.info(), session.current_brush());
            Ok(json!({
                "name": brush.name, "set": brush.set, "index": brush.index,
                "size": info.size, "opacity": info.opacity, "tool": tool_name(info.tool),
            }))
        }
        "brush.set" => {
            let (size, opacity) = (opt_number(&args, "size")?, opt_number(&args, "opacity")?);
            let session = state.reading().ok_or_else(ApiError::no_document)?;
            if let Some(size) = size {
                session.set_brush_size(size as f32);
            }
            if let Some(opacity) = opacity {
                session.set_brush_opacity(opacity as f32);
            }
            mark(state);
            Ok(json!({}))
        }
        "brush.data" => {
            let session = state.reading().ok_or_else(ApiError::no_document)?;
            let data = session
                .edited_brush_data(&state.shared.id)
                .ok_or_else(|| ApiError::not_found("the brush isn't one of this plugin's brush engines' brushes"))?;
            Ok(json!({ "data": base64(&data) }))
        }
        "brush.set_data" => {
            let data = unbase64(text(&args, "data")?).ok_or_else(|| ApiError::bad("`data` is base64"))?;
            let session = state.reading().ok_or_else(ApiError::no_document)?;
            if !session.set_edited_brush_data(&state.shared.id, data) {
                return Err(ApiError::not_found("the brush isn't one of this plugin's brush engines' brushes"));
            }
            mark(state);
            Ok(json!({}))
        }
        "colour.get" => {
            let session = state.reading().ok_or_else(ApiError::no_document)?;
            let c = session.color();
            let byte = |i: usize| (c.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0) * 255.0).round() as u32;
            Ok(json!({ "rgb": (byte(0) << 16) | (byte(1) << 8) | byte(2) }))
        }
        "colour.set" => {
            let rgb = whole(&args, "rgb")
                .ok()
                .filter(|&rgb| rgb <= 0xFF_FFFF)
                .ok_or_else(|| ApiError::bad("`rgb` is 0xRRGGBB"))?;
            let session = state.reading().ok_or_else(ApiError::no_document)?;
            let part = |shift: u64| ((rgb >> shift) & 0xFF) as f32 / 255.0;
            session.set_color(part(16), part(8), part(0));
            mark(state);
            Ok(json!({}))
        }
        "view.get" => {
            let session = state.reading().ok_or_else(ApiError::no_document)?;
            Ok(json!({ "turn": session.view_turn() }))
        }
        "view.set" => {
            let turn = opt_number(&args, "turn")?;
            let session = state.reading().ok_or_else(ApiError::no_document)?;
            if let Some(turn) = turn.filter(|t| t.is_finite()) {
                session.turn_view_to(turn as f32);
            }
            mark(state);
            Ok(json!({}))
        }
        "tool.get" => {
            let session = state.reading().ok_or_else(ApiError::no_document)?;
            Ok(json!({ "tool": tool_name(session.info().tool) }))
        }
        "tool.set" => {
            let tool = text(&args, "tool")?;
            if !matches!(tool, "paint" | "erase" | "smudge") {
                return Err(ApiError::bad("`tool` is paint, erase or smudge"));
            }
            // as the person would choose it, so the interface shows it chosen
            run_app_command(state, &format!("tool.{tool}"), &Value::Null)
        }
        "ui.menu_item" => ui_menu_item(state, &args),
        "ui.remove_menu_item" => {
            let key = format!("{}.{}", state.shared.id, text(&args, "id")?);
            let removed = {
                let mut registry = state.shared.registry();
                let before = registry.menu_items.len();
                registry.menu_items.retain(|m| m.action.key != key);
                registry.menu_items.len() != before
            };
            mark(state);
            Ok(json!({ "removed": removed }))
        }
        "ui.show_panel" => ui_show_panel(state, &args),
        "ui.close_panel" => {
            state.shared.registry().panel = None;
            if let Some(plugins) = state.shared.plugins.upgrade() {
                plugins.release_panel(&state.shared);
            }
            mark(state);
            Ok(json!({}))
        }
        "ui.notice" => {
            let words = labelled(&args, "text", 200)?;
            if let Some(plugins) = state.shared.plugins.upgrade() {
                plugins.say(&words);
            }
            mark(state);
            Ok(json!({}))
        }
        "ui.settings" => ui_settings(state, &args),
        "settings.get" => {
            let mut values = Map::new();
            let card = state.shared.plugins.upgrade().map(|p| p.card_controls(&state.shared.id)).unwrap_or_default();
            let registry = state.shared.registry();
            for control in registry.settings.iter().chain(&card) {
                let short = control.key().rsplit('.').next().unwrap_or_default().to_owned();
                values.insert(short, setting_value(control));
            }
            Ok(Value::Object(values))
        }
        "events.subscribe" | "events.unsubscribe" => {
            let names =
                arg(&args, "events").and_then(Value::as_array).ok_or_else(|| ApiError::bad("`events` is a list"))?;
            let mut bits = 0;
            for name in names {
                let event = name.as_str().and_then(PluginEvent::named).filter(|e| crate::plugin_host::TOLD.contains(e));
                bits |= event.ok_or_else(|| ApiError::bad(format!("no event {name}")))?.bit();
            }
            let now = state.shared.events();
            state.shared.set_events(if method == "events.subscribe" { now | bits } else { now & !bits });
            if let Some(plugins) = state.shared.plugins.upgrade() {
                plugins.rehook_v2();
            }
            Ok(json!({}))
        }
        "storage.get" => {
            let key = text(&args, "key")?;
            Ok(json!({ "value": state.shared.kept.lock().map(|k| k.storage.get(key).cloned()).ok().flatten() }))
        }
        "storage.set" | "storage.delete" => storage_change(state, method, &args),
        "storage.keys" => {
            let keys: Vec<String> =
                state.shared.kept.lock().map(|k| k.storage.keys().cloned().collect()).unwrap_or_default();
            Ok(json!(keys))
        }
        "files.read" | "files.write" | "files.list" | "files.rename" if arg(&args, "folder").is_some() => {
            not_counted(state, |state| folder_call(state, method, &args))
        }
        "files.folders" | "files.note" | "files.set_note" => folder_call(state, method, &args),
        "files.copy" => not_counted(state, |state| folder_call(state, method, &args)),
        "gallery.list" | "document.export" | "gallery.import" => {
            not_counted(state, |state| documents_call(state, method, &args))
        }
        "files.read" => {
            let path = data_path(state, &args)?;
            let bytes =
                crate::plugin_file::read_capped(&path, MOST_FILE).ok_or_else(|| ApiError::not_found("no such file"))?;
            Ok(json!({ "data": base64(&bytes) }))
        }
        "files.write" => {
            let path = data_path(state, &args)?;
            let data = unbase64(text(&args, "data")?).ok_or_else(|| ApiError::bad("`data` is base64"))?;
            if data.len() > MOST_FILE {
                return Err(ApiError::new("too_big", "the file is too big"));
            }
            write_whole(&path, &data).map_err(|e| ApiError::refused(format!("it couldn't be written: {e}")))?;
            Ok(json!({}))
        }
        "files.delete" => {
            let path = data_path(state, &args)?;
            let gone = std::fs::remove_file(&path).or_else(|_| std::fs::remove_dir_all(&path)).is_ok();
            Ok(json!({ "deleted": gone }))
        }
        "files.list" => files_list(state, &args),
        "assets.read" => {
            let path = text(&args, "path")?;
            let store = state.shared.store.clone().ok_or_else(|| ApiError::unsupported("no plugin folder"))?;
            let bytes = crate::plugin_v2::read_asset(&store, &state.shared.id, &state.shared.version, path)
                .ok_or_else(|| ApiError::not_found("no such asset"))?;
            Ok(json!({ "data": base64(&bytes) }))
        }
        "files.pick" => {
            let accept: Vec<String> = arg(&args, "accept")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default();
            let platform = state.shared.plugins.upgrade().and_then(|p| p.platform());
            let request = state.shared.number();
            let started = platform.is_some_and(|p| p.pick_file(state.shared.id.clone(), request, accept));
            if !started {
                return Err(ApiError::unsupported("this app can't show a file picker to plugins yet"));
            }
            Ok(json!({ "request": request }))
        }
        "timers.after" | "timers.every" => {
            let ms = number(&args, "ms")?;
            let wait = Duration::from_secs_f64((ms / 1000.0).clamp(0.0, 86_400.0));
            // (a test's app may run plugins' timers sooner)
            #[cfg(test)]
            let wait = state.shared.plugins.upgrade().map_or(wait, |p| wait.mul_f64(p.timer_scale()));
            let wait = wait.max(LEAST_TIMER);
            let every = (method == "timers.every").then_some(wait);
            Ok(json!({ "timer": state.shared.set_timer(wait, every) }))
        }
        "timers.cancel" => Ok(json!({ "cancelled": state.shared.cancel_timer(whole(&args, "timer")?) })),
        "http.request" => http_request(state, &args),
        _ => Err(ApiError::new("unknown_method", format!("this app has no method `{method}`"))),
    }
}

/// A value of the app's own feature held (`app.hold { key, value }`) or let go (`app.release { key }`):
/// it lasts while the plugin runs, the app's usual coming back as it stops.
fn app_hold(state: &HostState, method: &str, args: &Value) -> Answer {
    let key = text(args, "key")?;
    let feature = crate::app_values::named(key).ok_or_else(|| ApiError::not_found(format!("no value `{key}`")))?;
    let changed = {
        let mut registry = state.shared.registry();
        if method == "app.hold" {
            let value = arg(args, "value")
                .and_then(|v| feature.take(v))
                .ok_or_else(|| ApiError::bad(format!("`value` isn't one `{key}` takes: see app.values")))?;
            registry.held.insert(key.to_owned(), value.clone()) != Some(value)
        } else {
            registry.held.remove(key).is_some()
        }
    };
    if changed && let Some(plugins) = state.shared.plugins.upgrade() {
        plugins.held_changed();
    }
    mark(state);
    Ok(json!({}))
}

/// A door opened (`doors.open { door }`) or closed (`doors.close { door }`): the copy of the plugin's
/// code its doors go through started again on those open, told its settings.
fn doors_change(state: &HostState, method: &str, args: &Value) -> Answer {
    let name = text(args, "door")?;
    let door =
        crate::plugin_run::Hook::door_named(name).ok_or_else(|| ApiError::not_found(format!("no door `{name}`")))?;
    let plugins = state.shared.plugins.upgrade().ok_or_else(|| ApiError::refused("the app is closing"))?;
    let doors = {
        let registry = state.shared.registry();
        let mut doors = registry.doors.clone();
        if method == "doors.open" {
            if doors.contains(&door) {
                return Ok(json!({}));
            }
            doors.push(door);
        } else {
            if !doors.contains(&door) {
                return Ok(json!({}));
            }
            doors.retain(|d| *d != door);
        }
        doors
    };
    plugins.open_doors(&state.shared, doors).map_err(ApiError::refused)?;
    mark(state);
    Ok(json!({}))
}

/// Something the interface shows changed: it is woken once the message is done.
fn mark(state: &HostState) {
    state.shared.mark_dirty();
}

fn tool_name(tool: ToolKind) -> &'static str {
    match tool {
        ToolKind::Paint => "paint",
        ToolKind::Erase => "erase",
        ToolKind::Smudge => "smudge",
    }
}

fn commands_list(state: &HostState) -> Answer {
    let listed = state.shared.plugins.upgrade().map(|p| p.commands()).unwrap_or_default();
    let listed: Vec<Value> = listed
        .into_iter()
        .map(|c| json!({ "name": c.name, "label": c.label, "group": c.group, "args": c.args }))
        .collect();
    Ok(Value::Array(listed))
}

/// Where a canvas point (`x`, `y`) shows in the window, if it does.
type WindowPoint = Box<dyn Fn(f32, f32) -> Option<(f32, f32)>>;

/// The window point where canvas point (`x`, `y`) shows in `session`, and the window's middle.
fn window_of(session: Option<&Arc<CanvasSession>>) -> (WindowPoint, (f32, f32)) {
    let Some(session) = session else { return (Box::new(|_, _| None), (0.0, 0.0)) };
    let st = session.shared.lock();
    let (w, h) = st.window_size;
    let view = st.view;
    let at = move |x: f32, y: f32| {
        let p = view?.to_screen().apply(procraft_engine::geom::Vec2::new(x, y));
        p.is_finite().then_some((p.x, p.y))
    };
    (Box::new(at), (w as f32 / 2.0, h as f32 / 2.0))
}

fn run_app_command(state: &HostState, name: &str, args: &Value) -> Answer {
    let session = state.reading();
    let (at, middle) = window_of(session.as_ref());
    let command = crate::commands::resolve(name, args, &at, middle).map_err(|why| match why {
        crate::commands::CommandRefused::Unknown => ApiError::not_found(format!("no command `{name}`")),
        crate::commands::CommandRefused::BadArguments => {
            ApiError::bad(format!("`{name}` was given arguments it can't take"))
        }
    })?;
    let plugins = state.shared.plugins.upgrade().ok_or_else(|| ApiError::refused("the app is closing"))?;
    plugins.queue_command(command);
    mark(state);
    Ok(json!({ "queued": true }))
}

fn commands_run(state: &HostState, args: &Value) -> Answer {
    let name = text(args, "name")?;
    let given = arg(args, "args").cloned().unwrap_or(Value::Null);
    if name.contains(':') {
        let plugins = state.shared.plugins.upgrade().ok_or_else(|| ApiError::refused("the app is closing"))?;
        return if plugins.run_plugin_command(name, given) {
            Ok(json!({ "queued": true }))
        } else {
            Err(ApiError::not_found(format!("no plugin that's on has the command `{name}`")))
        };
    }
    run_app_command(state, name, &given)
}

fn commands_register(state: &HostState, args: &Value) -> Answer {
    let name = text(args, "name")?;
    if !own_name(name) {
        return Err(ApiError::bad("a command's name is lowercase letters, digits, - and _"));
    }
    let label = labelled(args, "label", 60)?;
    let group = match opt_text(args, "group")? {
        Some(group) if plain(group, 40) => group.to_owned(),
        Some(_) => return Err(ApiError::bad("`group` isn't plain words")),
        None => "Plugins".to_owned(),
    };
    let full = format!("{}:{name}", state.shared.id);
    {
        let mut registry = state.shared.registry();
        registry.commands.retain(|c| c.name != full);
        registry.commands.push(OwnCommand { name: full.clone(), label, group });
    }
    mark(state);
    Ok(json!({ "name": full }))
}

fn document_info(state: &HostState) -> Answer {
    let Some(session) = state.reading() else { return Ok(json!({ "open": false })) };
    let info = session.info();
    Ok(json!({ "open": true, "width": info.width, "height": info.height, "dpi": info.dpi, "revision": info.revision }))
}

fn layers_list(state: &HostState) -> Answer {
    let session = state.reading().ok_or_else(ApiError::no_document)?;
    let layers: Vec<Value> = session
        .layers()
        .into_iter()
        .map(|l| {
            let kind = match l.kind {
                crate::layers::LayerType::Paint if l.text => "text",
                crate::layers::LayerType::Paint if l.plugin_kind.is_some() => "plugin",
                crate::layers::LayerType::Paint => "paint",
                crate::layers::LayerType::Group => "group",
                crate::layers::LayerType::Mask => "mask",
            };
            json!({
                "id": l.id, "name": l.name, "kind": kind, "visible": l.visible, "opacity": l.opacity,
                "blend": l.blend, "alpha_lock": l.alpha_lock, "clipped": l.clipped, "locked": l.locked,
                "current": l.current, "parent": l.parent, "depth": l.depth, "reference": l.reference,
            })
        })
        .collect();
    Ok(Value::Array(layers))
}

fn layer_name(args: &Value) -> Result<Option<String>, ApiError> {
    match opt_text(args, "name")? {
        Some(name) if plain(name, 200) => Ok(Some(name.to_owned())),
        Some(_) => Err(ApiError::bad("`name` isn't plain words")),
        None => Ok(None),
    }
}

fn layers_add(state: &mut HostState, args: &Value) -> Answer {
    let name = layer_name(args)?;
    let session = state.changing().ok_or_else(ApiError::no_document)?;
    let id = session.add_layer_quietly();
    if id == 0 {
        return Err(ApiError::refused("there's no room for another layer"));
    }
    if let Some(name) = name {
        session.rename_layer(id, name);
    }
    Ok(json!({ "id": id }))
}

/// `change` made to layer `args.id`: an answer of whether it did.
fn with_layer(state: &mut HostState, args: &Value, change: impl FnOnce(&CanvasSession, u64) -> bool) -> Answer {
    let id = whole(args, "id")?;
    let session = state.changing().ok_or_else(ApiError::no_document)?;
    if !session.layers().iter().any(|l| l.id == id) {
        return Err(ApiError::not_found("no such layer"));
    }
    Ok(json!({ "done": change(&session, id) }))
}

fn layers_set(state: &mut HostState, args: &Value) -> Answer {
    let id = whole(args, "id")?;
    let name = layer_name(args)?;
    let opacity = opt_number(args, "opacity")?;
    let blend = arg(args, "blend")
        .map(|b| {
            b.as_u64()
                .and_then(|b| u32::try_from(b).ok())
                .ok_or_else(|| ApiError::bad("`blend` is a blend mode's number"))
        })
        .transpose()?;
    let (visible, alpha_lock, clipped, locked) =
        (flag(args, "visible")?, flag(args, "alpha_lock")?, flag(args, "clipped")?, flag(args, "locked")?);
    let session = state.changing().ok_or_else(ApiError::no_document)?;
    if !session.layers().iter().any(|l| l.id == id) {
        return Err(ApiError::not_found("no such layer"));
    }
    if let Some(name) = name {
        session.rename_layer(id, name);
    }
    if let Some(opacity) = opacity {
        session.set_layer_opacity(id, opacity.clamp(0.0, 1.0) as f32, true);
    }
    if let Some(blend) = blend {
        session.set_layer_blend(id, blend);
    }
    if let Some(on) = visible {
        session.set_layer_visible(id, on);
    }
    if let Some(on) = alpha_lock {
        session.set_layer_alpha_lock(id, on);
    }
    if let Some(on) = clipped {
        session.set_layer_clipped(id, on);
    }
    if let Some(on) = locked {
        session.set_layer_locked(id, on);
    }
    Ok(json!({}))
}

fn selection_set_rect(state: &mut HostState, args: &Value) -> Answer {
    use procraft_engine::geom::Vec2;
    use procraft_engine::selection::Mask;
    let (x, y, w, h) = (number(args, "x")?, number(args, "y")?, number(args, "w")?, number(args, "h")?);
    if w <= 0.0 || h <= 0.0 {
        return Err(ApiError::bad("a rectangle has a width and a height"));
    }
    let ellipse = flag(args, "ellipse")?.unwrap_or(false);
    let session = state.changing().ok_or_else(ApiError::no_document)?;
    let info = session.info();
    let (x, y, w, h) = (x as f32, y as f32, w as f32, h as f32);
    let mask = if ellipse {
        let (cx, cy, rx, ry) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
        let points: Vec<Vec2> = (0..256)
            .map(|i| {
                let t = i as f32 / 256.0 * std::f32::consts::TAU;
                Vec2::new(cx + rx * t.cos(), cy + ry * t.sin())
            })
            .collect();
        Mask::polygon(info.width, info.height, &points)
    } else {
        Mask::rect(info.width, info.height, Vec2::new(x, y), Vec2::new(x + w, y + h))
    };
    session.plugin_set_selection(Some(mask));
    Ok(json!({}))
}

fn ui_menu_item(state: &HostState, args: &Value) -> Answer {
    let id = text(args, "id")?;
    if !valid_key(id) {
        return Err(ApiError::bad("a menu item's id is lowercase letters, digits and _"));
    }
    let label = labelled(args, "label", 40)?;
    let command = text(args, "command")?;
    if command.is_empty() || command.len() > 200 {
        return Err(ApiError::bad("`command` names a command"));
    }
    let place = match opt_text(args, "place")? {
        None => PluginPlace::Card,
        Some(name) => PluginPlace::named(name).ok_or_else(|| ApiError::bad(format!("no place `{name}`")))?,
    };
    let key = format!("{}.{id}", state.shared.id);
    // its own command by its name alone, or anyone's by its whole name
    let command = if command.contains(':') || crate::commands::is_app_command(command) {
        command.to_owned()
    } else {
        format!("{}:{command}", state.shared.id)
    };
    {
        let mut registry = state.shared.registry();
        let item = MenuItem { action: PluginAction { key: key.clone(), label, place }, command };
        match registry.menu_items.iter_mut().find(|m| m.action.key == key) {
            Some(was) => *was = item,
            None => registry.menu_items.push(item),
        }
    }
    mark(state);
    Ok(json!({ "key": key }))
}

fn ui_show_panel(state: &HostState, args: &Value) -> Answer {
    let id = text(args, "id")?;
    if !own_name(id) {
        return Err(ApiError::bad("a panel's id is lowercase letters, digits, - and _"));
    }
    let title = text(args, "title")?;
    let rows = arg(args, "rows").and_then(Value::as_array).ok_or_else(|| ApiError::bad("`rows` is a list"))?;
    let ring = flag(args, "ring")?.unwrap_or(false);
    // each row's key kept here, the rest drawn as version 1's panels are
    let mut keys = Vec::with_capacity(rows.len());
    let mut plain_rows = Vec::with_capacity(rows.len());
    for row in rows {
        let mut row = row.as_object().cloned().ok_or_else(|| ApiError::bad("a row is an object"))?;
        let key = match row.remove("key") {
            None | Some(Value::Null) => None,
            Some(Value::String(key)) if own_name(&key) => Some(key),
            Some(_) => return Err(ApiError::bad("a row's key is lowercase letters, digits, - and _")),
        };
        keys.push(key);
        plain_rows.push(Value::Object(row));
    }
    let described = json!({ "title": title, "rows": plain_rows, "ring": ring }).to_string();
    let session = state.reading();
    let brush = |key: i64| session.as_ref().and_then(|s| s.plugin_brush(key));
    let mut shows = crate::plugin_panel::read_panel_with(&described, &brush, &|_| None)
        .ok_or_else(|| ApiError::bad("the panel doesn't hold up: see the rows a panel may have"))?;
    {
        let mut registry = state.shared.registry();
        shows.at = if ring { registry.at } else { None };
        registry.panel = Some(ShownPanel { id: id.to_owned(), keys, shows });
    }
    if let Some(plugins) = state.shared.plugins.upgrade() {
        plugins.claim_panel(&state.shared);
    }
    mark(state);
    Ok(json!({ "shown": true }))
}

/// A setting's value as a plugin is told it: a switch true or false, a slider its number.
pub(crate) fn setting_value(control: &PluginControl) -> Value {
    match control {
        PluginControl::Switch { control } => json!(control.on),
        PluginControl::Slider { control } => json!(control.value),
        // (a folder: whether one is chosen; the plugin reaches it through `files.*` by its key)
        PluginControl::Folder { control } => json!(control.location.is_some()),
        _ => Value::Null,
    }
}

fn ui_settings(state: &HostState, args: &Value) -> Answer {
    let rows = arg(args, "rows").and_then(Value::as_array).ok_or_else(|| ApiError::bad("`rows` is a list"))?;
    if rows.len() > 32 {
        return Err(ApiError::bad("a plugin has at most 32 settings"));
    }
    let id = &state.shared.id;
    let kept = state.shared.kept.lock().map(|k| k.settings.clone()).unwrap_or_default();
    let mut controls = Vec::with_capacity(rows.len());
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        let short = text(row, "key")?;
        if !seen.insert(short.to_owned()) {
            return Err(ApiError::bad("each setting has a key of its own: lowercase letters, digits and _"));
        }
        controls.push(setting_control(id, row, &kept)?);
    }
    // the rows kept, for its card while it is off
    if let Ok(mut kept) = state.shared.kept.lock()
        && kept.rows != *rows
    {
        kept.rows.clone_from(rows);
        kept.write(state.shared.store.as_deref(), id);
    }
    let doors = {
        let mut registry = state.shared.registry();
        registry.settings = controls;
        registry.doors.clone()
    };
    if !doors.is_empty()
        && let Some(plugins) = state.shared.plugins.upgrade()
    {
        plugins.open_doors(&state.shared, doors).map_err(ApiError::refused)?;
    }
    mark(state);
    Ok(json!({}))
}

/// Plugin `id`'s setting `row` (of `ui.settings`) as its card shows it, at the value `kept` for it if
/// there is one of its kind.
pub(crate) fn setting_control(id: &str, row: &Value, kept: &Map<String, Value>) -> Result<PluginControl, ApiError> {
    let short = text(row, "key")?;
    if !valid_key(short) {
        return Err(ApiError::bad("each setting has a key of its own: lowercase letters, digits and _"));
    }
    let key = format!("{id}.{short}");
    let label = labelled(row, "label", 40)?;
    let was = kept.get(short);
    Ok(match text(row, "type")? {
        "switch" => {
            let starts = flag(row, "value")?.unwrap_or(false);
            let on = was.and_then(Value::as_bool).unwrap_or(starts);
            PluginControl::Switch { control: PluginSwitch { key, label, on, starts } }
        }
        "slider" => {
            let (least, most) = (number(row, "least")?, number(row, "most")?);
            let step = opt_number(row, "step")?.unwrap_or(1.0);
            if least >= most || step <= 0.0 || (most - least) / step > 100_000.0 {
                return Err(ApiError::bad("a slider runs from `least` to `most` in steps"));
            }
            let unit = opt_text(row, "unit")?.unwrap_or_default().to_owned();
            if !shows_plainly(&unit, 8) {
                return Err(ApiError::bad("`unit` is a few plain characters"));
            }
            // shown as its value times this (a share as a percentage), 1 to 1000
            let shown_times = opt_number(row, "shown_times")?.unwrap_or(1.0);
            if !(1.0..=1000.0).contains(&shown_times) {
                return Err(ApiError::bad("`shown_times` is 1 to 1000"));
            }
            // a word shown in place of its least value ("None")
            let at_least = match opt_text(row, "least_label")? {
                Some(words) if plain(words, 20) => Some(words.to_owned()),
                Some(_) => return Err(ApiError::bad("`least_label` is a word or two")),
                None => None,
            };
            let mut slider = PluginSlider {
                key,
                label,
                least: least as f32,
                most: most as f32,
                step: step as f32,
                value: 0.0,
                starts: 0.0,
                shown_times: shown_times as f32,
                unit,
                at_least,
                names: Vec::new(),
                live: false,
            };
            slider.starts = slider.stepped(opt_number(row, "value")?.unwrap_or(least) as f32);
            let value = was.and_then(Value::as_f64).map_or(slider.starts, |v| slider.stepped(v as f32));
            slider.value = value;
            PluginControl::Slider { control: slider }
        }
        other => return Err(ApiError::bad(format!("no kind of setting `{other}`: switch or slider"))),
    })
}

/// `value` set for plugin `id`'s setting `key` while it is off, as [`set_setting`] sets one while it
/// runs: kept in `store` for it, to read as it next starts. The value it is set to; none if it isn't
/// one of its settings or not of its kind.
pub(crate) fn set_kept_setting(store: Option<&Path>, id: &str, key: &str, value: Value) -> Option<Value> {
    let short = key.strip_prefix(id)?.strip_prefix('.')?;
    let mut kept = Kept::read(store, id);
    let row = kept.rows.iter().find(|row| row.get("key").and_then(Value::as_str) == Some(short))?.clone();
    let mut control = setting_control(id, &row, &kept.settings).ok()?;
    match (&mut control, &value) {
        (PluginControl::Switch { control }, Value::Bool(on)) => control.on = *on,
        (PluginControl::Slider { control }, Value::Number(n)) => {
            control.value = control.stepped(n.as_f64().unwrap_or(f64::from(control.value)) as f32);
        }
        _ => return None,
    }
    let set = setting_value(&control);
    kept.settings.insert(short.to_owned(), set.clone());
    kept.write(store, id).then_some(set)
}

/// A setting of plugin `shared` set from its card (kept under `key`): kept, and the plugin told.
/// The value it is set to; none if it isn't one of its settings.
pub(crate) fn set_setting(shared: &HostShared, key: &str, value: Value) -> Option<Value> {
    let set = {
        let mut registry = shared.registry();
        let control = registry.settings.iter_mut().find(|c| c.key() == key)?;
        match (control, &value) {
            (PluginControl::Switch { control }, Value::Bool(on)) => control.on = *on,
            (PluginControl::Slider { control }, Value::Number(n)) => {
                control.value = control.stepped(n.as_f64().unwrap_or(f64::from(control.value)) as f32);
            }
            _ => return None,
        }
        let control = registry.settings.iter().find(|c| c.key() == key)?;
        setting_value(control)
    };
    let short = key.rsplit('.').next().unwrap_or_default().to_owned();
    if let Ok(mut kept) = shared.kept.lock() {
        kept.settings.insert(short.clone(), set.clone());
        kept.write(shared.store.as_deref(), &shared.id);
    }
    // its doors told it, by its place among the settings, as version 1's controls are
    let told = {
        let registry = shared.registry();
        let at = registry.settings.iter().position(|c| c.key() == key).filter(|_| !registry.doors.is_empty());
        at.and_then(|at| Some((at, registry.settings.get(at)?.number())))
    };
    if let (Some((at, number)), Some(plugins)) = (told, shared.plugins.upgrade()) {
        plugins.tell_doors(&shared.id, at, number);
    }
    shared.post(json!({ "type": "setting", "key": short, "value": set }));
    Some(set)
}

fn storage_change(state: &HostState, method: &str, args: &Value) -> Answer {
    let key = text(args, "key")?;
    if key.is_empty() || key.len() > 200 {
        return Err(ApiError::bad("`key` is 1 to 200 characters"));
    }
    let Ok(mut kept) = state.shared.kept.lock() else { return Err(ApiError::refused("storage is unavailable")) };
    let before = kept.storage.get(key).cloned();
    if method == "storage.set" {
        kept.storage.insert(key.to_owned(), arg(args, "value").cloned().unwrap_or(Value::Null));
    } else {
        kept.storage.remove(key);
    }
    if kept.bytes().len() > MOST_KEPT {
        match before {
            Some(was) => kept.storage.insert(key.to_owned(), was),
            None => kept.storage.remove(key),
        };
        return Err(ApiError::new("too_big", "a plugin stores at most 1 MiB"));
    }
    if !kept.write(state.shared.store.as_deref(), &state.shared.id) {
        return Err(ApiError::refused("it couldn't be kept"));
    }
    Ok(json!({}))
}

/// `call` made, its time not counted against the message's: the app's own work (a document
/// opened and written out, a folder of another app's reached) is no mistake of the plugin's.
fn not_counted(state: &mut HostState, call: impl FnOnce(&HostState) -> Answer) -> Answer {
    let started = std::time::Instant::now();
    let answer = call(state);
    state.not_counted(started.elapsed());
    answer
}

/// What the shared host's file methods need of this app for plugin `state`: its folders granted,
/// the app's way into them, its own folder and a scratch one beside it; `f` given them.
fn with_folders(state: &HostState, f: impl FnOnce(&craft_plugin_host::folders::FolderCall<'_>) -> Answer) -> Answer {
    let plugins = state.shared.plugins.upgrade().ok_or_else(|| ApiError::refused("the app is closing"))?;
    let store = state.shared.store.as_deref().ok_or_else(|| ApiError::unsupported("no plugin folder"))?;
    let grants = plugins.folder_grants(&state.shared.id);
    let access = plugins.folder_access().map(crate::folders::HostAccess);
    let scratch = store.join(&state.shared.id).join("passing");
    let data = data_folder(store, &state.shared.id);
    let at = craft_plugin_host::folders::FolderCall {
        grants: &grants,
        access: access.as_ref().map(|a| a as &dyn craft_plugin_host::folders::FolderAccess),
        scratch: &scratch,
        data: Some(data.as_path()),
        storage: &AppStorage,
    };
    f(&at)
}

/// `method` on a folder granted to the plugin (a `folder` control on its card, by its key), or a
/// file copied between its folders: through the shared host, and the app's way into folders.
fn folder_call(state: &HostState, method: &str, args: &Value) -> Answer {
    with_folders(state, |at| {
        craft_plugin_host::folders::call(method, args, at).map_err(|e| ApiError::new(e.code, e.message))
    })
}

/// `method` on the artworks (`gallery.list`, `document.export`, `gallery.import`): through the
/// shared host, the artworks as `documents.rs` reaches them.
fn documents_call(state: &HostState, method: &str, args: &Value) -> Answer {
    let plugins = state.shared.plugins.upgrade().ok_or_else(|| ApiError::refused("the app is closing"))?;
    let folders = plugins.folders();
    let documents = crate::documents::AppDocuments { folders: &folders, open: state.shared.artwork() };
    with_folders(state, |at| {
        craft_plugin_host::documents::call(method, args, Some(&documents), at)
            .map_err(|e| ApiError::new(e.code, e.message))
    })
}

/// Where `args.path` is in the plugin's own folder: never out of it.
fn data_path(state: &HostState, args: &Value) -> Result<PathBuf, ApiError> {
    let path = text(args, "path")?;
    if !safe_path(path) {
        return Err(ApiError::bad("a path is plain names, `/` between them, inside the plugin's folder"));
    }
    let store = state.shared.store.as_deref().ok_or_else(|| ApiError::unsupported("no plugin folder"))?;
    Ok(data_folder(store, &state.shared.id).join(path))
}

fn files_list(state: &HostState, args: &Value) -> Answer {
    let store = state.shared.store.as_deref().ok_or_else(|| ApiError::unsupported("no plugin folder"))?;
    let folder = match opt_text(args, "path")? {
        Some(path) if safe_path(path) => data_folder(store, &state.shared.id).join(path),
        Some(_) => return Err(ApiError::bad("a path is plain names inside the plugin's folder")),
        None => data_folder(store, &state.shared.id),
    };
    let mut listed = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&folder) {
        for entry in entries.flatten().take(MOST_LISTED) {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
            // (what is being written beside a file)
            if name.starts_with('.') {
                continue;
            }
            let meta = entry.metadata().ok();
            listed.push(json!({
                "name": name,
                "folder": meta.as_ref().is_some_and(std::fs::Metadata::is_dir),
                "size": meta.map_or(0, |m| m.len()),
            }));
        }
    }
    Ok(Value::Array(listed))
}

fn http_request(state: &HostState, args: &Value) -> Answer {
    let url = text(args, "url")?;
    if !(url.starts_with("https://") || url.starts_with("http://")) || url.len() > 8192 {
        return Err(ApiError::bad("`url` is an http or https address"));
    }
    let method = opt_text(args, "method")?.unwrap_or("GET").to_ascii_uppercase();
    if !matches!(method.as_str(), "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS") {
        return Err(ApiError::bad("no such method"));
    }
    let headers: Vec<crate::plugins::PluginHeader> = match arg(args, "headers") {
        None => Vec::new(),
        Some(Value::Object(headers)) => headers
            .iter()
            .map(|(name, value)| {
                value
                    .as_str()
                    .map(|v| crate::plugins::PluginHeader { name: name.clone(), value: v.to_owned() })
                    .ok_or_else(|| ApiError::bad("a header's value is text"))
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(ApiError::bad("`headers` is an object")),
    };
    let body = match opt_text(args, "body")? {
        Some(body) => unbase64(body).ok_or_else(|| ApiError::bad("`body` is base64"))?,
        None => Vec::new(),
    };
    if body.len() > MOST_FILE {
        return Err(ApiError::new("too_big", "the body is too big"));
    }
    let platform = state
        .shared
        .plugins
        .upgrade()
        .and_then(|p| p.platform())
        .ok_or_else(|| ApiError::unsupported("this app can't make requests for plugins yet"))?;
    let request = state.shared.number();
    let asked = crate::plugins::PluginRequest { method, url: url.to_owned(), headers, body };
    let shared = Arc::downgrade(&state.shared);
    let spawned = std::thread::Builder::new().name("plugin request".into()).spawn(move || {
        let answer = platform.fetch(asked);
        let Some(shared) = shared.upgrade() else { return };
        let headers: Map<String, Value> =
            answer.headers.into_iter().map(|h| (h.name.to_ascii_lowercase(), Value::String(h.value))).collect();
        let mut message = json!({
            "type": "http", "request": request, "status": answer.status, "headers": headers,
            "body": base64(&answer.body),
        });
        if let (Some(error), Some(m)) = (answer.error, message.as_object_mut()) {
            m.insert("error".into(), Value::String(error));
        }
        shared.post(message);
    });
    spawned.map_err(|_| ApiError::refused("the request couldn't start"))?;
    Ok(json!({ "request": request }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_goes_there_and_back() {
        for bytes in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar", &[0, 255, 128, 7]] {
            let text = base64(bytes);
            assert_eq!(unbase64(&text).unwrap(), bytes, "{text}");
        }
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(unbase64("Zm9v YmE=").unwrap(), b"fooba");
        assert!(unbase64("Zm9v*").is_none());
    }

    /// The functions the language-neutral description (docs/plugins/procraft-plugin.wit) gives
    /// through `call`, as methods: `interface.function`, in snake_case.
    fn described() -> Vec<String> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/plugins/procraft-plugin.wit");
        let text = std::fs::read_to_string(path).unwrap();
        let mut methods = Vec::new();
        let mut interface = String::new();
        for line in text.lines().map(str::trim) {
            if let Some(name) = line.strip_prefix("interface ").and_then(|l| l.strip_suffix(" {")) {
                interface = name.to_owned();
            } else if let Some((name, _)) = line.split_once(": func(") {
                // its own core functions, and what the plugin exports, aren't methods
                if !matches!(interface.as_str(), "pixels" | "masks" | "guest") {
                    methods.push(format!("{interface}.{}", name.trim_start_matches('%').replace('-', "_")));
                }
            }
        }
        methods
    }

    #[test]
    fn every_method_the_interface_describes_is_one_the_app_answers() {
        let methods = described();
        assert!(methods.len() > 40, "{methods:?}");
        let mut state = crate::plugin_host::tests::state();
        for method in &methods {
            if let Err(e) = call(&mut state, method, Value::Null) {
                assert_ne!(e.code, "unknown_method", "{method} is described but the app doesn't answer it");
            }
        }
        assert_eq!(call(&mut state, "layers.explode", Value::Null).unwrap_err().code, "unknown_method");
    }

    #[test]
    fn own_names_are_plain() {
        assert!(own_name("add-grid") && own_name("a_1"));
        assert!(!own_name("Add") && !own_name("1a") && !own_name("a.b") && !own_name("") && !own_name(&"a".repeat(41)));
    }

    #[test]
    fn what_a_plugin_stores_is_kept_whole_and_read_again() {
        let dir = std::env::temp_dir().join(format!("procraft-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut kept = Kept::default();
        kept.storage.insert("count".into(), json!(3));
        kept.settings.insert("spacing".into(), json!(24.0));
        assert!(kept.write(Some(&dir), "jane.grid"));
        let read = Kept::read(Some(&dir), "jane.grid");
        assert_eq!(read.storage.get("count"), Some(&json!(3)));
        assert_eq!(read.settings.get("spacing"), Some(&json!(24.0)));
        // nothing left beside it
        let names: Vec<String> = std::fs::read_dir(dir.join("jane.grid"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, ["storage.json"]);
        // a file that doesn't read is nothing kept
        std::fs::write(dir.join("jane.grid").join("storage.json"), b"{").unwrap();
        assert!(Kept::read(Some(&dir), "jane.grid").storage.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
