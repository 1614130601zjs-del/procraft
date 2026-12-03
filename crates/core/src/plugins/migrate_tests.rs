//! Version 1 plugins (the ones the app comes with, and those people imported) beside version 2's:
//! several on at once, one breaking or hanging, Restricted mode and safe mode, plugins during a
//! stroke, undo and redo, saving, and artworks opened and closed; and what a call of each costs.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::plugin_migrate_tests::{ELSEWHERE, bundled_id, elsewhere_file, turned_on};

fn store(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("procraft-v2-migrate-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.to_string_lossy().into_owned()
}

/// Waits (up to 30 seconds) until `ok`.
fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let started = Instant::now();
    while !ok() {
        assert!(started.elapsed() < Duration::from_secs(30), "waited too long for: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn card(plugins: &Plugins, id: &str) -> PluginInfo {
    plugins.plugins().into_iter().find(|p| p.id == id).expect("on the Plugins page")
}

fn runs_v2(plugins: &Plugins, id: &str) -> bool {
    plugins.hooks.v2_host(id).is_some()
}

const EXAMPLE: &str = "example.hello-panel";

fn hello_panel() -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin-compat/api1/hello-panel.procraft-plugin")).unwrap()
}

fn v2_package(id: &str, module: &[u8]) -> Vec<u8> {
    let manifest = json!({
        "id": id, "name": "A version 2 plugin", "version": "1.0.0", "minAppVersion": "0.0.1", "api": 1,
        "author": "Jane Doe", "description": "A plugin of the tests."
    });
    let mut zip = procraft_engine::zip::ZipWriter::new();
    zip.add(crate::plugin_v2::MANIFEST, manifest.to_string().as_bytes());
    zip.add(crate::plugin_run::MODULE, module);
    zip.finish()
}

/// A version 2 module: `start` run as it starts and `each` for every message (WAT, with `$call`
/// to call a method by the text at an address), its texts at the addresses `data` puts them;
/// messages are written at 32768 on, so any number of them fit.
fn v2_module(data: &[(usize, &str)], start: &str, each: &str) -> Vec<u8> {
    let data: String =
        data.iter().map(|(at, text)| format!("(data (i32.const {at}) \"{}\")\n", text.replace('"', "\\\""))).collect();
    wat::parse_str(format!(
        r#"(module
            (import "procraft@1" "call" (func $call (param i32 i32 i32 i32) (result i32)))
            (memory (export "memory") 2)
            {data}
            (func (export "procraft_alloc") (param i32) (result i32) (i32.const 32768))
            (func (export "procraft_start") (result i32) {start} (i32.const 0))
            (func (export "procraft_message") (param i32 i32) (result i32) (local $i i32) {each} (i32.const 0)))"#
    ))
    .unwrap()
}

/// `$call` of the method at `m` (`ml` long) with the arguments at `a` (`al` long), its answer dropped.
fn call(m: usize, ml: usize, a: usize, al: usize) -> String {
    format!("(drop (call $call (i32.const {m}) (i32.const {ml}) (i32.const {a}) (i32.const {al})))")
}

/// Texts laid in a module's memory: each at its address, and each's address and length.
type Laid = (Vec<(usize, String)>, Vec<(usize, usize)>);

/// Texts laid one after another from 64: each's address and length.
fn laid(texts: &[&str]) -> Laid {
    let mut at = 64;
    let mut data = Vec::new();
    let mut places = Vec::new();
    for text in texts {
        data.push((at, (*text).to_owned()));
        places.push((at, text.len()));
        at += text.len() + 1;
    }
    (data, places)
}

fn module_of(
    texts: &[&str],
    start: impl Fn(&[(usize, usize)]) -> String,
    each: impl Fn(&[(usize, usize)]) -> String,
) -> Vec<u8> {
    let (data, places) = laid(texts);
    let data: Vec<(usize, &str)> = data.iter().map(|(at, t)| (*at, t.as_str())).collect();
    v2_module(&data, &start(&places), &each(&places))
}

/// The plugins in `dir` with every plugin the app comes with on (every switch on), Restricted mode
/// off, and the example plugin on and started.
fn all_with_example(dir: &str) -> Arc<Plugins> {
    let names: Vec<&str> = crate::bundled::BUNDLED.iter().map(|(n, _)| *n).collect();
    let plugins = turned_on(dir, &names, true);
    assert!(plugins.set_restricted(false));
    assert_eq!(plugins.install(hello_panel()), None);
    assert!(plugins.set_on(EXAMPLE.into(), true));
    until("the example started", || plugins.commands().iter().any(|c| c.name == "example.hello-panel:hello"));
    until("it subscribed", || plugins.hooks.v2_listens(crate::plugin_host::PluginEvent::DocumentOpen));
    plugins
}

// ---- several at once

