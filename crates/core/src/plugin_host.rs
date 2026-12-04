//! A version 2 plugin running (`docs/plugins/v2.md`): its WebAssembly module, built against
//! `procraft@1`, on a thread of its own with a queue of messages. Everything that reaches it is a
//! message (a command it registered being run, an event, a touch on its panel, a timer, an answer
//! from the network), taken one at a time, so no plugin ever holds up the interface, the pen or
//! another plugin. Whatever it changes in the artwork while one message runs is one step undo takes
//! back.
//!
//! A plugin has full trust: it may call the whole API (`plugin_api.rs`). Its limits only catch
//! mistakes: a message runs for at most [`MOST_MESSAGE_TIME`], and its memory is capped. One that
//! traps or runs over is switched off and says why, as version 1's are.
//!
//! The module is built against the first interface (`craft@1`, or `procraft@1`, the same:
//! [`craft_plugin_host::abi`]): it exports `memory`, `craft_alloc(len: i32) -> i32` (where the app
//! may write `len` bytes), `craft_start() -> i32` (once, as it's turned on: 0 for started) and
//! `craft_message(at: i32, len: i32) -> i32` (a message, JSON text), and may export `craft_stop()`
//! (or the same under `procraft_`), and imports only the interface's functions.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use craft_plugin_host::runtime::{
    self, Budget, Caller, Engine, ErrorKind, Extern, Linker, Memory, Module, Store, StoreLimitsBuilder, TypedFunc,
    WasmParams, WasmResults,
};
use serde_json::{Value, json};

use crate::CanvasSession;
use crate::plugin_commands::OwnedPluginStep;
use crate::plugin_run::Stop;
use crate::plugins::{PluginAction, PluginControl, Plugins};

const MEMORY: &str = craft_plugin_host::abi::MEMORY;

/// The most memory a plugin may have.
const MOST_MEMORY: usize = 512 << 20;
const MOST_TABLE: usize = 100_000;
/// What starting may spend, and a message: the interpreter's steps, in slices, for at most so long.
const START_FUEL: u64 = 4_000_000_000;
const MESSAGE_FUEL: u64 = 4_000_000_000;
pub(crate) const MOST_MESSAGE_TIME: Duration = Duration::from_secs(20);
/// The longest a plugin's change waits for a stroke being drawn to end, before it goes ahead.
const MOST_PEN_WAIT: Duration = Duration::from_secs(120);
const STOP_FUEL: u64 = 20_000_000;
const FUEL_SLICE: u64 = 100_000_000;
/// The most bytes of a method's name, its arguments and a reply.
const MOST_METHOD: usize = 128;
const MOST_ARGS: usize = 64 << 20;
pub(crate) const MOST_REPLY: usize = 64 << 20;
/// The most messages waiting: past it, the oldest event goes (commands and answers never do).
const MOST_WAITING: usize = 1024;
/// The most pixels one read or write moves.
const MOST_PIXELS: u64 = 4096 * 4096;

/// Whether `bytes` is a module a version 2 plugin can be: valid, importing only the interface's
/// functions with their types (under any of its names), and exporting what it must. Nothing in it
/// runs. (The app reads plugin files through the shared host, which checks this.)
#[cfg(test)]
pub(crate) fn can_load(bytes: &[u8]) -> bool {
    craft_plugin_host::abi::can_load(bytes).is_some()
}

/// `run`, a panic in the interpreter or in our code counting as a crash of the plugin.
fn guarded<T>(run: impl FnOnce() -> Result<T, Stop>) -> Result<T, Stop> {
    catch_unwind(AssertUnwindSafe(run)).unwrap_or(Err(Stop::Crashed))
}

fn engine() -> Engine {
    craft_plugin_host::abi::engine()
}

fn stop_of(error: &runtime::Error) -> Stop {
    match error.kind() {
        ErrorKind::OutOfFuel | ErrorKind::OutOfTime => Stop::TooSlow,
        ErrorKind::Cancelled => Stop::Cancelled,
        // its imports checked before, all that can keep one from starting is the caps
        ErrorKind::Memory | ErrorKind::Instantiation => Stop::Memory,
        _ => Stop::Crashed,
    }
}

/// What a plugin can be told of as it happens, if it subscribed (`events.subscribe`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PluginEvent {
    StrokeEnd,
    LayerAdd,
    LayerChange,
    DocumentOpen,
    DocumentSave,
    ColourChange,
    ToolChange,
}

impl PluginEvent {
    const ALL: [PluginEvent; 7] = [
        PluginEvent::StrokeEnd,
        PluginEvent::LayerAdd,
        PluginEvent::LayerChange,
        PluginEvent::DocumentOpen,
        PluginEvent::DocumentSave,
        PluginEvent::ColourChange,
        PluginEvent::ToolChange,
    ];

