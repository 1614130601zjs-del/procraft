//! Version 2 plugins' doors (`doors.open`: the app asks a plugin's code on its own paths, a pen's
//! sample, a stroke, a key, through a copy of the code of its own) and the values of the app's own
//! features a plugin holds (`app.hold`): each answers as version 1's hook of the same name does,
//! told the plugin's settings, gone as the plugin stops; and what a door's call costs.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::plugin_migrate_tests::{ELSEWHERE, elsewhere_file};

fn store(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("procraft-doors-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.to_string_lossy().into_owned()
}

fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let started = Instant::now();
    while !ok() {
        assert!(started.elapsed() < Duration::from_secs(30), "waited too long for: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn package(id: &str, module: &[u8]) -> Vec<u8> {
    package_with(id, module, json!({}))
}

/// The same, its manifest given `more` (a card, the apps it names).
fn package_with(id: &str, module: &[u8], more: Value) -> Vec<u8> {
    let mut manifest = json!({
        "id": id, "name": "Doors", "version": "1.0.0", "minAppVersion": "0.0.1", "api": 1,
        "author": "Jane Doe", "description": "A plugin of the tests."
    });
    if let (Some(manifest), Some(more)) = (manifest.as_object_mut(), more.as_object()) {
        manifest.extend(more.clone());
    }
    let mut zip = procraft_engine::zip::ZipWriter::new();
    zip.add(crate::plugin_v2::MANIFEST, manifest.to_string().as_bytes());
    zip.add(crate::plugin_run::MODULE, module);
    zip.finish()
}

/// A version 2 module making `calls` (each a method and its arguments) as it starts, and each time a
/// command comes (any): its settings told to its doors as version 1's controls are, `procraft_control`
/// keeping two numbers, and `extra` its other functions (doors).
fn module(calls: &[(&str, String)], again: &[(&str, String)], extra: &str) -> Vec<u8> {
    module_in("procraft", calls, again, extra)
}

/// The same under interface family `family`'s names (`craft@1` and `craft_…`, say), `extra`'s
/// exports written with `procraft_` as theirs.
fn module_in(family: &str, calls: &[(&str, String)], again: &[(&str, String)], extra: &str) -> Vec<u8> {
    let mut data = String::new();
    let mut at = 64;
    let mut call = |method: &str, args: &str| {
        let (m, a) = (at, at + method.len() + 1);
        at = a + args.len() + 1;
        data.push_str(&format!(
            "(data (i32.const {m}) \"{}\") (data (i32.const {a}) \"{}\")\n",
            method,
            args.replace('\\', "\\\\").replace('"', "\\\"")
        ));
        format!(
            "(drop (call $call (i32.const {m}) (i32.const {}) (i32.const {a}) (i32.const {})))",
            method.len(),
            args.len()
        )
    };
    let start: String = calls.iter().map(|(m, a)| call(m, a)).collect();
    let each: String = again.iter().map(|(m, a)| call(m, a)).collect();
    let text = format!(
        r#"(module
            (import "procraft@1" "call" (func $call (param i32 i32 i32 i32) (result i32)))
            (memory (export "memory") 2)
            {data}
            (global $c0 (mut f32) (f32.const 0))
            (global $c1 (mut f32) (f32.const 0))
            (func (export "procraft_alloc") (param i32) (result i32) (i32.const 32768))
            (func (export "procraft_start") (result i32) {start} (i32.const 0))
            (func (export "procraft_message") (param i32 i32) (result i32) {each} (i32.const 0))
            (func (export "procraft_control") (param i32 f32)
                (if (i32.eqz (local.get 0))
                    (then (global.set $c0 (local.get 1)))
                    (else (if (i32.eq (local.get 0) (i32.const 1)) (then (global.set $c1 (local.get 1)))))))
            {extra})"#
    );
    wat::parse_str(
        text.replace("\"procraft@1\"", &format!("\"{family}@1\"")).replace("\"procraft_", &format!("\"{family}_")),
    )
    .unwrap()
}

/// The position door: the sample moved by its two settings.
const POSITION: &str = r#"(func (export "procraft_position") (param f32 f32) (result i64)
    (i64.or
        (i64.extend_i32_u (i32.reinterpret_f32 (f32.add (local.get 0) (global.get $c0))))
        (i64.shl (i64.extend_i32_u (i32.reinterpret_f32 (f32.add (local.get 1) (global.get $c1)))) (i64.const 32))))"#;

fn settings() -> (&'static str, String) {
    let slider =
        |key: &str| json!({ "key": key, "type": "slider", "label": key, "least": -100, "most": 100, "value": 0 });
    ("ui.settings", json!({ "rows": [slider("x"), slider("y")] }).to_string())
}

fn open(door: &str) -> (&'static str, String) {
    ("doors.open", json!({ "door": door }).to_string())
}

