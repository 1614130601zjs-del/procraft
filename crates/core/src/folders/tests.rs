//! A plugin's folder kept as a sync app keeps one between devices: packages written whole and
//! named after their artworks, never over a file the app didn't write; what changed there brought
//! in, both kept when both changed; nothing in the folder ever taken away; a folder out of reach
//! told once; and nothing at all with the plugin off.
//!
//! Most run twice ([`on_both`]): on a version 1 plugin made as the app's Storage folder was, the
//! app doing the work (this module), and on the version 2 Storage folder the app comes with, doing
//! it itself through the app's generic methods.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use procraft_engine::document::Document;
use serde_json::json;

use super::*;
use crate::gallery::{ArtworkStore, GalleryEntry};
use crate::plugin_file::sha256;
use crate::plugin_file::tests::pack;
use crate::plugin_run::MODULE;
use crate::plugins::PluginControl;

pub(crate) const ID: &str = "io.github.artcraftandroid.storage-folder";

/// Which Storage folder a test's app runs: version 1's, the app doing the work, or the version 2
/// one the app comes with, doing it itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edition {
    V1,
    V2,
}

std::thread_local! {
    static EDITION: std::cell::Cell<Edition> = const { std::cell::Cell::new(Edition::V1) };
}

/// Says which edition a test failed on.
struct Running(Edition);

impl Drop for Running {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("(on the {:?} Storage folder)", self.0);
        }
        EDITION.set(Edition::V1);
    }
}

/// `test` run on version 1's Storage folder and then on version 2's: the same answers from both.
fn on_both(test: impl Fn(Edition)) {
    for edition in [Edition::V1, Edition::V2] {
        EDITION.set(edition);
        let running = Running(edition);
        test(edition);
        drop(running);
    }
}

/// Waits (up to 30 seconds) until every version 2 plugin running has done what it was told and
/// has no timer waiting.
pub(crate) fn quiet(plugins: &Plugins) {
    let started = Instant::now();
    while plugins.hooks().v2_hosts().iter().any(|h| !h.idle() || h.timers_waiting()) {
        assert!(started.elapsed() < Duration::from_secs(30), "a version 2 plugin never settled");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The version 2 Storage folder's file, as the app comes with it.
pub(crate) fn version_2() -> Vec<u8> {
    crate::bundled::BUNDLED.iter().find(|(n, _)| *n == "storage-folder").unwrap().1.to_vec()
}

/// The work as soon as it is asked for: no waiting for saves to stop.
pub(crate) const AT_ONCE: Timing =
    Timing { settle: Duration::ZERO, left: Duration::ZERO, longest: Duration::ZERO, again: Duration::from_millis(5) };

/// A plugin made as the app's Storage folder is: a folder at the top of its card and three features,
/// each naming the folder (control 0) while it is on and one is picked.
const MODULE_TEXT: &str = r#"(module
    (global $c0 (mut f32) (f32.const 0))
    (global $c1 (mut f32) (f32.const 0))
    (global $c2 (mut f32) (f32.const 0))
    (global $c3 (mut f32) (f32.const 0))
    (func (export "procraft_control") (param i32 f32)
        (if (i32.eq (local.get 0) (i32.const 0)) (then (global.set $c0 (local.get 1))))
        (if (i32.eq (local.get 0) (i32.const 1)) (then (global.set $c1 (local.get 1))))
        (if (i32.eq (local.get 0) (i32.const 2)) (then (global.set $c2 (local.get 1))))
        (if (i32.eq (local.get 0) (i32.const 3)) (then (global.set $c3 (local.get 1)))))
    (func $while (param f32) (result i32)
        (if (result i32)
            (i32.and (f32.ne (local.get 0) (f32.const 0)) (f32.ne (global.get $c0) (f32.const 0)))
            (then (i32.const 0)) (else (i32.const -1))))
    (func (export "procraft_artwork_saved") (result i32) (call $while (global.get $c1)))
    (func (export "procraft_video_exported") (result i32) (call $while (global.get $c2)))
    (func (export "procraft_gallery_opened") (result i32) (call $while (global.get $c3))))"#;

fn plugin_file() -> Vec<u8> {
    let module = wat::parse_str(MODULE_TEXT).unwrap();
    let manifest = json!({
        "schema": 1,
        "id": ID,
        "name": "Storage folder",
        "version": "1.0.0",
        "holds": ["hooks"],
        "publisher": { "name": "ProCraft" },
        "description": "Keeps artworks in a folder.",
        "compat": { "procraft": { "interface": 22 } },
        "permissions": [],
        "hooks": ["artwork_saved", "video_exported", "gallery_opened"],
        "files": [{ "path": MODULE, "sha256": sha256(&module), "size": module.len() }],
        "controls": [
            { "key": "folder", "type": "folder", "label": "Folder" },
            { "key": "keep_artworks", "type": "feature", "label": "Keep artworks in a folder",
              "description": "Writes each artwork there.", "hooks": ["artwork_saved"] },
            { "key": "keep_videos", "type": "feature", "label": "Save time-lapse videos there",
              "description": "Puts time-lapse videos there.", "hooks": ["video_exported"] },
            { "key": "bring_in", "type": "feature", "label": "Bring in changes from the folder",
              "description": "Brings in what changed there.", "hooks": ["gallery_opened"] },
        ],
    });
    pack(&manifest, &[(MODULE, &module)])
}

/// A folder of the system's, plain files, watched: each call counted, every file name it ever
/// listed noted, and made to fail its writes partway or to be out of reach.
#[derive(Default)]
pub(crate) struct Watched {
    pub(crate) lists: AtomicU32,
    pub(crate) writes: AtomicU32,
    pub(crate) reads: AtomicU32,
    fail_writes: AtomicBool,
    unreachable: AtomicBool,
    seen: Mutex<BTreeSet<String>>,
    /// Each rename asked for and made: from, to.
    pub(crate) renamed: Mutex<Vec<(String, String)>>,
    /// Renames fail, as a folder whose provider can't rename its files fails them.
    fail_renames: AtomicBool,
}

impl Watched {
    fn calls(&self) -> u32 {
        self.lists.load(Ordering::Relaxed) + self.writes.load(Ordering::Relaxed) + self.reads.load(Ordering::Relaxed)
    }

    fn out_of_reach(&self) -> Result<(), FolderError> {
        if self.unreachable.load(Ordering::Relaxed) {
            return Err(FolderError::Unreachable { reason: "the permission was taken back".to_owned() });
        }
        Ok(())
    }
}

impl FolderAccess for Watched {
    fn list(&self, location: String) -> Result<Vec<FolderEntry>, FolderError> {
        self.lists.fetch_add(1, Ordering::Relaxed);
        self.out_of_reach()?;
        let listed = PlainFolderAccess.list(location)?;
        self.seen.lock().unwrap().extend(listed.iter().map(|e| e.name.clone()));
        Ok(listed)
    }

    fn write_whole(&self, location: String, name: String, from: String) -> Result<FolderEntry, FolderError> {
        self.writes.fetch_add(1, Ordering::Relaxed);
        self.out_of_reach()?;
        if self.fail_writes.load(Ordering::Relaxed) {
            // cut short: half of it beside, as a write that met a full disk leaves it, then let go
            let bytes = std::fs::read(&from).unwrap();
            let beside = Path::new(&location).join(format!(".{name}.partial"));
            std::fs::write(&beside, &bytes[..bytes.len() / 2]).unwrap();
            let _ = std::fs::remove_file(&beside);
            return Err(FolderError::Failed { reason: "no space left on the device".to_owned() });
        }
        PlainFolderAccess.write_whole(location, name, from)
    }

    fn read_whole(&self, location: String, name: String, to: String) -> Result<(), FolderError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.out_of_reach()?;
        PlainFolderAccess.read_whole(location, name, to)
    }

    fn rename(&self, location: String, from: String, to: String) -> Result<FolderEntry, FolderError> {
        self.out_of_reach()?;
        if self.fail_renames.load(Ordering::Relaxed) {
            return Err(FolderError::Failed { reason: "this folder can't rename its files".to_owned() });
        }
        let entry = PlainFolderAccess.rename(location, from.clone(), to.clone())?;
        self.renamed.lock().unwrap().push((from, to));
        Ok(entry)
    }
}

/// A layered package of a little canvas named `name`, its one layer all `colour`.
pub(crate) fn package_bytes(name: &str, colour: [u8; 4]) -> Vec<u8> {
    let doc = Document::new(8, 8);
    let mut pixels = std::collections::HashMap::new();
    pixels.insert(doc.current(), colour.repeat(64));
    let composite = colour.repeat(64);
    procraft_engine::native::write(&procraft_engine::native::Export {
        document: &doc,
        pixels: &pixels,
        composite: &composite,
        thumbnail_png: &[],
        name,
        author: "",
        strokes: 0,
        tracked_seconds: 0.0,
        seed: 1,
        time_lapse: None,
        reference: None,
        reference_picture: None,
        turns: 0,
    })
}

