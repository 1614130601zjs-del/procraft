//! The plugins the app comes with are plugins like any other: each goes in by the door an import
//! goes by, is known as the app's own by what its file holds and nothing else, is listed by safe
//! mode as an imported one is, is refused for code reaching past what it asks for as any file is,
//! and can be removed or replaced as any import can.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::*;
use crate::plugin_migrate_tests::{ELSEWHERE, bundled_id, doors_text, elsewhere_file, every_switch_on};

fn store(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("procraft-import-path-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.to_string_lossy().into_owned()
}

fn card(plugins: &Plugins, id: &str) -> Option<PluginInfo> {
    plugins.plugins().into_iter().find(|p| p.id == id)
}

fn shipped(name: &str) -> &'static [u8] {
    crate::bundled::BUNDLED.iter().find(|(n, _)| *n == name).unwrap().1
}

/// The file of `name` the app comes with, its manifest changed by `change` and packed again with the
/// same files: a version 1 manifest lists its files, so they go in as they are.
fn changed(name: &str, change: impl FnOnce(&mut Value)) -> Vec<u8> {
    let package = plugin_file::read_package(shipped(name)).unwrap();
    let was: Value = serde_json::from_slice(package.manifest_text()).unwrap();
    let mut manifest = was.clone();
    change(&mut manifest);
    // unchanged, its text as it was, byte for byte
    let text =
        if manifest == was { package.manifest_text().to_vec() } else { serde_json::to_vec_pretty(&manifest).unwrap() };
    let mut zip = procraft_engine::zip::ZipWriter::new();
    let name = if package.manifest.api > 0 { crate::plugin_v2::MANIFEST } else { plugin_file::MANIFEST };
    zip.add(name, &text);
    for (path, data) in &package.files {
        zip.add(path, data);
    }
    zip.finish()
}

