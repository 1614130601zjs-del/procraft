//! Version 2 plugins on the list (`docs/plugins/v2.md`), Restricted mode and safe mode.
//!
//! - A version 2 plugin runs on a thread of its own (`plugin_host.rs`). What it puts in the app (its
//!   commands, menu items, settings and panel) is read from it as the list is asked, so the pages
//!   draw it as they draw version 1's actions, controls and panels.
//! - The app's commands it runs are queued here, for the app to take on its next turn
//!   ([`Plugins::take_commands`]) and do as its QuickMenu or keyboard does them.
//! - The app hands over a [`PluginPlatform`]: woken when a plugin changed something off the
//!   interface's thread, and making requests and showing pickers for plugins.
//! - **Restricted mode**: while it's on, plugins from outside the app (anything the app didn't come
//!   with) don't run. It's on as the app is installed; an install that already had imported plugins
//!   finds it off, decided once and kept.
//! - **Safe mode**: while the app is in the foreground with plugins running, a note in the plugin
//!   folder names them. Found on a start, the app ended in the foreground with them running; until
//!   the app asks whether to start with them off ([`Plugins::safe_mode_offer`]), they don't start.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use super::{Listed, PluginInfo, PluginPlace, Plugins};
use crate::commands::{AppCommand, CommandInfo};
use crate::plugin_host::{HostShared, PluginEvent};
use crate::plugin_run::Stop;

/// The app's way to do what plugins ask that only the platform can: woken to read what a plugin
/// changed, a request made, a file picked. Called from plugins' threads, never the interface's.
#[uniffi::export(with_foreign)]
pub trait PluginPlatform: Send + Sync {
    /// A plugin changed something the interface shows (a panel, a menu item, a notice, a command
    /// for the app to do): the app reads it again on its own thread, soon.
    fn wake(&self);
    /// An HTTP request a plugin made, done whole, waiting for the answer (on a thread of its own).
    /// A request that couldn't be made answers status 0 and why.
    fn fetch(&self, request: PluginRequest) -> PluginResponse;
    /// The system's file picker shown for plugin `plugin`'s request `request`, taking files of the
    /// `accept` types (MIME types; none: any); false if this app can't show one. The file comes
    /// back through [`Plugins::file_picked`].
    fn pick_file(&self, plugin: String, request: u64, accept: Vec<String>) -> bool;
}

/// A header of a request or an answer.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PluginHeader {
    pub name: String,
    pub value: String,
}

/// An HTTP request a plugin made.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PluginRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<PluginHeader>,
    pub body: Vec<u8>,
}

/// Its answer: `status` 0 and `error` if it couldn't be made.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct PluginResponse {
    pub status: u16,
    pub headers: Vec<PluginHeader>,
    pub body: Vec<u8>,
    pub error: Option<String>,
}

/// What the app asks on a start after it ended in the foreground with plugins running: which, and
/// the question.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct SafeModeOffer {
    pub ids: Vec<String>,
    pub names: Vec<String>,
    pub message: String,
}

/// What a plugin from outside the app shows on its card while Restricted mode is on.
pub(crate) const RESTRICTED_NOTE: &str = "Restricted mode is on, so plugins from outside the app don't run. Turn it off at the top of this page to use this one.";

/// What turning Restricted mode off asks first.
pub const FULL_ACCESS_WARNING: &str = "Plugins can do anything ProCraft can do, including reading and changing your artworks and using the internet. Only turn on plugins from people you trust.";

/// What the import screen says a version 2 plugin can do.
pub(crate) const FULL_ACCESS_SENTENCE: &str = "This plugin can do anything ProCraft can do, including reading and changing your artworks, reading and writing its own files and using the internet. Only turn it on if you trust who made it.";

/// What it adds to the import screen while Restricted mode is on.
const RESTRICTED_OFFER: &str = " Restricted mode is on: turn it off on the Plugins page to use this plugin.";

/// Where Restricted mode is written down in the plugin folder (`on` or `off`).
const RESTRICTED_FILE: &str = "restricted";
/// Where the plugins running in the foreground are noted, an id a line.
const LIVE_FILE: &str = "live";
/// Where the plugins the app comes with that someone imported another file over are written down,
/// an id a line.
const IMPORTED_OVER_FILE: &str = "imported-over";