/// The colour of the one layer of the package `bytes`, and its name.
pub(crate) fn package_says(bytes: &[u8]) -> (String, [u8; 4]) {
    let read = procraft_engine::native::read(bytes).unwrap();
    let (_, pixels) = read.pixels.first().unwrap();
    (read.name, [pixels[0], pixels[1], pixels[2], pixels[3]])
}

/// Packages made on the CPU from what an artwork's folder says: its name, and a colour of its file
/// (another each time it is saved differently). Busy only the first `busy` times it is asked.
#[derive(Default)]
pub(crate) struct CpuPackages {
    pub(crate) made: AtomicU32,
    busy: AtomicU32,
}

impl MakesPackages for CpuPackages {
    fn make(&self, _: Option<Arc<CanvasSession>>, dir: &Path, to: &Path) -> Result<bool, String> {
        let busy = self.busy.load(Ordering::Relaxed);
        if busy > 0 && self.busy.compare_exchange(busy, busy - 1, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
            return Ok(false);
        }
        self.made.fetch_add(1, Ordering::Relaxed);
        let mut bytes = std::fs::read(dir.join("artwork.json")).map_err(|e| e.to_string())?;
        let mut layers: Vec<PathBuf> =
            std::fs::read_dir(dir.join("layers")).into_iter().flatten().flatten().map(|e| e.path()).collect();
        layers.sort();
        for layer in layers {
            bytes.extend(std::fs::read(layer).unwrap_or_default());
        }
        let h = bytes.iter().fold(7u32, |h, &b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
        let colour = [(h & 0xFF) as u8, ((h >> 8) & 0xFF) as u8, ((h >> 16) & 0xFF) as u8, 255];
        std::fs::write(to, package_bytes(&artwork_name(dir), colour)).map_err(|e| e.to_string())?;
        Ok(true)
    }
}

/// A test's app: its plugins (the storage folder's imported and on, of the edition the test runs
/// on), its gallery, the folder picked (watched), and where packages are made.
struct App {
    root: PathBuf,
    plugins: Arc<Plugins>,
    store: Arc<ArtworkStore>,
    folder: PathBuf,
    access: Arc<Watched>,
    cpu: Arc<CpuPackages>,
}

impl App {
    /// With the features `on` turned on (none: the plugin imported but off), packages made on the
    /// CPU, the work at once.
    fn new(name: &str, on: &[&str]) -> App {
        let app = App::bare(name);
        if !on.is_empty() {
            assert!(app.plugins.set_on(ID.to_owned(), true));
            for feature in on {
                assert!(app.plugins.set_switch(format!("{ID}.{feature}"), true), "{feature}");
            }
        }
        app.done();
        app
    }

    /// The feature `feature` turned on or off, and taken in.
    fn switch(&self, feature: &str, on: bool) {
        assert!(self.plugins.set_switch(format!("{ID}.{feature}"), on), "{feature}");
        self.done();
    }

    /// What the plugin was told is done: the app's work for version 1's, and version 2's own.
    fn done(&self) {
        assert!(self.folders().wait_done(Duration::from_secs(20)));
        quiet(&self.plugins);
    }

    /// What was told since this was last asked: version 1's folder out of reach, through the app,
    /// or what version 2's said.
    fn told(&self) -> Vec<String> {
        let mut told: Vec<String> = self.folders().take_notice().into_iter().collect();
        told.extend(self.plugins.hooks().take_said());
        told
    }

    /// The time-lapse video at `video`, of the artwork named `name`, exported, and the plugin's work
    /// on it done.
    fn video(&self, video: &Path, name: &str) {
        self.plugins.video_exported(video.to_string_lossy().into_owned(), name.to_owned());
        self.done();
    }

    fn bare(name: &str) -> App {
        App::bare_with(name, None)
    }

    /// Another device's app, with the features `on`, keeping its artworks in the same `folder` as
    /// the first (as a sync app keeps the two the same).
    fn sharing(name: &str, on: &[&str], folder: &Path) -> App {
        let app = App::bare_with(name, Some(folder));
        assert!(app.plugins.set_on(ID.to_owned(), true));
        for feature in on {
            assert!(app.plugins.set_switch(format!("{ID}.{feature}"), true), "{feature}");
        }
        app.done();
        app
    }

    fn bare_with(name: &str, folder: Option<&Path>) -> App {
        let edition = EDITION.get();
        let root = std::env::temp_dir().join(format!("procraft-folders-{name}-{edition:?}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = folder.map_or_else(|| root.join("synced"), Path::to_path_buf);
        std::fs::create_dir_all(&folder).unwrap();
        let plugins = Plugins::with_store(root.join("plugins").to_string_lossy().into_owned());
        match edition {
            Edition::V1 => assert_eq!(plugins.install(plugin_file()), None),
            Edition::V2 => {
                assert_eq!(plugins.install(version_2()), None);
                assert!(plugins.set_restricted(false));
                // its waits at once (the least a timer waits)
                plugins.scale_timers(0.0);
            }
        }
        let key = format!("{ID}.folder");
        assert!(plugins.set_folder(key, folder.to_string_lossy().into_owned(), "Synced".to_owned()));
        let access = Arc::new(Watched::default());
        plugins.use_folder_access(
            Arc::clone(&access) as Arc<dyn FolderAccess>,
            root.join("work").to_string_lossy().into_owned(),
        );
        let cpu = Arc::new(CpuPackages::default());
        plugins.folders().use_maker(Arc::clone(&cpu) as Arc<dyn MakesPackages>, AT_ONCE);
        let store = ArtworkStore::open(root.join("gallery").to_string_lossy().into_owned());
        // the gallery shown, as the app shows it first
        plugins.folders().note_gallery(PathBuf::from(store.root()));
        App { root, plugins, store, folder, access, cpu }
    }

    fn folders(&self) -> Arc<Folders> {
        self.plugins.folders()
    }

    /// A new artwork in the gallery named `name`, its layer all `colour`: its folder.
    fn artwork(&self, name: &str, colour: [u8; 4]) -> PathBuf {
        let dir = PathBuf::from(self.store.new_folder(None));
        self.save_over(&dir, name, colour);
        dir
    }

    /// The artwork in `dir` saved again as `name`, its layer all `colour` (no plugin told).
    fn save_over(&self, dir: &Path, name: &str, colour: [u8; 4]) {
        let package = self.root.join("making.procraft");
        std::fs::write(&package, package_bytes(name, colour)).unwrap();
        let s = CanvasSession::open_package(package.to_string_lossy().into_owned()).unwrap();
        s.save(dir.to_string_lossy().into_owned()).unwrap();
    }

    /// The artwork in `dir` was saved: the plugin told, as the session tells it, and its work done.
    fn saved(&self, dir: &Path) {
        self.folders().note_saved(dir);
        self.folders().artwork_saved(Weak::new(), dir);
        let event = crate::plugin_host::PluginEvent::DocumentSave;
        self.plugins.hooks().post_v2(event, &crate::project::document_saved(dir));
        self.done();
    }

    /// The folder's files, by name, with what each holds.
    fn folder_files(&self) -> BTreeMap<String, Vec<u8>> {
        std::fs::read_dir(&self.folder)
            .unwrap()
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap()))
            .collect()
    }

    /// The gallery's artworks, in its order: their names and folders.
    fn gallery(&self) -> Vec<(String, PathBuf)> {
        self.store
            .list(None)
            .into_iter()
            .flat_map(|e| match e {
                GalleryEntry::Artwork { artwork } => vec![artwork],
                GalleryEntry::Stack { artworks, .. } => artworks,
            })
            .map(|a| (a.name, PathBuf::from(a.dir)))
            .collect()
    }

