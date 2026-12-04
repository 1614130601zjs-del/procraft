//! The plugins the app comes with, through the coming of version 2 plugins: each answers, draws and
//! changes artworks as it did, and what people kept (plugins on and off, their settings and what
//! they keep, the plugins they imported) comes across an update, and back across a downgrade.
//!
//! - **Goldens.** Each plugin is turned on (as it comes, then with every switch it has on), and every
//!   door the app asks plugins through is asked the same questions; the answers, its card and what it
//!   puts in each place make a digest. `plugin_migrate_goldens.txt` holds the digests the app made
//!   before version 2 came in: a change in any is a change in what a plugin does. They are the same
//!   on every machine (the interpreter has no floating point of its own to differ by).
//! - **On the GPU** (`plugin_migrate_gpu.txt`): each plugin on draws a stroke, runs its actions,
//!   applies its filters, adds its layers and draws with its brushes on a small artwork, and the
//!   pixels make a digest. A GPU and its driver may round otherwise, so these are compared only on
//!   the adapter they were made on, and printed elsewhere.
//! - **Across versions.** `PROCRAFT_MIGRATE_WRITE=<folder>` keeps plugins and settings there as
//!   people would; `PROCRAFT_MIGRATE_READ=<folder>` reads them as the next start does and checks they
//!   are as they were. Run by one version of the app and then another (older or newer), they show
//!   what an update or a downgrade does to them. Both leave what they made for the next run.
//! - `PROCRAFT_GOLDENS_OUT=<folder>` writes the digests made and the text they are made of there,
//!   to compare one version's with another's.
//! - `PROCRAFT_THIRD_PARTY_PLUGINS=<folder>`: each plugin file in it (made outside this repository,
//!   never committed) imports and runs, or is refused with words to show; nothing panics.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::hooks::Hooks;
use crate::keys::KeyCombo;
use crate::plugin_file::sha256;
use crate::plugin_run::{Hook, PressureAsked};
use crate::plugins::{PluginControl, PluginInfo, PluginPlace, Plugins};
use crate::stroke_sound::{SoundBrush, SoundMotion};

pub(crate) const PLACES: [PluginPlace; 7] = [
    PluginPlace::Card,
    PluginPlace::Adjustments,
    PluginPlace::Layer,
    PluginPlace::Frame,
    PluginPlace::Canvas,
    PluginPlace::Pen,
    PluginPlace::Layers,
];