    /// Its name, as a plugin subscribes to it and is told it. Never changed.
    pub(crate) fn name(self) -> &'static str {
        match self {
            PluginEvent::StrokeEnd => "stroke.end",
            PluginEvent::LayerAdd => "layer.add",
            PluginEvent::LayerChange => "layer.change",
            PluginEvent::DocumentOpen => "document.open",
            PluginEvent::DocumentSave => "document.save",
            PluginEvent::ColourChange => "colour.change",
            PluginEvent::ToolChange => "tool.change",
        }
    }

    pub(crate) fn named(name: &str) -> Option<PluginEvent> {
        PluginEvent::ALL.into_iter().find(|e| e.name() == name)
    }

    pub(crate) fn bit(self) -> u64 {
        1 << (self as u32)
    }

    /// Whether only the latest of it matters: one waiting is replaced, not added to.
    fn coalesces(self) -> bool {
        matches!(self, PluginEvent::LayerChange | PluginEvent::ColourChange)
    }
}

/// A command a plugin added (`commands.register`): run by name, `<plugin id>:<name>`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OwnCommand {
    pub name: String,
    pub label: String,
    pub group: String,
}

/// A row a plugin put somewhere (`ui.menu_item`): `key` is `<plugin id>.<id>`, as version 1's
/// actions are, and tapping it runs `command`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MenuItem {
    pub action: PluginAction,
    pub command: String,
}

/// The panel a plugin shows (`ui.show_panel`): its id, the key of each row (if it gave one) and the
/// panel as the apps draw it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShownPanel {
    pub id: String,
    pub keys: Vec<Option<String>>,
    pub shows: crate::PluginPanel,
}

/// What a plugin has put in the app: read by the interface's thread, written by the plugin's.
#[derive(Debug, Default)]
pub(crate) struct Registry {
    pub commands: Vec<OwnCommand>,
    pub menu_items: Vec<MenuItem>,
    /// Its settings (`ui.settings`), shown on its card: their keys are `<plugin id>.<key>`.
    pub settings: Vec<PluginControl>,
    pub panel: Option<ShownPanel>,
    /// Where the action that came last came from (a pen's button), window pixels: where a ring
    /// shows.
    pub at: Option<crate::PanelPoint>,
    /// The values of the app's own features it holds (`app.hold`, [`crate::app_values`]), by name.
    pub held: std::collections::BTreeMap<String, serde_json::Value>,
    /// The doors it opened (`doors.open`), in the order it opened them.
    pub doors: Vec<crate::plugin_run::Hook>,
}

/// A timer a plugin set: when it is due, and how often after (none: once).
#[derive(Clone, Copy, Debug)]
struct Timer {
    id: u64,
    due: Instant,
    every: Option<Duration>,
}

#[derive(Default)]
struct Queue {
    /// Each message's text, and the event it is if only the latest of it matters.
    waiting: VecDeque<(Option<PluginEvent>, String)>,
    timers: Vec<Timer>,
}

/// What a running plugin and the app share: who it is, what it has put in the app, its queue.
pub(crate) struct HostShared {
    pub id: String,
    pub version: String,
    /// The plugin folder it is kept in.
    pub store: Option<PathBuf>,
    pub plugins: Weak<Plugins>,
    registry: Mutex<Registry>,
    /// The events it subscribed to, as bits.
    events: AtomicU64,
    queue: Mutex<Queue>,
    ready: Condvar,
    /// Asked to stop: its thread ends after the message it is on, which is cut short.
    stopping: AtomicBool,
    /// It changed something the interface reads (its menu items, settings, panel, the commands it
    /// ran), since the interface was last woken.
    dirty: AtomicBool,
    /// Numbers for its timers and requests.
    next: AtomicU64,
    /// What it stores (`storage.*`) and its settings' values, as kept in `storage.json`.
    pub(crate) kept: Mutex<crate::plugin_api::Kept>,
    /// Its start is done, and it is on a message now.
    started: AtomicBool,
    busy: AtomicBool,
}

