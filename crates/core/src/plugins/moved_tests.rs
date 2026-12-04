//! The plugins the app comes with that moved to version 2: each answers, shows and keeps what it did
//! as the version 1 file it replaced (kept in `moved-plugins/`). Its card is its
//! manifest's, kept by the app under the same keys, so what someone set on the version 1 plugin is the
//! version 2 one's, whatever order the app reads it back in.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::*;
use crate::plugin_migrate_tests::{bundled_id, settled};

fn store(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("procraft-moved-{name}-{}", std::process::id()));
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

/// The version 1 file of `name` the app came with before it moved.
fn version_1(name: &str, version: &str) -> Vec<u8> {
    crate::plugin_migrate_tests::moved_file(name, version)
}

fn card(plugins: &Plugins, id: &str) -> PluginInfo {
    plugins.plugins().into_iter().find(|p| p.id == id).unwrap()
}

/// What the app comes with, but `name`'s file the version 1 one.
fn shipped_with_version_1(name: &str, old: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
    crate::bundled::BUNDLED
        .iter()
        .map(|(n, bytes)| (*n, if *n == name { old.to_vec() } else { bytes.to_vec() }))
        .collect()
}

fn as_files<'a>(files: &'a [(&'static str, Vec<u8>)]) -> Vec<(&'static str, &'a [u8])> {
    files.iter().map(|(n, b)| (*n, b.as_slice())).collect()
}

fn read_back(plugins: &Plugins, lines: &[String]) {
    for line in lines {
        let (key, value) = line.split_once(' ').unwrap();
        plugins.read_kept(key.into(), value.into());
    }
}

#[test]
fn radial_segments_on_version_2_answers_and_shows_as_its_version_1_file_did() {
    let id = bundled_id("radial-segments");
    let (a, b) = (store("radial-v1"), store("radial-v2"));
    let old = Plugins::with_store(a.clone());
    assert_eq!(old.install(version_1("radial-segments", "1.2.0")), None);
    let new = Plugins::with_bundled(b.clone());
    assert_eq!(card(&new, &id).api, 1, "the app comes with it on version 2");
    // off: the same card, its setting shown
    let controls = |p: &Plugins| format!("{:?}", card(p, &id).controls);
    assert_eq!(controls(&old), controls(&new));
    let mut answers: Vec<Vec<Option<u32>>> = Vec::new();
    for plugins in [&old, &new] {
        let mut said = vec![plugins.hooks().radial_segments()];
        assert!(plugins.set_on(id.clone(), true));
        settled(plugins);
        said.push(plugins.hooks().radial_segments());
        for value in [2.0, 3.0, 12.0, 12.4, 31.0, 32.0, 40.0, 1.0] {
            plugins.set_slider(format!("{id}.parts"), value);
            settled(plugins);
            said.push(plugins.hooks().radial_segments());
        }
        assert!(plugins.set_on(id.clone(), false));
        said.push(plugins.hooks().radial_segments());
        answers.push(said);
    }
    assert_eq!(answers[0], answers[1], "version 1 answered {:?}", answers[0]);
    assert_eq!(answers[1].get(1), Some(&Some(8)));
    // and off, the card as version 1's, at the value last set
    assert_eq!(controls(&old), controls(&new));
    drop((old, new));
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

#[test]
fn what_someone_set_on_radial_segments_version_1_comes_across_to_version_2_in_either_order() {
    let id = bundled_id("radial-segments");
    let old_file = version_1("radial-segments", "1.2.0");
    for on_first in [true, false] {
        let dir = store(&format!("radial-carry-{on_first}"));
        // the app before: radial segments on version 1, on, set to 12
        let before_files = shipped_with_version_1("radial-segments", &old_file);
        let before = Plugins::shipping(Some(PathBuf::from(&dir)), &as_files(&before_files));
        assert_eq!(card(&before, &id).api, 0);
        assert!(before.set_on(id.clone(), true));
        assert!(before.set_slider(format!("{id}.parts"), 12.0).is_some());
        assert_eq!(before.hooks().radial_segments(), Some(12));
        let mut lines = before.kept_lines();
        drop(before);
        lines.sort_by_key(|l| l.starts_with(&format!("{id}.on")) != on_first);
        // the app now: its own version 2 file takes the place of the older one, what was set read back
        let after = Plugins::with_bundled(dir.clone());
        read_back(&after, &lines);
        assert_eq!(card(&after, &id).api, 1);
        until("it runs", || after.hooks().v2_host(&id).is_some());
        settled(&after);
        assert_eq!(after.hooks().radial_segments(), Some(12), "on first: {on_first}");
        let shown = card(&after, &id);
        assert!(shown.on && shown.problem.is_none(), "{shown:?}");
        assert!(format!("{:?}", shown.controls).contains("value: 12.0"), "{:?}", shown.controls);
        // set again on version 2: kept by the app as version 1's was, and read back so
        assert!(after.set_slider(format!("{id}.parts"), 20.0).is_some());
        settled(&after);
        assert_eq!(after.hooks().radial_segments(), Some(20));
        let lines = after.kept_lines();
        assert!(lines.contains(&format!("{id}.parts 20")), "{lines:?}");
        drop(after);
        let again = Plugins::with_bundled(dir.clone());
        read_back(&again, &lines);
        until("it runs again", || again.hooks().v2_host(&id).is_some());
        settled(&again);
        assert_eq!(again.hooks().radial_segments(), Some(20));
        drop(again);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_version_2_plugin_s_card_is_shown_and_set_while_it_is_off() {
    let dir = store("radial-off");
    let id = bundled_id("radial-segments");
    let plugins = Plugins::with_bundled(dir.clone());
    // never run: its card's slider shown
    assert!(format!("{:?}", card(&plugins, &id).controls).contains("value: 8.0"));
    assert_eq!(plugins.set_slider(format!("{id}.parts"), 5.0), Some(5.0));
    assert!(format!("{:?}", card(&plugins, &id).controls).contains("value: 5.0"));
    assert_eq!(plugins.set_slider(format!("{id}.nothing"), 5.0), None);
    // turned on: it starts with the value set
    assert!(plugins.set_on(id.clone(), true));
    settled(&plugins);
    assert_eq!(plugins.hooks().radial_segments(), Some(5));
    drop(plugins);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn krita_brushes_on_version_2_makes_and_draws_brushes_as_its_version_1_file_did() {
    use procraft_engine::brush::{Brush, OutsideBrush};
    let id = bundled_id("krita-brushes");
    let (a, b) = (store("krita-v1"), store("krita-v2"));
    let old = Plugins::with_store(a.clone());
    assert_eq!(old.install(version_1("krita-brushes", "1.2.0")), None);
    let new = Plugins::with_bundled(b.clone());
    assert!(new.set_restricted(false));
    assert_eq!(card(&new, &id).api, 1, "the app comes with it on version 2");
    let preset = crate::plugin_brushes::tests::square_preset();
    let mut answers = Vec::new();
    for plugins in [&old, &new] {
        assert!(plugins.set_on(id.clone(), true));
        let hooks = plugins.hooks();
        until("its engine", || !hooks.engines_reading(Some("kpp")).is_empty());
        let engines: Vec<(String, usize, String)> =
            hooks.engines_reading(None).into_iter().map(|(p, _, at, key)| (p, at, key)).collect();
        let studio = engines.first().and_then(|(_, _, key)| hooks.engine_studio(key));
        let made = crate::plugin_brushes::make_brushes(&hooks, "Square.kpp", &preset);
        let looks: Vec<String> = made
            .iter()
            .map(|m| {
                let brush = Brush {
                    engine: Some(OutsideBrush { engine: m.engine.clone(), data: m.data.clone().into() }),
                    ..Brush::round_pen()
                };
                format!("{:?}", crate::plugin_brushes::look_of(&hooks, &brush, true))
            })
            .collect();
        answers.push(format!(
            "engines {engines:?}
studio {studio:?}
made {made:?}
looks {looks:?}"
        ));
        assert!(plugins.set_on(id.clone(), false));
    }
    assert_eq!(
        answers[0], answers[1],
        "version 1 answered:
{}",
        answers[0]
    );
    assert!(answers[1].contains("made [MadeBrush"), "{}", answers[1]);
    drop((old, new));
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

/// A test's gallery and the folder its Storage folder keeps, with the folder watched and packages
/// made on the CPU, for the plugins kept in `plugins`.
struct FolderApp {
    root: PathBuf,
    store: Arc<crate::gallery::ArtworkStore>,
    folder: PathBuf,
}

impl FolderApp {
    fn new(name: &str) -> FolderApp {
        let root = std::env::temp_dir().join(format!("procraft-moved-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("synced")).unwrap();
        let store = crate::gallery::ArtworkStore::open(root.join("gallery").to_string_lossy().into_owned());
        FolderApp { folder: root.join("synced"), store, root }
    }

    fn plugins_dir(&self) -> PathBuf {
        self.root.join("plugins")
    }

    /// `plugins` given the folder's way in (watched) and packages made on the CPU, at once.
    fn hand(
        &self,
        plugins: &Plugins,
    ) -> (Arc<crate::folders::tests::Watched>, Arc<crate::folders::tests::CpuPackages>) {
        use crate::folders::{FolderAccess, MakesPackages};
        let access = Arc::new(crate::folders::tests::Watched::default());
        plugins.use_folder_access(
            Arc::clone(&access) as Arc<dyn FolderAccess>,
            self.root.join("work").to_string_lossy().into_owned(),
        );
        let cpu = Arc::new(crate::folders::tests::CpuPackages::default());
        plugins.folders().use_maker(Arc::clone(&cpu) as Arc<dyn MakesPackages>, crate::folders::tests::AT_ONCE);
        plugins.folders().note_gallery(PathBuf::from(self.store.root()));
        plugins.scale_timers(0.0);
        (access, cpu)
    }

    /// A new artwork named `name`, its one layer all `colour` (or the artwork in `dir` saved over).
    fn artwork(&self, dir: Option<&std::path::Path>, name: &str, colour: [u8; 4]) -> PathBuf {
        let dir = dir.map_or_else(|| PathBuf::from(self.store.new_folder(None)), std::path::Path::to_path_buf);
        let package = self.root.join("making.procraft");
        std::fs::write(&package, crate::folders::tests::package_bytes(name, colour)).unwrap();
        let s = crate::CanvasSession::open_package(package.to_string_lossy().into_owned()).unwrap();
        s.save(dir.to_string_lossy().into_owned()).unwrap();
        dir
    }

    /// The artwork in `dir` saved: `plugins` told as a session tells them, and their work done.
    fn saved(&self, plugins: &Plugins, dir: &std::path::Path) {
        plugins.folders().note_saved(dir);
        plugins.folders().artwork_saved(std::sync::Weak::new(), dir);
        let event = crate::plugin_host::PluginEvent::DocumentSave;
        plugins.hooks().post_v2(event, &crate::project::document_saved(dir));
        self.done(plugins);
    }

    fn done(&self, plugins: &Plugins) {
        assert!(plugins.folders().wait_done(Duration::from_secs(20)));
        crate::folders::tests::quiet(plugins);
    }

    fn video(&self, plugins: &Plugins, bytes: &[u8], name: &str) {
        let video = self.root.join("lapse.mp4");
        std::fs::write(&video, bytes).unwrap();
        plugins.video_exported(video.to_string_lossy().into_owned(), name.to_owned());
        self.done(plugins);
    }

    /// The folder's file `name` written as another device writes it, a few seconds on.
    fn written_elsewhere(&self, name: &str, bytes: &[u8]) {
        let path = self.folder.join(name);
        std::fs::write(&path, bytes).unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for FolderApp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The Storage folder moved to version 2 and does the work itself: what someone set on version 1
/// (on, its features, the folder picked) and what was noted of the folder come across, so nothing
/// kept there is written again or brought in twice, and it goes on from there.
#[test]
fn storage_folder_on_version_2_goes_on_from_what_its_version_1_file_kept_and_noted() {
    use crate::folders::tests::{ID, package_bytes, package_says};
    let id = bundled_id("storage-folder");
    assert_eq!(id, ID);
    let app = FolderApp::new("folder-carry");
    let plugins_dir = app.plugins_dir();
    // the app before: version 1, on, its features on, a folder picked, and some work done
    let old_file = version_1("storage-folder", "1.0.0");
    let before_files = shipped_with_version_1("storage-folder", &old_file);
    let before = Plugins::shipping(Some(plugins_dir.clone()), &as_files(&before_files));
    assert_eq!(card(&before, &id).api, 0);
    let location = app.folder.to_string_lossy().into_owned();
    assert!(before.set_folder(format!("{id}.folder"), location.clone(), "Synced".to_owned()));
    assert!(before.set_on(id.clone(), true));
    for feature in ["keep_artworks", "keep_videos", "bring_in"] {
        assert!(before.set_switch(format!("{id}.{feature}"), true));
    }
    let (_, _) = app.hand(&before);
    let cat = app.artwork(None, "Cat", [1, 2, 3, 255]);
    let dog = app.artwork(None, "Dog", [4, 5, 6, 255]);
    app.saved(&before, &cat);
    app.saved(&before, &dog);
    app.video(&before, &[7; 32], "Cat");
    app.written_elsewhere("Bird.procraft", &package_bytes("Bird", [8, 8, 8, 255]));
    assert_eq!(before.gallery_opened(Arc::clone(&app.store)).added, 1);
    let kept = ["Bird.procraft", "Cat time-lapse.mp4", "Cat.procraft", "Dog.procraft"];
    assert_eq!(app.files(), kept);
    let lines = before.kept_lines();
    drop(before);
    // the app now: its own version 2 file in the older one's place, what was set read back
    let after = Plugins::shipping(Some(plugins_dir), crate::bundled::BUNDLED);
    read_back(&after, &lines);
    let shown = card(&after, &id);
    assert_eq!(shown.api, 1);
    assert!(shown.on && shown.problem.is_none(), "{shown:?}");
    let folder = shown.top.iter().find_map(|c| match c {
        PluginControl::Folder { control } => control.location.clone(),
        _ => None,
    });
    assert_eq!(folder.as_deref(), Some(location.as_str()), "the folder picked comes across");
    let (access, cpu) = app.hand(&after);
    until("it runs", || after.hooks().v2_host(&id).is_some());
    app.done(&after);
    // told what its features need, as version 1 was put on their hooks
    use crate::plugin_run::Hook;
    let listens = [Hook::ArtworkSaved, Hook::VideoExported, Hook::GalleryOpened].map(|h| after.hooks().listens(h));
    assert_eq!(listens, [true; 3]);
    // nothing brought in again, nothing written again
    assert_eq!(after.gallery_opened(Arc::clone(&app.store)), crate::folders::FolderBroughtIn::default());
    app.saved(&after, &cat);
    app.saved(&after, &dog);
    let calls = |n: &std::sync::atomic::AtomicU32| n.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!((calls(&access.writes), calls(&access.reads)), (0, 0));
    assert!(calls(&access.lists) >= 3, "it looked");
    assert_eq!(app.files(), kept);
    // and from there on: a change written over its own file, its video over its own, theirs in
    app.artwork(Some(&dog), "Dog", [9, 9, 9, 255]);
    app.saved(&after, &dog);
    assert_eq!(cpu.made.load(std::sync::atomic::Ordering::Relaxed), 1);
    app.video(&after, &[1; 16], "Cat");
    assert_eq!(app.files(), kept, "the same files, written over");
    assert_eq!(std::fs::read(app.folder.join("Cat time-lapse.mp4")).unwrap(), [1; 16]);
    app.written_elsewhere("Cat.procraft", &package_bytes("Cat", [10, 20, 30, 255]));
    let brought = after.gallery_opened(Arc::clone(&app.store));
    assert_eq!((brought.added, brought.updated, brought.copies), (0, 1, 0));
    let names: Vec<String> = app
        .store
        .list(None)
        .into_iter()
        .filter_map(|e| match e {
            crate::gallery::GalleryEntry::Artwork { artwork } => Some(artwork.name),
            crate::gallery::GalleryEntry::Stack { .. } => None,
        })
        .collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(sorted, ["Bird", "Cat", "Dog"], "one of each");
    assert_eq!(package_says(&std::fs::read(app.folder.join("Dog.procraft")).unwrap()).0, "Dog");
    // its notes where version 1's were, in its own words now
    let notes = crate::plugin_file::chosen_folder_paths(&app.plugins_dir(), &id, &format!("{id}.folder")).2;
    let noted: serde_json::Value = serde_json::from_slice(&std::fs::read(notes).unwrap()).unwrap();
    assert!(noted["files"]["Dog.procraft"]["revision"].is_string(), "{noted}");
    drop(after);
}