fn store(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("procraft-migrate-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.to_string_lossy().into_owned()
}

/// The id of the plugin the app comes with in folder `name`.
pub(crate) fn bundled_id(name: &str) -> String {
    let (_, bytes) = crate::bundled::BUNDLED.iter().find(|(n, _)| *n == name).unwrap();
    crate::plugin_file::read_package(bytes).unwrap().manifest.id
}

fn card(plugins: &Plugins, id: &str) -> PluginInfo {
    plugins.plugins().into_iter().find(|p| p.id == id).unwrap()
}

/// Every switch plugin `id` shows turned on, and those it then shows, until none is off.
pub(crate) fn every_switch_on(plugins: &Plugins, id: &str) {
    for _ in 0..8 {
        let card = card(plugins, id);
        let mut off = Vec::new();
        let switches = |controls: &[PluginControl], off: &mut Vec<String>| {
            for control in controls {
                if let PluginControl::Switch { control } = control
                    && !control.on
                {
                    off.push(control.key.clone());
                }
            }
        };
        switches(&card.controls, &mut off);
        switches(&card.top, &mut off);
        for feature in &card.features {
            if !feature.control.on {
                off.push(feature.control.key.clone());
            }
            switches(&feature.controls, &mut off);
        }
        if off.is_empty() {
            return;
        }
        for key in off {
            plugins.set_switch(key, true);
        }
    }
}

/// The plugins the app comes with that moved to version 2 since the goldens were made, by folder,
/// each with the version of its version 1 file, kept in `moved-plugins/`. A moved
/// plugin's card is compared with that file's version, experimental flag and permissions (what
/// packing it again for version 2 changes: a newer version, and neither the flag nor permissions,
/// which version 2 has none of); all it answers and every other field of its card, its settings and
/// their values included, are compared as they are.
pub(crate) const MOVED: &[(&str, &str)] =
    &[("krita-brushes", "1.2.0"), ("radial-segments", "1.2.0"), ("storage-folder", "1.0.0"), ("view-tools", "1.2.0")];

/// The version 1 file of the plugin of the app's in folder `name` that moved, as it was.
pub(crate) fn moved_file(name: &str, version: &str) -> Vec<u8> {
    let path = format!("moved-plugins/{name}-{version}.procraft-plugin");
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

/// `p` as its version 1 file's card had it, if it is a plugin of the app's that moved.
fn moved_from(p: &PluginInfo) -> Option<PluginInfo> {
    let (name, version) = MOVED.iter().find(|(name, _)| bundled_id(name) == p.id)?;
    if p.api == 0 {
        return None;
    }
    let before = crate::plugin_file::read_package(&moved_file(name, version)).ok()?.manifest;
    Some(PluginInfo {
        version: before.version,
        experimental: before.experimental,
        permissions: before.permissions,
        ..p.clone()
    })
}

/// Waits (up to 30 seconds) until every version 2 plugin running has done what it was told.
pub(crate) fn settled(plugins: &Plugins) {
    let started = std::time::Instant::now();
    while plugins.hooks().v2_hosts().iter().any(|h| !h.idle()) {
        assert!(started.elapsed() < std::time::Duration::from_secs(30), "a version 2 plugin never settled");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// How a plugin's card shows it, field by field: what an older and a newer app both have.
fn card_text(p: &PluginInfo) -> String {
    match moved_from(p) {
        Some(before) => card_text_as_is(&before),
        None => card_text_as_is(p),
    }
}

fn card_text_as_is(p: &PluginInfo) -> String {
    format!(
        "card {} {:?} {} {:?} {:?} on={} {} {:?}\n  controls {:?}\n  brush {:?}\n  actions {:?}\n  kinds {:?} {:?}\n  permissions {:?}\n  features {:?}\n  top {:?}\n  {:?} {:?} {}",
        p.id,
        p.name,
        p.version,
        p.source,
        p.holds,
        p.on,
        p.on_key,
        p.problem,
        p.controls,
        p.brush_controls,
        p.actions,
        p.kinds,
        p.layer_kinds,
        p.permissions,
        p.features,
        p.top,
        p.publisher,
        p.description,
        p.experimental,
    )
}

/// What the doors answer, asked the same questions every time, in the same order.
fn doors(hooks: &Hooks) -> String {
    let mut out = String::new();
    let mut say = |line: String| {
        out.push_str(&line);
        out.push('\n');
    };
    let flags = [
        hooks.pick_layer(),
        hooks.fill_all_layers(),
        hooks.opacity_together(),
        hooks.pin_panels(),
        hooks.keep_clear(),
        hooks.hide_undo_notice(),
        hooks.paste_mask(),
        hooks.colour_triangle(),
        hooks.randomises_brushes(),
        hooks.floating_picker_only(),
        hooks.view_smooth(),
        hooks.tweens(),
        hooks.makes_stroke_sound(),
        hooks.rebinds_keys(),
    ];
    say(format!("flags {flags:?}"));
    for hook in [
        Hook::Position,
        Hook::StrokeKept,
        Hook::LayerAdded,
        Hook::Layers,
        Hook::Brushes,
        Hook::Pressure,
        Hook::StrokeFill,
        Hook::ArtworkSaved,
        Hook::VideoExported,
        Hook::GalleryOpened,
    ] {
        say(format!("listens {hook:?} {}", hooks.listens(hook)));
    }
    for (x, y) in [(0.0, 0.0), (10.5, 20.25), (300.0, 200.0), (-4.0, 1e4)] {
        say(format!("position {x} {y} {:?}", hooks.position(x, y)));
    }
    say(format!("colours {:?}", (0..16).map(|role| hooks.interface_colour(role)).collect::<Vec<_>>()));
    say(format!("radial {:?}", hooks.radial_segments()));
    for (w, h) in [(1600.0, 1000.0), (2560.0, 1600.0), (800.0, 1280.0), (2732.0, 2048.0)] {
        say(format!("scale {w} {h} {}", hooks.interface_scale(w, h)));
    }
    say(format!("part scales {:?}", (0..12).map(|part| hooks.interface_part_scale(part)).collect::<Vec<_>>()));
    say(format!("notices {:?}", (0..12).map(|kind| hooks.hide_notice(kind)).collect::<Vec<_>>()));
    say(format!("floating {:?}", (0..12).map(|panel| hooks.floating_panel(panel)).collect::<Vec<_>>()));
    say(format!("locks {:?}", (0..12).map(|part| hooks.gesture_lock(part)).collect::<Vec<_>>()));
    say(format!("view look {:?}", hooks.view_look()));
    say(format!("reference windows {}", hooks.reference_windows()));
    say(format!("sliders {:?}", (0..8).map(|what| hooks.slider_look(what)).collect::<Vec<_>>()));
    say(format!("layout {:?}", (0..16).map(|part| hooks.panel_layout(part)).collect::<Vec<_>>()));
    say(format!("dim {}", hooks.view_dim_others()));
    say(format!("colour panel {:?}", (0..8).map(|part| hooks.colour_panel(part)).collect::<Vec<_>>()));
    say(format!("surround {:?}", hooks.surround_picture()));
    for hook in [Hook::ArtworkSaved, Hook::VideoExported, Hook::GalleryOpened] {
        say(format!("folder {hook:?} {:?}", hooks.folder(hook)));
    }
    for (current, chosen) in [(0x00ff_0000, false), (0x0012_3456, true), (0, true)] {
        say(format!("brush preview {current:x} {chosen} {:?}", hooks.brush_preview_colour(current, chosen)));
    }
    say(format!("tapers {:?}", (0..4).map(|pointer| hooks.pressure_tapers(pointer)).collect::<Vec<_>>()));
    for pointer in 0..4 {
        let mut said = Vec::new();
        for (i, (x, y, pressure)) in
            [(10.0, 10.0, 0.2), (40.0, 12.0, 0.5), (90.0, 30.0, 0.9), (91.0, 30.5, 1.0)].into_iter().enumerate()
        {
            let asked = PressureAsked { pointer, first: i == 0, x, y, ms: i as f32 * 16.0, pressure };
            said.push(hooks.pressure(asked));
        }
        say(format!("pressure {pointer} {said:?}"));
    }
    let mut randoms = Vec::new();
    for setting in 0..48 {
        for seed in [1, 7] {
            randoms.push(hooks.randomise(setting, seed));
        }
    }
    say(format!("randomise {randoms:?}"));
    // a rough circle, a rough line and a corner, each fitted as each kind QuickShape asks for
    let circle: Vec<(f32, f32)> = (0..24)
        .map(|i| {
            let a = i as f32 / 24.0 * std::f32::consts::TAU;
            (50.0 + 30.0 * a.cos() + (i % 3) as f32 * 0.7, 50.0 + 28.0 * a.sin())
        })
        .collect();
    let line: Vec<(f32, f32)> = (0..16).map(|i| (i as f32 * 6.0, i as f32 * 2.0 + (i % 2) as f32)).collect();
    let corner: Vec<(f32, f32)> =
        (0..12).map(|i| if i < 6 { (i as f32 * 8.0, 0.0) } else { (40.0, (i - 5) as f32 * 8.0) }).collect();
    for (name, points) in [("circle", &circle), ("line", &line), ("corner", &corner)] {
        for best in 0..6 {
            say(format!("quickshape {name} {best} {:?}", hooks.quickshape_curve(points, best)));
        }
    }
    let keys = ["a", "b", "e", "s", "z", "1", "[", "]", "space", "tab", "backspace", "left", "up", "escape"];
    for key in keys {
        for (command, shift, alt) in
            [(false, false, false), (true, false, false), (true, true, false), (false, false, true)]
        {
            let press = KeyCombo::of(key, command, shift, alt);
            say(format!(
                "key {key} {command} {shift} {alt} {:?} {:?}",
                hooks.key_shortcut(press.clone()),
                hooks.key_shortcut_keys(&press)
            ));
        }
    }
    // a paste, a fill and a frame between two
    let (w, h) = (24usize, 16usize);
    let mut rgba: Vec<u8> = (0..w * h * 4).map(|i| ((i * 37) % 251) as u8).collect();
    let pasted = hooks.paste_rows(&mut rgba, w);
    say(format!("paste {pasted} {}", sha256(&rgba)));
    say(format!("fill mask {}", hooks.fill_mask()));
    let (fw, fh) = (64usize, 40usize);
    let mut rows: Vec<u64> = (0..fh).map(|y| if (8..30).contains(&y) { 0x0000_ffff_ff00_0000 } else { 0 }).collect();
    let filled = hooks.fill_rows(&mut rows, fw, fh, (40, 20));
    say(format!("fill {filled} {rows:x?}"));
    let this: Vec<u8> = (0..w * h * 4).map(|i| if (i / 4) % w < 8 { 255 } else { 0 }).collect();
    let next: Vec<u8> = (0..w * h * 4).map(|i| if (i / 4) % w >= 16 { 255 } else { 0 }).collect();
    say(format!("between {:?}", hooks.inbetween(&this, &next, w, h).map(|b| sha256(&b))));
    // a sound for a stroke being drawn, told the brush with each of the plugin's rows at the middle
    let sound_keys = hooks.sound_brush_keys();
    say(format!("sound keys {sound_keys:?}"));
    let brush = SoundBrush {
        name: "Studio Pen".to_owned(),
        set: "Inking".to_owned(),
        controls: vec![0.5; sound_keys.len()],
        key: 42,
    };
    let motion =
        SoundMotion { speed: 600.0, pressure: 0.7, since_ms: 12.0, state: 1, hover: (0.0, 0.0), height: 1000.0 };
    for frames in [64usize, 512] {
        let sound = hooks.stroke_sound(frames, 48_000, &motion, &brush);
        let bytes: Option<Vec<u8>> = sound.map(|s| s.iter().flat_map(|v| v.to_le_bytes()).collect());
        say(format!("sound {frames} {:?}", bytes.map(|b| sha256(&b))));
    }
    for (tool, pointer) in [(0, 0), (0, 1), (1, 1), (0, 3)] {
        let fill = hooks.stroke_fill(tool, pointer, |keys| SoundBrush {
            name: "Studio Pen".to_owned(),
            set: "Inking".to_owned(),
            controls: vec![1.0; keys.len()],
            key: 7,
        });
        say(format!("stroke fill {tool} {pointer} {fill}"));
    }
    // the picker's picture, and what its points pick
    match hooks.picker() {
        Some((id, picture)) => say(format!(
            "picker {id} {} {:?} {:?}",
            sha256(picture.text.as_bytes()),
            picture.keys.as_deref(),
            picture.values
        )),
        None => say("picker none".to_owned()),
    }
    say(format!(
        "picks {:?} {:?} {:?} {:?}",
        hooks.picker_pick(0.25, 0.75),
        hooks.picker_point(0.5, 0.5),
        hooks.picker_hue(0.9, 0.1),
        hooks.picker_hue_point(0.3)
    ));
    match hooks.paper() {
        Some((id, paper)) => say(format!(
            "paper {id} {} {:?} {} {} {} {} {:?}",
            sha256(&paper.tile),
            paper.picture,
            paper.strength,
            paper.scale,
            paper.depth,
            paper.tooth,
            paper.colour
        )),
        None => say("paper none".to_owned()),
    }
    let mut marks = BTreeMap::new();
    for (i, name) in crate::bundled::BUNDLED.iter().map(|(n, _)| bundled_id(n)).enumerate() {
        marks.insert(name, (i % 5) as i64);
    }
    say(format!("label {:?}", hooks.layer_label(&marks)));
    say(format!("engines {:?}", hooks.engines_reading(None).into_iter().map(|e| (e.0, e.2, e.3)).collect::<Vec<_>>()));
    say(format!("said {:?} stopped {:?}", hooks.take_said(), hooks.take_stopped()));
    out
}

/// What the doors answer with the plugins on in `plugins`.
pub(crate) fn doors_text(plugins: &Plugins) -> String {
    doors(&plugins.hooks())
}

/// What plugins put in the app, besides their doors: cards, places, filters, kinds, brush sets,
/// values kept.
fn listed(plugins: &Plugins) -> String {
    let mut out = String::new();
    for p in plugins.plugins() {
        let _ = writeln!(out, "{}", card_text(&p));
    }
    for place in PLACES {
        let _ = writeln!(out, "actions {place:?} {:?}", plugins.actions_in(place));
        let _ = writeln!(out, "controls {place:?} {:?}", plugins.controls_in(place));
    }
    let filters: Vec<(String, String)> = plugins.filters().into_iter().map(|f| (f.id, f.name)).collect();
    let _ = writeln!(out, "filters {filters:?}");
    let _ = writeln!(out, "layer filters {:?}", plugins.layer_filters());
    let _ = writeln!(out, "kinds {:?}", plugins.kinds());
    let sets: Vec<(String, String)> = plugins.brush_sets().into_iter().map(|(id, set)| (id, sha256(&set))).collect();
    let _ = writeln!(out, "brush sets {sets:?}");
    for (w, h) in [(1600.0, 1000.0), (2560.0, 1600.0)] {
        let _ = writeln!(out, "interface scale {w} {h} {}", plugins.interface_scale(w, h));
    }
    let mut lines = plugins.kept_lines();
    lines.sort();
    let _ = writeln!(out, "kept {lines:?}");
    out
}

/// The digest of everything the plugins on in `plugins` answer and put in the app, and its text.
fn digest(plugins: &Plugins) -> (String, String) {
    let text = format!("{}{}", listed(plugins), doors(&plugins.hooks()));
    (sha256(text.as_bytes()), text)
}

/// The goldens kept in `file` (a line each: what was turned on, then its digest).
fn goldens(file: &str) -> BTreeMap<String, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(file);
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| l.split_once(' ').map(|(k, v)| (k.to_owned(), v.trim().to_owned())))
        .collect()
}

/// Where `PROCRAFT_GOLDENS_OUT` asks the digests and their texts to go.
fn goldens_out() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("PROCRAFT_GOLDENS_OUT")?);
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// The configurations each digest is made in: the name, and what is turned on (folder names; each
/// with every switch on, or as it comes).
fn configurations() -> Vec<(String, Vec<&'static str>, bool)> {
    let names: Vec<&'static str> = crate::bundled::BUNDLED.iter().map(|(n, _)| *n).collect();
    let mut all = vec![("none".to_owned(), Vec::new(), false)];
    for name in &names {
        all.push((format!("{name}/as-it-comes"), vec![*name], false));
        all.push((format!("{name}/every-switch"), vec![*name], true));
    }
    all.push(("all/as-they-come".to_owned(), names.clone(), false));
    all.push(("all/every-switch".to_owned(), names, true));
    all
}

/// The app's plugins in a new store, those in `on` turned on (each with every switch on if
/// `switches`).
pub(crate) fn turned_on(dir: &str, on: &[&str], switches: bool) -> Arc<Plugins> {
    let plugins = Plugins::with_bundled(dir.to_owned());
    for name in on {
        let id = bundled_id(name);
        assert!(plugins.set_on(id.clone(), true), "{name}");
        settled(&plugins);
        if switches {
            every_switch_on(&plugins, &id);
            settled(&plugins);
        }
        let shown = card(&plugins, &id);
        assert!(shown.on && shown.problem.is_none(), "{name} doesn't run: {:?}", shown.problem);
    }
    plugins
}

#[test]
fn each_plugin_the_app_comes_with_answers_as_it_did_before_version_2() {
    let kept = goldens("plugin_migrate_goldens.txt");
    let out = goldens_out();
    let mut made = String::new();
    let mut differ = Vec::new();
    for (name, on, switches) in configurations() {
        let dir = store(&format!("golden-{}", name.replace('/', "-")));
        let plugins = turned_on(&dir, &on, switches);
        let (sum, text) = digest(&plugins);
        // made again from the start, the same: nothing in the answers depends on when they're asked
        // (a plugin may answer the second time otherwise, as one keeping a sound going does)
        let again_dir = store(&format!("golden-again-{}", name.replace('/', "-")));
        let (again, again_text) = digest(&turned_on(&again_dir, &on, switches));
        if again != sum
            && let Some(out) = &out
        {
            std::fs::write(out.join(format!("{}-again.txt", name.replace('/', "-"))), &again_text).unwrap();
        }
        assert_eq!(again, sum, "{name} answers differently made again");
        let _ = std::fs::remove_dir_all(&again_dir);
        let _ = writeln!(made, "{name} {sum}");
        if let Some(out) = &out {
            std::fs::write(out.join(format!("{}.txt", name.replace('/', "-"))), &text).unwrap();
        }
        if let Some(was) = kept.get(&name)
            && *was != sum
        {
            differ.push(name.clone());
        }
        drop(plugins);
        let _ = std::fs::remove_dir_all(&dir);
    }
    if let Some(out) = &out {
        std::fs::write(out.join("goldens.txt"), &made).unwrap();
    }
    println!("{made}");
    assert!(differ.is_empty(), "these answer otherwise than before: {differ:?}");
    if !kept.is_empty() {
        assert_eq!(kept.len(), configurations().len(), "a golden for each configuration");
    }
}

/// The same goldens, every plugin's module run on the interpreter (as on the iPad) where the
/// compiler runs them here: run again in a process of its own, told to.
#[test]
fn each_plugin_the_app_comes_with_answers_the_same_on_the_interpreter() {
    let asked = std::env::var("CRAFT_PLUGIN_ENGINE").unwrap_or_default();
    if !craft_plugin_host::runtime::compiler_built_in() || asked == "interpreter" {
        return;
    }
    let me = std::env::current_exe().unwrap();
    let ran = std::process::Command::new(me)
        .args(["--exact", "plugin_migrate_tests::each_plugin_the_app_comes_with_answers_as_it_did_before_version_2"])
        .args(["--test-threads", "1"])
        .env("CRAFT_PLUGIN_ENGINE", "interpreter")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success() && said.contains("1 passed"), "on the interpreter: {said}");
}