    /// The file `name` in the folder written anew as another device writes it: `bytes`, a few
    /// seconds on.
    fn written_elsewhere(&self, name: &str, bytes: &[u8]) {
        let path = self.folder.join(name);
        std::fs::write(&path, bytes).unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The colour of the one layer of the artwork in `dir`, as it opens.
pub(crate) fn artwork_colour(dir: &Path) -> [u8; 4] {
    let s = CanvasSession::open(dir.to_string_lossy().into_owned()).unwrap();
    let mut st = s.shared.lock();
    let (w, h) = (st.doc.width(), st.doc.height());
    let (_, opened) = st.pending_pixels.pop().unwrap();
    let pixels = opened.pixels(w, h).unwrap();
    [pixels[0], pixels[1], pixels[2], pixels[3]]
}

#[test]
fn a_plugin_names_a_folder_by_its_place_and_the_first_by_id_that_names_one_is_used() {
    use crate::plugin_run::{Running, Stop};
    let naming = |hook: &str, at: i32| {
        let text = format!(r#"(module (func (export "procraft_{hook}") (result i32) (i32.const {at})))"#);
        Running::start(&wat::parse_str(text).unwrap(), &[]).unwrap()
    };
    for (hook, name) in [
        (Hook::ArtworkSaved, "artwork_saved"),
        (Hook::VideoExported, "video_exported"),
        (Hook::GalleryOpened, "gallery_opened"),
    ] {
        assert_eq!(naming(name, -1).folder(hook), Ok(None));
        assert_eq!(naming(name, -9).folder(hook), Ok(None));
        assert_eq!(naming(name, 0).folder(hook), Ok(Some(0)));
        assert_eq!(naming(name, 63).folder(hook), Ok(Some(63)));
        assert_eq!(naming(name, 64).folder(hook), Err(Stop::Nonsense), "past its controls");
    }
    assert_eq!(naming("artwork_saved", 0).folder(Hook::GalleryOpened), Ok(None), "a hook it doesn't answer");
    // each a bit of its own in a set of hooks, none another hook's
    let folders = [Hook::ArtworkSaved, Hook::VideoExported, Hook::GalleryOpened];
    let others = crate::hooks::tests::every_hook().iter().fold(0u64, |all, h| all | h.bit());
    let bits = folders.iter().fold(0u64, |all, h| all | h.bit());
    assert_eq!((bits.count_ones(), bits & others), (3, 0));
    assert_eq!(naming("artwork_saved", 0).folder(Hook::Position), Ok(None), "not a folder's hook");
    let hooks = Hooks::default();
    assert_eq!(hooks.folder(Hook::ArtworkSaved), None, "none on");
    hooks.put_on("b".to_owned(), naming("artwork_saved", 2), &[Hook::ArtworkSaved]);
    hooks.put_on("a".to_owned(), naming("artwork_saved", -1), &[Hook::ArtworkSaved]);
    assert_eq!(hooks.folder(Hook::ArtworkSaved), Some(("b".to_owned(), 2)));
    hooks.put_on("a".to_owned(), naming("artwork_saved", 1), &[Hook::ArtworkSaved]);
    assert_eq!(hooks.folder(Hook::ArtworkSaved), Some(("a".to_owned(), 1)));
    assert_eq!(hooks.folder(Hook::VideoExported), None);
}

#[test]
fn a_package_is_named_after_its_artwork_and_never_goes_over_a_file_the_app_didnt_write() {
    use ArtworkKey::Changes;
    let entry = |name: &str, size: u64, modified_ms: i64| FolderEntry { name: name.to_owned(), size, modified_ms };
    let write = |name: &str| Plan::Write(name.to_owned());
    let mut records = Records::default();
    // nothing there: its own name, as Share names it
    let listing = vec![entry("Notes.txt", 3, 1)];
    assert_eq!(Folders::file_for(&mut records, &listing, "a", "Dragon", Changes(0)), write("Dragon.procraft"));
    // someone else's of that name (case aside): one of its own beside it, never over it
    let listing = vec![entry("dragon.PROCRAFT", 10, 1), entry("Dragon_2.procraft", 10, 1)];
    assert_eq!(Folders::file_for(&mut records, &listing, "a", "Dragon", Changes(0)), write("Dragon_3.procraft"));
    // its own, as written: written over once it changed here, else left as it is
    let mine = |stamp: (u64, i64), changes: u64, named: &str| Record {
        stamp: Some(Stamp { size: stamp.0, modified: stamp.1 }),
        artwork: Some("a".to_owned()),
        artwork_key: Some(Changes(changes)),
        named: Some(named.to_owned()),
        video: false,
    };
    records.files.insert("Dragon_3.procraft".to_owned(), mine((9, 5), 4, "Dragon"));
    let mut listing = listing;
    listing.push(entry("Dragon_3.procraft", 9, 5));
    assert_eq!(Folders::file_for(&mut records, &listing, "a", "Dragon", Changes(5)), write("Dragon_3.procraft"));
    assert_eq!(Folders::file_for(&mut records, &listing, "a", "Dragon", Changes(4)), Plan::Nothing, "as it was");
    // renamed here: its file renamed, never a second one written
    assert_eq!(
        Folders::file_for(&mut records, &listing, "a", "Wyvern", Changes(4)),
        Plan::Rename {
            from: "Dragon_3.procraft".to_owned(),
            to: "Wyvern.procraft".to_owned(),
            was: "Dragon".to_owned()
        }
    );
    // written over there since (another device): unchanged here, it waits to come in; changed here
    // too, let go, never written over, a name of its own
    listing.last_mut().unwrap().modified_ms = 6;
    assert_eq!(Folders::file_for(&mut records, &listing, "a", "Dragon", Changes(4)), Plan::Nothing);
    assert_eq!(records.files.get("Dragon_3.procraft").and_then(|r| r.artwork.clone()).as_deref(), Some("a"), "kept");
    assert_eq!(Folders::file_for(&mut records, &listing, "a", "Dragon", Changes(5)), write("Dragon_4.procraft"));
    assert_eq!(records.files.get("Dragon_3.procraft").and_then(|r| r.artwork.clone()), None);
    // gone from the folder (taken away, or renamed elsewhere): not put back unless it changed here
    records.files.insert("Dragon_4.procraft".to_owned(), mine((9, 7), 4, "Dragon"));
    for _ in 0..2 {
        assert_eq!(Folders::file_for(&mut records, &listing, "a", "Dragon", Changes(4)), Plan::Nothing);
    }
    assert_eq!(records.files.get("Dragon_4.procraft").and_then(|r| r.artwork.clone()).as_deref(), Some("a"), "kept");
    assert_eq!(Folders::file_for(&mut records, &listing, "a", "Dragon", Changes(5)), write("Dragon_5.procraft"));
    assert!(records.files.values().all(|r| r.artwork.is_none()), "let go once it changed");
    // noted before names were: renamed by its file's name
    let old = Record { named: None, ..mine((9, 8), 1, "") };
    records.files.insert("Dragon_5.procraft".to_owned(), old);
    listing.push(entry("Dragon_5.procraft", 9, 8));
    assert_eq!(Folders::file_for(&mut records, &listing, "a", "Dragon", Changes(1)), Plan::Nothing);
    assert!(matches!(Folders::file_for(&mut records, &listing, "a", "Wyvern", Changes(1)), Plan::Rename { .. }));
    assert!(named_after("Dragon_12.procraft", "Dragon", "_", "procraft"));
    assert!(!named_after("Dragon_x.procraft", "Dragon", "_", "procraft"));
    assert!(!named_after("Dragon.png", "Dragon", "_", "procraft"));
}

#[test]
fn what_was_noted_reads_leniently_and_another_folder_starts_afresh() {
    let dir = std::env::temp_dir().join(format!("procraft-folders-noted-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let target =
        Target { key: format!("{ID}.folder"), location: "here".to_owned(), records: Some(dir.join("noted.json")) };
    let mut records = Records { location: "here".to_owned(), ..Records::default() };
    records.files.insert(
        "A.procraft".to_owned(),
        Record {
            stamp: Some(Stamp { size: 1, modified: 2 }),
            artwork: Some("x".to_owned()),
            artwork_key: Some(ArtworkKey::Changes(3)),
            named: Some("A".to_owned()),
            video: false,
        },
    );
    // noted by a version before changes were counted: by the artwork's file's stamp
    records.files.insert(
        "B.procraft".to_owned(),
        Record {
            stamp: Some(Stamp { size: 7, modified: 8 }),
            artwork: Some("y".to_owned()),
            artwork_key: Some(ArtworkKey::Saved(Stamp { size: 3, modified: 4 })),
            ..Record::default()
        },
    );
    records.files.insert(
        "A time-lapse.mp4".to_owned(),
        Record { stamp: Some(Stamp { size: 5, modified: 6 }), video: true, ..Record::default() },
    );
    assert!(records.write(&target));
    assert_eq!(Records::read(&target), records);
    // one bad field costs only itself; an entry with nothing that reads goes
    std::fs::write(
        dir.join("noted.json"),
        r#"{"location":"here","files":{"A.procraft":{"size":"one","modified_ms":2,"artwork":"x"},"B":{"video":1},"C":7}}"#,
    )
    .unwrap();
    let read = Records::read(&target);
    assert_eq!(read.files.len(), 1);
    assert_eq!(read.files.get("A.procraft").map(|r| (r.stamp, r.artwork.clone())), Some((None, Some("x".to_owned()))));
    // unreadable, or another folder's: nothing known, so nothing there is written over
    std::fs::write(dir.join("noted.json"), b"{ not json").unwrap();
    assert!(Records::read(&target).files.is_empty());
    assert!(records.write(&target));
    assert!(Records::read(&Target { location: "elsewhere".to_owned(), ..target }).files.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn twenty_saves_keep_one_whole_package_in_the_folder() {
    on_both(|_edition| {
        let app = App::new("twenty", &["keep_artworks"]);
        let dir = app.artwork("Dragon", [200, 10, 10, 255]);
        let mut colours = BTreeSet::new();
        for i in 0..20u8 {
            app.save_over(&dir, "Dragon", [i * 10, 255 - i * 10, 7, 255]);
            app.saved(&dir);
            let files = app.folder_files();
            assert_eq!(files.keys().collect::<Vec<_>>(), ["Dragon.procraft"], "save {i}");
            // whole and readable, as the artwork now is
            let (name, colour) = package_says(files.get("Dragon.procraft").unwrap());
            assert_eq!(name, "Dragon");
            colours.insert(colour);
        }
        let writes = app.access.writes.load(Ordering::Relaxed);
        println!(
            "20 saves: {writes} packages written, {} distinct, {} made",
            colours.len(),
            app.cpu.made.load(Ordering::Relaxed)
        );
        assert_eq!(writes, 20);
        assert_eq!(colours.len(), 20, "each package was the artwork as saved");
        // nothing half written left beside it, in the folder or where packages are made
        assert!(std::fs::read_dir(&app.folder).unwrap().count() == 1);
        assert_eq!(std::fs::read_dir(app.root.join("work")).map_or(0, Iterator::count), 0);
    });
}

#[test]
fn saves_close_together_are_one_package_once_they_stop() {
    let app = App::new("settle", &["keep_artworks"]);
    let timing = Timing { settle: Duration::from_millis(150), longest: Duration::from_secs(5), ..AT_ONCE };
    app.folders().use_maker(Arc::clone(&app.cpu) as Arc<dyn MakesPackages>, timing);
    let dir = app.artwork("Settled", [1, 2, 3, 255]);
    let started = Instant::now();
    for _ in 0..20 {
        app.folders().artwork_saved(Weak::new(), &dir);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.folders().wait_done(Duration::from_secs(10)));
    let made = app.cpu.made.load(Ordering::Relaxed);
    println!("20 saves 10 ms apart: {made} package, written {:?} after the first", started.elapsed());
    assert_eq!(made, 1);
    assert_eq!(app.folder_files().len(), 1);
}

#[test]
fn a_write_that_fails_leaves_the_last_good_package() {
    on_both(|_edition| {
        let app = App::new("failed", &["keep_artworks"]);
        let dir = app.artwork("Kept", [10, 20, 30, 255]);
        app.saved(&dir);
        let good = app.folder_files();
        assert_eq!(good.len(), 1);
        app.access.fail_writes.store(true, Ordering::Relaxed);
        for i in 0..5u8 {
            app.save_over(&dir, "Kept", [i, i, i, 255]);
            app.saved(&dir);
            // byte for byte as it was, readable, and nothing half written beside it
            assert_eq!(app.folder_files(), good, "failed write {i}");
            assert_eq!(package_says(good.values().next().unwrap()).0, "Kept");
        }
        // not a folder out of reach: nothing told
        assert_eq!(app.told(), Vec::<String>::new());
        app.access.fail_writes.store(false, Ordering::Relaxed);
        app.save_over(&dir, "Kept", [99, 98, 97, 255]);
        app.saved(&dir);
        assert_ne!(app.folder_files(), good, "written again once writes work");
        assert_eq!(app.access.writes.load(Ordering::Relaxed), 7);
    });
}

#[test]
fn a_package_dropped_into_the_folder_comes_into_the_gallery_once() {
    on_both(|_edition| {
        let app = App::new("dropped", &["bring_in"]);
        let mine = app.artwork("Already here", [5, 5, 5, 255]);
        app.written_elsewhere("From_the_phone.procraft", &package_bytes("From the phone", [0, 128, 255, 255]));
        app.written_elsewhere("notes.txt", b"not a package");
        let brought = app.plugins.gallery_opened(Arc::clone(&app.store));
        assert_eq!((brought.added, brought.updated, brought.copies, brought.notice), (1, 0, 0, None));
        let gallery = app.gallery();
        assert_eq!(gallery.len(), 2);
        let (_, new) = gallery.iter().find(|(n, _)| n == "From the phone").unwrap();
        assert_eq!(artwork_colour(new), [0, 128, 255, 255]);
        assert!(gallery.iter().any(|(_, d)| *d == mine));
        // opened again: nothing new, nothing twice
        for _ in 0..3 {
            assert_eq!(app.plugins.gallery_opened(Arc::clone(&app.store)), FolderBroughtIn::default());
        }
        assert_eq!(app.gallery().len(), 2);
        // deleted from the gallery, it stays deleted until it changes there
        app.store.delete(new.to_string_lossy().into_owned());
        assert_eq!(app.plugins.gallery_opened(Arc::clone(&app.store)).added, 0);
        app.written_elsewhere("From_the_phone.procraft", &package_bytes("From the phone", [1, 2, 3, 255]));
        assert_eq!(app.plugins.gallery_opened(Arc::clone(&app.store)).added, 1);
        assert_eq!(app.access.reads.load(Ordering::Relaxed), 2);
    });
}

/// Brought in on a thread with an iPad dispatch queue's stack (512 KB; an Android thread has 1 MB),
/// as the apps bring artworks in as the gallery opens.
#[test]
fn a_package_comes_in_on_a_queues_small_stack() {
    on_both(|_edition| {
        let app = App::new("small-stack", &["bring_in"]);
        app.written_elsewhere("Small.procraft", &package_bytes("Small", [3, 4, 5, 255]));
        let (plugins, store) = (Arc::clone(&app.plugins), Arc::clone(&app.store));
        let brought = std::thread::Builder::new()
            .name("bringing in on a 512 KB stack".into())
            .stack_size(512 * 1024)
            .spawn(move || plugins.gallery_opened(store))
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(brought.added, 1);
    });
}

#[test]
fn newer_there_comes_in_over_the_gallerys_copy_in_its_place() {
    on_both(|_edition| {
        let app = App::new("newer", &["keep_artworks", "bring_in"]);
        let first = app.artwork("First", [1, 1, 1, 255]);
        let dragon = app.artwork("Dragon", [2, 2, 2, 255]);
        let last = app.artwork("Last", [3, 3, 3, 255]);
        app.saved(&dragon);
        let order = |app: &App| app.gallery().into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        let before = order(&app);
        assert_eq!(before, ["Last", "Dragon", "First"]);
        // the app's own package is no change: nothing comes in
        assert_eq!(app.plugins.gallery_opened(Arc::clone(&app.store)), FolderBroughtIn::default());
        // another device painted on it
        app.written_elsewhere("Dragon.procraft", &package_bytes("Dragon", [40, 50, 60, 255]));
        let brought = app.plugins.gallery_opened(Arc::clone(&app.store));
        assert_eq!((brought.added, brought.updated, brought.copies), (0, 1, 0));
        assert_eq!(order(&app), before, "in its place");
        let now = app.gallery().into_iter().find(|(n, _)| n == "Dragon").unwrap().1;
        assert_ne!(now, dragon);
        assert!(!dragon.exists());
        assert_eq!(artwork_colour(&now), [40, 50, 60, 255]);
        assert!(first.exists() && last.exists());
        // and from then on it is the one written there, over the same file
        app.save_over(&now, "Dragon", [7, 8, 9, 255]);
        app.saved(&now);
        assert_eq!(app.folder_files().keys().collect::<Vec<_>>(), ["Dragon.procraft"]);
        assert_eq!(app.plugins.gallery_opened(Arc::clone(&app.store)), FolderBroughtIn::default());
    });
}

#[test]
fn an_artwork_changed_on_both_sides_is_kept_both_ways() {
    on_both(|_edition| {
        let app = App::new("both", &["keep_artworks", "bring_in"]);
        let dragon = app.artwork("Dragon", [2, 2, 2, 255]);
        app.saved(&dragon);
        // changed here (saved, its package not written yet) and there
        app.switch("keep_artworks", false);
        app.save_over(&dragon, "Dragon", [11, 12, 13, 255]);
        app.saved(&dragon);
        let theirs = package_bytes("Dragon", [70, 80, 90, 255]);
        app.written_elsewhere("Dragon.procraft", &theirs);
        let brought = app.plugins.gallery_opened(Arc::clone(&app.store));
        assert_eq!((brought.added, brought.updated, brought.copies), (0, 0, 1));
        // the gallery's as it was, and theirs beside it as a copy, named plainly
        assert_eq!(artwork_colour(&dragon), [11, 12, 13, 255]);
        let copy = app.gallery().into_iter().find(|(n, _)| n == "Dragon (from folder)").unwrap().1;
        assert_eq!(artwork_colour(&copy), [70, 80, 90, 255]);
        assert_eq!(app.folder_files().get("Dragon.procraft"), Some(&theirs), "the folder's left as it was");
        // not brought in twice
        assert_eq!(app.plugins.gallery_opened(Arc::clone(&app.store)), FolderBroughtIn::default());
        // writing again: ours goes there (theirs is kept as the copy), and the copy has a file of its own
        app.switch("keep_artworks", true);
        app.saved(&dragon);
        app.saved(&copy);
        let files = app.folder_files();
        assert_eq!(files.keys().collect::<Vec<_>>(), ["Dragon.procraft", "Dragon_from_folder.procraft"]);
        assert_eq!(package_says(files.get("Dragon_from_folder.procraft").unwrap()).0, "Dragon (from folder)");
        // an artwork open here is changed here: never brought in over
        app.written_elsewhere("Dragon.procraft", &package_bytes("Dragon", [1, 1, 1, 255]));
        let open = CanvasSession::open(dragon.to_string_lossy().into_owned()).unwrap();
        opened(&dragon, Arc::downgrade(&open));
        let brought = app.plugins.gallery_opened(Arc::clone(&app.store));
        assert_eq!((brought.updated, brought.copies), (0, 1));
        assert!(dragon.exists());
    });
}

#[test]
fn nothing_in_the_folder_is_ever_taken_away() {
    on_both(|_edition| {
        let app = App::new("kept", &["keep_artworks", "keep_videos", "bring_in"]);
        app.written_elsewhere("Theirs.procraft", &package_bytes("Theirs", [9, 9, 9, 255]));
        app.written_elsewhere("Dragon.procraft", &package_bytes("Someone else's dragon", [9, 9, 9, 255]));
        app.written_elsewhere("readme.txt", b"hello");
        let a = app.artwork("Dragon", [1, 0, 0, 255]);
        let b = app.artwork("Wyvern", [0, 1, 0, 255]);
        for round in 0..4u8 {
            app.save_over(&a, "Dragon", [round, 0, 0, 255]);
            app.saved(&a);
            app.saved(&b);
            app.plugins.gallery_opened(Arc::clone(&app.store));
            app.written_elsewhere("Wyvern.procraft", &package_bytes("Wyvern", [round, round, 1, 255]));
            app.plugins.gallery_opened(Arc::clone(&app.store));
            // renamed: its file renamed with it
            app.store.rename(a.to_string_lossy().into_owned(), format!("Dragon {round}"));
            app.saved(&a);
            let video = app.root.join("lapse.mp4");
            std::fs::write(&video, [round; 64]).unwrap();
            app.video(&video, "Wyvern");
            app.store.delete(b.to_string_lossy().into_owned());
        }
        let seen = app.access.seen.lock().unwrap().clone();
        let there: BTreeSet<String> = app.folder_files().into_keys().collect();
        // a file of the app's renamed with its artwork is still there, under the name it took
        let renamed = app.access.renamed.lock().unwrap().clone();
        let gone: Vec<&String> =
            seen.difference(&there).filter(|n| !renamed.iter().any(|(from, _)| from == *n)).collect();
        println!(
            "{} files seen in the folder over the run, {} there now, {} renamed with their artworks, {} gone",
            seen.len(),
            there.len(),
            renamed.len(),
            gone.len()
        );
        assert!(gone.is_empty(), "taken away: {gone:?}");
        assert!(renamed.len() >= 4, "{renamed:?}");
        assert!(renamed.iter().all(|(from, _)| from != "Dragon.procraft" && from != "Theirs.procraft"), "{renamed:?}");
        assert_eq!(app.folder_files().get("readme.txt").map(Vec::as_slice), Some(b"hello".as_slice()));
        let someone = app.folder_files().get("Dragon.procraft").cloned().unwrap();
        assert_eq!(
            package_says(&someone).0,
            "Someone else's dragon",
            "a file the app didn't write is never written over"
        );
    });
}

#[test]
fn a_folder_out_of_reach_is_told_once_and_again_after_it_was_reached() {
    on_both(|edition| {
        let app = App::new("reach", &["keep_artworks", "bring_in"]);
        let dir = app.artwork("Out of reach", [1, 2, 3, 255]);
        app.access.unreachable.store(true, Ordering::Relaxed);
        let mut told = Vec::new();
        // what each says: the app's words for version 1's, the plugin's own for version 2's
        let said = |told: &[String]| {
            told.len() == 1
                && match edition {
                    Edition::V1 => told[0] == FOLDER_UNREACHABLE,
                    Edition::V2 => told[0].contains("can't be reached"),
                }
        };
        for _ in 0..5 {
            app.saved(&dir);
            told.extend(app.told());
            told.extend(app.plugins.gallery_opened(Arc::clone(&app.store)).notice);
            told.extend(app.told());
        }
        println!("folder out of reach through 5 saves and 5 gallery openings: told {} time(s)", told.len());
        assert!(said(&told), "{told:?}");
        // the app goes on: the artwork as it was, nothing in the gallery changed
        assert_eq!(app.gallery().len(), 1);
        assert!(Stamp::of_artwork(&dir).is_some());
        // reached again: works, and the next time it can't be, told again, once
        app.access.unreachable.store(false, Ordering::Relaxed);
        app.saved(&dir);
        assert_eq!(app.folder_files().len(), 1);
        app.access.unreachable.store(true, Ordering::Relaxed);
        let mut again = Vec::new();
        for _ in 0..3 {
            app.saved(&dir);
            again.extend(app.told());
            again.extend(app.plugins.gallery_opened(Arc::clone(&app.store)).notice);
            again.extend(app.told());
        }
        assert!(said(&again), "{again:?}");
        // a folder picked again starts afresh
        app.access.unreachable.store(false, Ordering::Relaxed);
        assert!(app.plugins.set_folder(
            format!("{ID}.folder"),
            app.folder.to_string_lossy().into_owned(),
            "Synced".to_owned()
        ));
        app.done();
        assert_eq!(app.told(), Vec::<String>::new());
    });
}

#[test]
fn a_session_tells_a_folder_out_of_reach_with_its_other_notices() {
    let app = App::new("session-told", &["keep_artworks"]);
    let s = CanvasSession::new(16, 16);
    s.use_plugins(Arc::clone(&app.plugins));
    app.folders().unreachable("gone");
    assert_eq!(s.take_failure().as_deref(), Some(FOLDER_UNREACHABLE));
    assert_eq!(s.take_failure(), None);
}

#[test]
fn with_the_plugin_off_nothing_goes_to_a_folder_or_comes_from_one() {
    on_both(|edition| {
        for (name, on) in [("off", &[][..]), ("features-off", &["none"][..]), ("no-folder", &["all"][..])] {
            let app = App::new(name, &[]);
            if on == ["none"] {
                // on, its features each off
                assert!(app.plugins.set_on(ID.to_owned(), true));
            }
            if on == ["all"] {
                // on, every feature on, but no folder picked
                assert!(app.plugins.clear_file(format!("{ID}.folder")));
                assert!(app.plugins.set_on(ID.to_owned(), true));
                for feature in ["keep_artworks", "keep_videos", "bring_in"] {
                    assert!(app.plugins.set_switch(format!("{ID}.{feature}"), true));
                }
            }
            app.done();
            app.written_elsewhere("Theirs.procraft", &package_bytes("Theirs", [9, 9, 9, 255]));
            let dir = app.artwork("Mine", [1, 1, 1, 255]);
            let package = app.root.join("mine.procraft");
            std::fs::write(&package, package_bytes("Mine", [1, 1, 1, 255])).unwrap();
            let s = CanvasSession::open_package(package.to_string_lossy().into_owned()).unwrap();
            s.use_plugins(Arc::clone(&app.plugins));
            for _ in 0..20 {
                s.save(dir.to_string_lossy().into_owned()).unwrap();
            }
            let video = app.root.join("lapse.mp4");
            std::fs::write(&video, [1u8; 16]).unwrap();
            assert!(!app.plugins.video_exported(video.to_string_lossy().into_owned(), "Mine".to_owned()));
            assert_eq!(app.plugins.gallery_opened(Arc::clone(&app.store)), FolderBroughtIn::default());
            app.done();
            println!("{name}: 20 saves, a video and the gallery: {} calls on the folder", app.access.calls());
            assert_eq!(app.access.calls(), 0, "{name}");
            assert_eq!(app.cpu.made.load(Ordering::Relaxed), 0, "{name}");
            let folders = app.folders();
            let queue = locked(&folders.queue);
            // (version 1's features on wake the app's worker, which finds no folder and stops a
            // second later; off, nothing wakes it)
            let woken = edition == Edition::V1 && name == "no-folder";
            assert!(queue.jobs.is_empty() && (woken || !queue.worker), "{name}");
            drop(queue);
            assert_eq!(app.folder_files().keys().collect::<Vec<_>>(), ["Theirs.procraft"]);
            assert_eq!(app.gallery().len(), 1);
        }
    });
}

#[test]
fn each_feature_names_the_folder_only_while_it_is_on_and_one_is_picked() {
    let app = App::new("features", &[]);
    let folders = app.folders();
    let named = |folders: &Folders| {
        [Hook::ArtworkSaved, Hook::VideoExported, Hook::GalleryOpened].map(|h| folders.target(h).is_some())
    };
    assert_eq!(named(&folders), [false; 3], "the plugin off");
    assert!(app.plugins.set_on(ID.to_owned(), true));
    assert_eq!(named(&folders), [false; 3], "on, no feature on");
    assert!(app.plugins.set_switch(format!("{ID}.keep_videos"), true));
    assert_eq!(named(&folders), [false, true, false]);
    assert!(app.plugins.set_switch(format!("{ID}.bring_in"), true));
    assert_eq!(named(&folders), [false, true, true]);
    // no folder picked: none named
    assert!(app.plugins.clear_file(format!("{ID}.folder")));
    assert_eq!(named(&folders), [false; 3]);
    let card = app.plugins.plugins().into_iter().find(|p| p.id == ID).unwrap();
    assert!(matches!(card.top.as_slice(), [PluginControl::Folder { control }] if control.location.is_none()));
    assert!(card.features.iter().all(|f| f.controls.is_empty()));
    // picked again, kept through a start
    let location = app.folder.to_string_lossy().into_owned();
    assert!(app.plugins.set_folder(format!("{ID}.folder"), location.clone(), "Synced".to_owned()));
    let again = Plugins::with_store(app.root.join("plugins").to_string_lossy().into_owned());
    let card = again.plugins().into_iter().find(|p| p.id == ID).unwrap();
    match card.top.as_slice() {
        [PluginControl::Folder { control }] => {
            assert_eq!(
                (control.chosen.as_deref(), control.location.as_deref()),
                (Some("Synced"), Some(location.as_str()))
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_storage_folder_the_app_comes_with_names_its_folder_as_its_features_say() {
    let root = std::env::temp_dir().join(format!("procraft-folders-bundled-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("synced")).unwrap();
    let plugins = Plugins::with_bundled(root.join("plugins").to_string_lossy().into_owned());
    let card = plugins.plugins().into_iter().find(|p| p.id == ID).unwrap();
    assert!(!card.on, "it comes off");
    // version 2: it does the work itself, told what each feature needs (nothing while it is off)
    assert_eq!(card.api, 1);
    let hooks = plugins.hooks();
    let told = |plugins: &Plugins| {
        quiet(plugins);
        [Hook::ArtworkSaved, Hook::VideoExported, Hook::GalleryOpened].map(|h| hooks.listens(h))
    };
    let location = root.join("synced").to_string_lossy().into_owned();
    assert!(plugins.set_folder(format!("{ID}.folder"), location.clone(), "Synced".to_owned()));
    assert_eq!(told(&plugins), [false; 3], "off");
    assert!(plugins.set_on(ID.to_owned(), true));
    let started = Instant::now();
    while hooks.v2_host(ID).is_none() {
        assert!(started.elapsed() < Duration::from_secs(30), "it never ran");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(told(&plugins), [false; 3], "on, every feature off");
    for (feature, now) in
        [("keep_artworks", [true, false, false]), ("keep_videos", [true, true, false]), ("bring_in", [true; 3])]
    {
        assert!(plugins.set_switch(format!("{ID}.{feature}"), true));
        assert_eq!(told(&plugins), now, "{feature}");
    }
    // the folder granted to it by its card's key, its notes kept where the app keeps a card's
    let grants = plugins.folder_grants(ID);
    assert_eq!(grants.get("folder").map(|g| g.location.as_str()), Some(location.as_str()));
    let notes =
        crate::plugin_file::chosen_folder_paths(Path::new(&root.join("plugins")), ID, &format!("{ID}.folder")).2;
    assert_eq!(grants.notes_path("folder"), Some(notes));
    // and the version 1 work done for none of it
    let folders = plugins.folders();
    assert!(
        [Hook::ArtworkSaved, Hook::VideoExported, Hook::GalleryOpened].iter().all(|h| folders.target(*h).is_none())
    );
    // the card: the folder at its top, the three features under it with their words
    let card = plugins.plugins().into_iter().find(|p| p.id == ID).unwrap();
    assert!(
        matches!(card.top.as_slice(), [PluginControl::Folder { control }] if control.chosen.as_deref() == Some("Synced"))
    );
    let features: Vec<&str> = card.features.iter().map(|f| f.control.label.as_str()).collect();
    assert_eq!(
        features,
        ["Keep artworks in a folder", "Save time-lapse videos there", "Bring in changes from the folder"]
    );
    assert!(card.features.iter().all(|f| !f.description.is_empty()));
    assert!(card.features.last().unwrap().description.starts_with("Careful"));
    assert!(plugins.clear_file(format!("{ID}.folder")));
    assert!(plugins.folder_grants(ID).get("folder").is_none(), "no folder picked");
    drop(plugins);
    let _ = std::fs::remove_dir_all(&root);
}

/// Version 2's own waits: saves close together are one package once they stop, as version 1's
/// were (its waits made 1/66 as long).
#[test]
fn version_2_s_saves_close_together_are_one_package_once_they_stop() {
    EDITION.set(Edition::V2);
    let running = Running(Edition::V2);
    let app = App::new("settle-v2", &["keep_artworks"]);
    // 150 ms after the last save, at most 1.8 s after the first
    app.plugins.scale_timers(0.015);
    let dir = app.artwork("Settled", [1, 2, 3, 255]);
    let started = Instant::now();
    for _ in 0..20 {
        app.plugins
            .hooks()
            .post_v2(crate::plugin_host::PluginEvent::DocumentSave, &crate::project::document_saved(&dir));
        std::thread::sleep(Duration::from_millis(10));
    }
    app.done();
    let made = app.cpu.made.load(Ordering::Relaxed);
    println!("20 saves 10 ms apart: {made} package, written {:?} after the first", started.elapsed());
    assert_eq!(made, 1);
    assert_eq!(app.folder_files().len(), 1);
    drop(running);
}

/// An artwork busy each time its package is asked for (a stroke under way) is asked again before
/// long, and written once it can be.
#[test]
fn a_busy_artwork_is_written_once_it_can_be() {
    on_both(|_edition| {
        let app = App::new("busy", &["keep_artworks"]);
        let dir = app.artwork("Busy", [1, 2, 3, 255]);
        app.cpu.busy.store(3, Ordering::Relaxed);
        app.saved(&dir);
        assert_eq!(app.cpu.made.load(Ordering::Relaxed), 1);
        assert_eq!(app.folder_files().keys().collect::<Vec<_>>(), ["Busy.procraft"]);
        assert_eq!(app.access.writes.load(Ordering::Relaxed), 1);
    });
}

#[test]
fn a_time_lapse_video_goes_into_the_folder_too() {
    on_both(|_edition| {
        let app = App::new("video", &["keep_videos"]);
        let video = app.root.join("export.mp4");
        std::fs::write(&video, [1u8; 100]).unwrap();
        app.video(&video, "Dragon");
        assert_eq!(app.folder_files().get("Dragon time-lapse.mp4").map(Vec::len), Some(100));
        // exported again: over its own
        std::fs::write(&video, [2u8; 50]).unwrap();
        app.video(&video, "Dragon");
        assert_eq!(app.folder_files().get("Dragon time-lapse.mp4").map(Vec::len), Some(50));
        // one there someone else wrote under that name: never over it
        app.written_elsewhere("Wyvern time-lapse.mp4", &[9u8; 10]);
        app.video(&video, "Wyvern");
        let files = app.folder_files();
        assert_eq!(files.get("Wyvern time-lapse.mp4").map(Vec::len), Some(10));
        assert_eq!(files.get("Wyvern time-lapse 2.mp4").map(Vec::len), Some(50));
        // the video stays where the app made it, and the copy version 2's was handed is let go
        assert!(video.exists());
        let handed = app.root.join("plugins").join(ID).join("data").join(crate::plugin_host::EXPORTS);
        assert_eq!(std::fs::read_dir(handed).map_or(0, Iterator::count), 0);
    });
}

/// In an app whose videos are animations (`export.done` of kind `video`), version 2's puts each one
/// exported in the folder under the name the app gave it, over its own as a time-lapse goes over
/// its own; another kind of export (a picture) stays out.
#[test]
fn an_animation_video_exported_goes_into_the_folder_under_its_own_name() {
    EDITION.set(Edition::V2);
    let running = Running(Edition::V2);
    let app = App::new("animation", &["keep_videos"]);
    let video = app.root.join("Walk cycle.mp4");
    std::fs::write(&video, [3u8; 40]).unwrap();
    app.plugins.export_done("video", &video, "Walk cycle");
    app.done();
    std::fs::write(&video, [4u8; 30]).unwrap();
    app.plugins.export_done("video", &video, "Walk cycle");
    app.done();
    let picture = app.root.join("Walk cycle.png");
    std::fs::write(&picture, [5u8; 20]).unwrap();
    app.plugins.export_done("image", &picture, "Walk cycle");
    app.done();
    let files = app.folder_files();
    assert_eq!(files.keys().collect::<Vec<_>>(), ["Walk cycle.mp4"]);
    assert_eq!(files.get("Walk cycle.mp4").map(Vec::len), Some(30));
    drop(running);
}

/// The packages written for the folder are Share's, byte for byte: made from the artwork while it
/// is open (20 saves of it, painted between), and from its folder once it was left.
#[test]
fn twenty_saves_of_an_open_artwork_write_shares_package_each_time() {
    on_both(|_edition| {
        use crate::tests::{pixel, sample, session};
        let Some(s) = session(96, 96) else { return };
        let app = App::new("share", &["keep_artworks"]);
        app.folders().use_maker(Arc::new(SharePackages), AT_ONCE);
        let dir = PathBuf::from(app.store.new_folder(None));
        let at = dir.to_string_lossy().into_owned();
        s.set_name("Share's".to_owned());
        s.use_plugins(Arc::clone(&app.plugins));
        // open there, as the app keeps it saved there
        opened(&dir, Arc::downgrade(&s));
        let share = app.root.join("share.procraft");
        let mut took = Duration::ZERO;
        for i in 0..20 {
            let y = 8.0 + i as f32 * 4.0;
            s.set_color((i as f32 * 0.37).fract(), 0.5, 0.2);
            s.stroke_begin(crate::PointerKind::Stylus, vec![sample(8.0, y, 0.0)]);
            s.stroke_add(vec![sample(80.0, y + 3.0, 16.0)]);
            s.stroke_end(vec![]);
            let _ = pixel(&s, 0, 0);
            s.save(at.clone()).unwrap();
            let started = Instant::now();
            app.done();
            took += started.elapsed();
            s.export_package(share.to_string_lossy().into_owned(), seed_of(&dir), time_lapse_of(&dir)).unwrap();
            let files = app.folder_files();
            assert_eq!(files.len(), 1, "save {i}");
            assert_eq!(files.get("Shares.procraft"), Some(&std::fs::read(&share).unwrap()), "save {i}");
        }
        println!("20 saves: 20 packages identical to Share's, {:?} each on average", took / 20);
        assert_eq!(app.access.writes.load(Ordering::Relaxed), 20);
        // painted on once more and left: written again from its folder, as Share makes it of the
        // artwork opened again
        s.stroke_begin(crate::PointerKind::Stylus, vec![sample(8.0, 90.0, 0.0)]);
        s.stroke_add(vec![sample(80.0, 92.0, 16.0)]);
        s.stroke_end(vec![]);
        let _ = pixel(&s, 0, 0);
        let saved = Arc::clone(&s).save_to_leave(at.clone());
        assert_eq!(saved, crate::project::Leaving::Left);
        s.release_canvas();
        app.saved(&dir);
        let again = CanvasSession::open(at.clone()).unwrap();
        assert!(again.prepare_offscreen());
        again.export_package(share.to_string_lossy().into_owned(), seed_of(&dir), time_lapse_of(&dir)).unwrap();
        assert_eq!(app.folder_files().get("Shares.procraft"), Some(&std::fs::read(&share).unwrap()));
    });
}

/// The package made for a plugin's folder waits for a stroke under way, and never cuts it short.
#[test]
fn a_package_waits_for_a_stroke_under_way() {
    use crate::tests::{pixel, sample, session};
    let Some(s) = session(64, 64) else { return };
    let to = std::env::temp_dir().join(format!("procraft-folders-busy-{}.procraft", std::process::id()));
    s.stroke_begin(crate::PointerKind::Stylus, vec![sample(8.0, 8.0, 0.0)]);
    s.stroke_add(vec![sample(40.0, 20.0, 16.0)]);
    let made = s.export_package_when(to.to_string_lossy().into_owned(), 1, None, true).unwrap();
    assert!(!made && !to.exists(), "not while a stroke is under way");
    assert!(s.shared.lock().stroke.is_some(), "the stroke goes on");
    s.stroke_end(vec![]);
    let _ = pixel(&s, 0, 0);
    assert!(s.export_package_when(to.to_string_lossy().into_owned(), 1, None, true).unwrap());
    assert!(procraft_engine::native::read(&std::fs::read(&to).unwrap()).is_ok());
    let _ = std::fs::remove_file(&to);
}

/// The artwork in `dir` opened in the app and left as it was: its time on it counted, saved as
/// leaving saves it, the plugin told (as the session tells it) and its work done.
fn opened_and_left(app: &App, dir: &Path) {
    let at = dir.to_string_lossy().into_owned();
    let s = CanvasSession::open(at.clone()).unwrap();
    s.use_plugins(Arc::clone(&app.plugins));
    Arc::clone(&s).start_autosave(at.clone());
    s.add_tracked_time(90_000);
    s.stop_autosave();
    s.save(at).unwrap();
    app.done();
}

#[test]
fn renaming_an_artwork_renames_its_file_in_the_folder_and_writes_no_second_one() {
    on_both(|_edition| {
        // #441: renamed in the app, it was written under its new name beside the old file, which
        // every other device then brought in as a second artwork
        let app = App::new("rename", &["keep_artworks", "bring_in"]);
        let dir = app.artwork("1", [5, 6, 7, 255]);
        app.saved(&dir);
        assert_eq!(app.folder_files().keys().collect::<Vec<_>>(), ["1.procraft"]);
        app.store.rename(dir.to_string_lossy().into_owned(), "2".to_owned());
        app.saved(&dir);
        let files = app.folder_files();
        assert_eq!(files.keys().collect::<Vec<_>>(), ["2.procraft"], "one file, renamed");
        assert_eq!(package_says(files.get("2.procraft").unwrap()).0, "2");
        assert_eq!(*app.access.renamed.lock().unwrap(), [("1.procraft".to_owned(), "2.procraft".to_owned())]);
        // nothing comes back in from it, and saves as it was write nothing more
        assert_eq!(app.plugins.gallery_opened(Arc::clone(&app.store)), FolderBroughtIn::default());
        let writes = app.access.writes.load(Ordering::Relaxed);
        opened_and_left(&app, &dir);
        assert_eq!(app.access.writes.load(Ordering::Relaxed), writes, "left as it was: not written again");
        assert_eq!(app.gallery().len(), 1);
        // a folder that can't rename its files: written on under the name it has, never a second file
        app.access.fail_renames.store(true, Ordering::Relaxed);
        app.store.rename(dir.to_string_lossy().into_owned(), "3".to_owned());
        app.saved(&dir);
        let files = app.folder_files();
        assert_eq!(files.keys().collect::<Vec<_>>(), ["2.procraft"]);
        assert_eq!(package_says(files.get("2.procraft").unwrap()).0, "3");
        // and renamed once it can be
        app.access.fail_renames.store(false, Ordering::Relaxed);
        app.save_over(&dir, "3", [8, 8, 8, 255]);
        app.saved(&dir);
        assert_eq!(app.folder_files().keys().collect::<Vec<_>>(), ["3.procraft"]);
        assert_eq!(app.plugins.gallery_opened(Arc::clone(&app.store)), FolderBroughtIn::default());
        assert_eq!(app.gallery().len(), 1);
    });
}

#[test]
fn an_artwork_opened_and_left_as_it_was_takes_a_newer_one_from_the_folder_over_it() {
    on_both(|_edition| {
        // #441: edited on another device, then opened (and left) here before the gallery brought it
        // in: leaving saved it, which counted as a change here, so the newer one came in beside it as
        // a copy "(from folder)", and this one went to the folder under a name of its own
        let app = App::new("left-as-it-was", &["keep_artworks", "bring_in"]);
        let dragon = app.artwork("Dragon", [2, 2, 2, 255]);
        app.saved(&dragon);
        let writes = app.access.writes.load(Ordering::Relaxed);
        app.written_elsewhere("Dragon.procraft", &package_bytes("Dragon", [40, 50, 60, 255]));
        opened_and_left(&app, &dragon);
        assert_eq!(app.access.writes.load(Ordering::Relaxed), writes, "nothing written over theirs, nor beside it");
        let brought = app.plugins.gallery_opened(Arc::clone(&app.store));
        assert_eq!((brought.added, brought.updated, brought.copies), (0, 1, 0));
        let gallery = app.gallery();
        assert_eq!(gallery.len(), 1, "{gallery:?}");
        let now = &gallery[0].1;
        assert_eq!(artwork_colour(now), [40, 50, 60, 255]);
        // painted on here from then on, it goes over the same file
        app.save_over(now, "Dragon", [9, 9, 9, 255]);
        app.saved(now);
        let files = app.folder_files();
        assert_eq!(files.keys().collect::<Vec<_>>(), ["Dragon.procraft"]);
        assert_ne!(files.get("Dragon.procraft"), Some(&package_bytes("Dragon", [40, 50, 60, 255])), "written over");
        assert_eq!(app.plugins.gallery_opened(Arc::clone(&app.store)), FolderBroughtIn::default());
    });
}

#[test]
fn a_file_renamed_in_the_folder_by_another_device_is_followed_not_brought_in_again() {
    on_both(|_edition| {
        let app = App::new("renamed-there", &["keep_artworks", "bring_in"]);
        let dragon = app.artwork("Dragon", [2, 2, 2, 255]);
        app.saved(&dragon);
        // another device's artwork renamed: the file renamed as it was (its size and time kept)
        std::fs::rename(app.folder.join("Dragon.procraft"), app.folder.join("Wyvern.procraft")).unwrap();
        let brought = app.plugins.gallery_opened(Arc::clone(&app.store));
        assert_eq!(brought, FolderBroughtIn::default(), "followed, nothing brought in");
        // saved here as it was: nothing written, the old name not put back
        opened_and_left(&app, &dragon);
        assert_eq!(app.folder_files().keys().collect::<Vec<_>>(), ["Wyvern.procraft"]);
        // then written there with its new name: it comes in over this one
        app.written_elsewhere("Wyvern.procraft", &package_bytes("Wyvern", [3, 3, 3, 255]));
        let brought = app.plugins.gallery_opened(Arc::clone(&app.store));
        assert_eq!((brought.added, brought.updated, brought.copies), (0, 1, 0));
        let gallery = app.gallery();
        assert_eq!(gallery.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["Wyvern"]);
        // and painted on here, it goes over that file
        app.save_over(&gallery[0].1, "Wyvern", [4, 4, 4, 255]);
        app.saved(&gallery[0].1);
        assert_eq!(app.folder_files().keys().collect::<Vec<_>>(), ["Wyvern.procraft"]);
    });
}

#[test]
fn a_file_taken_out_of_the_folder_is_not_put_back_unless_its_artwork_changes() {
    on_both(|_edition| {
        let app = App::new("taken-out", &["keep_artworks"]);
        let dragon = app.artwork("Dragon", [2, 2, 2, 255]);
        app.saved(&dragon);
        std::fs::remove_file(app.folder.join("Dragon.procraft")).unwrap();
        opened_and_left(&app, &dragon);
        assert!(app.folder_files().is_empty(), "not put back");
        app.save_over(&dragon, "Dragon", [3, 3, 3, 255]);
        app.saved(&dragon);
        let files = app.folder_files();
        assert_eq!(files.len(), 1, "{:?}", files.keys());
        assert_eq!(package_says(files.values().next().unwrap()).0, "Dragon");
    });
}

#[test]
fn saves_count_what_changed_an_artwork_not_its_being_saved() {
    use crate::tests::{sample, session};
    let Some(s) = session(32, 32) else { return };
    let dir = std::env::temp_dir().join(format!("procraft-folders-changes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let at = dir.to_string_lossy().into_owned();
    s.save(at.clone()).unwrap();
    assert_eq!(crate::project::changes_in(&dir), Some(0), "a new artwork");
    s.save(at.clone()).unwrap();
    assert_eq!(crate::project::changes_in(&dir), Some(0), "saved again as it was");
    s.stroke_begin(crate::PointerKind::Stylus, vec![sample(4.0, 4.0, 0.0)]);
    s.stroke_end(vec![sample(20.0, 20.0, 16.0)]);
    s.save(at.clone()).unwrap();
    assert_eq!(crate::project::changes_in(&dir), Some(1), "painted on");
    s.add_tracked_time(60_000);
    s.save(at.clone()).unwrap();
    assert_eq!(crate::project::changes_in(&dir), Some(1), "only its time counted");
    assert!(s.set_name("Renamed".to_owned()));
    s.save(at.clone()).unwrap();
    assert_eq!(crate::project::changes_in(&dir), Some(2), "renamed");
    // opened again: counted on from there, and opening it is no change
    let again = CanvasSession::open(at.clone()).unwrap();
    Arc::clone(&again).start_autosave(at.clone());
    again.stop_autosave();
    again.save(at.clone()).unwrap();
    assert_eq!(crate::project::changes_in(&dir), Some(2));
    assert!(again.set_name("Again".to_owned()));
    again.save(at.clone()).unwrap();
    assert_eq!(crate::project::changes_in(&dir), Some(3));
    // renamed in the gallery: a change too
    let store = ArtworkStore::open(
        std::env::temp_dir().join("procraft-folders-changes-gallery").to_string_lossy().into_owned(),
    );
    store.rename(at.clone(), "From the gallery".to_owned());
    assert_eq!(crate::project::changes_in(&dir), Some(4));
    store.rename(at.clone(), "From the gallery".to_owned());
    assert_eq!(crate::project::changes_in(&dir), Some(4), "the same name: no change");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn two_devices_sharing_a_folder_keep_one_file_through_edits_on_each_and_a_rename() {
    on_both(|_edition| {
        // #441 end to end: two devices' apps keeping their artworks in one folder
        let pause = || std::thread::sleep(Duration::from_millis(30));
        let a = App::new("two-a", &["keep_artworks", "bring_in"]);
        let b = App::sharing("two-b", &["keep_artworks", "bring_in"], &a.folder);
        let dragon = a.artwork("Dragon", [1, 2, 3, 255]);
        a.saved(&dragon);
        assert_eq!(b.plugins.gallery_opened(Arc::clone(&b.store)).added, 1);
        let on_b = b.gallery()[0].1.clone();
        // B opened and left it as it was: nothing written back
        opened_and_left(&b, &on_b);
        assert_eq!(b.access.writes.load(Ordering::Relaxed), 0);
        // edited on B, written over the same file
        pause();
        b.save_over(&on_b, "Dragon", [4, 5, 6, 255]);
        b.saved(&on_b);
        assert_eq!(a.folder_files().keys().collect::<Vec<_>>(), ["Dragon.procraft"]);
        // A opens and leaves it before its gallery brings that in: nothing written, beside or over
        let writes = a.access.writes.load(Ordering::Relaxed);
        opened_and_left(&a, &dragon);
        assert_eq!(a.access.writes.load(Ordering::Relaxed), writes);
        // then its gallery brings B's in over its own: one artwork, B's picture, one file
        let brought = a.plugins.gallery_opened(Arc::clone(&a.store));
        assert_eq!((brought.added, brought.updated, brought.copies), (0, 1, 0));
        let on_a = a.gallery()[0].1.clone();
        assert_eq!(a.gallery().len(), 1);
        let in_folder = |app: &App| package_says(app.folder_files().get("Dragon.procraft").unwrap()).1;
        assert_eq!(artwork_colour(&on_a), in_folder(&a), "B's, as it wrote it");
        assert_eq!(b.plugins.gallery_opened(Arc::clone(&b.store)), FolderBroughtIn::default());
        // edited on A in turn: B takes it over its own
        pause();
        a.save_over(&on_a, "Dragon", [7, 8, 9, 255]);
        a.saved(&on_a);
        let brought = b.plugins.gallery_opened(Arc::clone(&b.store));
        assert_eq!((brought.added, brought.updated, brought.copies), (0, 1, 0));
        assert_eq!(b.gallery().len(), 1);
        assert_eq!(artwork_colour(&b.gallery()[0].1), in_folder(&b), "A's, as it wrote it");
        // renamed on A: the file renamed and written; never a second file
        pause();
        a.store.rename(on_a.to_string_lossy().into_owned(), "Wyvern".to_owned());
        a.saved(&on_a);
        assert_eq!(a.folder_files().keys().collect::<Vec<_>>(), ["Wyvern.procraft"]);
        // B (which saw only the file renamed and rewritten at once) brings it in, and its own copy,
        // left as it was, is never put back in the folder under its old name
        assert_eq!(b.plugins.gallery_opened(Arc::clone(&b.store)).added, 1);
        let old_on_b = b.gallery().into_iter().find(|(n, _)| n == "Dragon").unwrap().1;
        opened_and_left(&b, &old_on_b);
        b.saved(&old_on_b);
        assert_eq!(a.folder_files().keys().collect::<Vec<_>>(), ["Wyvern.procraft"]);
        println!(
            "two devices: {} writes and {} renames by A, {} writes by B, files at the end: {:?}",
            a.access.writes.load(Ordering::Relaxed),
            a.access.renamed.lock().unwrap().len(),
            b.access.writes.load(Ordering::Relaxed),
            a.folder_files().keys().collect::<Vec<_>>()
        );
        drop(b);
    });
}