/// Every file under `dir`, by its path there, and its bytes.
fn files_under(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(at) = stack.pop() {
        for entry in std::fs::read_dir(dir.join(&at)).unwrap() {
            let entry = entry.unwrap();
            let path = at.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                stack.push(path);
            } else {
                found.push((path.to_string_lossy().replace('\\', "/"), std::fs::read(entry.path()).unwrap()));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn each_plugin_the_app_comes_with_goes_in_by_the_import_door_and_is_kept_as_an_import_is() {
    for (name, bytes) in crate::bundled::BUNDLED {
        let id = bundled_id(name);
        // the app adding it, and someone importing the same file into a folder of their own
        let (a, b) = (store(&format!("app-{name}")), store(&format!("imported-{name}")));
        let app = Plugins::with_bundled(a.clone());
        let imported = Plugins::with_store(b.clone());
        assert_eq!(imported.install(bytes.to_vec()), None, "{name}");
        // the same card, and the same files kept
        assert_eq!(card(&app, &id), card(&imported, &id), "{name}");
        let kept = |dir: &str| files_under(&PathBuf::from(dir).join(&id));
        assert_eq!(kept(&a), kept(&b), "{name}: the folders kept differ");
        // on, every switch on: the same answers through every door
        for plugins in [&app, &imported] {
            assert!(plugins.set_on(id.clone(), true), "{name}");
            every_switch_on(plugins, &id);
        }
        let only = |plugins: &Plugins| {
            for other in plugins.plugins().into_iter().filter(|p| p.id != id && p.on) {
                plugins.set_on(other.id, false);
            }
            crate::plugin_migrate_tests::settled(plugins);
            doors_text(plugins)
        };
        assert_eq!(only(&app), only(&imported), "{name}: it answers otherwise imported");
        // the app knows its own by the file: the imported copy, in a folder where the app has
        // none of its own, is from elsewhere; the app's is its own
        assert!(!v2::community(&app.listed(), &id), "{name}");
        assert!(v2::community(&imported.listed(), &id), "{name}");
        drop((app, imported));
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }
}

#[test]
fn the_app_s_own_plugin_is_known_by_what_its_file_holds_and_nothing_else() {
    let dir = store("hash");
    let plugins = Plugins::with_bundled(dir.clone());
    assert!(plugins.restricted());
    // every one of the app's runs with Restricted mode on
    for (name, _) in crate::bundled::BUNDLED {
        let id = bundled_id(name);
        assert!(plugins.set_on(id.clone(), true), "{name}");
        assert_eq!(card(&plugins, &id).unwrap().problem, None, "{name}");
        plugins.set_on(id, false);
    }
    let id = bundled_id("radial-segments");
    // (radial segments is a version 2 plugin: what it holds, once it has started)
    let segments = |p: &Plugins| {
        crate::plugin_migrate_tests::settled(p);
        p.hooks().radial_segments()
    };
    // the same file packed again (other zip bytes, the same files): still the app's own
    let repacked = changed("radial-segments", |_| {});
    assert_ne!(repacked.as_slice(), shipped("radial-segments"));
    assert_eq!(plugins.install(repacked), None);
    assert!(plugins.set_on(id.clone(), true));
    assert_eq!(segments(&plugins), Some(8));
    // one word of its manifest changed, the same id and version: from elsewhere, held
    let other = changed("radial-segments", |m| m["description"] = json!("Changed by someone."));
    let offer = plugins.inspect(other.clone());
    assert!(offer.message.contains("Restricted mode is on"), "{}", offer.message);
    assert!(!plugins.inspect(shipped("radial-segments").to_vec()).message.contains("Restricted mode is on"));
    assert_eq!(plugins.install(other), None);
    let shown = card(&plugins, &id).unwrap();
    assert_eq!((shown.on, shown.problem.as_deref()), (false, Some(v2::RESTRICTED_NOTE)));
    assert!(!plugins.set_on(id.clone(), true));
    assert_eq!(segments(&plugins), None);
    // after a restart the app's own file takes the changed copy's place. On each start the app
    // takes a kept file of its plugin's version that isn't its own file (`Plugins::add_bundled`): an
    // earlier build may have come with another file under that version (Brush extras 1.0.1 did),
    // and kept, that file would count as from outside the app, so Restricted mode couldn't be turned
    // off. The app can't tell that file from a changed copy, so a changed copy is replaced the same
    // way: it never runs with Restricted mode on, and what was set on the plugin is kept.
    let said = plugin_file::read_package(shipped("radial-segments")).unwrap().manifest.description;
    let lines = plugins.kept_lines();
    drop(plugins);
    let next = Plugins::with_bundled(dir.clone());
    for line in &lines {
        let (key, value) = line.split_once(' ').unwrap();
        next.read_kept(key.into(), value.into());
    }
    let shown = card(&next, &id).unwrap();
    assert_eq!(
        (shown.problem.as_deref(), shown.description.as_str()),
        (None, said.as_str()),
        "the app's file in its place"
    );
    assert!(!v2::community(&next.listed(), &id));
    assert_eq!(segments(&next), Some(8), "on, as it was set, and the app's own");
    // the app's own file imported again: still its own, running
    assert_eq!(next.install(shipped("radial-segments").to_vec()), None);
    assert!(next.set_on(id.clone(), true));
    assert_eq!(segments(&next), Some(8));
    // the kept manifest changed in the folder (its files as listed): on the next start the app's own
    // file takes its place in the same way, so the change never runs with Restricted mode on
    let version = card(&next, &id).unwrap().version;
    drop(next);
    let manifest = PathBuf::from(&dir).join(&id).join(&version).join(crate::plugin_v2::MANIFEST);
    let mut text: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    text["description"] = json!("Changed in the folder.");
    std::fs::write(&manifest, serde_json::to_vec(&text).unwrap()).unwrap();
    let after = Plugins::with_bundled(dir.clone());
    after.read_kept(format!("{id}.on"), "true".into());
    let shown = card(&after, &id).expect("still kept");
    assert_eq!(
        (shown.problem.as_deref(), shown.description.as_str()),
        (None, said.as_str()),
        "the app's file in its place"
    );
    assert!(!v2::community(&after.listed(), &id));
    assert_eq!(segments(&after), Some(8));
    // and with Restricted mode off it runs too
    assert!(after.set_restricted(false));
    assert!(after.set_on(id.clone(), true));
    assert_eq!(segments(&after), Some(8));
    drop(after);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn safe_mode_lists_the_app_s_plugins_and_imported_ones_alike() {
    let dir = store("safe");
    let first = Plugins::with_bundled(dir.clone());
    assert!(first.set_restricted(false));
    assert_eq!(first.install(elsewhere_file()), None);
    let radial = bundled_id("radial-segments");
    assert!(first.set_on(radial.clone(), true));
    assert!(first.set_on(ELSEWHERE.into(), true));
    assert!(first.set_slider(format!("{ELSEWHERE}.y"), -3.0).is_some());
    first.set_foreground(true);
    let lines = first.kept_lines();
    // ended in the foreground, as a crash ends it
    drop(first);
    let second = Plugins::with_bundled(dir.clone());
    for line in &lines {
        let (key, value) = line.split_once(' ').unwrap();
        second.read_kept(key.into(), value.into());
    }
    let offer = second.safe_mode_offer().expect("it asks");
    let mut asked = offer.ids.clone();
    asked.sort();
    let mut wanted = vec![radial.clone(), ELSEWHERE.to_owned()];
    wanted.sort();
    assert_eq!(asked, wanted, "both named, the app's and the imported one alike");
    for name in [card(&second, &radial).unwrap().name, card(&second, ELSEWHERE).unwrap().name] {
        assert!(offer.names.contains(&name), "{name} not named: {:?}", offer.names);
    }
    // both held alike until it's answered
    assert_eq!(second.hooks().radial_segments(), None);
    assert_eq!(second.hooks().position(10.0, 20.0), (10.0, 20.0));
    // turned off: both off alike, each can be turned on again on its card
    let off = second.answer_safe_mode(true);
    assert!(off.contains(&format!("{radial}.on")) && off.contains(&format!("{ELSEWHERE}.on")), "{off:?}");
    assert!(!card(&second, &radial).unwrap().on && !card(&second, ELSEWHERE).unwrap().on);
    assert!(second.set_on(radial.clone(), true) && second.set_on(ELSEWHERE.into(), true));
    crate::plugin_migrate_tests::settled(&second);
    assert_eq!(second.hooks().radial_segments(), Some(8));
    assert_eq!(second.hooks().position(10.0, 20.0), (10.0, 17.0));
    drop(second);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_of_the_app_s_whose_code_reaches_past_what_it_asks_for_is_refused_as_any_import() {
    for name in ["colour-tools", "keyboard-shortcuts", "layer-toolbox", "pop-up-palette"] {
        let asks = plugin_file::read_package(shipped(name)).unwrap().manifest.permissions;
        assert!(!asks.is_empty(), "{name} asks for nothing");
        let refused_file = changed(name, |m| m["permissions"] = json!([]));
        // imported: refused, with words
        let dir = store(&format!("asks-{name}"));
        let plugins = Plugins::with_store(dir.clone());
        let offer = plugins.inspect(refused_file.clone());
        let refused = plugins.install(refused_file.clone());
        assert_eq!(refused.as_deref(), Some(Refusal::Code.text()), "{name}");
        assert_eq!(offer.refused, refused, "{name}");
        // as the file the app comes with: refused by the same door, so not added
        let app_dir = store(&format!("asks-app-{name}"));
        let app = Plugins::shipping(Some(PathBuf::from(&app_dir)), &[(name, refused_file.as_slice())]);
        assert!(card(&app, &bundled_id(name)).is_none(), "{name} went in past its permissions");
        drop((plugins, app));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&app_dir);
    }
}

#[test]
fn a_plugin_the_app_comes_with_is_removed_and_replaced_as_any_import() {
    let dir = store("remove");
    let plugins = Plugins::with_bundled(dir.clone());
    let id = bundled_id("tweening");
    assert!(plugins.set_on(id.clone(), true));
    assert!(plugins.remove(id.clone()).is_some());
    assert!(card(&plugins, &id).is_none());
    assert!(!PathBuf::from(&dir).join(&id).exists(), "its folder goes, as an import's does");
    drop(plugins);
    // removed stays removed across starts, the app coming with it or not
    let next = Plugins::with_bundled(dir.clone());
    assert!(card(&next, &id).is_none(), "the app put back one someone removed");
    // a file of someone's own in its place: kept, from elsewhere
    let theirs = changed("tweening", |m| m["version"] = json!("9.0.0"));
    assert_eq!(next.install(theirs), None);
    assert_eq!(card(&next, &id).unwrap().version, "9.0.0");
    assert_eq!(card(&next, &id).unwrap().problem.as_deref(), Some(v2::RESTRICTED_NOTE));
    drop(next);
    // the next start keeps theirs: the app's older file doesn't take its place
    let after = Plugins::with_bundled(dir.clone());
    assert_eq!(card(&after, &id).unwrap().version, "9.0.0");
    drop(after);
    let _ = std::fs::remove_dir_all(&dir);
}