// ---- on the GPU

/// Whether there is a step to undo.
/// The same digests, every plugin of the app's imported by hand into a folder the app knows none of
/// its own in, as a file from anywhere would be: the app's plugins answer by what their files hold
/// alone, exactly as when the app adds them.
#[test]
fn each_plugin_the_app_comes_with_answers_the_same_imported_by_hand_as_any_file() {
    let kept = goldens("plugin_migrate_goldens.txt");
    let mut differ = Vec::new();
    for (name, on, switches) in configurations() {
        let dir = store(&format!("imported-{}", name.replace('/', "-")));
        let plugins = Plugins::with_store(dir.clone());
        for (file, bytes) in crate::bundled::BUNDLED {
            assert_eq!(plugins.install(bytes.to_vec()), None, "{file}");
        }
        assert!(!plugins.restricted());
        for folder in &on {
            let id = bundled_id(folder);
            assert!(plugins.set_on(id.clone(), true), "{folder}");
            settled(&plugins);
            if switches {
                every_switch_on(&plugins, &id);
                settled(&plugins);
            }
        }
        let (sum, text) = digest(&plugins);
        if kept.get(&name) != Some(&sum) {
            if let Some(out) = goldens_out() {
                std::fs::write(out.join(format!("{}-by-hand.txt", name.replace('/', "-"))), &text).unwrap();
            }
            differ.push(name.clone());
        }
        drop(plugins);
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert!(differ.is_empty(), "imported by hand, these answer otherwise: {differ:?}");
}

pub(crate) fn can_undo(s: &crate::CanvasSession) -> bool {
    s.shared.lock().canvas.as_ref().is_some_and(|c| c.can_undo())
}

/// Every step undone (at most a few hundred).
pub(crate) fn undo_all(s: &crate::CanvasSession) {
    for _ in 0..400 {
        if !can_undo(s) {
            return;
        }
        s.undo();
    }
}

/// Layer `id`'s pixels as the canvas has them.
fn layer_pixels(s: &crate::CanvasSession, id: u64) -> Vec<u8> {
    s.shared.lock().layer_pixels(procraft_engine::document::LayerId(id)).unwrap_or_default()
}

/// The digest of every layer's pixels and the composite, and of the frame the window shows.
fn artwork_sum(s: &crate::CanvasSession, side: u32) -> String {
    let mut all = Vec::new();
    for layer in s.layers() {
        all.extend_from_slice(
            format!("{}:{}:{}:{:?}|", layer.name, layer.visible, layer.opacity, layer.filter).as_bytes(),
        );
        all.extend_from_slice(&layer_pixels(s, layer.id));
    }
    let _ = crate::tests::pixel(s, 0, 0);
    all.extend_from_slice(&crate::tests::frame_of(s, side));
    sha256(&all)[..16].to_owned()
}

/// A stroke round the corners `corners` (window pixels, as the canvas here), back to the first: a
/// closed path, which a stroke that fills what it goes round fills.
fn loop_stroke(s: &crate::CanvasSession, corners: &[(f32, f32)]) {
    use crate::tests::sample;
    let steps = 8;
    let mut points = Vec::new();
    for (i, &(x0, y0)) in corners.iter().enumerate() {
        let (x1, y1) = corners[(i + 1) % corners.len()];
        for k in 0..steps {
            let t = k as f32 / steps as f32;
            points.push((x0 + (x1 - x0) * t, y0 + (y1 - y0) * t));
        }
    }
    points.push(corners[0]);
    let at = |i: usize| sample(points[i].0, points[i].1, i as f64 * 8.0);
    s.stroke_begin(crate::PointerKind::Stylus, vec![at(0)]);
    s.stroke_add((1..points.len() - 1).map(at).collect());
    s.stroke_end(vec![at(points.len() - 1)]);
}

pub(crate) fn stroke(s: &crate::CanvasSession, (x0, y0): (f32, f32), (x1, y1): (f32, f32)) {
    use crate::tests::sample;
    let steps = 14;
    let at = |i: u32| {
        let t = i as f32 / steps as f32;
        (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t)
    };
    s.stroke_begin(crate::PointerKind::Stylus, vec![sample(x0, y0, 0.0)]);
    s.stroke_add((1..steps).map(|i| sample(at(i).0, at(i).1, f64::from(i) * 8.0)).collect());
    s.stroke_end(vec![sample(x1, y1, f64::from(steps) * 8.0)]);
}

/// Plugin `name` on (every switch on) over an artwork of two strokes: a stroke drawn, its actions
/// run, its filters applied, its layers added, its brushes drawn with, and all undone; what each
/// left, as a digest.
fn drawn(name: &str) -> Option<String> {
    const SIDE: u32 = 96;
    let s = crate::tests::session(SIDE, SIDE)?;
    let dir = store(&format!("gpu-{name}"));
    let plugins = turned_on(&dir, &[], false);
    // a brush library of its own, for the brushes a plugin brings to go into
    s.open_brushes(Path::new(&dir).join("brushes").to_string_lossy().into_owned());
    s.use_plugins(Arc::clone(&plugins));
    crate::tests::no_streamline(&s);
    s.set_color(0.8, 0.1, 0.1);
    stroke(&s, (10.0, 10.0), (86.0, 80.0));
    let mut log = String::new();
    let start = artwork_sum(&s, SIDE);
    let _ = writeln!(log, "start {start}");
    let library_before: Vec<String> = s.brush_library().into_iter().map(|set| set.name).collect();
    let id = bundled_id(name);
    assert!(plugins.set_on(id.clone(), true));
    settled(&plugins);
    every_switch_on(&plugins, &id);
    settled(&plugins);
    s.use_plugins(Arc::clone(&plugins));
    let _ = writeln!(log, "on {}", artwork_sum(&s, SIDE));
    // a stroke with it on
    s.set_color(0.1, 0.2, 0.9);
    stroke(&s, (15.0, 80.0), (80.0, 15.0));
    let _ = writeln!(log, "stroke {}", artwork_sum(&s, SIDE));
    // and round a shape, closed
    loop_stroke(&s, &[(20.0, 20.0), (76.0, 24.0), (72.0, 76.0), (24.0, 72.0)]);
    let _ = writeln!(log, "stroke {}", artwork_sum(&s, SIDE));
    // each of its actions, wherever it puts them
    let mine: Vec<_> = PLACES
        .iter()
        .filter(|place| **place != PluginPlace::Pen)
        .flat_map(|place| plugins.actions_in(*place))
        .filter(|a| a.key.starts_with(&id))
        .collect();
    for action in &mine {
        let ran = plugins.run_action(action.key.clone(), Arc::clone(&s));
        // (a version 2 plugin's comes to it as a command, done on its thread)
        settled(&plugins);
        let panel = plugins.panel().map(|p| format!("{p:?}"));
        let _ = writeln!(
            log,
            "action {} {ran} {:?} {}",
            action.key,
            panel.map(|p| sha256(p.as_bytes())[..16].to_owned()),
            artwork_sum(&s, SIDE)
        );
        plugins.close_panel();
    }
    // its filters, each applied as it opens
    let filters: Vec<String> = plugins.filters().into_iter().map(|f| f.id).filter(|f| f.starts_with(&id)).collect();
    for filter in &filters {
        let said = s.plugin_filter_start(Arc::clone(&plugins), filter.clone(), None);
        let applied = s.adjustment_end(true);
        let _ = writeln!(log, "filter {filter} {said:?} {applied} {}", artwork_sum(&s, SIDE));
    }
    // its filter layers, each added and taken away
    for filter in plugins.layer_filters().into_iter().filter(|f| f.id.starts_with(&id)) {
        let layer = s.add_filter_layer(filter.id.clone());
        let _ = writeln!(log, "filter layer {} {} {}", filter.id, layer != 0, artwork_sum(&s, SIDE));
        if layer != 0 {
            s.delete_layer(layer);
        }
    }
    // its kinds of layer, each added and drawn on
    for kind in card(&plugins, &id).layer_kinds {
        let layer = s.add_plugin_layer(kind.key.clone());
        if layer != 0 {
            stroke(&s, (20.0, 50.0), (76.0, 50.0));
        }
        let _ = writeln!(log, "layer kind {} {} {}", kind.key, layer != 0, artwork_sum(&s, SIDE));
    }
    // its brushes, a stroke with each of the first few of each set it brought
    let library = s.brush_library();
    for (set, info) in library.iter().enumerate().filter(|(_, info)| !library_before.contains(&info.name)) {
        for (index, brush) in info.brushes.iter().enumerate().take(4) {
            if s.select_brush(set as u32, index as u32) {
                let (x, y) = (8.0 + index as f32 * 20.0, 8.0 + index as f32 * 20.0);
                loop_stroke(&s, &[(x, y), (x + 30.0, y + 2.0), (x + 28.0, y + 30.0), (x + 2.0, y + 26.0)]);
                let _ = writeln!(log, "brush {} {} {}", info.name, brush.name, artwork_sum(&s, SIDE));
            }
        }
    }
    // all of it undone, a step at a time, to as it started (what the plugin keeps on show, such as a
    // paper, aside)
    let mut undone = 0;
    while undone < 120 && can_undo(&s) && artwork_sum(&s, SIDE) != start {
        s.undo();
        undone += 1;
    }
    let _ = writeln!(log, "undone {undone} {}", artwork_sum(&s, SIDE));
    assert!(plugins.set_on(id, false));
    s.use_plugins(Arc::clone(&plugins));
    let _ = writeln!(log, "off {}", artwork_sum(&s, SIDE));
    drop(s);
    drop(plugins);
    let _ = std::fs::remove_dir_all(&dir);
    Some(log)
}

#[test]
fn each_plugin_the_app_comes_with_draws_and_changes_artworks_as_it_did_before_version_2() {
    let Some(adapter) = crate::tests::session(8, 8).map(|s| {
        let st = s.shared.lock();
        let info = st.gpu.as_ref().unwrap().adapter.get_info();
        format!("{} {:?} {}", info.name, info.backend, info.driver_info).replace(' ', "_")
    }) else {
        return;
    };
    let kept = goldens("plugin_migrate_gpu.txt");
    let ours = kept.get("adapter").is_some_and(|a| *a == adapter);
    let out = goldens_out();
    let mut made = format!("adapter {adapter}\n");
    let mut differ = Vec::new();
    for (name, _) in crate::bundled::BUNDLED {
        let Some(log) = drawn(name) else { return };
        // drawn again, the same
        let again = drawn(name).unwrap();
        assert_eq!(log, again, "{name} draws differently drawn twice");
        let sum = sha256(log.as_bytes());
        let _ = writeln!(made, "{name} {sum}");
        if let Some(out) = &out {
            std::fs::write(out.join(format!("gpu-{name}.txt")), &log).unwrap();
        }
        if ours && kept.get(*name).is_some_and(|was| *was != sum) {
            differ.push(*name);
        }
    }
    if let Some(out) = &out {
        std::fs::write(out.join("gpu.txt"), &made).unwrap();
    }
    println!("{made}");
    if !ours {
        println!("(made on another adapter than the goldens': printed, not compared)");
    }
    assert!(differ.is_empty(), "these draw otherwise than before: {differ:?}");
}

// ---- across versions

/// A plugin from elsewhere: it moves samples by its two sliders, and keeps what its action tells it
/// to (interface 2).
pub(crate) const ELSEWHERE: &str = "org.example.moves-and-keeps";

pub(crate) fn elsewhere_file() -> Vec<u8> {
    let module = wat::parse_str(
        r#"(module
            (memory (export "memory") 1)
            (data (i32.const 16) "kept since 0.0.8")
            (global $x (mut f32) (f32.const 0))
            (global $y (mut f32) (f32.const 0))
            (func (export "procraft_control") (param i32 f32)
                (if (i32.eqz (local.get 0))
                    (then (global.set $x (local.get 1)))
                    (else (if (i32.eq (local.get 0) (i32.const 1)) (then (global.set $y (local.get 1)))))))
            (func (export "procraft_position") (param f32 f32) (result i64)
                (i64.or
                    (i64.extend_i32_u (i32.reinterpret_f32 (f32.add (local.get 0) (global.get $x))))
                    (i64.shl
                        (i64.extend_i32_u (i32.reinterpret_f32 (f32.add (local.get 1) (global.get $y))))
                        (i64.const 32))))
            (func (export "procraft_action") (param i32) (result i32) (i32.const 0))
            (func (export "procraft_keep") (result i64)
                (i64.or (i64.const 16) (i64.shl (i64.const 16) (i64.const 32))))
            (func (export "procraft_kept_buffer") (param i32) (result i32) (i32.const 1024))
            (func (export "procraft_kept") (param i32)))"#,
    )
    .unwrap();
    let mut manifest = crate::plugin_file::tests::coded(ELSEWHERE, &module);
    manifest["compat"]["procraft"]["interface"] = serde_json::json!(2);
    manifest["name"] = serde_json::json!("Moves and keeps");
    manifest["controls"] = serde_json::json!([
        { "key": "x", "type": "slider", "label": "X", "least": -100, "most": 100, "step": 1, "starts": 0 },
        { "key": "y", "type": "slider", "label": "Y", "least": -100, "most": 100, "step": 1, "starts": 0 },
        { "key": "wide", "type": "switch", "label": "Wide", "starts": false },
    ]);
    manifest["actions"] = serde_json::json!([{ "key": "keep", "label": "Keep it", "place": "canvas" }]);
    crate::plugin_file::tests::pack(&manifest, &[(crate::plugin_run::MODULE, module.as_slice())])
}