impl std::fmt::Debug for HostShared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostShared").field("id", &self.id).finish_non_exhaustive()
    }
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl HostShared {
    pub(crate) fn new(id: String, version: String, store: Option<PathBuf>, plugins: Weak<Plugins>) -> Arc<HostShared> {
        let kept = crate::plugin_api::Kept::read(store.as_deref(), &id);
        Arc::new(HostShared {
            id,
            version,
            store,
            plugins,
            registry: Mutex::new(Registry::default()),
            events: AtomicU64::new(0),
            queue: Mutex::new(Queue::default()),
            ready: Condvar::new(),
            stopping: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            next: AtomicU64::new(1),
            kept: Mutex::new(kept),
            started: AtomicBool::new(false),
            busy: AtomicBool::new(false),
        })
    }

    /// Whether it started, and has no message waiting or on: what it does as it starts, or for
    /// what was posted to it, is done.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn idle(&self) -> bool {
        // what is on and what waits, read together under the queue's lock: the plugin's thread
        // takes a message and says it is on it under that lock, so a message taken between reading
        // one and the other can't read as neither
        let queue = locked(&self.queue);
        self.started.load(Ordering::Acquire) && !self.busy.load(Ordering::Acquire) && queue.waiting.is_empty()
    }

    pub(crate) fn registry(&self) -> MutexGuard<'_, Registry> {
        locked(&self.registry)
    }

    /// A number of its own, for a timer or a request.
    pub(crate) fn number(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }

    pub(crate) fn events(&self) -> u64 {
        self.events.load(Ordering::Relaxed)
    }

    pub(crate) fn set_events(&self, bits: u64) {
        self.events.store(bits, Ordering::Relaxed);
    }

    pub(crate) fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Relaxed)
    }

    /// Asks it to stop: it ends after the message it is on, which is cut short.
    pub(crate) fn stop(&self) {
        self.stopping.store(true, Ordering::Relaxed);
        let _queue = locked(&self.queue);
        self.ready.notify_all();
    }

    /// `message` for it to take in turn. Past [`MOST_WAITING`] waiting, the oldest event goes.
    pub(crate) fn post(&self, message: Value) {
        self.post_as(None, message);
    }

    fn post_as(&self, event: Option<PluginEvent>, message: Value) {
        if self.stopping() {
            return;
        }
        let text = message.to_string();
        let mut queue = locked(&self.queue);
        // only the latest of some matters
        if let Some(event) = event.filter(|e| e.coalesces())
            && let Some(waiting) = queue.waiting.iter_mut().find(|(e, _)| *e == Some(event))
        {
            waiting.1 = text;
            return;
        }
        if queue.waiting.len() >= MOST_WAITING {
            match queue.waiting.iter().position(|(e, _)| e.is_some()) {
                Some(oldest) => {
                    queue.waiting.remove(oldest);
                }
                None if event.is_some() => return,
                None => {}
            }
        }
        queue.waiting.push_back((event, text));
        self.ready.notify_all();
    }

    /// `event` happened, with `fields`: told if it subscribed.
    pub(crate) fn post_event(&self, event: PluginEvent, fields: &Value) {
        if self.events() & event.bit() == 0 {
            return;
        }
        let mut message = json!({ "type": "event", "event": event.name() });
        if let (Some(message), Some(fields)) = (message.as_object_mut(), fields.as_object()) {
            for (k, v) in fields {
                message.insert(k.clone(), v.clone());
            }
        }
        self.post_as(Some(event), message);
    }

    /// A timer, due in `after` and then every `every` (none: once): its number.
    pub(crate) fn set_timer(&self, after: Duration, every: Option<Duration>) -> u64 {
        let id = self.number();
        let mut queue = locked(&self.queue);
        queue.timers.push(Timer { id, due: Instant::now() + after, every });
        self.ready.notify_all();
        id
    }

    pub(crate) fn cancel_timer(&self, id: u64) -> bool {
        let mut queue = locked(&self.queue);
        let before = queue.timers.len();
        queue.timers.retain(|t| t.id != id);
        queue.timers.len() != before
    }

    /// The next message, waiting for one (a timer's, when it is due); none once it is to stop.
    fn next_message(&self) -> Option<String> {
        let mut queue = locked(&self.queue);
        loop {
            if self.stopping() {
                return None;
            }
            let now = Instant::now();
            // a timer due goes first
            if let Some(at) = queue.timers.iter().position(|t| t.due <= now) {
                let timer = queue.timers.remove(at);
                if let Some(every) = timer.every {
                    queue.timers.push(Timer { due: now + every, ..timer });
                }
                // (on it from here, under the queue's lock: never idle between)
                self.busy.store(true, Ordering::Release);
                return Some(json!({ "type": "timer", "timer": timer.id }).to_string());
            }
            if let Some((_, text)) = queue.waiting.pop_front() {
                self.busy.store(true, Ordering::Release);
                return Some(text);
            }
            let wait = queue.timers.iter().map(|t| t.due.saturating_duration_since(now)).min();
            queue = match wait {
                Some(wait) => self.ready.wait_timeout(queue, wait).map_or_else(|e| e.into_inner().0, |(q, _)| q),
                None => self.ready.wait(queue).unwrap_or_else(std::sync::PoisonError::into_inner),
            };
        }
    }

    /// The artwork open, if there is one.
    pub(crate) fn artwork(&self) -> Option<Arc<CanvasSession>> {
        self.plugins.upgrade()?.open_artwork()
    }

    /// The interface woken to read what it changed, if it changed anything.
    fn wake_if_dirty(&self) {
        if self.dirty.swap(false, Ordering::Relaxed)
            && let Some(plugins) = self.plugins.upgrade()
        {
            plugins.wake();
        }
    }
}

