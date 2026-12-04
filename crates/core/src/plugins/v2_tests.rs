//! Version 2 plugins end to end: imported and kept, Restricted mode, safe mode, the commands, the
//! platform's doors, and the example plugin built with the SDK (`sdk/examples/hello-panel`, frozen
//! in `plugin-compat/api1/`) running a command, editing pixels, showing a panel and getting events.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::v2::RESTRICTED_NOTE;
use super::*;
use crate::commands::AppCommand;
use crate::plugin_api::Kept;
use crate::plugin_host::tests::module;

/// A folder of its own, empty, for a test's plugins.
fn store(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("procraft-v2-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.to_string_lossy().into_owned()
}

/// Waits (up to 20 seconds) until `ok`, which a plugin's thread makes so.
fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let started = Instant::now();
    while !ok() {
        assert!(started.elapsed() < Duration::from_secs(20), "waited too long for: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn manifest(id: &str, name: &str) -> Value {
    json!({
        "id": id, "name": name, "version": "1.0.0", "minAppVersion": "0.0.1", "api": 1,
        "author": "Jane Doe", "description": "A plugin of the tests."
    })
}

fn package(manifest: &Value, module: &[u8]) -> Vec<u8> {
    let mut zip = procraft_engine::zip::ZipWriter::new();
    zip.add(crate::plugin_v2::MANIFEST, manifest.to_string().as_bytes());
    zip.add(crate::plugin_run::MODULE, module);
    zip.finish()
}

/// A module making API calls, each a method and its arguments (JSON): `start`'s as it starts, and
/// `each`'s for every message.
fn calling(start: &[(&str, Value)], each: &[(&str, Value)]) -> Vec<u8> {
    let mut data = String::new();
    let mut at = 16_usize;
    let mut calls = |list: &[(&str, Value)]| {
        let mut code = String::new();
        for (method, args) in list {
            let args = args.to_string();
            let (m, a) = (at, at + method.len());
            at = a + args.len();
            data.push_str(&format!("(data (i32.const {m}) \"{method}{}\")\n", args.replace('"', "\\\"")));
            code.push_str(&format!(
                "(drop (call $call (i32.const {m}) (i32.const {}) (i32.const {a}) (i32.const {})))\n",
                method.len(),
                args.len()
            ));
        }
        code
    };
    let (start, each) = (calls(start), calls(each));
    module(&format!(
        r#"{data}
        (func (export "procraft_start") (result i32) {start} i32.const 0)
        (func (export "procraft_message") (param i32 i32) (result i32) {each} i32.const 0)"#
    ))
}

/// A plugin that does nothing.
fn quiet() -> Vec<u8> {
    calling(&[], &[])
}

fn card(plugins: &Plugins, id: &str) -> PluginInfo {
    plugins.plugins().into_iter().find(|p| p.id == id).expect("on the Plugins page")
}

fn runs(plugins: &Plugins, id: &str) -> bool {
    plugins.hooks.v2_host(id).is_some()
}

fn kept(dir: &str, id: &str) -> Kept {
    Kept::read(Some(Path::new(dir)), id)
}

const HELLO: &str = "jane.hello";

/// The app gone as a crash takes it: nothing of it runs after (its plugins' threads find it gone).
fn end_abruptly(plugins: Arc<Plugins>) {
    let hosts = plugins.hooks.v2_hosts();
    drop(plugins);
    for host in hosts {
        host.stop();
    }
}

#[test]
fn a_version_2_plugin_is_imported_kept_and_read_again_on_a_start() {
    let dir = store("keep");
    let plugins = Plugins::with_store(dir.clone());
    assert_eq!(plugins.install(package(&manifest(HELLO, "Hello"), &quiet())), None);
    let hello = card(&plugins, HELLO);
    assert_eq!((hello.api, hello.publisher.as_str(), hello.on), (1, "Jane Doe", false));
    assert_eq!(hello.holds, [PluginPart::Hooks]);
    // the import screen says what it may do
    let offer = plugins.inspect(package(&manifest(HELLO, "Hello"), &quiet()));
    assert!(offer.message.contains("anything ProCraft can do"), "{}", offer.message);
    // a start finds it, its files as the list the app wrote says
    assert_eq!(card(&Plugins::with_store(dir.clone()), HELLO).api, 1);
    let folder = PathBuf::from(&dir).join(HELLO).join("1.0.0");
    assert!(folder.join(crate::plugin_v2::FILES).is_file());
    // a version 1 file isn't one, nor one with a module of the wrong interface
    let v1 = crate::plugin_file::tests::coded("jane.old", &crate::plugin_run::tests::position_module("", ""));
    assert!(crate::plugin_file::read_package(&package(&v1, &quiet())).is_err());
    let broken = package(&manifest("jane.broken", "Broken"), &crate::plugin_run::tests::position_module("", ""));
    assert_eq!(plugins.install(broken).as_deref(), Some(crate::plugin_file::Refusal::Code.text()));
    // its module changed on the disk: it doesn't hold up, so it isn't there
    std::fs::write(folder.join(crate::plugin_run::MODULE), b"not what was kept").unwrap();
    assert!(Plugins::with_store(dir.clone()).plugins().iter().all(|p| p.id != HELLO));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_update_keeps_what_a_version_2_plugin_stored_and_removing_it_takes_it_away() {
    let dir = store("update");
    let plugins = Plugins::with_store(dir.clone());
    let storing = calling(&[("storage.set", json!({ "key": "n", "value": 7 }))], &[]);
    assert_eq!(plugins.install(package(&manifest(HELLO, "Hello"), &storing)), None);
    assert!(plugins.set_on(HELLO.into(), true));
    until("it stored", || kept(&dir, HELLO).storage.get("n") == Some(&json!(7)));
    // a folder granted to it, and its notes
    use craft_plugin_host::folders::Grants;
    let mut grants = Grants::read(Path::new(&dir), HELLO);
    let handle = grants.grant("/a/folder", "Folder").unwrap();
    grants.write(&crate::plugin_api::AppStorage, Path::new(&dir), HELLO).unwrap();
    let notes = grants.notes_path(&handle).unwrap();
    std::fs::create_dir_all(notes.parent().unwrap()).unwrap();
    std::fs::write(&notes, "[1]").unwrap();
    let mut newer = manifest(HELLO, "Hello");
    newer["version"] = json!("1.1.0");
    assert_eq!(plugins.install(package(&newer, &quiet())), None);
    assert_eq!(card(&plugins, HELLO).version, "1.1.0");
    assert_eq!(kept(&dir, HELLO).storage.get("n"), Some(&json!(7)), "an update keeps it");
    assert_eq!(Grants::read(Path::new(&dir), HELLO), grants, "and the folders granted to it");
    assert_eq!(std::fs::read_to_string(&notes).ok().as_deref(), Some("[1]"), "and their notes");
    assert!(plugins.remove(HELLO.into()).is_some());
    assert!(!PathBuf::from(&dir).join(HELLO).exists(), "removing it takes its folder");
    assert!(!runs(&plugins, HELLO));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn restricted_mode_keeps_plugins_from_outside_the_app_from_running_and_lets_the_app_s_own_run() {
    let dir = store("restricted");
    let plugins = Plugins::with_bundled(dir.clone());
    assert!(plugins.restricted(), "on as the app is installed");
    // importing says so; it comes in, but doesn't run
    let offer = plugins.inspect(package(&manifest(HELLO, "Hello"), &quiet()));
    assert!(offer.message.contains("Restricted mode is on"), "{}", offer.message);
    assert_eq!(plugins.install(package(&manifest(HELLO, "Hello"), &quiet())), None);
    assert!(!plugins.set_on(HELLO.into(), true));
    let held = card(&plugins, HELLO);
    assert_eq!((held.on, held.problem.as_deref()), (false, Some(RESTRICTED_NOTE)));
    assert!(!runs(&plugins, HELLO));
    // read back on from a start, it stays off
    plugins.read_kept(format!("{HELLO}.on"), "true".into());
    assert!(!card(&plugins, HELLO).on);
    // every plugin the app comes with still runs
    let bundled: Vec<String> = plugins.list.lock().unwrap().added.iter().map(|a| a.id.clone()).collect();
    assert_eq!(bundled.len(), crate::bundled::BUNDLED.len());
    for id in &bundled {
        assert!(plugins.set_on(id.clone(), true), "{id}");
        let shown = card(&plugins, id);
        assert!(shown.on && shown.problem.is_none(), "{id}: {:?}", shown.problem);
        // (those moved to version 2 run as version 2 plugins)
        let moved =
            crate::plugin_migrate_tests::MOVED.iter().any(|(n, _)| crate::plugin_migrate_tests::bundled_id(n) == *id);
        assert_eq!(shown.api, u32::from(moved), "{id} runs as it should");
    }
    // off: it was on, so it starts
    assert!(plugins.set_restricted(false));
    until("it runs", || runs(&plugins, HELLO));
    assert!(card(&plugins, HELLO).problem.is_none());
    // on again: it stops at once, and is remembered as on
    assert!(plugins.set_restricted(true));
    assert!(!runs(&plugins, HELLO));
    assert_eq!(card(&plugins, HELLO).problem.as_deref(), Some(RESTRICTED_NOTE));
    assert!(Plugins::with_bundled(dir.clone()).restricted(), "kept for the next start");
    assert!(plugins.set_restricted(false));
    until("it runs again", || runs(&plugins, HELLO));
    // turned off while Restricted mode is on, it stays off once it isn't
    assert!(plugins.set_restricted(true));
    assert!(plugins.set_on(HELLO.into(), false));
    assert!(plugins.set_restricted(false));
    assert!(!runs(&plugins, HELLO) && !card(&plugins, HELLO).on);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A plugin the app comes with, kept from an earlier build's file of the same version (Brush extras
/// 1.0.1 came with two builds, its code changed between them), is the app's own after an update:
/// the app's file takes its place, what was set on it is kept, Restricted mode doesn't hold it, and
/// Restricted mode turns off and on again.
#[test]
fn a_plugin_the_app_comes_with_kept_from_an_earlier_build_s_file_of_its_version_is_the_app_s_own() {
    let dir = store("same-version");
    let name = "brush-extras";
    let (_, bytes) = crate::bundled::BUNDLED.iter().find(|(n, _)| *n == name).unwrap();
    let package = crate::plugin_file::read_package(bytes).unwrap();
    let id = package.manifest.id.clone();
    // the earlier build's file: its version, other contents
    let mut manifest: Value = serde_json::from_slice(package.manifest_text()).unwrap();
    let said = manifest["description"].as_str().unwrap().to_owned();
    manifest["description"] = json!(format!("{said} An earlier build."));
    let code = package.file(crate::plugin_run::MODULE).unwrap();
    let earlier = crate::plugin_file::tests::pack(&manifest, &[(crate::plugin_run::MODULE, code)]);
    assert_eq!(crate::plugin_file::read_package(&earlier).unwrap().manifest.version, package.manifest.version);
    let shipped_then: Vec<(&str, &[u8])> =
        crate::bundled::BUNDLED.iter().map(|(n, b)| (*n, if *n == name { earlier.as_slice() } else { *b })).collect();
    // the earlier build: Restricted mode on (decided with nothing from outside), Brush extras on,
    // one of its features on
    let before = Plugins::shipping(Some(PathBuf::from(&dir)), &shipped_then);
    assert!(before.restricted());
    assert!(before.set_on(id.clone(), true));
    let feature = card(&before, &id).features.first().map(|f| f.control.key.clone()).expect("a feature");
    assert!(before.set_switch(feature.clone(), true));
    let shown = card(&before, &id);
    assert!(shown.on && shown.problem.is_none(), "{:?}", shown.problem);
    let lines = before.kept_lines();
    drop(before);
    // this build: the app's own file, under the same version
    let after = Plugins::shipping(Some(PathBuf::from(&dir)), crate::bundled::BUNDLED);
    for line in &lines {
        let (key, value) = line.split_once(' ').unwrap();
        after.read_kept(key.into(), value.into());
    }
    let shown = card(&after, &id);
    assert!(shown.on && shown.problem.is_none(), "held as from outside the app: {:?}", shown.problem);
    assert_eq!(shown.description, said, "the app's file in its place");
    assert!(shown.features.iter().any(|f| f.control.key == feature && f.control.on), "what was set is kept");
    assert!(!v2::community(&after.listed(), &id));
    // (started as the app starts them, once what was kept is read back)
    assert!(after.hooks().is_on(&id), "it runs");
    // and Restricted mode turns off, and on again, Brush extras running throughout
    assert!(after.restricted());
    assert!(after.set_restricted(false));
    assert!(!after.restricted());
    assert!(!Plugins::with_bundled(dir.clone()).restricted(), "off is kept for the next start");
    assert!(after.set_restricted(true));
    assert!(after.restricted() && after.hooks().is_on(&id));
    assert!(card(&after, &id).problem.is_none());
    drop(after);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_install_that_already_had_imported_plugins_finds_restricted_mode_off() {
    let dir = store("migrate");
    // imported on an app from before Restricted mode
    assert_eq!(Plugins::with_store(dir.clone()).install(package(&manifest(HELLO, "Hello"), &quiet())), None);
    assert_eq!(v2::read_restricted(Path::new(&dir)), None);
    let plugins = Plugins::with_bundled(dir.clone());
    assert!(!plugins.restricted(), "what they used goes on working");
    assert!(plugins.set_on(HELLO.into(), true));
    assert_eq!(v2::read_restricted(Path::new(&dir)), Some(false), "decided once, and kept");
    plugins.set_on(HELLO.into(), false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn after_ending_in_the_foreground_with_plugins_running_the_app_asks_and_holds_them_until_it_does() {
    let dir = store("safe");
    let live = PathBuf::from(&dir).join("live");
    let first = Plugins::with_store(dir.clone());
    assert_eq!(first.install(package(&manifest(HELLO, "Hello"), &quiet())), None);
    assert!(first.set_on(HELLO.into(), true));
    until("it runs", || runs(&first, HELLO));
    assert!(!live.exists(), "nothing noted while in the background");
    first.set_foreground(true);
    assert_eq!(std::fs::read_to_string(&live).unwrap(), HELLO);
    // the app ends here, in the foreground (killed, or crashed): nothing of it runs after
    end_abruptly(first);

    let second = Plugins::with_store(dir.clone());
    second.read_kept(format!("{HELLO}.on"), "true".into());
    let offer = second.safe_mode_offer().unwrap();
    assert_eq!((offer.ids.as_slice(), offer.names.as_slice()), (&[HELLO.to_owned()][..], &["Hello".to_owned()][..]));
    assert!(offer.message.contains("Hello"), "{}", offer.message);
    // the sessions taking the plugins up don't start it meanwhile
    let _ = second.hooks();
    assert!(!runs(&second, HELLO));
    // kept on: it starts, and nothing more is asked
    assert!(second.answer_safe_mode(false).is_empty());
    until("it runs", || runs(&second, HELLO));
    assert!(second.safe_mode_offer().is_none());
    second.set_foreground(true);
    end_abruptly(second);

    // turned off this time: the key to write it off under, and nothing noted after
    let third = Plugins::with_store(dir.clone());
    third.read_kept(format!("{HELLO}.on"), "true".into());
    assert!(third.safe_mode_offer().is_some());
    assert_eq!(third.answer_safe_mode(true), [format!("{HELLO}.on")]);
    assert!(!card(&third, HELLO).on);
    let _ = third.hooks();
    assert!(!runs(&third, HELLO));
    assert!(!live.exists());

    // to the background as it should: nothing to ask on the next start
    let fourth = Plugins::with_store(dir.clone());
    assert!(fourth.safe_mode_offer().is_none());
    assert!(fourth.set_on(HELLO.into(), true));
    until("it runs", || runs(&fourth, HELLO));
    fourth.set_foreground(true);
    assert!(live.exists());
    fourth.set_foreground(false);
    assert!(!live.exists());
    assert!(Plugins::with_store(dir.clone()).safe_mode_offer().is_none());
    fourth.set_on(HELLO.into(), false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_app_s_commands_are_listed_and_queued_for_the_app_and_a_plugin_s_go_to_it() {
    let dir = store("commands");
    let plugins = Plugins::with_store(dir.clone());
    let listed = plugins.commands();
    assert!(listed.iter().any(|c| c.name == "layer.new" && c.label == "New layer"));
    assert!(plugins.run_command("layer.new".into(), String::new()));
    assert!(plugins.run_command("brush.size-by".into(), r#"{"by": 0.1}"#.into()));
    assert!(!plugins.run_command("layer.explode".into(), String::new()));
    assert!(!plugins.run_command("brush.size-by".into(), "not json".into()));
    assert_eq!(
        plugins.take_commands(),
        [
            AppCommand::Quick { action: crate::QuickAction::NewLayer, x: 0.0, y: 0.0 },
            AppCommand::Key { shortcut: crate::KeyShortcut::BrushSize { by: 0.1 } },
        ]
    );
    assert!(plugins.take_commands().is_empty());
    // a plugin's own, registered as it starts, and run
    let registering = calling(
        &[("commands.register", json!({ "name": "go", "label": "Go" }))],
        &[("storage.set", json!({ "key": "ran", "value": true }))],
    );
    assert_eq!(plugins.install(package(&manifest(HELLO, "Hello"), &registering)), None);
    assert!(plugins.set_on(HELLO.into(), true));
    until("it registered", || plugins.commands().iter().any(|c| c.name == "jane.hello:go"));
    assert!(plugins.run_command("jane.hello:go".into(), String::new()));
    until("it ran", || kept(&dir, HELLO).storage.get("ran") == Some(&json!(true)));
    assert!(!plugins.run_command("jane.hello:nothing".into(), String::new()));
    plugins.set_on(HELLO.into(), false);
    assert!(plugins.commands().iter().all(|c| c.name != "jane.hello:go"), "gone with it");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A platform of the tests: requests answered at once, wakes and pickers counted.
#[derive(Default)]
struct Fake {
    wakes: AtomicU32,
    asked: Mutex<Vec<String>>,
    picks: AtomicU32,
}

impl PluginPlatform for Fake {
    fn wake(&self) {
        self.wakes.fetch_add(1, Ordering::Relaxed);
    }

    fn fetch(&self, request: PluginRequest) -> PluginResponse {
        self.asked.lock().unwrap().push(format!("{} {}", request.method, request.url));
        PluginResponse {
            status: 200,
            headers: vec![PluginHeader { name: "Content-Type".into(), value: "text/plain".into() }],
            body: b"hi".to_vec(),
            error: None,
        }
    }

    fn pick_file(&self, _plugin: String, _request: u64, _accept: Vec<String>) -> bool {
        self.picks.fetch_add(1, Ordering::Relaxed);
        true
    }
}

#[test]
fn requests_pickers_timers_and_notices_go_through_the_platform_and_come_back_as_messages() {
    let dir = store("platform");
    let plugins = Plugins::with_store(dir.clone());
    let fake = Arc::new(Fake::default());
    plugins.use_platform(Arc::clone(&fake) as Arc<dyn PluginPlatform>);
    let asking = calling(
        &[
            ("http.request", json!({ "url": "https://example.com/data", "method": "post", "body": "aGk=" })),
            ("files.pick", json!({ "accept": ["image/png"] })),
            ("timers.after", json!({ "ms": 10 })),
            ("ui.notice", json!({ "text": "Hello there" })),
        ],
        &[("storage.set", json!({ "key": "told", "value": true }))],
    );
    assert_eq!(plugins.install(package(&manifest(HELLO, "Hello"), &asking)), None);
    assert!(plugins.set_on(HELLO.into(), true));
    until("the request was made", || fake.asked.lock().unwrap().len() == 1);
    assert_eq!(fake.asked.lock().unwrap()[0], "POST https://example.com/data");
    assert_eq!(fake.picks.load(Ordering::Relaxed), 1);
    until("an answer or the timer came back", || kept(&dir, HELLO).storage.get("told") == Some(&json!(true)));
    until("the app was woken", || fake.wakes.load(Ordering::Relaxed) > 0);
    assert_eq!(plugins.hooks.take_said().as_deref(), Some("Hello there"));
    // a file picked comes into its folder
    plugins.file_picked(HELLO.into(), 2, "my photo.png".into(), Some(b"png".to_vec()));
    let picked = PathBuf::from(&dir).join(HELLO).join("data").join("picked").join("my_photo.png");
    until("the file was put there", || picked.is_file());
    plugins.set_on(HELLO.into(), false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_plugin_that_traps_or_never_ends_is_switched_off_and_says_why() {
    let dir = store("stops");
    let plugins = Plugins::with_store(dir.clone());
    let trapping = module(
        r#"(func (export "procraft_start") (result i32) unreachable)
           (func (export "procraft_message") (param i32 i32) (result i32) i32.const 0)"#,
    );
    assert_eq!(plugins.install(package(&manifest(HELLO, "Hello"), &trapping)), None);
    assert!(plugins.set_on(HELLO.into(), true));
    until("it was switched off", || !card(&plugins, HELLO).on);
    assert_eq!(card(&plugins, HELLO).problem.as_deref(), Some(Stop::Crashed.text()));
    // stays off through a start, until turned on
    assert!(!card(&Plugins::with_store(dir.clone()), HELLO).on);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The example plugin, as frozen in the compatibility suite.
fn hello_panel() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin-compat/api1/hello-panel.procraft-plugin");
    std::fs::read(path).unwrap()
}

const EXAMPLE: &str = "example.hello-panel";

#[test]
fn the_example_plugin_runs_a_command_edits_pixels_shows_a_panel_and_is_told_events() {
    let dir = store("example");
    let plugins = Plugins::with_store(dir.clone());
    assert_eq!(plugins.install(hello_panel()), None);
    assert!(plugins.set_on(EXAMPLE.into(), true));
    // what it put in the app as it started: its commands, menu items and settings
    until("it started", || plugins.commands().iter().any(|c| c.name == "example.hello-panel:hello"));
    until("it subscribed", || plugins.hooks.v2_listens(crate::plugin_host::PluginEvent::DocumentOpen));
    let shown = card(&plugins, EXAMPLE);
    assert_eq!(shown.controls.len(), 2, "{:?}", shown.controls);
    assert_eq!(shown.actions.len(), 2);
    let layers_row = plugins.actions_in(PluginPlace::Layers);
    assert_eq!(layers_row.iter().map(|a| a.key.as_str()).collect::<Vec<_>>(), ["example.hello-panel.hello"]);
    // the artwork opened: on a GPU if there is one, to read its pixels
    let gpu = crate::tests::session(64, 128);
    if std::env::var_os("PROCRAFT_TEST_PLUGIN_UNDO").is_some() {
        assert!(gpu.is_some(), "plugin undo needs a GPU canvas");
    }
    let session = gpu.clone().unwrap_or_else(|| crate::CanvasSession::new(64, 64));
    session.set_color(1.0, 0.0, 0.0);
    session.use_plugins(Arc::clone(&plugins));
    until("it was told the artwork opened", || kept(&dir, EXAMPLE).storage.get("opened") == Some(&json!(1)));
    // its menu item in the Layers panel: a layer, a frame painted, the canvas fitted, a panel
    let before = session.layers().len();
    assert!(plugins.run_action("example.hello-panel.hello".into(), Arc::clone(&session)));
    until("its panel showed", || plugins.panel().is_some());
    until("its message was done", || session.shared.lock().plugin_stepping == 0);
    let layers = session.layers();
    assert_eq!(layers.len(), before + 1);
    let hello = layers.iter().find(|l| l.name == "Hello").expect("its layer");
    let panel = plugins.panel().unwrap();
    assert_eq!(panel.title, "Hello");
    assert!(matches!(&panel.rows[1], crate::PanelRow::Button { label } if label == "Paint the frame again"));
    let commands = plugins.take_commands();
    assert!(
        commands.iter().any(|c| matches!(c, AppCommand::Quick { action: crate::QuickAction::FitCanvas, .. })),
        "{commands:?}"
    );
    let painted = kept(&dir, EXAMPLE).storage.get("painted").cloned();
    assert_eq!(kept(&dir, EXAMPLE).storage.get("hello_layer"), Some(&json!(hello.id)));
    if gpu.is_some() {
        assert_eq!(painted, Some(json!(true)));
        assert_eq!(crate::tests::pixel(&session, 0, 0), [255, 0, 0, 255], "its frame, in the paint colour");
        assert_ne!(crate::tests::pixel(&session, 32, 32), [255, 0, 0, 255], "inside it, as it was");
        // The canvas holds the undo history.
        session.undo();
        assert_eq!(session.layers().len(), before, "one undo takes its layer and its frame back");
        session.redo();
        assert!(session.layers().iter().any(|layer| layer.id == hello.id), "redo brings the layer back");
    }
    // its panel touched: it is told by the row's key
    assert!(plugins.panel_touched(1, 1.0, Arc::clone(&session)));
    until("it was told the touch", || kept(&dir, EXAMPLE).storage.get("repainted") == Some(&json!(1)));
    // its settings, set on its card: kept with it, and it told
    assert_eq!(plugins.set_slider("example.hello-panel.frame".into(), 9.4), Some(9.0));
    assert_eq!(kept(&dir, EXAMPLE).settings.get("frame"), Some(&json!(9.0)));
    assert!(plugins.set_switch("example.hello-panel.count_strokes".into(), true));
    // a stroke ended
    session.tell_plugins(crate::plugin_run::Hook::StrokeKept);
    until("it counted the stroke", || kept(&dir, EXAMPLE).storage.get("strokes") == Some(&json!(1)));
    // the person closes its panel, then turns it off: gone, with what it put in the app
    plugins.close_panel();
    assert!(plugins.panel().is_none());
    assert!(plugins.set_on(EXAMPLE.into(), false));
    assert!(!runs(&plugins, EXAMPLE));
    assert!(plugins.actions_in(PluginPlace::Layers).is_empty());
    // its settings stay on its card, as it last gave them, to set while it is off
    assert_eq!(card(&plugins, EXAMPLE).controls.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_plugin_in_the_compatibility_suite_still_loads() {
    let suite = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin-compat");
    let mut found = 0;
    for api in std::fs::read_dir(&suite).unwrap() {
        let api = api.unwrap().path();
        if !api.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(&api).unwrap() {
            let path = file.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("procraft-plugin") {
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            let package = crate::plugin_file::read_package(&bytes)
                .unwrap_or_else(|e| panic!("{} no longer loads: {e:?}", path.display()));
            assert!(package.manifest.api >= 1, "{}", path.display());
            found += 1;
        }
    }
    assert!(found >= 1, "the suite holds the example at least");
}

#[test]
fn a_plugin_is_told_of_exports_and_subscribes_only_to_events_this_app_has() {
    let dir = store("exports");
    let plugins = Plugins::with_store(dir.clone());
    assert!(plugins.set_restricted(false));
    let id = "jane.exports";
    let code = calling(
        &[
            ("events.subscribe", json!({ "events": ["export.done", "gallery.open"] })),
            // (no frames to change here: refused, the rest kept)
            ("events.subscribe", json!({ "events": ["frame.change"] })),
        ],
        &[("storage.set", json!({ "key": "told", "value": 1 }))],
    );
    assert_eq!(plugins.install(package(&manifest(id, "Exports"), &code)), None);
    assert!(plugins.set_on(id.into(), true));
    until("it subscribed", || plugins.hooks.v2_listens(crate::plugin_host::PluginEvent::ExportDone));
    assert!(plugins.hooks.v2_listens(crate::plugin_host::PluginEvent::GalleryOpen));
    assert!(!plugins.hooks.v2_listens(crate::plugin_host::PluginEvent::FrameChange), "no frames here");
    assert_eq!(kept(&dir, id).storage.get("told"), None);
    // a time-lapse exported: told, whether or not a folder takes it
    assert!(!plugins.video_exported("cat.mp4".into(), "Cat".into()));
    until("it was told", || kept(&dir, id).storage.get("told") == Some(&json!(1)));
    drop(plugins);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_plugin_reaches_the_folder_its_card_was_given_and_no_other() {
    let dir = store("granted");
    let outside = std::env::temp_dir().join(format!("procraft-granted-folder-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(&outside).unwrap();
    let plugins = Plugins::with_store(dir.clone());
    assert!(plugins.set_restricted(false));
    plugins.use_folder_access(Arc::new(crate::folders::PlainFolderAccess), dir.clone());
    let id = "jane.granted";
    let mut m = manifest(id, "Granted");
    m["controls"] = json!([{ "key": "folder", "type": "folder", "label": "Folder" }]);
    let code = calling(
        &[("commands.register", json!({ "name": "save", "label": "Save" }))],
        &[
            ("files.write", json!({ "folder": "folder", "path": "Cat.txt", "data": "Y2F0" })),
            ("files.write", json!({ "folder": "elsewhere", "path": "Dog.txt", "data": "ZG9n" })),
            ("storage.set", json!({ "key": "saved", "value": 1 })),
        ],
    );
    assert_eq!(plugins.install(package(&m, &code)), None);
    assert!(plugins.set_on(id.into(), true));
    until("it started", || plugins.commands().iter().any(|c| c.name == format!("{id}:save")));
    // no folder given yet: nothing written anywhere
    assert!(plugins.run_command(format!("{id}:save"), String::new()));
    until("it ran", || kept(&dir, id).storage.get("saved") == Some(&json!(1)));
    assert!(!outside.join("Cat.txt").exists());
    // given on its card: written there, whole; a folder it wasn't given still refused
    assert!(plugins.set_folder(format!("{id}.folder"), outside.to_string_lossy().into_owned(), "Outside".into()));
    assert!(plugins.run_command(format!("{id}:save"), String::new()));
    until("it wrote", || outside.join("Cat.txt").exists());
    assert_eq!(std::fs::read(outside.join("Cat.txt")).unwrap(), b"cat");
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1, "only the file it was asked for");
    drop(plugins);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&outside);
}