/// What someone has, as the app shows it and keeps it: the plugins' cards (by what both versions
/// have), what they answer, the values kept, and every file in the store but those a version keeps
/// for itself.
fn state_text(plugins: &Plugins, store: &Path) -> String {
    let mut out = String::new();
    let mut cards: Vec<PluginInfo> = plugins.plugins();
    cards.sort_by(|a, b| a.id.cmp(&b.id));
    for p in &cards {
        let _ = writeln!(out, "{}", card_text(p));
    }
    let mut lines = plugins.kept_lines();
    lines.sort();
    let _ = writeln!(out, "kept {lines:?}");
    let hooks = plugins.hooks();
    let _ = writeln!(out, "position {:?}", hooks.position(10.0, 20.0));
    let _ = writeln!(out, "on {:?}", cards.iter().filter(|p| hooks.is_on(&p.id)).map(|p| &p.id).collect::<Vec<_>>());
    let _ = writeln!(out, "files {:?}", files_in(store));
    out
}

/// Every file under `dir`, with its digest, by its path in it.
pub(crate) fn files_in(dir: &Path) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
                found.insert(name, sha256(&std::fs::read(&path).unwrap_or_default())[..16].to_owned());
            }
        }
    }
    found
}

/// The values kept (as the desktop app keeps them, a line each) in `folder`.
fn read_kept_file(plugins: &Plugins, folder: &Path) {
    let text = std::fs::read_to_string(folder.join("interface.txt")).unwrap_or_default();
    for line in text.lines() {
        if let Some((key, value)) = line.split_once(' ') {
            plugins.read_kept(key.to_owned(), value.to_owned());
        }
    }
}