/// What a plugin's module reaches while it runs.
pub(crate) struct HostState {
    pub(crate) shared: Arc<HostShared>,
    /// The reply to its last call, until it takes it.
    reply: Vec<u8>,
    /// The step what it changes in the artwork goes into, from its first change in a message.
    step: Option<OwnedPluginStep>,
    /// How long this message waited for a stroke being drawn to end: not counted against its time.
    waited: Duration,
}

impl HostState {
    /// The artwork open, its changes from now on one step with the rest of this message's: for a
    /// call about to change it. A stroke being drawn ends as the pen lifts, never cut short by a
    /// plugin: its first change waits for the pen (and that wait isn't counted against its time).
    pub(crate) fn changing(&mut self) -> Option<Arc<CanvasSession>> {
        if let Some(step) = &self.step {
            return Some(Arc::clone(step.session()));
        }
        let session = self.shared.artwork()?;
        let shared = Arc::clone(&self.shared);
        let (step, waited) =
            OwnedPluginStep::begin_after_pen(Arc::clone(&session), MOST_PEN_WAIT, || shared.stopping());
        self.waited += waited;
        self.step = Some(step);
        Some(session)
    }

    /// The artwork open, to read.
    pub(crate) fn reading(&self) -> Option<Arc<CanvasSession>> {
        match &self.step {
            Some(step) => Some(Arc::clone(step.session())),
            None => self.shared.artwork(),
        }
    }
}

/// The module's exports the app calls.
struct Calls {
    alloc: TypedFunc<i32, i32>,
    message: TypedFunc<(i32, i32), i32>,
    stop: Option<TypedFunc<(), ()>>,
    memory: Memory,
}

/// A plugin's module, started.
struct Running {
    store: Store<HostState>,
    calls: Calls,
}

/// `func` called with `params` on `left` steps, in slices, until `until` (put off by the time it
/// waited for the pen); cut short once the plugin is asked to stop.
fn long_call<P: WasmParams, R: WasmResults>(
    store: &mut Store<HostState>,
    func: &TypedFunc<P, R>,
    params: P,
    left: &mut u64,
    until: Instant,
) -> Result<R, Stop> {
    let budget = Budget {
        left,
        slice: FUEL_SLICE,
        until,
        later: |state: &HostState| state.waited,
        cancelled: |state: &HostState| state.shared.stopping(),
    };
    func.call_sliced(store, params, budget).map_err(|e| stop_of(&e))
}

fn memory_of(caller: &Caller<'_, HostState>) -> Option<Memory> {
    caller.get_export(MEMORY).and_then(Extern::into_memory)
}

/// `len` bytes of the module's memory from `at`, at most `most`.
fn read_bytes(caller: &Caller<'_, HostState>, at: i32, len: i32, most: usize) -> Option<Vec<u8>> {
    let len = usize::try_from(len).ok().filter(|&n| n <= most)?;
    let at = usize::try_from(at).ok()?;
    let memory = memory_of(caller)?;
    let mut bytes = vec![0_u8; len];
    memory.read(caller, at, &mut bytes).ok()?;
    Some(bytes)
}

fn write_bytes(caller: &mut Caller<'_, HostState>, at: i32, bytes: &[u8]) -> bool {
    let (Some(memory), Ok(at)) = (memory_of(caller), usize::try_from(at)) else { return false };
    memory.write(caller, at, bytes).is_ok()
}

/// The rectangle (`x`, `y`, `w` × `h`) if it is wholly on a canvas `size` big and not too many
/// pixels; with its pixel count.
fn rect_on(size: (u32, u32), x: i32, y: i32, w: i32, h: i32) -> Option<(procraft_engine::geom::IRect, usize)> {
    let (rect, bytes) = crate::plugin_commands::rect_on(size, x, y, w, h)?;
    (u64::try_from(bytes / 4).ok()? <= MOST_PIXELS).then_some((rect, bytes / 4))
}

/// `procraft@1`'s functions as the copy of a plugin's code its doors go through has them: a door
/// is called on the app's own paths (a pen's sample, a stroke, a key), so it reaches nothing of the
/// app's. A method answers the error `refused`, the pixel and mask doors nothing; it may write to
/// the log.
pub(crate) fn link_door(linker: &mut Linker<crate::plugin_commands::Host>) -> Result<(), runtime::Error> {
    for family in craft_plugin_host::format::FAMILIES {
        link_door_as(linker, &craft_plugin_host::format::interface(family, craft_plugin_host::abi::API))?;
    }
    Ok(())
}