/// Its command `any`, run by the tests: the module does what it does for every message.
fn any() -> (&'static str, String) {
    ("commands.register", json!({ "name": "any", "label": "Any" }).to_string())
}

fn started(dir: &str, id: &str, module: &[u8]) -> Arc<Plugins> {
    started_with(dir, id, module, json!({}))
}

fn started_with(dir: &str, id: &str, module: &[u8], more: Value) -> Arc<Plugins> {
    let plugins = Plugins::with_bundled(dir.to_owned());
    assert!(plugins.set_restricted(false));
    assert_eq!(plugins.install(package_with(id, module, more)), None);
    assert!(plugins.set_on(id.into(), true));
    until("it started", || plugins.hooks.v2_host(id).is_some());
    plugins
}

#[test]
fn a_door_answers_as_version_1_s_hook_told_the_plugin_s_settings_and_goes_as_it_stops() {
    let dir = store("position");
    let id = "jane.doors";
    let plugins = started(&dir, id, &module(&[settings(), open("position")], &[], POSITION));
    let hooks = plugins.hooks();
    until("the door opened", || hooks.listens(Hook::Position));
    assert_eq!(hooks.position(10.0, 20.0), (10.0, 20.0));
    // its settings reach the door, as they change
    assert!(plugins.set_slider(format!("{id}.x"), 5.0).is_some());
    assert!(plugins.set_slider(format!("{id}.y"), -3.0).is_some());
    assert_eq!(hooks.position(10.0, 20.0), (15.0, 17.0));
    // as running, the plugin's own: one copy noted in safe mode's list
    assert_eq!(hooks.running_ids().iter().filter(|r| *r == id).count(), 1);
    // off: the door goes with it
    assert!(plugins.set_on(id.into(), false));
    assert!(!hooks.listens(Hook::Position));
    assert_eq!(hooks.position(10.0, 20.0), (10.0, 20.0));
    // on again: its settings kept, the door opened again by its start
    assert!(plugins.set_on(id.into(), true));
    until("the door opened again", || hooks.listens(Hook::Position));
    assert_eq!(hooks.position(10.0, 20.0), (15.0, 17.0));
    drop(plugins);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_door_closes_on_the_plugin_s_word_and_one_it_can_t_answer_is_refused() {
    let dir = store("close");
    let id = "jane.closes";
    // opens the door as it starts; each command closes it, then asks for doors it can't have
    let again = [
        ("doors.close", json!({ "door": "position" }).to_string()),
        open("pressure"),
        open("no_such_door"),
        ("ui.notice", json!({ "text": "done" }).to_string()),
    ];
    let plugins = started(&dir, id, &module(&[settings(), any(), open("position")], &again, POSITION));
    let hooks = plugins.hooks();
    until("the door opened", || hooks.listens(Hook::Position));
    let _ = hooks.take_said();
    assert!(plugins.run_plugin_command(&format!("{id}:any"), Value::Null));
    until("it ran", || hooks.take_said().is_some());
    assert!(!hooks.listens(Hook::Position), "closed");
    assert!(!hooks.listens(Hook::Pressure), "a door its code doesn't answer opened");
    // still running, nothing stopped
    assert!(plugins.hooks.v2_host(id).is_some());
    assert_eq!(plugins.plugins().into_iter().find(|p| p.id == id).unwrap().problem, None);
    drop(plugins);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_door_that_breaks_stops_its_plugin_whole_and_says_why() {
    let dir = store("breaks");
    let id = "jane.breaks";
    let broken = r#"(func (export "procraft_position") (param f32 f32) (result i64) unreachable)"#;
    let plugins = started(&dir, id, &module(&[settings(), open("position")], &[], broken));
    let hooks = plugins.hooks();
    until("the door opened", || hooks.listens(Hook::Position));
    // the sample as it was, and the plugin off, its thread too
    assert_eq!(hooks.position(10.0, 20.0), (10.0, 20.0));
    let card = plugins.plugins().into_iter().find(|p| p.id == id).unwrap();
    assert!(!card.on && card.problem.is_some(), "{card:?}");
    until("its thread stopped", || plugins.hooks.v2_host(id).is_none());
    drop(plugins);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_value_of_the_app_s_held_by_a_plugin_lasts_while_it_runs() {
    let dir = store("hold");
    let id = "jane.holds";
    let hold = |key: &str, value: serde_json::Value| ("app.hold", json!({ "key": key, "value": value }).to_string());
    let calls = [
        any(),
        hold("guide.radial_segments", json!(12)),
        hold("reference.windows", json!(4)),
        hold("gesture.keep_turn", json!(true)),
        hold("gesture.keep_fit", json!(true)),
        hold("view.smooth", json!(true)),
        hold("panels.stay_open", json!(true)),
        hold("layers.opacity_together", json!(true)),
        hold("eyedropper.current_layer", json!(true)),
        hold("colordrop.all_layers", json!(true)),
        hold("notices.undo_hidden", json!(true)),
        // not its kind, and no such value: refused, nothing held
        hold("guide.radial_segments", json!(40)),
        hold("guide.nothing", json!(1)),
    ];
    let again = [
        ("app.release", json!({ "key": "guide.radial_segments" }).to_string()),
        ("ui.notice", json!({ "text": "done" }).to_string()),
    ];
    let plugins = Plugins::with_bundled(dir.clone());
    let hooks = plugins.hooks();
    let all = |h: &crate::hooks::Hooks| {
        (
            h.radial_segments(),
            h.reference_windows(),
            h.gesture_lock(crate::hooks::GESTURE_TURN),
            h.gesture_lock(crate::hooks::GESTURE_FIT),
            h.view_smooth(),
            h.pin_panels(),
            h.opacity_together(),
            h.pick_layer(),
            h.fill_all_layers(),
            h.hide_undo_notice(),
        )
    };
    let usual = (None, 1, false, false, false, false, false, false, false, false);
    assert_eq!(all(&hooks), usual);
    assert!(plugins.set_restricted(false));
    assert_eq!(plugins.install(package(id, &module(&calls, &again, ""))), None);
    let generation = hooks.generation();
    assert!(plugins.set_on(id.into(), true));
    until("it holds them", || hooks.radial_segments().is_some());
    until("all of them", || hooks.hide_undo_notice());
    assert!(hooks.generation() > generation, "the interface told to read again");
    assert_eq!(all(&hooks), (Some(12), 4, true, true, true, true, true, true, true, true));
    // let go: the app's usual back
    let _ = hooks.take_said();
    assert!(plugins.run_plugin_command(&format!("{id}:any"), Value::Null));
    until("it ran", || hooks.take_said().is_some());
    assert_eq!(hooks.radial_segments(), None);
    assert_eq!(hooks.reference_windows(), 4);
    // stopped: every one of them back
    assert!(plugins.set_on(id.into(), false));
    assert_eq!(all(&hooks), usual);
    drop(plugins);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_a_door_s_call_costs_against_version_1_s_hook() {
    let dir = store("cost");
    let id = "jane.cost";
    let plugins = started(&dir, id, &module(&[settings(), open("position")], &[], POSITION));
    let hooks = plugins.hooks();
    until("the door opened", || hooks.listens(Hook::Position));
    let n = 20_000;
    let time = |hooks: &crate::hooks::Hooks| {
        let mut times: Vec<Duration> = (0..5)
            .map(|_| {
                let t = Instant::now();
                for i in 0..n {
                    std::hint::black_box(hooks.position(i as f32, 1.0));
                }
                t.elapsed() / n
            })
            .collect();
        times.sort();
        times[2]
    };
    let door = time(&hooks);
    assert!(plugins.set_on(id.into(), false));
    // the same through a version 1 plugin's hook
    assert_eq!(plugins.install(elsewhere_file()), None);
    assert!(plugins.set_on(ELSEWHERE.into(), true));
    let hook = time(&hooks);
    println!("a sample through a version 2 plugin's door: {door:?}; through a version 1 plugin's hook: {hook:?}");
    if let Some(out) = std::env::var_os("PROCRAFT_GOLDENS_OUT") {
        let _ = std::fs::write(
            std::path::PathBuf::from(out).join("door-costs.txt"),
            format!("door {door:?}\nhook {hook:?}\n"),
        );
    }
    // the same machinery: no dearer than a hook beyond noise (loose, a debug build on a busy machine)
    assert!(door < Duration::from_micros(200), "{door:?}");
    assert!(door.as_secs_f64() < hook.as_secs_f64() * 3.0 + 2e-6, "{door:?} against {hook:?}");
    drop(plugins);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_version_2_plugin_s_settings_show_and_are_kept_while_it_is_off() {
    let dir = store("off");
    let id = "jane.off";
    let plugins = started(&dir, id, &module(&[settings(), open("position")], &[], POSITION));
    let hooks = plugins.hooks();
    until("the door opened", || hooks.listens(Hook::Position));
    let controls = |p: &Plugins| p.plugins().into_iter().find(|c| c.id == id).unwrap().controls;
    assert_eq!(controls(&plugins).len(), 2);
    assert!(plugins.set_on(id.into(), false));
    // off: still on its card, and set there
    assert_eq!(controls(&plugins).len(), 2);
    assert_eq!(plugins.set_slider(format!("{id}.x"), 7.0), Some(7.0));
    assert!(format!("{:?}", controls(&plugins)).contains("value: 7.0"));
    // on: it starts with what was set, its door told it
    assert!(plugins.set_on(id.into(), true));
    until("the door opened again", || hooks.listens(Hook::Position));
    assert_eq!(hooks.position(10.0, 20.0), (17.0, 20.0));
    drop(plugins);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_door_of_a_module_under_another_name_answers_under_its_prefix() {
    // a neutral module runs anywhere; one under another app's names, where its manifest names this app
    for (family, more) in
        [("craft", json!({})), ("tooncraft", json!({ "apps": { "procraft": "0.0.1", "tooncraft": "0.0.1" } }))]
    {
        let dir = store(&format!("prefix-{family}"));
        let id = "jane.named";
        let plugins = started_with(&dir, id, &module_in(family, &[settings(), open("position")], &[], POSITION), more);
        let hooks = plugins.hooks();
        until("the door opened", || hooks.listens(Hook::Position));
        assert!(plugins.set_slider(format!("{id}.x"), 5.0).is_some());
        assert_eq!(hooks.position(10.0, 20.0), (15.0, 20.0), "{family}");
        drop(plugins);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// `bytes` as a string in the text format.
fn data(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("\\{b:02x}")).collect()
}

#[test]
fn a_brush_engine_behind_its_door_makes_brushes_of_the_files_it_reads_and_goes_as_it_stops() {
    use craft_plugin_host::brushes::field;
    use craft_plugin_host::records::Record;
    let mut ink = Record::default();
    ink.field(field::MADE_NAME, b"Ink").field(field::MADE_DATA, b"settings");
    let mut made = Record::default();
    made.field(field::MADE, &ink.bytes());
    let made = made.bytes();
    let engine = format!(
        r#"(global $out (mut i32) (i32.const 0))
        (data (i32.const 60000) "{made}")
        (func (export "procraft_brush_in") (param i32) (result i32) (i32.const 40000))
        (func (export "procraft_brush_out") (result i32) (global.get $out))
        (func (export "procraft_brush_import") (param i32 i32) (result i32)
            (global.set $out (i32.const 60000)) (i32.const {len}))
        (func (export "procraft_brush_load") (param i32 i32) (result i32) (i32.const -1))
        (func (export "procraft_brush_begin") (param i32) (result i32) (i32.const -1))
        (func (export "procraft_brush_add") (param i32 i32) (result i32) (i32.const 0))
        (func (export "procraft_brush_end") (param i32) (result i32) (i32.const 0))"#,
        made = data(&made),
        len = made.len(),
    );
    let dir = store("engine");
    let id = "jane.pens";
    let card = json!({ "brush_engines": [{ "key": "pens", "label": "Pens", "accepts": ["pens"] }] });
    let plugins = started_with(&dir, id, &module_in("craft", &[open("brush_engine")], &[], &engine), card);
    let hooks = plugins.hooks();
    until("the door opened", || hooks.listens(Hook::Brushes));
    let brushes = crate::plugin_brushes::make_brushes(&hooks, "Set.pens", b"a file");
    assert_eq!(brushes.len(), 1);
    assert_eq!((brushes[0].engine.as_str(), brushes[0].name.as_str()), ("jane.pens.pens", "Ink"));
    assert_eq!(brushes[0].data, b"settings");
    assert!(crate::plugin_brushes::make_brushes(&hooks, "Set.abr", b"a file").is_empty(), "not a file it reads");
    // off: its engines go with it
    assert!(plugins.set_on(id.into(), false));
    assert!(crate::plugin_brushes::make_brushes(&hooks, "Set.pens", b"a file").is_empty());
    drop(plugins);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_setting_changed_while_a_door_s_copy_starts_reaches_the_copy() {
    let dir = store("slow-start");
    let id = "jane.slow";
    // the door opens on its command, its copy starting slowly (as compiling one under load does)
    let plugins = started(&dir, id, &module(&[settings(), any()], &[open("position")], POSITION));
    *super::v2::SLOW_DOOR_START.lock().unwrap() = Some((id.to_owned(), Duration::from_millis(600)));
    crate::plugin_migrate_tests::settled(&plugins);
    assert!(plugins.run_plugin_command(&format!("{id}:any"), Value::Null));
    // set while the copy is starting: the copy on before it (none) is told, the one starting isn't
    std::thread::sleep(Duration::from_millis(150));
    assert!(plugins.set_slider(format!("{id}.x"), 5.0).is_some());
    crate::plugin_migrate_tests::settled(&plugins);
    *super::v2::SLOW_DOOR_START.lock().unwrap() = None;
    let hooks = plugins.hooks();
    assert!(hooks.listens(Hook::Position));
    assert_eq!(hooks.position(10.0, 20.0), (15.0, 20.0), "the setting made while it started reached it");
    drop(plugins);
    let _ = std::fs::remove_dir_all(&dir);
}