/// The values kept written down as the desktop app does: whole, each time.
fn write_kept_file(plugins: &Plugins, folder: &Path) {
    let text = plugins.kept_lines().join("\n") + "\n";
    crate::storage::write(folder.join("interface.txt"), text).unwrap();
}

/// What this version of the app is called in what it leaves.
fn this_version() -> &'static str {
    if Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin-compat").is_dir() { "with-v2" } else { "before-v2" }
}

#[test]
fn what_people_kept_is_written_as_they_would_for_another_version_to_read() {
    let Some(folder) = std::env::var_os("PROCRAFT_MIGRATE_WRITE").map(PathBuf::from) else { return };
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let store = folder.join("plugins");
    // (someone using a plugin from elsewhere on an app with Restricted mode has turned it off)
    if this_version() == "with-v2" {
        std::fs::create_dir_all(&store).unwrap();
        std::fs::write(store.join("restricted"), "off").unwrap();
    }
    let plugins = Plugins::with_bundled(store.to_string_lossy().into_owned());
    // some of the app's plugins on, with settings changed
    for name in
        ["interface-look", "radial-segments", "colour-tools", "layer-toolbox", "brush-extras", "keyboard-shortcuts"]
    {
        assert!(plugins.set_on(bundled_id(name), true), "{name}");
    }
    every_switch_on(&plugins, &bundled_id("layer-toolbox"));
    every_switch_on(&plugins, &bundled_id("interface-look"));
    assert!(plugins.set_slider(format!("{}.parts", bundled_id("radial-segments")), 12.0).is_some());
    // one off again, with a setting changed while it was on
    assert!(plugins.set_on(bundled_id("view-tools"), true));
    every_switch_on(&plugins, &bundled_id("view-tools"));
    assert!(plugins.set_on(bundled_id("view-tools"), false));
    // a plugin from elsewhere, on, its sliders moved, and what it keeps
    assert_eq!(plugins.install(elsewhere_file()), None);
    assert!(plugins.set_on(ELSEWHERE.to_owned(), true));
    assert!(plugins.set_slider(format!("{ELSEWHERE}.x"), 5.0).is_some());
    assert!(plugins.set_slider(format!("{ELSEWHERE}.y"), -3.0).is_some());
    assert!(plugins.set_switch(format!("{ELSEWHERE}.wide"), true));
    if let Some(s) = crate::tests::session(32, 32) {
        s.use_plugins(Arc::clone(&plugins));
        assert!(plugins.run_action(format!("{ELSEWHERE}.keep"), Arc::clone(&s)));
    } else {
        // (without a GPU, what the action would keep, written as it would)
        plugins.hooks().give_kept(ELSEWHERE, b"kept since 0.0.8");
    }
    // a newer app also has a version 2 plugin, and what it stored
    let compat = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin-compat/api1/hello-panel.procraft-plugin");
    if let Ok(bytes) = std::fs::read(&compat) {
        assert_eq!(plugins.install(bytes), None);
        let bundled: Vec<String> = crate::bundled::BUNDLED.iter().map(|(n, _)| bundled_id(n)).collect();
        let v2 = plugins.plugins().into_iter().find(|p| p.id != ELSEWHERE && !bundled.contains(&p.id));
        if let Some(v2) = v2 {
            let _ = plugins.set_on(v2.id.clone(), true);
            std::fs::write(folder.join("v2-plugin.txt"), &v2.id).unwrap();
            let storage = store.join(&v2.id).join("storage.json");
            std::fs::write(storage, br#"{"n":7}"#).unwrap();
            let data = store.join(&v2.id).join("data");
            std::fs::create_dir_all(&data).unwrap();
            std::fs::write(data.join("notes.txt"), b"kept by a version 2 plugin").unwrap();
        }
    }
    write_kept_file(&plugins, &folder);
    let state = state_text(&plugins, &store);
    std::fs::write(folder.join(format!("state-{}.txt", this_version())), &state).unwrap();
    std::fs::write(folder.join("written-by.txt"), this_version()).unwrap();
    println!("written by {}:\n{state}", this_version());
}

#[test]
fn what_another_version_kept_is_read_as_it_was() {
    let Some(folder) = std::env::var_os("PROCRAFT_MIGRATE_READ").map(PathBuf::from) else { return };
    let store = folder.join("plugins");
    let written_by = std::fs::read_to_string(folder.join("written-by.txt")).unwrap();
    let files_before = files_in(&store);
    let plugins = Plugins::with_bundled(store.to_string_lossy().into_owned());
    read_kept_file(&plugins, &folder);
    let state = state_text(&plugins, &store);
    let files_after = files_in(&store);
    let mut report = format!("written by {written_by}, read by {}\n", this_version());
    // nothing the other version kept is gone or changed; what this one adds is said
    for (path, sum) in &files_before {
        match files_after.get(path) {
            Some(now) if now == sum => {}
            Some(_) => {
                let _ = writeln!(report, "CHANGED {path}");
            }
            None => {
                let _ = writeln!(report, "GONE {path}");
            }
        }
    }
    for path in files_after.keys().filter(|p| !files_before.contains_key(*p)) {
        let _ = writeln!(report, "added {path}");
    }
    // every plugin and setting as the other version had them (the cards, values and answers)
    let theirs = std::fs::read_to_string(folder.join(format!("state-{written_by}.txt"))).unwrap_or_default();
    let strip_files = |t: &str| t.lines().filter(|l| !l.starts_with("files ")).collect::<Vec<_>>().join("\n");
    let (theirs, ours) = (strip_files(&theirs), strip_files(&state));
    for line in theirs.lines() {
        if !ours.lines().any(|l| l == line) {
            let _ = writeln!(report, "THEIRS ONLY {line}");
        }
    }
    for line in ours.lines() {
        if !theirs.lines().any(|l| l == line) {
            let _ = writeln!(report, "OURS ONLY {line}");
        }
    }
    let restricted = std::fs::read_to_string(store.join("restricted")).ok();
    let _ = writeln!(report, "restricted file {restricted:?}");
    // the plugin from elsewhere still runs, its sliders as they were, what it kept still there
    let elsewhere = plugins.plugins().into_iter().find(|p| p.id == ELSEWHERE);
    let _ = writeln!(report, "elsewhere {:?}", elsewhere.as_ref().map(|p| (p.on, p.problem.clone())));
    let _ = writeln!(report, "elsewhere moves (10, 20) to {:?}", plugins.hooks().position(10.0, 20.0));
    let kept = std::fs::read(store.join(ELSEWHERE).join("kept")).ok().map(|k| String::from_utf8_lossy(&k).into_owned());
    let _ = writeln!(report, "elsewhere kept {kept:?}");
    if let Ok(v2) = std::fs::read_to_string(folder.join("v2-plugin.txt")) {
        let shown = plugins.plugins().into_iter().find(|p| p.id == v2);
        let _ = writeln!(report, "v2 plugin {v2} shown {:?}", shown.map(|p| (p.on, p.problem)));
        let storage = std::fs::read_to_string(store.join(&v2).join("storage.json")).ok();
        let data = std::fs::read_to_string(store.join(&v2).join("data/notes.txt")).ok();
        let _ = writeln!(report, "v2 plugin storage {storage:?} data {data:?}");
    }
    // written back as the app does as it goes, for the next version to read
    write_kept_file(&plugins, &folder);
    std::fs::write(folder.join(format!("state-{}.txt", this_version())), &state).unwrap();
    std::fs::write(folder.join("written-by.txt"), this_version()).unwrap();
    std::fs::write(folder.join(format!("read-by-{}.txt", this_version())), &report).unwrap();
    println!("{report}");
    assert!(!report.contains("GONE ") && !report.contains("CHANGED "), "{report}");
}

// ---- plugins made elsewhere

#[test]
fn plugins_made_elsewhere_import_and_run_or_say_why_never_breaking_anything() {
    let Some(folder) = std::env::var_os("PROCRAFT_THIRD_PARTY_PLUGINS").map(PathBuf::from) else { return };
    let mut files: Vec<PathBuf> = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "procraft-plugin"))
        .collect();
    files.sort();
    let session = crate::tests::session(64, 64);
    // as a new install has them; and, where there is Restricted mode, with it turned off as someone
    // using plugins from elsewhere has it
    let mut passes = vec![(this_version().to_owned(), false)];
    if this_version() == "with-v2" {
        passes.insert(0, ("with-v2-restricted".to_owned(), true));
    }
    for (name, restricted) in passes {
        let report = elsewhere_pass(&files, session.as_ref(), restricted);
        println!(
            "{name}:
{report}"
        );
        if let Some(out) = goldens_out() {
            std::fs::write(out.join(format!("elsewhere-{name}.txt")), &report).unwrap();
        }
    }
}