fn link_door_as(linker: &mut Linker<crate::plugin_commands::Host>, interface: &str) -> Result<(), runtime::Error> {
    type DoorCaller<'a> = Caller<'a, crate::plugin_commands::Host>;
    linker.func_wrap(interface, "call", |_: DoorCaller<'_>, _: i32, _: i32, _: i32, _: i32| -> i32 { -1 })?;
    linker.func_wrap(interface, "reply", |_: DoorCaller<'_>, _: i32| -> i32 { 0 })?;
    linker.func_wrap(
        interface,
        "read_pixels",
        |_: DoorCaller<'_>, _: i64, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { 0 },
    )?;
    linker.func_wrap(
        interface,
        "write_pixels",
        |_: DoorCaller<'_>, _: i64, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { 0 },
    )?;
    linker
        .func_wrap(interface, "read_mask", |_: DoorCaller<'_>, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { 0 })?;
    linker
        .func_wrap(interface, "write_mask", |_: DoorCaller<'_>, _: i32, _: i32, _: i32, _: i32, _: i32| -> i32 { 0 })?;
    linker.func_wrap(interface, "log", |caller: DoorCaller<'_>, level: i32, at: i32, len: i32| {
        let memory = caller.get_export(MEMORY).and_then(Extern::into_memory);
        let (Some(memory), Ok(at), Ok(len)) = (memory, usize::try_from(at), usize::try_from(len)) else { return };
        let mut bytes = vec![0_u8; len.min(4096)];
        if memory.read(&caller, at, &mut bytes).is_err() {
            return;
        }
        let text = String::from_utf8_lossy(&bytes);
        let id = &caller.data().owner;
        match level {
            2 => log::error!("plugin {id} (a door): {text}"),
            1 => log::warn!("plugin {id} (a door): {text}"),
            _ => log::info!("plugin {id} (a door): {text}"),
        }
    })?;
    Ok(())
}

/// The first interface's functions, put in `linker` under each of its names (`craft@1`,
/// `procraft@1`, …): a module imports from one.
fn link_1(linker: &mut Linker<HostState>) -> Result<(), runtime::Error> {
    for family in craft_plugin_host::format::FAMILIES {
        link_1_as(linker, &craft_plugin_host::format::interface(family, craft_plugin_host::abi::API))?;
    }
    Ok(())
}

fn link_1_as(linker: &mut Linker<HostState>, interface: &str) -> Result<(), runtime::Error> {
    linker.func_wrap(
        interface,
        "call",
        |mut caller: Caller<'_, HostState>, method: i32, method_len: i32, args: i32, args_len: i32| -> i32 {
            let name = read_bytes(&caller, method, method_len, MOST_METHOD).and_then(|b| String::from_utf8(b).ok());
            let given = read_bytes(&caller, args, args_len, MOST_ARGS);
            let parsed =
                given.map(|bytes| if bytes.is_empty() { Ok(Value::Null) } else { serde_json::from_slice(&bytes) });
            let answer = match (name, parsed) {
                (Some(name), Some(Ok(args))) => crate::plugin_api::call(caller.data_mut(), &name, args),
                _ => Err(crate::plugin_api::ApiError::bad("the method or its arguments couldn't be read")),
            };
            let (ok, value) = match answer {
                Ok(value) => (true, value),
                Err(error) => (false, error.to_json()),
            };
            let mut bytes = serde_json::to_vec(&value).unwrap_or_default();
            let mut ok = ok;
            if bytes.len() > MOST_REPLY {
                bytes = serde_json::to_vec(&crate::plugin_api::ApiError::too_big().to_json()).unwrap_or_default();
                ok = false;
            }
            let len = i32::try_from(bytes.len()).unwrap_or(0);
            caller.data_mut().reply = bytes;
            if ok { len } else { -len - 1 }
        },
    )?;
    linker.func_wrap(interface, "reply", |mut caller: Caller<'_, HostState>, to: i32| -> i32 {
        let reply = std::mem::take(&mut caller.data_mut().reply);
        i32::from(write_bytes(&mut caller, to, &reply))
    })?;
    linker.func_wrap(
        interface,
        "read_pixels",
        |mut caller: Caller<'_, HostState>, layer: i64, x: i32, y: i32, w: i32, h: i32, to: i32| -> i32 {
            let Some(session) = caller.data().reading() else { return 0 };
            let info = session.info();
            let Some((rect, _)) = rect_on((info.width, info.height), x, y, w, h) else { return 0 };
            let id = procraft_engine::document::LayerId(layer as u64);
            let Some(pixels) = session.shared.lock().layer_part(id, rect) else { return 0 };
            i32::from(write_bytes(&mut caller, to, &pixels))
        },
    )?;
    linker.func_wrap(
        interface,
        "write_pixels",
        |mut caller: Caller<'_, HostState>, layer: i64, x: i32, y: i32, w: i32, h: i32, from: i32| -> i32 {
            let Some(session) = caller.data().reading() else { return 0 };
            let info = session.info();
            let Some((rect, count)) = rect_on((info.width, info.height), x, y, w, h) else { return 0 };
            let Some(part) = read_bytes(&caller, from, i32::try_from(count * 4).unwrap_or(-1), MOST_ARGS) else {
                return 0;
            };
            let Some(session) = caller.data_mut().changing() else { return 0 };
            i32::from(session.plugin_write(layer as u64, rect, part))
        },
    )?;
    linker.func_wrap(
        interface,
        "read_mask",
        |mut caller: Caller<'_, HostState>, x: i32, y: i32, w: i32, h: i32, to: i32| -> i32 {
            let Some(session) = caller.data().reading() else { return 0 };
            let info = session.info();
            let Some((rect, _)) = rect_on((info.width, info.height), x, y, w, h) else { return 0 };
            let part = session.plugin_selection_part(rect);
            i32::from(write_bytes(&mut caller, to, &part))
        },
    )?;
    linker.func_wrap(
        interface,
        "write_mask",
        |mut caller: Caller<'_, HostState>, x: i32, y: i32, w: i32, h: i32, from: i32| -> i32 {
            let Some(session) = caller.data().reading() else { return 0 };
            let info = session.info();
            let Some((rect, count)) = rect_on((info.width, info.height), x, y, w, h) else { return 0 };
            let Some(part) = read_bytes(&caller, from, i32::try_from(count).unwrap_or(-1), MOST_ARGS) else {
                return 0;
            };
            let Some(session) = caller.data_mut().changing() else { return 0 };
            i32::from(session.plugin_write_selection(rect, &part))
        },
    )?;
    linker.func_wrap(interface, "log", |caller: Caller<'_, HostState>, level: i32, at: i32, len: i32| {
        let Some(text) = read_bytes(&caller, at, len, 4096).map(|b| String::from_utf8_lossy(&b).into_owned()) else {
            return;
        };
        let id = &caller.data().shared.id;
        match level {
            2 => log::error!("plugin {id}: {text}"),
            1 => log::warn!("plugin {id}: {text}"),
            _ => log::info!("plugin {id}: {text}"),
        }
    })?;
    Ok(())
}

