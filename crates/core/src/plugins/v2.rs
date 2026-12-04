//! Version 2 plugins on the list (`docs/plugins/v2.md`), Restricted mode and safe mode.
//!
//! - A version 2 plugin runs on a thread of its own (`plugin_host.rs`). What it puts in the app (its
//!   commands, menu items, settings and panel) is read from it as the list is asked, so the pages
//!   draw it as they draw version 1's actions, controls and panels.
//! - The app's commands it runs are queued here, for the app to take on its next turn
//!   ([`Plugins::take_commands`]) and do as its QuickMenu or keyboard does them.
//! - The app hands over a [`PluginPlatform`]: woken when a plugin changed something off the
//!   interface's thread, and making requests and showing pickers for plugins.
//! - **Restricted mode**: while it's on, plugins from outside the app (anything kept from a file
//!   other than the app's own file of it, known by what the file holds) don't run. It's on as the app is installed; an install that already had imported plugins
//!   finds it off, decided once and kept.
//! - **Safe mode**: while the app is in the foreground with plugins running, a note in the plugin
//!   folder names them. Found on a start, the app ended in the foreground with them running; until
//!   the app asks whether to start with them off ([`Plugins::safe_mode_offer`]), they don't start.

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
pub(crate) use craft_plugin_host::trust::RESTRICTED_NOTE;

/// What turning Restricted mode off asks first.
pub const FULL_ACCESS_WARNING: &str = "Plugins can do anything ProCraft can do, including reading and changing your artworks and using the internet. Only turn on plugins from people you trust.";

/// What the import screen says a version 2 plugin can do.
pub(crate) const FULL_ACCESS_SENTENCE: &str = "This plugin can do anything ProCraft can do, including reading and changing your artworks, reading and writing its own files and using the internet. Only turn it on if you trust who made it.";

/// What it adds to the import screen while Restricted mode is on.
const RESTRICTED_OFFER: &str = " Restricted mode is on: turn it off on the Plugins page to use this plugin.";

/// The app's platform, held for plugins.
pub(crate) struct Platform(pub(crate) Arc<dyn PluginPlatform>);

impl std::fmt::Debug for Platform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Platform")
    }
}

/// Safe mode's state, Restricted mode as written down, and the plugins noted running.
pub(crate) use craft_plugin_host::trust::{SafeMode, read_live, read_restricted};

fn write_restricted(store: &Path, on: bool) -> bool {
    let written = craft_plugin_host::trust::write_restricted(&crate::plugin_api::AppStorage, store, on);
    written.map_err(|e| log::warn!("Restricted mode couldn't be kept: {e}")).is_ok()
}

/// Whether plugin `id` is from outside the app: kept from any file but the app's own file of it,
/// known by what the file holds ([`crate::plugin_file::Shape::digest`]) and nothing else, whatever
/// its id or where it came from.
pub(super) fn community(list: &Listed, id: &str) -> bool {
    let kept = list.shapes.get(id).map(|shape| shape.digest.as_str());
    list.shipped.community(id, kept)
}

/// A plugin whose door copies start slowly, as compiling one under load does, and how slowly: for
/// the tests that change its settings meanwhile.
#[cfg(test)]
pub(crate) static SLOW_DOOR_START: std::sync::Mutex<Option<(String, std::time::Duration)>> =
    std::sync::Mutex::new(None);