/// The app's platform, held for plugins.
pub(crate) struct Platform(pub(crate) Arc<dyn PluginPlatform>);

impl std::fmt::Debug for Platform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Platform")
    }
}

/// Safe mode's state: the plugins held off until the app asks about them, whether the app is in
/// the foreground, and what the note in the folder says now.
#[derive(Debug, Default)]
pub(crate) struct SafeMode {
    pub offer: Option<Vec<String>>,
    pub foreground: bool,
    pub noted: Vec<String>,
}

/// Restricted mode as written down in `store`; none if it never was.
pub(crate) fn read_restricted(store: &Path) -> Option<bool> {
    let text = crate::plugin_file::read_capped(&store.join(RESTRICTED_FILE), 16)?;
    match String::from_utf8_lossy(&text).trim() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

fn write_restricted(store: &Path, on: bool) -> bool {
    // whole, so a start never finds it half written and decides it again
    let written = crate::plugin_api::write_whole(&store.join(RESTRICTED_FILE), if on { b"on" } else { b"off" });
    written.map_err(|e| log::warn!("Restricted mode couldn't be kept: {e}")).is_ok()
}

/// The plugins the app comes with that someone imported another file over, as `store` has them.
pub(crate) fn read_imported_over(store: &Path) -> HashSet<String> {
    let text = crate::plugin_file::read_capped(&store.join(IMPORTED_OVER_FILE), 64 << 10).unwrap_or_default();
    let ids = String::from_utf8_lossy(&text).lines().map(str::trim).map(str::to_owned).collect::<Vec<_>>();
    ids.into_iter().filter(|id| crate::plugin_file::valid_id(id)).collect()
}

fn write_imported_over(store: &Path, ids: &HashSet<String>) -> bool {
    let mut lines: Vec<&str> = ids.iter().map(String::as_str).collect();
    lines.sort_unstable();
    let written = crate::plugin_api::write_whole(&store.join(IMPORTED_OVER_FILE), lines.join("\n").as_bytes());
    written.map_err(|e| log::warn!("the plugins imported over the app's couldn't be noted: {e}")).is_ok()
}

/// The id of the plugin the app comes with that file `bytes` takes the place of, if it is one of
/// theirs, and whether it is the app's own file of it (byte for byte).
fn of_the_apps(bytes: &[u8]) -> Option<(String, bool)> {
    let id = crate::plugin_file::read_package(bytes).ok()?.manifest.id;
    let mut theirs = crate::bundled::BUNDLED
        .iter()
        .filter(|(_, file)| crate::plugin_file::read_package(file).is_ok_and(|package| package.manifest.id == id))
        .peekable();
    theirs.peek()?;
    let own = theirs.any(|(_, file)| *file == bytes);
    Some((id, own))
}

/// The plugins noted as running in the foreground when the app last ended, as `store` has them.
pub(crate) fn read_live(store: &Path) -> Vec<String> {
    let text = crate::plugin_file::read_capped(&store.join(LIVE_FILE), 64 << 10).unwrap_or_default();
    let ids = String::from_utf8_lossy(&text).lines().map(str::trim).map(str::to_owned).collect::<Vec<_>>();
    ids.into_iter().filter(|id| crate::plugin_file::valid_id(id)).collect()
}

/// Whether plugin `id` is from outside the app: one the app didn't come with, or one it did that
/// someone imported a file of their own over.
pub(super) fn community(list: &Listed, id: &str) -> bool {
    !list.added.iter().any(|a| a.id == id) || list.imported_over.contains(id)
}

impl Plugins {
    // ---- Restricted mode

    pub(crate) fn is_restricted(&self) -> bool {
        self.restricted.load(Ordering::Relaxed)
    }

    /// While Restricted mode is on, each plugin from outside the app off (remembering that it was on),
    /// saying why; one that stopped keeps saying that.
    pub(super) fn hold_community(&self, list: &mut Listed) {
        if !self.is_restricted() {
            return;
        }
        let ids: Vec<String> = list.files.iter().filter(|p| community(list, &p.id)).map(|p| p.id.clone()).collect();
        for id in ids {
            let Some(plugin) = list.files.iter_mut().find(|p| p.id == id) else { continue };
            if plugin.on {
                list.restricted_on.insert(id.clone());
            }
            if plugin.problem.is_none() || plugin.problem.as_deref() == Some(RESTRICTED_NOTE) {
                plugin.on = false;
                plugin.problem = Some(RESTRICTED_NOTE.to_owned());
            }
            self.take_off(&id);
        }
    }

    /// Restricted mode as the app comes to it the first time: on, unless plugins from outside the
    /// app were imported before (they go on as they were). Written down once, and kept.
    pub(crate) fn settle_restricted_default(&self) {
        let Some(store) = self.store.as_deref() else { return };
        if read_restricted(store).is_some() {
            return;
        }
        let on = {
            let list = self.listed();
            !list.files.iter().any(|p| community(&list, &p.id))
        };
        write_restricted(store, on);
        self.restricted.store(on, Ordering::Relaxed);
        let mut list = self.listed();
        self.hold_community(&mut list);
    }

    /// File `bytes`, about to go in, taking the id of a plugin the app added: that id is from
    /// outside the app from now on unless `bytes` is the app's own file, in which case it is the
    /// app's again (written down at once, before the file can start). The id and whether it was from
    /// outside before, to put back if the file doesn't go in.
    pub(super) fn note_import(&self, bytes: &[u8]) -> Option<(String, bool)> {
        let (id, own) = of_the_apps(bytes)?;
        let mut list = self.listed();
        if !list.added.iter().any(|a| a.id == id) {
            return None;
        }
        let was = list.imported_over.contains(&id);
        if was == own {
            if own {
                list.imported_over.remove(&id);
            } else {
                list.imported_over.insert(id.clone());
            }
            if let Some(store) = self.store.as_deref() {
                write_imported_over(store, &list.imported_over);
            }
        }
        Some((id, was))
    }

    /// What [`Plugins::note_import`] noted, put back: the file didn't go in.
    pub(super) fn unnote_import(&self, (id, was): (String, bool)) {
        let mut list = self.listed();
        if list.imported_over.contains(&id) != was {
            if was {
                list.imported_over.insert(id);
            } else {
                list.imported_over.remove(&id);
            }
            if let Some(store) = self.store.as_deref() {
                write_imported_over(store, &list.imported_over);
            }
        }
    }

    // ---- safe mode

    fn safe(&self) -> std::sync::MutexGuard<'_, SafeMode> {
        self.safe.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether plugin `id` waits for the app to ask about safe mode.
    pub(crate) fn held_by_safe_mode(&self, id: &str) -> bool {
        self.safe().offer.as_ref().is_some_and(|ids| ids.iter().any(|held| held == id))
    }

    /// The note of the plugins running in the foreground, written down again if it changed: none
    /// while the app is in the background or a question about it is waiting.
    pub(crate) fn note_live(&self) {
        let Some(store) = self.store.as_deref() else { return };
        let running = self.hooks.running_ids();
        let mut safe = self.safe();
        if safe.offer.is_some() {
            return;
        }
        let noted = if safe.foreground { running } else { Vec::new() };
        if noted == safe.noted {
            return;
        }
        let path = store.join(LIVE_FILE);
        let written = if noted.is_empty() {
            std::fs::remove_file(&path)
                .or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
        } else {
            crate::storage::write(&path, noted.join("\n"))
        };
        match written {
            Ok(()) => safe.noted = noted,
            Err(e) => log::warn!("the running plugins couldn't be noted: {e}"),
        }
    }

    // ---- what plugins reach

    /// The artwork open, the last to take the plugins up.
    pub(crate) fn open_artwork(&self) -> Option<Arc<crate::CanvasSession>> {
        self.artwork.lock().unwrap_or_else(|e| e.into_inner()).upgrade()
    }

    /// The app woken to read what plugins changed.
    pub(crate) fn wake(&self) {
        let platform = self.platform();
        if let Some(platform) = platform {
            platform.wake();
        }
    }

    pub(crate) fn platform(&self) -> Option<Arc<dyn PluginPlatform>> {
        self.platform.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(|p| Arc::clone(&p.0))
    }

    /// A short notice, as the app's own.
    pub(crate) fn say(&self, words: &str) {
        self.hooks.say(words);
    }

    /// One of the app's commands, for the app to do on its next turn.
    pub(crate) fn queue_command(&self, command: AppCommand) {
        let mut queue = self.commands_queue.lock().unwrap_or_else(|e| e.into_inner());
        // (an app that never takes them doesn't keep them for ever)
        if queue.len() < 4096 {
            queue.push(command);
        }
    }

    /// The events the version 2 plugins subscribed to, gathered again.
    pub(crate) fn rehook_v2(&self) {
        self.hooks.v2_rehook();
    }

    /// The plugin command `name` (`<plugin id>:<name>`) sent to the plugin that registered it, with
    /// `args`; false if no plugin that runs has it.
    pub(crate) fn run_plugin_command(&self, name: &str, args: Value) -> bool {
        let Some(host) =
            self.hooks.v2_hosts().into_iter().find(|h| h.registry().commands.iter().any(|c| c.name == name))
        else {
            return false;
        };
        host.post(json!({ "type": "command", "command": name, "args": args }));
        true
    }

    /// The app's command `name` with `args` queued for the app, as the artwork open shows the
    /// canvas; false if there's no such command or its arguments make no sense.
    fn run_app_command(&self, name: &str, args: &Value) -> bool {
        let session = self.open_artwork();
        let (view, middle) = match &session {
            Some(s) => {
                let st = s.shared.lock();
                (st.view, (st.window_size.0 as f32 / 2.0, st.window_size.1 as f32 / 2.0))
            }
            None => (None, (0.0, 0.0)),
        };
        let at = |x: f32, y: f32| {
            let p = view?.to_screen().apply(procraft_engine::geom::Vec2::new(x, y));
            p.is_finite().then_some((p.x, p.y))
        };
        match crate::commands::resolve(name, args, &at, middle) {
            Ok(command) => {
                self.queue_command(command);
                true
            }
            Err(_) => false,
        }
    }

    /// The version 2 plugin running whose menu item is `key`, and what it runs.
    pub(crate) fn v2_menu_item(&self, key: &str) -> Option<(Arc<HostShared>, String)> {
        self.hooks.v2_hosts().into_iter().find_map(|host| {
            let command = host.registry().menu_items.iter().find(|m| m.action.key == key).map(|m| m.command.clone())?;
            Some((host, command))
        })
    }

    /// A version 2 plugin's menu item `key` tapped, come from window point `at` (a pen's button):
    /// what it runs is run. False if it is no plugin's menu item.
    pub(crate) fn run_v2_action(&self, key: &str, at: Option<crate::PanelPoint>) -> bool {
        let Some((host, command)) = self.v2_menu_item(key) else { return false };
        host.registry().at = at;
        let args = at.map_or(Value::Null, |at| json!({ "x": at.x, "y": at.y }));
        let ran = if command.contains(':') {
            self.run_plugin_command(&command, args)
        } else {
            self.run_app_command(&command, &Value::Null)
        };
        self.wake();
        ran
    }

    /// The version 2 plugin running that has the setting kept under `key`.
    pub(crate) fn v2_setting_host(&self, key: &str) -> Option<Arc<HostShared>> {
        let id = key.rsplit_once('.').map(|(id, _)| id)?;
        let host = self.hooks.v2_host(id)?;
        let has = host.registry().settings.iter().any(|c| c.key() == key);
        has.then_some(host)
    }

    /// Each version 2 plugin's card, as its plugin has it now: its settings, and its menu items.
    pub(crate) fn overlay_v2(&self, shown: &mut [PluginInfo]) {
        for plugin in shown.iter_mut().filter(|p| p.api > 0) {
            match self.hooks.v2_host(&plugin.id).filter(|_| plugin.on) {
                Some(host) => {
                    let registry = host.registry();
                    plugin.controls = registry.settings.clone();
                    plugin.actions = registry.menu_items.iter().map(|m| m.action.clone()).collect();
                }
                None => {
                    plugin.controls.clear();
                    plugin.actions.clear();
                }
            }
        }
    }

    /// The menu items in `place` of the version 2 plugins running.
    pub(crate) fn v2_actions_in(&self, place: PluginPlace) -> Vec<crate::plugins::PluginAction> {
        let hosts = self.hooks.v2_hosts();
        hosts
            .iter()
            .flat_map(|h| {
                let registry = h.registry();
                registry
                    .menu_items
                    .iter()
                    .filter(|m| m.action.place == place)
                    .map(|m| m.action.clone())
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    // ---- panels

    fn v2_panel_slot(&self) -> std::sync::MutexGuard<'_, Option<Arc<HostShared>>> {
        self.v2_panel.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `host`'s panel is the one showing: any other closes (another plugin's told so).
    pub(crate) fn claim_panel(&self, host: &Arc<HostShared>) {
        *self.open_panel() = None;
        let was = self.v2_panel_slot().replace(Arc::clone(host));
        if let Some(was) = was.filter(|was| !Arc::ptr_eq(was, host)) {
            let closed = was.registry().panel.take();
            if let Some(closed) = closed {
                was.post(json!({ "type": "panel_closed", "panel": closed.id }));
            }
        }
    }

    /// `host`'s panel no longer shows.
    pub(crate) fn release_panel(&self, host: &Arc<HostShared>) {
        let mut slot = self.v2_panel_slot();
        if slot.as_ref().is_some_and(|h| Arc::ptr_eq(h, host)) {
            *slot = None;
        }
    }

    /// The version 2 panel showing, if one is.
    pub(crate) fn v2_panel(&self) -> Option<crate::PluginPanel> {
        let host = self.v2_panel_slot().clone()?;
        let registry = host.registry();
        registry.panel.as_ref().map(|p| p.shows.clone())
    }

    /// Row `row` of the version 2 panel showing touched with `value`: shown at once, and the plugin
    /// told. None if no version 2 panel shows.
    pub(crate) fn v2_panel_touched(&self, row: usize, value: f32) -> Option<bool> {
        let host = self.v2_panel_slot().clone()?;
        let told = {
            let mut registry = host.registry();
            let panel = registry.panel.as_mut()?;
            match crate::plugin_panel::touched(&panel.shows, row, value) {
                Some(value) => {
                    panel.shows = crate::plugin_panel::with_value(panel.shows.clone(), row, value);
                    Some((panel.id.clone(), panel.keys.get(row).cloned().flatten(), value))
                }
                None => None,
            }
        };
        if let Some((panel, key, value)) = told {
            host.post(json!({ "type": "panel", "panel": panel, "row": row, "key": key, "value": value }));
        }
        Some(true)
    }

    /// The version 2 panel showing closed by the person: its plugin told.
    pub(crate) fn close_v2_panel(&self) {
        let Some(host) = self.v2_panel_slot().take() else { return };
        let closed = host.registry().panel.take();
        if let Some(closed) = closed {
            host.post(json!({ "type": "panel_closed", "panel": closed.id }));
        }
    }

    // ---- running

    /// Puts version 2 plugin `plugin` on, on a thread of its own, if it isn't already. One whose
    /// code doesn't hold up goes off, and says why; one that stops later is taken off as it does.
    pub(crate) fn start_v2(&self, plugin: &mut PluginInfo) {
        if self.hooks.v2_host(&plugin.id).is_some() {
            return;
        }
        let code = self.store.as_deref().and_then(|s| crate::plugin_v2::read_code(s, &plugin.id, &plugin.version));
        let Some(bytes) = code else {
            self.hooks.failed(&plugin.id, Stop::Damaged);
            plugin.on = false;
            plugin.problem = Some(Stop::Damaged.text().to_owned());
            return;
        };
        let shared = HostShared::new(plugin.id.clone(), plugin.version.clone(), self.store.clone(), self.me.clone());
        self.hooks.put_on_v2(Arc::clone(&shared));
        let (me, host) = (self.me.clone(), Arc::clone(&shared));
        let ended = Box::new(move |stop: Option<Stop>| {
            if let Some(plugins) = me.upgrade() {
                plugins.v2_ended(&host, stop);
            }
        });
        if !crate::plugin_host::run(shared, bytes, ended) {
            self.hooks.take_off_v2(&plugin.id);
            self.hooks.failed(&plugin.id, Stop::Damaged);
            plugin.on = false;
            plugin.problem = Some(Stop::Damaged.text().to_owned());
            return;
        }
        self.note_live();
    }

    /// Version 2 plugin `host` ended by itself (`stop` says why; none: asked to).
    fn v2_ended(&self, host: &Arc<HostShared>, stop: Option<Stop>) {
        self.hooks.v2_ended(host, stop);
        self.release_panel(host);
        self.note_live();
        self.wake();
    }

    /// The artwork `session` was taken up: version 2 plugins subscribed are told it opened.
    pub(crate) fn tell_opened(&self, session: &crate::CanvasSession) {
        let event = PluginEvent::DocumentOpen;
        if self.hooks.v2_listens(event) {
            let info = session.info();
            self.hooks.post_v2(event, &json!({ "width": info.width, "height": info.height }));
        }
    }

    /// What the import screen adds about Restricted mode, for a plugin from outside the app.
    pub(crate) fn restricted_offer(&self, id: &str) -> Option<&'static str> {
        let list = self.listed();
        (self.is_restricted() && community(&list, id)).then_some(RESTRICTED_OFFER)
    }
}

#[uniffi::export]
impl Plugins {
    /// Every command there is to run (`docs/plugins/v2.md`): the app's, then those of the version 2
    /// plugins running.
    pub fn commands(&self) -> Vec<CommandInfo> {
        let mut listed = crate::commands::app_commands();
        for host in self.hooks.v2_hosts() {
            let registry = host.registry();
            listed.extend(registry.commands.iter().map(|c| CommandInfo {
                name: c.name.clone(),
                label: c.label.clone(),
                group: c.group.clone(),
                args: Vec::new(),
            }));
        }
        listed
    }

    /// Runs the command `name` with `args` (JSON text; empty for none): a plugin's is sent to it, the
    /// app's is queued for the app to take ([`Plugins::take_commands`]). False if there's no such
    /// command, or its arguments make no sense.
    pub fn run_command(&self, name: String, args: String) -> bool {
        let args: Value = if args.trim().is_empty() {
            Value::Null
        } else {
            match serde_json::from_str(&args) {
                Ok(args) => args,
                Err(_) => return false,
            }
        };
        if name.contains(':') { self.run_plugin_command(&name, args) } else { self.run_app_command(&name, &args) }
    }

    /// The app's commands plugins ran since this was last asked, in order, for the app to do as its
    /// QuickMenu's buttons and its keyboard's shortcuts do them.
    pub fn take_commands(&self) -> Vec<AppCommand> {
        std::mem::take(&mut *self.commands_queue.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// The app's way to do what plugins ask that only it can (see [`PluginPlatform`]).
    pub fn use_platform(&self, platform: Arc<dyn PluginPlatform>) {
        *self.platform.lock().unwrap_or_else(|e| e.into_inner()) = Some(Platform(platform));
    }

    /// The file picked for plugin `plugin`'s request `request` (none: the picker was cancelled):
    /// copied into the plugin's folder (`picked/`) and the plugin told.
    pub fn file_picked(&self, plugin: String, request: u64, name: String, bytes: Option<Vec<u8>>) {
        let Some(host) = self.hooks.v2_host(&plugin) else { return };
        let mut files = Vec::new();
        if let (Some(bytes), Some(store)) = (bytes, self.store.as_deref()) {
            let plain: String = name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' })
                .collect();
            let plain = plain.trim_start_matches('.').chars().take(100).collect::<String>();
            let plain = if crate::plugin_file::safe_path(&plain) { plain } else { "picked".to_owned() };
            let path = format!("picked/{plain}");
            let to = store.join(&plugin).join(crate::plugin_v2::DATA).join(&path);
            let written =
                to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| crate::storage::write(&to, &bytes));
            if written.is_ok() {
                files.push(json!({ "name": name, "path": path }));
            }
        }
        host.post(json!({ "type": "picked", "request": request, "files": files }));
    }

    /// Whether Restricted mode is on: plugins from outside the app don't run.
    pub fn restricted(&self) -> bool {
        self.is_restricted()
    }

    /// Turns Restricted mode on or off, written down for the next start. On, every plugin from
    /// outside the app stops at once (what each had set kept); off, those that were on start again.
    /// False if it couldn't be written down (it is as asked meanwhile).
    pub fn set_restricted(&self, on: bool) -> bool {
        let kept = self.store.as_deref().is_none_or(|store| write_restricted(store, on));
        self.restricted.store(on, Ordering::Relaxed);
        let mut list = self.listed();
        if on {
            self.hold_community(&mut list);
        } else {
            let ids: Vec<String> = list.files.iter().map(|p| p.id.clone()).collect();
            let was_on = std::mem::take(&mut list.restricted_on);
            let Listed { files, shapes, .. } = &mut *list;
            for id in ids {
                let Some(plugin) = files.iter_mut().find(|p| p.id == id) else { continue };
                if plugin.problem.as_deref() == Some(RESTRICTED_NOTE) {
                    plugin.problem = None;
                    plugin.on = was_on.contains(&id);
                    self.start(plugin, shapes.get(&id));
                }
            }
        }
        drop(list);
        self.hooks.bump();
        kept
    }

    /// What turning Restricted mode off asks first.
    pub fn full_access_warning(&self) -> String {
        FULL_ACCESS_WARNING.to_owned()
    }

    /// What to ask on this start, if the app last ended in the foreground with plugins running:
    /// whether to start with them off. Until it's answered ([`Plugins::answer_safe_mode`]), they
    /// don't start.
    pub fn safe_mode_offer(&self) -> Option<SafeModeOffer> {
        let ids = self.safe().offer.clone()?;
        let names: Vec<String> = {
            let list = self.listed();
            ids.iter().filter_map(|id| list.files.iter().find(|p| p.id == *id).map(|p| p.name.clone())).collect()
        };
        let named = match names.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            Some((last, _)) => last.clone(),
            None => "some plugins".to_owned(),
        };
        let message = format!(
            "ProCraft closed unexpectedly while these plugins were on: {named}. Start with them turned off? You can turn each on again on the Plugins page."
        );
        Some(SafeModeOffer { ids, names, message })
    }

    /// The answer to [`Plugins::safe_mode_offer`]: `turn_off` switches those plugins off (the keys to
    /// write `false` under, where on and off are kept), else they start as usual.
    pub fn answer_safe_mode(&self, turn_off: bool) -> Vec<String> {
        let Some(ids) = self.safe().offer.take() else { return Vec::new() };
        let mut keys = Vec::new();
        {
            let mut list = self.listed();
            let Listed { files, shapes, .. } = &mut *list;
            for id in &ids {
                let Some(plugin) = files.iter_mut().find(|p| p.id == *id) else { continue };
                if turn_off {
                    plugin.on = false;
                    self.take_off(id);
                    keys.push(plugin.on_key.clone());
                } else {
                    self.start(plugin, shapes.get(id));
                }
            }
        }
        self.note_live();
        self.hooks.bump();
        keys
    }

    /// The app came to the foreground (`true`), or went to the background or is closing as it
    /// should (`false`): the note safe mode reads is kept, or cleared.
    pub fn set_foreground(&self, foreground: bool) {
        self.safe().foreground = foreground;
        self.note_live();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_on_and_off_are_read_as_restricted_mode() {
        let dir = std::env::temp_dir().join(format!("procraft-restricted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(read_restricted(&dir), None);
        assert!(write_restricted(&dir, true));
        assert_eq!(read_restricted(&dir), Some(true));
        assert!(write_restricted(&dir, false));
        assert_eq!(read_restricted(&dir), Some(false));
        std::fs::write(dir.join(RESTRICTED_FILE), "maybe").unwrap();
        assert_eq!(read_restricted(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_live_note_keeps_only_ids() {
        let dir = std::env::temp_dir().join(format!("procraft-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(read_live(&dir).is_empty());
        std::fs::write(dir.join(LIVE_FILE), "jane.grid\n\nnot an id\nbob.tools\n").unwrap();
        assert_eq!(read_live(&dir), ["jane.grid", "bob.tools"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