impl Running {
    /// `bytes` started for `shared`: instantiated, then `procraft_start` called.
    fn start(bytes: &[u8], shared: Arc<HostShared>) -> Result<Running, Stop> {
        use craft_plugin_host::abi::{ALLOC, MESSAGE, START, STOP};
        // the names its exports carry
        let names = craft_plugin_host::abi::can_load(bytes).ok_or(Stop::Damaged)?;
        let module = Module::new(&engine(), bytes).map_err(|_| Stop::Damaged)?;
        let engine = module.engine();
        let limits = StoreLimitsBuilder::new()
            .memory_size(MOST_MEMORY)
            .table_elements(MOST_TABLE)
            .instances(1)
            .memories(1)
            .tables(1)
            .trap_on_grow_failure(true)
            .build();
        let mut store =
            Store::new(engine, HostState { shared, reply: Vec::new(), step: None, waited: Duration::ZERO }, limits);
        store.set_fuel(START_FUEL).map_err(|_| Stop::Damaged)?;
        let mut linker = Linker::new(engine);
        link_1(&mut linker).map_err(|_| Stop::Damaged)?;
        let instance = linker.instantiate_and_start(&mut store, &module).map_err(|e| stop_of(&e))?;
        let calls = Calls {
            alloc: instance.get_typed_func(&mut store, &names.export(ALLOC)).map_err(|_| Stop::Damaged)?,
            message: instance.get_typed_func(&mut store, &names.export(MESSAGE)).map_err(|_| Stop::Damaged)?,
            stop: instance.get_typed_func(&mut store, &names.export(STOP)).ok(),
            memory: instance.get_memory(&mut store, MEMORY).ok_or(Stop::Damaged)?,
        };
        let start: TypedFunc<(), i32> =
            instance.get_typed_func(&mut store, &names.export(START)).map_err(|_| Stop::Damaged)?;
        let mut running = Running { store, calls };
        let mut left = START_FUEL;
        let started = long_call(&mut running.store, &start, (), &mut left, Instant::now() + MOST_MESSAGE_TIME);
        running.store.data_mut().step = None;
        if started? != 0 {
            return Err(Stop::Nonsense);
        }
        Ok(running)
    }

    /// `text` told to it, as a message.
    fn deliver(&mut self, text: &str) -> Result<(), Stop> {
        let len = i32::try_from(text.len()).map_err(|_| Stop::Nonsense)?;
        let mut left = MESSAGE_FUEL;
        let until = Instant::now() + MOST_MESSAGE_TIME;
        self.store.data_mut().waited = Duration::ZERO;
        let answer = (|| {
            let at = long_call(&mut self.store, &self.calls.alloc, len, &mut left, until)?;
            let at = usize::try_from(at).map_err(|_| Stop::Nonsense)?;
            self.calls.memory.write(&mut self.store, at, text.as_bytes()).map_err(|_| Stop::Nonsense)?;
            long_call(&mut self.store, &self.calls.message, (at as i32, len), &mut left, until)
        })();
        // what it changed in the artwork is one step, however it ended
        self.store.data_mut().step = None;
        answer.map(|_| ())
    }