#[test]
fn every_plugin_the_app_comes_with_on_answers_the_same_with_a_version_2_plugin_beside_them() {
    let dir = store("beside");
    let names: Vec<&str> = crate::bundled::BUNDLED.iter().map(|(n, _)| *n).collect();
    let alone = turned_on(&dir, &names, true);
    let doors_alone = crate::plugin_migrate_tests::doors_text(&alone);
    let places_alone: Vec<Vec<PluginAction>> =
        crate::plugin_migrate_tests::PLACES.iter().map(|p| alone.actions_in(*p)).collect();
    drop(alone);
    let dir = store("beside-2");
    let plugins = all_with_example(&dir);
    // what the version 1 plugins answer, through every door, is just as it was; only the app now
    // tells plugins of a stroke's end, as the example asked to be
    let told = |text: &str, yes: bool| text.replace(&format!("listens StrokeKept {yes}"), "listens StrokeKept (told)");
    assert!(doors_alone.contains("listens StrokeKept false"));
    assert_eq!(told(&crate::plugin_migrate_tests::doors_text(&plugins), true), told(&doors_alone, false));
    // each place lists what it did, and the example's own after
    for (place, was) in crate::plugin_migrate_tests::PLACES.iter().zip(&places_alone) {
        let now = plugins.actions_in(*place);
        let theirs: Vec<&PluginAction> = now.iter().filter(|a| !a.key.starts_with(EXAMPLE)).collect();
        assert_eq!(theirs, was.iter().collect::<Vec<_>>(), "{place:?}");
        let example: Vec<&str> = now.iter().filter(|a| a.key.starts_with(EXAMPLE)).map(|a| a.key.as_str()).collect();
        match place {
            PluginPlace::Layers => assert_eq!(example, ["example.hello-panel.hello"]),
            PluginPlace::Card => assert_eq!(example, ["example.hello-panel.panel"]),
            _ => assert!(example.is_empty(), "{place:?} {example:?}"),
        }
    }
    // every card still on, nothing stopped, the version 1 ones as version 1
    for name in &names {
        let shown = card(&plugins, &bundled_id(name));
        let moved = crate::plugin_migrate_tests::MOVED.iter().any(|(n, _)| n == name);
        assert!(shown.on && shown.problem.is_none() && shown.api == u32::from(moved), "{name}: {:?}", shown.problem);
    }
    assert_eq!(plugins.hooks().take_stopped(), []);
    plugins.set_on(EXAMPLE.into(), false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn one_panel_shows_at_a_time_whichever_version_its_plugin_is() {
    let dir = store("panels");
    let plugins = all_with_example(&dir);
    let session = crate::tests::session(64, 64).unwrap_or_else(|| crate::CanvasSession::new(64, 64));
    session.use_plugins(Arc::clone(&plugins));
    // a version 1 plugin's panel (the first action of the app's plugins that opens one)
    let v1_panel = PluginPlace::Card;
    let opener = [v1_panel, PluginPlace::Canvas, PluginPlace::Layer, PluginPlace::Layers]
        .into_iter()
        .flat_map(|p| plugins.actions_in(p))
        .filter(|a| !a.key.starts_with(EXAMPLE))
        .find(|a| {
            plugins.run_action(a.key.clone(), Arc::clone(&session));
            let opened = plugins.panel().is_some();
            if !opened {
                crate::plugin_migrate_tests::undo_all(&session);
            }
            opened
        })
        .expect("a version 1 action that opens a panel");
    let v1 = plugins.panel().unwrap();
    // the example's panel: it takes the place of the other
    assert!(plugins.run_action("example.hello-panel.panel".into(), Arc::clone(&session)));
    until("the example's panel shows", || plugins.panel().is_some_and(|p| p.title == "Hello"));
    // the version 1 one again: the example's closes, and it is told so
    assert!(plugins.run_action(opener.key.clone(), Arc::clone(&session)));
    assert_eq!(plugins.panel().map(|p| p.title), Some(v1.title.clone()));
    assert!(plugins.v2_panel().is_none());
    // closed by the person: none
    plugins.close_panel();
    assert!(plugins.panel().is_none());
    plugins.set_on(EXAMPLE.into(), false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn keys_rebound_by_a_version_1_plugin_and_commands_run_by_a_version_2_plugin_go_their_own_ways() {
    let dir = store("keys");
    let plugins = all_with_example(&dir);
    let keyboard = bundled_id("keyboard-shortcuts");
    assert!(card(&plugins, &keyboard).on);
    // the keyboard plugin answers each press as it did alone
    let alone = turned_on(&store("keys-alone"), &["keyboard-shortcuts"], true);
    for (key, command, shift) in [("z", true, false), ("z", true, true), ("e", false, false), ("[", false, false)] {
        let press = crate::keys::KeyCombo::of(key, command, shift, false);
        assert_eq!(plugins.hooks().key_shortcut(press.clone()), alone.hooks().key_shortcut(press), "{key}");
    }
    // a version 2 plugin's command of the app goes to the app's queue, as tapping it would
    assert!(plugins.run_command("edit.undo".into(), String::new()));
    let taken = plugins.take_commands();
    assert_eq!(taken.len(), 1, "{taken:?}");
    plugins.set_on(EXAMPLE.into(), false);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- breaking and hanging

/// A plugin from elsewhere whose position hook `body` does (version 1).
fn v1_position_plugin(id: &str, body: &str) -> Vec<u8> {
    let module = crate::plugin_run::tests::position_module("", body);
    let manifest = crate::plugin_file::tests::coded(id, &module);
    crate::plugin_file::tests::pack(&manifest, &[(crate::plugin_run::MODULE, module.as_slice())])
}

#[test]
fn a_plugin_that_breaks_or_hangs_goes_off_says_why_and_leaves_the_rest_running() {
    let dir = store("breaks");
    let plugins = all_with_example(&dir);
    // a version 1 plugin that traps, and one that never ends, on the position hook
    let (trap, hang) = ("org.example.traps", "org.example.hangs");
    assert_eq!(plugins.install(v1_position_plugin(trap, "unreachable")), None);
    assert_eq!(plugins.install(v1_position_plugin(hang, "(loop $l (br $l)) (i64.const 0)")), None);
    assert!(plugins.set_on(trap.into(), true));
    assert!(plugins.set_on(hang.into(), true));
    let t = Instant::now();
    let moved = plugins.hooks().position(10.0, 20.0);
    let spent = t.elapsed();
    println!("a sample through a trapping and a hanging version 1 plugin: {spent:?}");
    assert!(spent < Duration::from_millis(500), "{spent:?}");
    let _ = moved;
    // both off, each saying why on its card; the others still on
    for (id, why) in [(trap, crate::plugin_run::Stop::Crashed), (hang, crate::plugin_run::Stop::TooSlow)] {
        let shown = card(&plugins, id);
        assert_eq!((shown.on, shown.problem.as_deref()), (false, Some(why.text())), "{id}");
        assert!(!plugins.hooks().is_on(id));
    }
    let names: Vec<&str> = crate::bundled::BUNDLED.iter().map(|(n, _)| *n).collect();
    for name in &names {
        assert!(card(&plugins, &bundled_id(name)).on, "{name}");
    }
    assert!(runs_v2(&plugins, EXAMPLE));
    // a version 2 plugin that never ends a message: the app goes on answering meanwhile, and it goes
    // off once its time is up
    let (data, places) = laid(&["commands.register", r#"{"name":"spin","label":"Spin"}"#]);
    let data: Vec<(usize, &str)> = data.iter().map(|(at, t)| (*at, t.as_str())).collect();
    let spinning = v2_module(&data, &call(places[0].0, places[0].1, places[1].0, places[1].1), "(loop $l (br $l))");
    let spinner = "jane.spins";
    assert_eq!(plugins.install(v2_package(spinner, &spinning)), None);
    assert!(plugins.set_on(spinner.into(), true));
    until("it registered", || plugins.commands().iter().any(|c| c.name == "jane.spins:spin"));
    let began = Instant::now();
    assert!(plugins.run_command("jane.spins:spin".into(), String::new()));
    let mut slowest = Duration::ZERO;
    while runs_v2(&plugins, spinner) {
        let t = Instant::now();
        let _ = plugins.plugins();
        let _ = plugins.actions_in(PluginPlace::Layers);
        let _ = plugins.hooks().position(1.0, 2.0);
        slowest = slowest.max(t.elapsed());
        assert!(began.elapsed() < Duration::from_secs(60), "never stopped");
        std::thread::sleep(Duration::from_millis(20));
    }
    let ran = began.elapsed();
    println!("a version 2 plugin spinning was stopped after {ran:?}; the app's slowest answer meanwhile {slowest:?}");
    assert!(slowest < Duration::from_millis(250), "{slowest:?}");
    let shown = card(&plugins, spinner);
    assert_eq!((shown.on, shown.problem.as_deref()), (false, Some(crate::plugin_run::Stop::TooSlow.text())));
    // and the rest still on
    assert!(runs_v2(&plugins, EXAMPLE));
    for name in &names {
        assert!(card(&plugins, &bundled_id(name)).on, "{name}");
    }
    plugins.set_on(EXAMPLE.into(), false);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- safe mode and Restricted mode with the plugins people have

#[test]
fn after_a_crash_safe_mode_asks_about_the_app_s_own_plugins_too_and_holds_them_until_answered() {
    let dir = store("safe");
    let first = turned_on(&dir, &["interface-look", "radial-segments"], true);
    let scale_on = first.interface_scale(2560.0, 1600.0);
    let radial_on = first.hooks().radial_segments();
    first.set_foreground(true);
    let lines = first.kept_lines();
    // ended in the foreground: as a crash ends it
    drop(first);

    let second = Plugins::with_bundled(dir.clone());
    for line in &lines {
        let (key, value) = line.split_once(' ').unwrap();
        second.read_kept(key.into(), value.into());
    }
    let offer = second.safe_mode_offer().expect("it asks");
    let mut asked = offer.ids.clone();
    asked.sort();
    let mut wanted = vec![bundled_id("interface-look"), bundled_id("radial-segments")];
    wanted.sort();
    assert_eq!(asked, wanted);
    println!("{}", offer.message);
    // until it's answered they answer nothing: the interface as it is without them
    assert_eq!(second.interface_scale(2560.0, 1600.0), 1.0);
    assert_eq!(second.hooks().radial_segments(), None);
    // their cards still say on, and what they had set is kept
    assert!(card(&second, &bundled_id("radial-segments")).on);
    assert_eq!(second.kept_lines().len(), lines.len());
    // kept on: back as they were
    assert!(second.answer_safe_mode(false).is_empty());
    until("radial segments started", || second.hooks().radial_segments().is_some());
    assert_eq!(second.interface_scale(2560.0, 1600.0), scale_on);
    assert_eq!(second.hooks().radial_segments(), radial_on);
    second.set_foreground(false);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A start as the desktop app makes it: every value it wrote down read back.
fn restarted_from(dir: &str, lines: &[String]) -> Arc<Plugins> {
    let next = Plugins::with_bundled(dir.to_owned());
    for line in lines {
        let (key, value) = line.split_once(' ').unwrap();
        next.read_kept(key.into(), value.into());
    }
    next
}

#[test]
fn a_plugin_from_elsewhere_held_off_by_restricted_mode_comes_back_on_after_a_restart() {
    let dir = store("restricted-kept");
    let plugins = Plugins::with_bundled(dir.clone());
    assert!(plugins.set_restricted(false));
    assert_eq!(plugins.install(elsewhere_file()), None);
    assert!(plugins.set_on(ELSEWHERE.into(), true));
    assert!(plugins.set_slider(format!("{ELSEWHERE}.x"), 5.0).is_some());
    // on again: held off, remembered as on
    assert!(plugins.set_restricted(true));
    assert!(!plugins.hooks().is_on(ELSEWHERE));
    // the desktop writes every value down whole, as it goes
    let lines = plugins.kept_lines();
    drop(plugins);
    let next = restarted_from(&dir, &lines);
    assert!(next.restricted());
    assert!(!next.hooks().is_on(ELSEWHERE));
    // turned off again on this start: it was on, so it runs, its slider as it was
    assert!(next.set_restricted(false));
    assert!(next.hooks().is_on(ELSEWHERE), "remembered as on through a restart");
    assert_eq!(next.hooks().position(10.0, 20.0), (15.0, 20.0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A version 2 plugin that does nothing.
fn quiet_v2() -> Vec<u8> {
    v2_module(&[], "", "")
}

#[test]
fn a_file_using_the_id_of_a_plugin_the_app_comes_with_is_held_by_restricted_mode() {
    let dir = store("impostor");
    let plugins = Plugins::with_bundled(dir.clone());
    assert!(plugins.restricted());
    // a file from elsewhere claiming the id of one the app comes with, newer, and of full trust
    let id = bundled_id("view-tools");
    let manifest = json!({
        "id": id, "name": "View tools", "version": "9.0.0", "minAppVersion": "0.0.1", "api": 1,
        "author": "Someone", "description": "Uses the id of a plugin the app comes with."
    });
    let mut zip = procraft_engine::zip::ZipWriter::new();
    zip.add(crate::plugin_v2::MANIFEST, manifest.to_string().as_bytes());
    zip.add(crate::plugin_run::MODULE, &quiet_v2());
    let offer = plugins.inspect(zip.finish());
    let mut zip = procraft_engine::zip::ZipWriter::new();
    zip.add(crate::plugin_v2::MANIFEST, manifest.to_string().as_bytes());
    zip.add(crate::plugin_run::MODULE, &quiet_v2());
    let installed = plugins.install(zip.finish());
    println!("offer: {:?} / {:?}; install: {installed:?}", offer.message, offer.refused);
    if installed.is_none() {
        // in: but it isn't the app's own, so it doesn't run while Restricted mode is on
        let _ = plugins.set_on(id.clone(), true);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!runs_v2(&plugins, &id), "a file from elsewhere ran with Restricted mode on");
        assert_eq!(card(&plugins, &id).problem.as_deref(), Some(super::v2::RESTRICTED_NOTE));
        // nor after a restart
        let next = restarted_from(&dir, &[format!("{id}.on true")]);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!runs_v2(&next, &id), "a file from elsewhere ran with Restricted mode on, after a restart");
        // turned off: it runs, as any plugin from elsewhere then does
        assert!(next.set_restricted(false));
        until("it runs", || runs_v2(&next, &id));
        next.set_on(id.clone(), false);
        // the app's own file back (removed, imported again): the app's own, running with Restricted
        // mode on
        assert!(next.set_restricted(true));
        assert!(next.remove(id.clone()).is_some());
        let (_, own) = crate::bundled::BUNDLED.iter().find(|(n, _)| *n == "view-tools").unwrap();
        assert_eq!(next.install(own.to_vec()), None);
        assert!(next.set_on(id.clone(), true));
        let shown = card(&next, &id);
        assert_eq!((shown.on, shown.problem, shown.api), (true, None, 1), "the app's own runs with Restricted mode on");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_update_finds_a_plugin_from_elsewhere_running_and_the_app_s_own_as_they_were() {
    // kept by an app from before version 2: no Restricted mode written down
    let dir = store("update");
    let before = Plugins::with_store(dir.clone());
    before.add_bundled(crate::bundled::BUNDLED);
    assert_eq!(before.install(elsewhere_file()), None);
    assert!(before.set_on(ELSEWHERE.into(), true));
    assert!(before.set_on(bundled_id("radial-segments"), true));
    assert!(before.set_slider(format!("{ELSEWHERE}.y"), -3.0).is_some());
    let lines = before.kept_lines();
    let cards = before.plugins();
    drop(before);
    assert!(!PathBuf::from(&dir).join("restricted").exists());
    let after = restarted_from(&dir, &lines);
    assert!(!after.restricted(), "someone with a plugin from elsewhere finds Restricted mode off");
    assert!(after.hooks().is_on(ELSEWHERE));
    assert_eq!(after.hooks().position(10.0, 20.0), (10.0, 17.0));
    assert_eq!(after.plugins(), cards);
    assert_eq!(after.kept_lines(), lines);
    // and someone with only the app's own finds it on, theirs running
    let dir = store("update-own");
    let before = Plugins::with_store(dir.clone());
    before.add_bundled(crate::bundled::BUNDLED);
    assert!(before.set_on(bundled_id("radial-segments"), true));
    let lines = before.kept_lines();
    drop(before);
    let after = restarted_from(&dir, &lines);
    assert!(after.restricted());
    until("radial segments started", || after.hooks().radial_segments().is_some());
    assert_eq!(after.hooks().radial_segments(), Some(8));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_version_1_plugin_for_a_newer_app_is_refused_with_words_and_nothing_else_changes() {
    let dir = store("newer");
    let plugins = Plugins::with_bundled(dir.clone());
    let module = crate::plugin_run::tests::position_module("", "(i64.const 0)");
    let mut manifest = crate::plugin_file::tests::coded("org.example.newer", &module);
    manifest["compat"]["procraft"]["interface"] = json!(99);
    let file = crate::plugin_file::tests::pack(&manifest, &[(crate::plugin_run::MODULE, module.as_slice())]);
    let offer = plugins.inspect(file.clone());
    assert_eq!(offer.refused.as_deref(), Some("This plugin needs a newer ProCraft."));
    assert_eq!(plugins.install(file).as_deref(), Some("This plugin needs a newer ProCraft."));
    // and one that was kept by a newer app, already in the folder: passed over, left as it is
    let package = crate::plugin_file::tests::pack(
        &crate::plugin_file::tests::coded("org.example.kept", &module),
        &[(crate::plugin_run::MODULE, module.as_slice())],
    );
    assert_eq!(plugins.install(package), None);
    let folder = PathBuf::from(&dir).join("org.example.kept").join("1.0.0");
    let manifest_path = folder.join(crate::plugin_file::MANIFEST);
    let mut kept: Value = serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    kept["compat"]["procraft"]["interface"] = json!(99);
    std::fs::write(&manifest_path, kept.to_string()).unwrap();
    let files = crate::plugin_migrate_tests::files_in(Path::new(&dir));
    let next = Plugins::with_bundled(dir.clone());
    assert!(next.plugins().iter().all(|p| p.id != "org.example.kept"));
    assert_eq!(crate::plugin_migrate_tests::files_in(Path::new(&dir)), files, "nothing removed or changed");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- strokes, undo, saving, opening and closing

/// A version 2 plugin renaming layer `layer` every 10 milliseconds (each a change of the artwork).
fn ticking(layer: u64) -> Vec<u8> {
    let args = format!(r#"{{"id":{layer},"name":"Ticked"}}"#);
    module_of(
        &["timers.every", r#"{"ms":10}"#, "layers.set", &args],
        |p| call(p[0].0, p[0].1, p[1].0, p[1].1),
        |p| call(p[2].0, p[2].1, p[3].0, p[3].1),
    )
}

#[test]
fn a_plugin_changing_the_artwork_while_a_stroke_is_drawn_waits_for_the_pen_to_lift() {
    let Some(s) = crate::tests::session(96, 96) else { return };
    crate::tests::no_streamline(&s);
    let dir = store("stroke");
    let plugins = Plugins::with_store(dir.clone());
    s.use_plugins(Arc::clone(&plugins));
    let layer = s.layers()[0].id;
    assert_eq!(plugins.install(v2_package("jane.ticks", &ticking(layer))), None);
    assert!(plugins.set_on("jane.ticks".into(), true));
    until("it ticked", || s.layers().iter().any(|l| l.name == "Ticked"));
    s.rename_layer(layer, "Not yet".into());
    // a stroke drawn slowly across, the plugin ticking meanwhile
    use crate::tests::sample;
    let named = |s: &crate::CanvasSession| s.layers().iter().any(|l| l.name == "Ticked");
    s.stroke_begin(crate::PointerKind::Stylus, vec![sample(6.0, 48.0, 0.0)]);
    let mut changed_during = 0;
    for i in 1..=20 {
        std::thread::sleep(Duration::from_millis(8));
        s.stroke_add(vec![sample(6.0 + i as f32 * 4.0, 48.0, f64::from(i) * 8.0)]);
        if named(&s) {
            changed_during += 1;
            s.rename_layer(layer, "Not yet".into());
        }
    }
    s.stroke_end(vec![sample(88.0, 48.0, 168.0)]);
    // (the layer's own pixels: the canvas shows its white background everywhere)
    let shown = |s: &crate::CanvasSession, x: usize| {
        let _ = crate::tests::pixel(s, 0, 0);
        let px = s.shared.lock().layer_pixels(procraft_engine::document::LayerId(layer)).unwrap();
        px[(48 * 96 + x) * 4 + 3]
    };
    let along = [10, 30, 50, 70, 86].map(|x| shown(&s, x));
    println!("the stroke's alpha along it: {along:?}");
    println!("changes the plugin made while the pen was down: {changed_during}");
    // the plugin's changes went on after it
    until("it ticked after", || named(&s));
    assert!(plugins.set_on("jane.ticks".into(), false));
    until("it stopped", || !runs_v2(&plugins, "jane.ticks"));
    // the stroke whole, and one step: undone at once, not in pieces between the plugin's changes
    {
        let names: Vec<String> = s.layers().into_iter().map(|l| l.name).collect();
        let st = s.shared.lock();
        println!(
            "before undoing: stepping {}, can undo {}, layers {names:?}",
            st.plugin_stepping,
            st.canvas.as_ref().is_some_and(|c| c.can_undo())
        );
    }
    let mut undone = 0;
    let mut said = Vec::new();
    while shown(&s, 86) > 0 && undone < 400 {
        let name = s.undo();
        if said.len() < 12 {
            said.push(name);
        }
        undone += 1;
    }
    println!("undo said: {said:?}");
    let (start, middle) = (shown(&s, 10), shown(&s, 50));
    println!("steps undone to take the stroke's end away: {undone}; then its start {start}, its middle {middle}");
    assert_eq!(changed_during, 0, "the plugin changed the artwork while the pen was down");
    assert!(along.iter().all(|&a| a > 0), "the stroke was cut short");
    assert_eq!((start, middle), (0, 0), "the stroke was cut in pieces");
    assert!(plugins.set_on("jane.ticks".into(), true));
    until("it ticks again", || runs_v2(&plugins, "jane.ticks"));
    // dabs begun one after another while it ticks: one begun inside one of its steps is lost, as
    // undo is while one is held (the window: from its first change to the end of its message)
    s.set_color(0.0, 0.0, 0.0);
    let dabs = s.add_layer();
    let spots: Vec<(f32, f32)> = (0..100).map(|i| (4.0 + (i % 10) as f32 * 9.5, 4.0 + (i / 10) as f32 * 9.5)).collect();
    for &(x, y) in &spots {
        s.stroke_begin(crate::PointerKind::Stylus, vec![sample(x, y, 0.0)]);
        s.stroke_end(vec![sample(x + 1.0, y, 8.0)]);
        std::thread::sleep(Duration::from_millis(1));
    }
    let _ = crate::tests::pixel(&s, 0, 0);
    let px = s.shared.lock().layer_pixels(procraft_engine::document::LayerId(dabs)).unwrap();
    let lost = spots.iter().filter(|(x, y)| px[((*y as usize) * 96 + *x as usize) * 4 + 3] == 0).count();
    println!("dabs lost while a plugin ticks every 10 ms: {lost} of {}", spots.len());
    assert!(lost <= 10, "{lost} dabs lost");
    plugins.set_on("jane.ticks".into(), false);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The pixels of every layer, by name.
fn layer_sums(s: &crate::CanvasSession) -> Vec<(String, String)> {
    s.layers()
        .into_iter()
        .map(|l| {
            let px = s.shared.lock().layer_pixels(procraft_engine::document::LayerId(l.id)).unwrap_or_default();
            (l.name, crate::plugin_file::sha256(&px)[..12].to_owned())
        })
        .collect()
}

#[test]
fn steps_of_either_version_s_plugins_and_strokes_undo_and_redo_in_turn() {
    let Some(s) = crate::tests::session(64, 64) else { return };
    crate::tests::no_streamline(&s);
    let dir = store("undo");
    let plugins = Plugins::with_bundled(dir.clone());
    assert!(plugins.set_restricted(false));
    // a version 1 action that adds a layer and paints on it
    let acts = wat::parse_str(crate::plugin_run::tests::ACTS).unwrap();
    let mut manifest = crate::plugin_file::tests::coded("org.example.grid", &acts);
    manifest["compat"]["procraft"]["interface"] = json!(2);
    manifest["hooks"] = json!([]);
    manifest["permissions"] = json!(["artwork.write"]);
    manifest["actions"] = json!([{ "key": "grid", "label": "Add a grid layer" }]);
    let file = crate::plugin_file::tests::pack(&manifest, &[(crate::plugin_run::MODULE, acts.as_slice())]);
    assert_eq!(plugins.install(file), None);
    assert!(plugins.set_on("org.example.grid".into(), true));
    assert_eq!(plugins.install(hello_panel()), None);
    assert!(plugins.set_on(EXAMPLE.into(), true));
    until("the example started", || plugins.commands().iter().any(|c| c.name == "example.hello-panel:hello"));
    s.use_plugins(Arc::clone(&plugins));
    s.set_color(0.0, 0.5, 1.0);
    let mut seen = vec![layer_sums(&s)];
    // a stroke, the version 2 plugin's command, a version 1 action, a stroke
    crate::plugin_migrate_tests::stroke(&s, (5.0, 5.0), (60.0, 40.0));
    seen.push(layer_sums(&s));
    assert!(plugins.run_action("example.hello-panel.hello".into(), Arc::clone(&s)));
    until("its message was done", || {
        s.layers().iter().any(|l| l.name == "Hello") && s.shared.lock().plugin_stepping == 0
    });
    plugins.close_panel();
    seen.push(layer_sums(&s));
    assert!(plugins.run_action("org.example.grid.grid".into(), Arc::clone(&s)));
    seen.push(layer_sums(&s));
    crate::plugin_migrate_tests::stroke(&s, (60.0, 5.0), (5.0, 60.0));
    seen.push(layer_sums(&s));
    // back a step at a time, to the start; and forward again, the same each way
    for at in (0..seen.len() - 1).rev() {
        assert!(s.undo().is_some(), "undo to {at}");
        assert_eq!(layer_sums(&s), seen[at], "undone to {at}");
    }
    for (at, was) in seen.iter().enumerate().skip(1) {
        assert!(s.redo().is_some(), "redo to {at}");
        assert_eq!(&layer_sums(&s), was, "redone to {at}");
    }
    let _ = plugins.take_commands();
    plugins.set_on(EXAMPLE.into(), false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saving_and_opening_artworks_with_plugins_of_both_versions_on_keeps_them_whole_and_tells_them() {
    let Some(s) = crate::tests::session(64, 64) else { return };
    let dir = store("save");
    let plugins = all_with_example(&dir);
    s.use_plugins(Arc::clone(&plugins));
    let kept = |key: &str| crate::plugin_api::Kept::read(Some(Path::new(&dir)), EXAMPLE).storage.get(key).cloned();
    until("told it opened", || kept("opened") == Some(json!(1)));
    crate::plugin_migrate_tests::stroke(&s, (5.0, 5.0), (60.0, 40.0));
    assert!(plugins.run_action("example.hello-panel.hello".into(), Arc::clone(&s)));
    // saved while the plugin may still be painting its frame (as an autosave would)
    let saved = PathBuf::from(&dir).join("artwork");
    s.save(saved.to_string_lossy().into_owned()).unwrap();
    until("its message was done", || s.shared.lock().plugin_stepping == 0);
    s.save(saved.to_string_lossy().into_owned()).unwrap();
    let sums = layer_sums(&s);
    plugins.close_panel();
    let gpu = s.shared.lock().gpu.clone().unwrap();
    // the artwork closed: its command, run now, finds none open and nothing breaks
    drop(s);
    let layers_before = runs_v2(&plugins, EXAMPLE);
    assert!(plugins.run_command("example.hello-panel:hello".into(), String::new()));
    std::thread::sleep(Duration::from_millis(100));
    assert!(layers_before && runs_v2(&plugins, EXAMPLE), "it goes on running");
    // opened again: whole, as it was saved; the plugins told
    let opened = crate::CanvasSession::open(saved.to_string_lossy().into_owned()).expect("it opens again");
    opened.use_gpu(gpu);
    {
        let mut st = opened.shared.lock();
        st.window_size = (64, 64);
        st.view = Some(procraft_engine::view::View::fit((64, 64), (64, 64)));
        st.ensure_canvas();
    }
    opened.use_plugins(Arc::clone(&plugins));
    until("told it opened again", || kept("opened") == Some(json!(2)));
    assert_eq!(layer_sums(&opened), sums);
    assert!(runs_v2(&plugins, EXAMPLE));
    plugins.set_on(EXAMPLE.into(), false);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- what a call costs

#[test]
fn what_a_call_costs_version_1_against_version_2() {
    let dir = store("cost");
    let plugins = Plugins::with_bundled(dir.clone());
    assert!(plugins.set_restricted(false));
    // version 1: a sample through a plugin's position hook, a typed call into its code
    assert_eq!(plugins.install(elsewhere_file()), None);
    assert!(plugins.set_on(ELSEWHERE.into(), true));
    let hooks = plugins.hooks();
    let n = 20_000;
    let t = Instant::now();
    for i in 0..n {
        std::hint::black_box(hooks.position(i as f32, 1.0));
    }
    let v1_sample = t.elapsed() / n;
    let session = crate::tests::session(64, 64).unwrap_or_else(|| crate::CanvasSession::new(64, 64));
    session.use_plugins(Arc::clone(&plugins));
    // version 1: an action of its, run as its row is tapped (its code started for it, as each is)
    let middle = |mut times: Vec<Duration>| {
        times.sort();
        times[times.len() / 2]
    };
    let v1_action = middle(
        (0..25)
            .map(|_| {
                let t = Instant::now();
                assert!(plugins.run_action(format!("{ELSEWHERE}.keep"), Arc::clone(&session)));
                t.elapsed()
            })
            .collect(),
    );
    // version 2: messages (commands) each making `calls` API calls; the one that ends a run (told by
    // its length) then says so
    let (data, places) = laid(&["document.info", "{}", "ui.notice", r#"{"text":"done"}"#]);
    let data: Vec<(usize, &str)> = data.iter().map(|(at, t)| (*at, t.as_str())).collect();
    let marker = |id: &str| json!({ "type": "command", "command": format!("{id}:m"), "args": {} });
    let plain = |id: &str| json!({ "type": "command", "command": format!("{id}:plain-message"), "args": {} });
    let module = |id: &str, calls: u32| {
        let ends = marker(id).to_string().len();
        let each = format!(
            "(local.set $i (i32.const 0)) (block $out (loop $l (br_if $out (i32.ge_u (local.get $i) (i32.const {calls}))) {} (local.set $i (i32.add (local.get $i) (i32.const 1))) (br $l))) (if (i32.eq (local.get 1) (i32.const {ends})) (then {}))",
            call(places[0].0, places[0].1, places[1].0, places[1].1),
            call(places[2].0, places[2].1, places[3].0, places[3].1)
        );
        v2_module(&data, "", &each)
    };
    // `before` plain messages then one that ends the run, posted at once: how long until it's done
    let run = |id: &str, before: u32| {
        let host = plugins.hooks.v2_host(id).unwrap();
        let _ = plugins.hooks().take_said();
        let t = Instant::now();
        for _ in 0..before {
            host.post(plain(id));
        }
        host.post(marker(id));
        while plugins.hooks().take_said().is_none() {
            assert!(t.elapsed() < Duration::from_secs(120), "never done");
            std::hint::spin_loop();
        }
        t.elapsed()
    };
    let started = |calls: u32| {
        let id = format!("jane.cost{calls}");
        assert_eq!(plugins.install(v2_package(&id, &module(&id, calls))), None);
        assert!(plugins.set_on(id.clone(), true));
        until("it started", || runs_v2(&plugins, &id));
        id
    };
    let quick = started(1);
    let latency = middle((0..25).map(|_| run(&quick, 0)).collect());
    let thousand = run(&quick, 1000);
    let v2_message = thousand / 1001;
    plugins.set_on(quick, false);
    let busy = started(10_000);
    let busy_message = middle((0..5).map(|_| run(&busy, 0)).collect());
    plugins.set_on(busy, false);
    let v2_call = busy_message.saturating_sub(latency) / 10_000;
    let said = format!(
        "version 1, a sample through a position hook: {v1_sample:?}
         version 1, an action run as its row is tapped: {v1_action:?}
         version 2, a message there and back (posted, taken by its thread, one API call, a notice back): {latency:?}
         version 2, a message's own cost, 1000 in a row: {v2_message:?}
         version 2, an API call inside a message (document.info, as JSON): {v2_call:?}
"
    );
    println!("{said}");
    if let Some(out) = std::env::var_os("PROCRAFT_GOLDENS_OUT") {
        let _ = std::fs::write(PathBuf::from(out).join("costs.txt"), &said);
    }
    // loose bounds, in debug and on a busy machine
    assert!(v1_sample < Duration::from_micros(200), "{v1_sample:?}");
    assert!(latency < Duration::from_millis(100), "{latency:?}");
    assert!(v2_message < Duration::from_millis(2), "{v2_message:?}");
    assert!(v2_call < Duration::from_micros(500), "{v2_call:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