/// The plugin files `files` imported, each turned on, drawn with and its actions run; what each did.
/// `restricted`: Restricted mode as a new install decides it, else off (as an app without it is).
fn elsewhere_pass(files: &[PathBuf], session: Option<&Arc<crate::CanvasSession>>, restricted: bool) -> String {
    let dir = store(if restricted { "elsewhere-restricted" } else { "elsewhere" });
    if !restricted {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(Path::new(&dir).join("restricted"), "off").unwrap();
    }
    let plugins = Plugins::with_bundled(dir.clone());
    let mut report = String::new();
    for path in files {
        let bytes = std::fs::read(path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let offer = plugins.inspect(bytes.clone());
        let installed = plugins.install(bytes);
        let _ =
            writeln!(report, "{name}: offer {:?} / refused {:?} / install {installed:?}", offer.message, offer.refused);
        let id = crate::plugin_file::read_package(&std::fs::read(path).unwrap()).ok().map(|p| p.manifest.id);
        let Some(id) = id.filter(|_| installed.is_none()) else { continue };
        let on = plugins.set_on(id.clone(), true);
        every_switch_on(&plugins, &id);
        let shown = card(&plugins, &id);
        let _ = writeln!(report, "  on {on} -> {} {:?}", shown.on, shown.problem);
        if let Some(s) = session {
            s.use_plugins(Arc::clone(&plugins));
            stroke(s, (5.0, 5.0), (60.0, 60.0));
            for place in PLACES.iter().filter(|p| **p != PluginPlace::Pen) {
                for action in plugins.actions_in(*place).into_iter().filter(|a| a.key.starts_with(&id)) {
                    let ran = plugins.run_action(action.key.clone(), Arc::clone(s));
                    let _ = writeln!(report, "  action {} {ran} panel {}", action.key, plugins.panel().is_some());
                    plugins.close_panel();
                }
            }
            undo_all(s);
        }
        let (sum, _) = digest(&plugins);
        let _ = writeln!(report, "  doors {sum}, stopped {:?}", plugins.hooks().take_stopped());
        let _ = plugins.set_on(id, false);
    }
    drop(plugins);
    let _ = std::fs::remove_dir_all(&dir);
    report
}

// ---- what drawing costs

/// What a stroke costs (its events, a frame every two, its end, the GPU done) with none of the
/// plugins the app comes with on, with every one on (every switch on), and, where there are version 2
/// plugins, with the example one on too (told each stroke's end): the cases taken in turn, round
/// after round, and the middle of each case's strokes said. Run by each version of the app, on the
/// same machine, with `--ignored --nocapture` (`PROCRAFT_DRAW_ROUNDS`, 7 unless said).
#[test]
#[ignore]
fn what_drawing_costs_with_every_plugin_on() {
    let rounds: usize = std::env::var("PROCRAFT_DRAW_ROUNDS").ok().and_then(|r| r.parse().ok()).unwrap_or(7);
    let names: Vec<&'static str> = crate::bundled::BUNDLED.iter().map(|(n, _)| *n).collect();
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin-compat/api1/hello-panel.procraft-plugin");
    let mut cases: Vec<(&str, Arc<Plugins>)> = Vec::new();
    cases.push(("none", turned_on(&store("cost-none"), &[], false)));
    cases.push(("every bundled plugin", turned_on(&store("cost-all"), &names, true)));
    if let Ok(bytes) = std::fs::read(&example) {
        let dir = store("cost-v2");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(Path::new(&dir).join("restricted"), "off").unwrap();
        let plugins = turned_on(&dir, &names, true);
        assert_eq!(plugins.install(bytes), None);
        let id = plugins.plugins().into_iter().map(|p| p.id).find(|id| id.starts_with("example.")).unwrap();
        assert!(plugins.set_on(id, true));
        cases.push(("every bundled plugin and a version 2 one", plugins));
    }
    let Some(s) = crate::tests::session(1024, 1024) else { return };
    let frame = |s: &crate::CanvasSession| {
        let mut guard = s.shared.lock();
        let st = &mut *guard;
        if let (Some(c), Some(g)) = (st.canvas.as_mut(), st.gpu.as_ref()) {
            c.render(g, &mut st.doc, None);
        }
    };
    let flush = |s: &crate::CanvasSession| {
        if let Some(g) = s.shared.lock().gpu.as_ref() {
            g.flush();
        }
    };
    let point = |k: usize, events: usize| {
        let t = k as f32 / (2 * events) as f32;
        crate::PenSample {
            x: 60.0 + t * 900.0,
            y: 500.0 + (t * 25.0).sin() * 300.0,
            pressure: 0.3 + 0.6 * (t * 40.0).sin().abs(),
            tilt: 0.0,
            orientation: 0.0,
            time_ms: k as f64 * 4.17,
            roll: 0.0,
        }
    };
    let events = 240;
    let mut took: Vec<Vec<f64>> = vec![Vec::new(); cases.len()];
    for round in 0..rounds + 1 {
        for (c, (_, plugins)) in cases.iter().enumerate() {
            s.use_plugins(Arc::clone(plugins));
            flush(&s);
            let t = std::time::Instant::now();
            s.stroke_begin(crate::PointerKind::Stylus, vec![point(0, events)]);
            for e in 1..=events {
                s.stroke_add(vec![point(2 * e - 1, events), point(2 * e, events)]);
                if e % 2 == 0 {
                    frame(&s);
                }
            }
            s.stroke_end(vec![]);
            frame(&s);
            flush(&s);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            // (the first round warms up)
            if round > 0 {
                took[c].push(ms);
            }
            s.undo();
        }
    }
    let mut said = String::new();
    for ((name, _), times) in cases.iter().zip(&mut took) {
        times.sort_by(f64::total_cmp);
        let middle = times[times.len() / 2];
        let _ = writeln!(
            said,
            "{name}: a stroke of {events} events {middle:.1} ms (middle of {}), {:.1}–{:.1}",
            times.len(),
            times[0],
            times[times.len() - 1]
        );
    }
    println!("{}:\n{said}", this_version());
    if let Some(out) = goldens_out() {
        std::fs::write(out.join(format!("drawing-{}.txt", this_version())), &said).unwrap();
    }
}

/// What a moved plugin's version 1 file and its version 2 file answer and list with every switch on,
/// line by line where they differ (`--ignored --nocapture`).
#[test]
#[ignore]
fn moved_plugins_line_by_line() {
    for (name, version) in MOVED {
        let texts: Vec<String> =
            [moved_file(name, version), crate::bundled::BUNDLED.iter().find(|(n, _)| n == name).unwrap().1.to_vec()]
                .into_iter()
                .enumerate()
                .map(|(at, bytes)| {
                    let dir = store(&format!("line-{name}-{at}"));
                    let plugins = Plugins::with_store(dir);
                    assert_eq!(plugins.install(bytes), None);
                    let id = bundled_id(name);
                    assert!(plugins.set_on(id.clone(), true));
                    settled(&plugins);
                    every_switch_on(&plugins, &id);
                    settled(&plugins);
                    digest(&plugins).1
                })
                .collect();
        for (a, b) in texts[0].lines().zip(texts[1].lines()) {
            if a != b {
                println!(
                    "{name}
  v1 {a}
  v2 {b}"
                );
            }
        }
    }
}