    /// Told it is being turned off, briefly.
    fn stop(&mut self) {
        if let Some(stop) = &self.calls.stop {
            let mut left = STOP_FUEL;
            let _ = long_call(&mut self.store, stop, (), &mut left, Instant::now() + Duration::from_secs(1));
            self.store.data_mut().step = None;
        }
    }
}

/// Runs plugin `shared`'s module `bytes` on a thread of its own until it is asked to stop or stops
/// itself; `ended` is told how it ended (none: asked to).
pub(crate) fn run(shared: Arc<HostShared>, bytes: Vec<u8>, ended: Box<dyn FnOnce(Option<Stop>) + Send>) -> bool {
    let name = format!("plugin {}", shared.id);
    let spawned = std::thread::Builder::new().name(name).stack_size(8 << 20).spawn(move || {
        let outcome = (|| {
            let mut running = guarded(|| Running::start(&bytes, Arc::clone(&shared)))?;
            shared.started.store(true, Ordering::Release);
            shared.wake_if_dirty();
            while let Some(text) = shared.next_message() {
                let delivered = guarded(|| running.deliver(&text));
                shared.busy.store(false, Ordering::Release);
                delivered?;
                shared.wake_if_dirty();
            }
            running.stop();
            Ok(())
        })();
        shared.wake_if_dirty();
        match outcome {
            Ok(()) | Err(Stop::Cancelled) => ended(None),
            Err(stop) => {
                log::warn!("a plugin stopped: {}: {stop:?}", shared.id);
                ended(Some(stop));
            }
        }
    });
    spawned.map_err(|e| log::warn!("a plugin's thread couldn't start: {e}")).is_ok()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A module of `procraft@1` in the text format: `body` inside it, after what every plugin
    /// needs (its memory, a bump allocator, `procraft_start` answering 0 unless `body` has its own).
    pub(crate) fn module(body: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(module
                (import "procraft@1" "call" (func $call (param i32 i32 i32 i32) (result i32)))
                (import "procraft@1" "reply" (func $reply (param i32) (result i32)))
                (memory (export "memory") 2)
                (global $next (mut i32) (i32.const 4096))
                (func (export "procraft_alloc") (param $n i32) (result i32)
                    (local $at i32)
                    global.get $next
                    local.set $at
                    global.get $next
                    local.get $n
                    i32.add
                    global.set $next
                    local.get $at)
                {body})"#
        ))
        .unwrap()
    }

    /// What a plugin reaches, for calling the API with no app around it.
    pub(crate) fn state() -> HostState {
        let shared = HostShared::new("jane.test".into(), "1.0.0".into(), None, Weak::new());
        HostState { shared, reply: Vec::new(), step: None, waited: Duration::ZERO }
    }

    #[test]
    fn a_module_must_import_only_the_interface_and_export_what_it_is_called_by() {
        let start = r#"(func (export "procraft_start") (result i32) i32.const 0)
                       (func (export "procraft_message") (param i32 i32) (result i32) i32.const 0)"#;
        assert!(can_load(&module(start)));
        // with a stop of the right type, and not of the wrong one
        assert!(can_load(&module(&format!(r#"{start} (func (export "procraft_stop"))"#))));
        assert!(!can_load(&module(&format!(r#"{start} (func (export "procraft_stop") (param i32))"#))));
        // missing what it is called by
        assert!(!can_load(&module(r#"(func (export "procraft_start") (result i32) i32.const 0)"#)));
        // version 1's functions, or anything else from outside
        let v1 = wat::parse_str(format!(
            r#"(module (import "procraft" "notice" (func (param i32 i32)))
                (memory (export "memory") 1)
                (func (export "procraft_alloc") (param i32) (result i32) i32.const 0) {start})"#
        ))
        .unwrap();
        assert!(!can_load(&v1));
        let wrong_type = wat::parse_str(format!(
            r#"(module (import "procraft@1" "call" (func (param i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "procraft_alloc") (param i32) (result i32) i32.const 0) {start})"#
        ))
        .unwrap();
        assert!(!can_load(&wrong_type));
        let newer = wat::parse_str(format!(
            r#"(module (import "procraft@2" "call" (func (param i32 i32 i32 i32) (result i32)))
                (memory (export "memory") 1)
                (func (export "procraft_alloc") (param i32) (result i32) i32.const 0) {start})"#
        ))
        .unwrap();
        assert!(!can_load(&newer));
        assert!(!can_load(b"\0asm not a module"));
    }

    #[test]
    fn events_have_names_of_their_own_and_bits_of_their_own() {
        let mut bits = 0;
        for event in PluginEvent::ALL {
            assert_eq!(PluginEvent::named(event.name()), Some(event));
            assert_eq!(bits & event.bit(), 0);
            bits |= event.bit();
        }
        assert_eq!(PluginEvent::named("stroke.begin"), None);
    }

    #[test]
    fn only_the_latest_of_a_coalescing_event_waits_and_the_queue_has_an_end() {
        let shared = HostShared::new("jane.test".into(), "1.0.0".into(), None, Weak::new());
        shared.set_events(PluginEvent::ColourChange.bit() | PluginEvent::StrokeEnd.bit());
        shared.post_event(PluginEvent::ColourChange, &json!({ "rgb": 1 }));
        shared.post_event(PluginEvent::ColourChange, &json!({ "rgb": 2 }));
        shared.post_event(PluginEvent::StrokeEnd, &json!({}));
        shared.post_event(PluginEvent::ToolChange, &json!({ "tool": "paint" }));
        let first: Value = serde_json::from_str(&shared.next_message().unwrap()).unwrap();
        assert_eq!(first, json!({ "type": "event", "event": "colour.change", "rgb": 2 }));
        let second: Value = serde_json::from_str(&shared.next_message().unwrap()).unwrap();
        assert_eq!(second["event"], "stroke.end");
        // events past the most waiting push the oldest event out, never a command
        shared.post(json!({ "type": "command", "command": "jane.test:a" }));
        for _ in 0..MOST_WAITING + 10 {
            shared.post_event(PluginEvent::StrokeEnd, &json!({}));
        }
        let first: Value = serde_json::from_str(&shared.next_message().unwrap()).unwrap();
        assert_eq!(first["type"], "command");
        shared.stop();
        assert!(shared.next_message().is_none());
    }

    /// Idle means what was posted is done, however the threads fall: the plugin's thread taking a
    /// message as idle is asked (busy threads beside them, as a build's load) never reads as idle
    /// with the message not yet done.
    #[test]
    fn a_plugin_is_never_idle_while_a_message_posted_to_it_is_still_to_be_done() {
        let shared = HostShared::new("jane.test".into(), "1.0.0".into(), None, Weak::new());
        shared.started.store(true, Ordering::Release);
        let done = Arc::new(AtomicU64::new(0));
        let plugin = {
            let (shared, done) = (Arc::clone(&shared), Arc::clone(&done));
            std::thread::spawn(move || {
                while shared.next_message().is_some() {
                    done.fetch_add(1, Ordering::Relaxed);
                    shared.busy.store(false, Ordering::Release);
                }
            })
        };
        let spinning = Arc::new(AtomicBool::new(true));
        let load: Vec<_> = (0..std::thread::available_parallelism().map_or(4, |n| n.get()))
            .map(|_| {
                let spinning = Arc::clone(&spinning);
                std::thread::spawn(move || {
                    while spinning.load(Ordering::Relaxed) {
                        std::hint::spin_loop();
                    }
                })
            })
            .collect();
        let mut early = 0;
        for posted in 1..=20_000_u64 {
            shared.post(json!({ "type": "setting", "key": "n", "value": posted }));
            while !shared.idle() {
                std::hint::spin_loop();
            }
            if done.load(Ordering::Relaxed) != posted {
                early += 1;
                while done.load(Ordering::Relaxed) != posted {
                    std::hint::spin_loop();
                }
            }
        }
        spinning.store(false, Ordering::Relaxed);
        shared.stop();
        plugin.join().unwrap();
        for spinner in load {
            spinner.join().unwrap();
        }
        assert_eq!(early, 0, "idle with the message posted not yet done, {early} times in 20000");
    }

    #[test]
    fn a_timer_comes_when_it_is_due_and_again_if_it_repeats() {
        let shared = HostShared::new("jane.test".into(), "1.0.0".into(), None, Weak::new());
        let once = shared.set_timer(Duration::from_millis(30), None);
        let every = shared.set_timer(Duration::from_millis(10), Some(Duration::from_millis(15)));
        let started = Instant::now();
        let timers: Vec<u64> = (0..3)
            .map(|_| serde_json::from_str::<Value>(&shared.next_message().unwrap()).unwrap()["timer"].as_u64().unwrap())
            .collect();
        assert!(started.elapsed() >= Duration::from_millis(25), "{:?}", started.elapsed());
        assert_eq!(timers.iter().filter(|t| **t == once).count(), 1);
        assert_eq!(timers.iter().filter(|t| **t == every).count(), 2);
        assert!(shared.cancel_timer(every) && !shared.cancel_timer(once));
    }
}