#[cfg(test)]
fn slow_door_start(id: &str) {
    let slow = SLOW_DOOR_START.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some((_, wait)) = slow.filter(|(slow, _)| slow == id) {
        std::thread::sleep(wait);
    }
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
        let noted = self.safe().note(&crate::plugin_api::AppStorage, store, running);
        if let Err(e) = noted {
            log::warn!("the running plugins couldn't be noted: {e}");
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

    /// Something of `kind` was exported to `path`, of the artwork named `name`: each version 2
    /// plugin subscribed told, with a copy of the file in its own folder (`exports/…`) for it to
    /// take.
    pub(crate) fn export_done(&self, kind: &str, path: &std::path::Path, name: &str) {
        let event = crate::plugin_host::PluginEvent::ExportDone;
        if !self.hooks.v2_listens(event) {
            return;
        }
        static EXPORTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let n = EXPORTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let ext =
            path.extension().map(|e| e.to_string_lossy().to_lowercase()).filter(|e| crate::plugin_file::safe_path(e));
        let ext = ext.unwrap_or_else(|| "bin".to_owned());
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let file = format!("{}/{}-{n}.{ext}", crate::plugin_host::EXPORTS, since.as_millis());
        let fields = serde_json::json!({
            "kind": kind,
            "name": name,
            "file_name": crate::project::export_file_name(name.to_owned(), false),
            "extension": ext,
        });
        for host in self.hooks.v2_hosts().into_iter().filter(|h| h.events() & event.bit() != 0) {
            let mut told = fields.clone();
            let copied = self.store.as_deref().is_some_and(|store| {
                let to = crate::plugin_api::data_folder(store, &host.id).join(&file);
                let made = to.parent().is_some_and(|folder| std::fs::create_dir_all(folder).is_ok());
                made && std::fs::copy(path, &to).map_err(|e| log::warn!("an export for a plugin: {e}")).is_ok()
            });
            if copied && let Some(told) = told.as_object_mut() {
                told.insert("file".into(), serde_json::json!(file));
            }
            host.post_event(event, &told);
        }
    }

    /// The events the version 2 plugins subscribed to, gathered again.
    pub(crate) fn rehook_v2(&self) {
        self.hooks.v2_rehook();
    }

    /// Version 2 plugin `host`'s doors, `doors` open now (`doors.open`): a copy of its code of its
    /// own put on the hooks they are, told its settings in their order, in place of the one before;
    /// none open, none. Why not, if they can't be: its code doesn't answer one, or doesn't start.
    pub(crate) fn open_doors(&self, host: &Arc<HostShared>, doors: Vec<crate::plugin_run::Hook>) -> Result<(), String> {
        // its card's controls, as version 1's are told them, or the settings it gave
        let card = self.card_controls(&host.id);
        let values: Vec<f32> = if card.is_empty() {
            host.registry().settings.iter().map(super::PluginControl::number).collect()
        } else {
            card.iter().map(super::PluginControl::number).collect()
        };
        let started = if doors.is_empty() {
            None
        } else {
            let store = self.store.as_deref().ok_or("there is no plugin folder")?;
            let (_, bytes) = crate::plugin_file::read_code(store, &host.id, &host.version)
                .ok_or("its code couldn't be read again")?;
            if !crate::plugin_run::doors_fit(&bytes, &doors) {
                return Err("its code doesn't answer that door: see the exports each door calls".to_owned());
            }
            let mut running = crate::plugin_run::Running::start_door(&bytes, &values, &doors)
                .map_err(|stop| format!("its doors couldn't start: {}", stop.text()))?;
            running.own(&host.id);
            running.own_marks(&host.id);
            #[cfg(test)]
            slow_door_start(&host.id);
            Some(running)
        };
        host.registry().doors.clone_from(&doors);
        self.hooks.take_off(&host.id);
        if let Some(running) = started {
            let copy = crate::hooks::OnCopy {
                id: host.id.clone(),
                feature: None,
                features: Arc::from([]),
                marks: host.id.clone(),
            };
            // a brush engine's engines and imports there as soon as its copy is
            let (engines, copier) = if doors.contains(&crate::plugin_run::Hook::Brushes) {
                self.brush_engines_of(host, values)
            } else {
                (Vec::new(), None)
            };
            self.hooks.put_on_copy_with(copy, running, &doors, engines, copier);
            self.tell_doors_again(host);
        }
        self.note_live();
        Ok(())
    }

    /// Version 2 plugin `host`'s copy behind its doors, just put on, told its settings as they are
    /// now: one changed while the copy was starting (compiling it can take a second) told only the
    /// copy that was on then. Each is read and told under the lock its changes are told under (a
    /// card's under the list's, its own settings' under its registry's), so the last word is the
    /// latest value either way.
    fn tell_doors_again(&self, host: &Arc<HostShared>) {
        // (as `open_doors` read them: its card's controls, or the settings it gave if it has none)
        let list = self.listed();
        let card = list.shapes.get(&host.id).is_some_and(|shape| shape.card);
        let plugin = list.files.iter().find(|p| p.id == host.id && card && !p.controls.is_empty());
        if let Some(plugin) = plugin {
            for (at, control) in plugin.controls.iter().enumerate() {
                self.hooks.control(&host.id, at, control.number());
            }
            return;
        }
        drop(list);
        let registry = host.registry();
        for (at, control) in registry.settings.iter().enumerate() {
            self.hooks.control(&host.id, at, control.number());
        }
    }

    /// Version 2 plugin `host` opening the brush engine door: the engines its card declares, and
    /// how their imports are made on a copy of its code of their own (as version 1's are), told its
    /// settings `values`.
    fn brush_engines_of(
        &self,
        host: &Arc<HostShared>,
        values: Vec<f32>,
    ) -> (Vec<crate::plugin_brushes::BrushEngine>, Option<crate::hooks::Copier>) {
        let Some(store) = self.store.as_deref() else { return (Vec::new(), None) };
        let engines = crate::plugin_file::read_brush_engines(store, &host.id, &host.version);
        let copier = crate::plugin_v2::read_code(store, &host.id, &host.version).map(|bytes| {
            let id = host.id.clone();
            let copier: crate::hooks::Copier = Arc::new(move |memory| {
                let mut running = crate::plugin_run::Running::start_door_within(&bytes, &values, memory)?;
                running.own(&id);
                Ok(running)
            });
            copier
        });
        (engines, copier)
    }

    /// The folders granted to plugin `id`: those it was given (kept with it) and its card's folder
    /// controls with a folder chosen, by their keys (`folder` for `<id>.folder`).
    pub(crate) fn folder_grants(&self, id: &str) -> craft_plugin_host::folders::Grants {
        let mut grants =
            self.store.as_deref().map(|store| craft_plugin_host::folders::Grants::read(store, id)).unwrap_or_default();
        let list = self.listed();
        if let Some(plugin) = list.files.iter().find(|p| p.id == id) {
            for control in &plugin.controls {
                if let super::PluginControl::Folder { control } = control
                    && let Some(location) = control.location.clone()
                {
                    let short = control.key.strip_prefix(id).and_then(|k| k.strip_prefix('.')).unwrap_or(&control.key);
                    let label = control.chosen.clone().unwrap_or_else(|| control.label.clone());
                    let grant = craft_plugin_host::folders::Grant { location, label };
                    // its notes where the app keeps what it notes of a card's folder (version 1's
                    // too), gone when another folder is chosen
                    match self.store.as_deref() {
                        Some(store) => {
                            let notes = crate::plugin_file::chosen_folder_paths(store, id, &control.key).2;
                            grants.insert_noted(short, grant, notes);
                        }
                        None => grants.insert(short, grant),
                    }
                }
            }
        }
        grants
    }

    /// The app's way into folders, if it gave one.
    pub(crate) fn folder_access(&self) -> Option<Arc<dyn crate::folders::FolderAccess>> {
        self.folders.access()
    }

    /// Version 2 plugin `id`'s doors told its setting at `at` is `value` now.
    pub(crate) fn tell_doors(&self, id: &str, at: usize, value: f32) {
        self.hooks.control(id, at, value);
    }

    /// A value of the app's own a version 2 plugin holds changed: gathered again, and what was
    /// worked out from the plugins worked out again.
    pub(crate) fn held_changed(&self) {
        self.hooks.v2_rehook();
        self.hooks.bump();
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

    /// `value` set for a version 2 plugin's setting `key` while it isn't running, kept for it: the
    /// value it is set to, if `key` is one of a version 2 plugin's settings.
    pub(crate) fn set_off_v2_setting(&self, key: &str, value: Value) -> Option<Value> {
        let id = {
            let list = self.listed();
            let plugin = list.files.iter().find(|p| {
                let card = list.shapes.get(&p.id).is_some_and(|shape| shape.card);
                p.api > 0 && !card && key.strip_prefix(&p.id).is_some_and(|k| k.starts_with('.'))
            });
            plugin.map(|p| p.id.clone())?
        };
        if self.hooks.v2_host(&id).is_some() {
            return None;
        }
        crate::plugin_api::set_kept_setting(self.store.as_deref(), &id, key, value)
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
        let cards: std::collections::HashSet<String> = {
            let list = self.listed();
            list.shapes.iter().filter(|(_, shape)| shape.card).map(|(id, _)| id.clone()).collect()
        };
        for plugin in shown.iter_mut().filter(|p| p.api > 0) {
            // a card's controls and actions are its manifest's, as version 1's; menu items it adds
            // as it runs come after
            let card = cards.contains(&plugin.id);
            match self.hooks.v2_host(&plugin.id).filter(|_| plugin.on) {
                Some(host) => {
                    let registry = host.registry();
                    let items = registry.menu_items.iter().map(|m| m.action.clone());
                    if card {
                        plugin.actions.extend(items);
                    } else {
                        plugin.controls = registry.settings.clone();
                        plugin.actions = items.collect();
                    }
                }
                None if card => {}
                None => {
                    // off: its settings as it last gave them, at the values kept
                    let kept = crate::plugin_api::Kept::read(self.store.as_deref(), &plugin.id);
                    plugin.controls = kept.controls(&plugin.id);
                    plugin.actions.clear();
                }
            }
        }
    }

    /// Version 2 plugin `id`'s card's controls (none without a card), at their values.
    pub(crate) fn card_controls(&self, id: &str) -> Vec<super::PluginControl> {
        let list = self.listed();
        let card = list.shapes.get(id).is_some_and(|shape| shape.card);
        let plugin = list.files.iter().find(|p| p.id == id && card);
        plugin.map(|p| p.controls.clone()).unwrap_or_default()
    }

    /// One of a version 2 plugin's card's controls changed (`at` among them, `control` as it is
    /// now): the plugin told, as a `setting` message.
    pub(crate) fn tell_card_setting(&self, id: &str, control: &super::PluginControl) {
        if let Some(host) = self.hooks.v2_host(id) {
            let short = control.key().rsplit('.').next().unwrap_or_default();
            host.post(json!({ "type": "setting", "key": short, "value": crate::plugin_api::setting_value(control) }));
        }
    }

    /// A version 2 plugin's card's action `key`, run: sent to it as a command of its action's key
    /// (with where it came from, window pixels); false if `key` is no action of a version 2 plugin
    /// running.
    pub(crate) fn run_card_action(&self, key: &str, at: Option<crate::PanelPoint>) -> bool {
        let Some((id, short)) = key.rsplit_once('.') else { return false };
        let Some(host) = self.hooks.v2_host(id) else { return false };
        let card =
            self.listed().files.iter().any(|p| p.id == id && p.api > 0 && p.actions.iter().any(|a| a.key == key));
        if !card {
            return false;
        }
        host.registry().at = at;
        let args = at.map_or(Value::Null, |at| json!({ "x": at.x, "y": at.y }));
        host.post(json!({ "type": "command", "command": format!("{id}:{short}"), "args": args }));
        self.wake();
        true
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

    /// What the import screen adds about Restricted mode, for a file from outside the app.
    pub(crate) fn restricted_offer(&self, manifest: &crate::plugin_file::Manifest) -> Option<&'static str> {
        let list = self.listed();
        let own = list.shipped.apps_own(&manifest.id, Some(&manifest.shape.digest));
        (self.is_restricted() && !own).then_some(RESTRICTED_OFFER)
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
        let message = craft_plugin_host::trust::safe_mode_question(&crate::plugin_v2::app(), &names);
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
    use craft_plugin_host::trust::{LIVE_FILE, RESTRICTED_FILE};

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
