//! The plugins that come inside the app, for now: each the packed file of its folder under
//! `plugins/`, kept in `crates/core/bundled-plugins/` (`python tools/pack_plugin.py --bundle`
//! writes them). [`crate::Plugins::with_bundled`] adds each to the store the first time the app
//! comes with it, as if imported but off, and from then on it is like any imported plugin. To ship
//! the app without them, this file (its test with it), its `mod` line and that folder go, and
//! `with_bundled` adds none: what was added stays, as imported.

/// Each by its folder's name under `plugins/`, and the file packed from it.
pub(crate) const BUNDLED: &[(&str, &[u8])] = &[
    ("brush-extras", include_bytes!("../bundled-plugins/brush-extras.procraft-plugin")),
    ("colour-tools", include_bytes!("../bundled-plugins/colour-tools.procraft-plugin")),
    ("edit-layout", include_bytes!("../bundled-plugins/edit-layout.procraft-plugin")),
    ("infinite-plugins", include_bytes!("../bundled-plugins/infinite-plugins.procraft-plugin")),
    ("interface-look", include_bytes!("../bundled-plugins/interface-look.procraft-plugin")),
    ("keyboard-shortcuts", include_bytes!("../bundled-plugins/keyboard-shortcuts.procraft-plugin")),
    ("krita-brushes", include_bytes!("../bundled-plugins/krita-brushes.craft-plugin")),
    ("layer-toolbox", include_bytes!("../bundled-plugins/layer-toolbox.procraft-plugin")),
    ("pop-up-palette", include_bytes!("../bundled-plugins/pop-up-palette.procraft-plugin")),
    ("radial-segments", include_bytes!("../bundled-plugins/radial-segments.procraft-plugin")),
    ("storage-folder", include_bytes!("../bundled-plugins/storage-folder.procraft-plugin")),
    ("tweening", include_bytes!("../bundled-plugins/tweening.procraft-plugin")),
    ("vector-layers", include_bytes!("../bundled-plugins/vector-layers.procraft-plugin")),
    ("view-tools", include_bytes!("../bundled-plugins/view-tools.procraft-plugin")),
];

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use serde_json::Value;

    use super::*;
    use crate::plugin_file::{read_package, sha256};
    use crate::plugins::PluginPart;

    /// What to do when one of these fails.
    const REPACK: &str = "re-pack them: python tools/pack_plugin.py --bundle";

    /// The folders under `plugins/` the app doesn't come with: plugins for the other apps (the
    /// brush engine reads files ProCraft reads itself).
    const NOT_BUNDLED: &[&str] = &["brush-engine"];

    fn plugins_folder() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins")
    }

    /// The paths under `folder`, `prefix` before each, as `tools/pack_plugin.py` walks them.
    fn paths(folder: &Path, prefix: &str, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            if name.starts_with('.') {
                continue;
            }
            if entry.file_type().unwrap().is_dir() {
                if name != "target" {
                    paths(&entry.path(), &format!("{prefix}{name}/"), found);
                }
            } else {
                found.push(format!("{prefix}{name}"));
            }
        }
    }

    /// `folder` as `tools/pack_plugin.py` digests it: each file's path, size and bytes, in order.
    fn digest(folder: &Path) -> String {
        let mut found = Vec::new();
        paths(folder, "", &mut found);
        found.sort();
        let mut all = Vec::new();
        for path in found {
            let data = std::fs::read(folder.join(&path)).unwrap();
            all.extend_from_slice(format!("{path}\n{}\n", data.len()).as_bytes());
            all.extend_from_slice(&data);
        }
        sha256(&all)
    }

    /// What a plugin's packed file is made from, as `tools/pack_plugin.py` digests it: its folder,
    /// and the plugin kit too when it is built with it, or for a version 2 plugin the SDK.
    fn source_digest(folder: &Path) -> String {
        let mine = digest(folder);
        if is_v2(folder) {
            let sdk = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../sdk/procraft-plugin");
            return sha256(format!("{mine}{}", digest(&sdk)).as_bytes());
        }
        let cargo = std::fs::read_to_string(folder.join("Cargo.toml")).unwrap_or_default();
        if cargo.contains("path = \"../kit\"") {
            sha256(format!("{mine}{}", digest(&plugins_folder().join("kit"))).as_bytes())
        } else {
            mine
        }
    }

    /// Whether `folder` is a version 2 plugin's: a manifest.json and no craft-extension.json.
    fn is_v2(folder: &Path) -> bool {
        folder.join(crate::plugin_v2::MANIFEST).is_file() && !folder.join("craft-extension.json").is_file()
    }

    #[test]
    fn each_holds_up_as_a_plugin_file_and_is_its_folder_as_it_is_now() {
        let root = plugins_folder();
        let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("bundled-plugins/sources.txt");
        let sources = std::fs::read_to_string(sources).unwrap();
        let mut ids = Vec::new();
        for (name, bytes) in BUNDLED {
            let package = read_package(bytes).unwrap_or_else(|refusal| panic!("{name}: {refusal:?}"));
            let folder = root.join(name);
            if is_v2(&folder) {
                // a version 2 plugin's manifest goes in as it is, with its code
                let text = std::fs::read(folder.join(crate::plugin_v2::MANIFEST)).unwrap();
                assert_eq!(package.manifest_text(), text.as_slice(), "{name}'s manifest has changed: {REPACK}");
                assert!(package.file(crate::plugin_run::MODULE).is_some(), "{name}");
                let line = format!("{name} {}", source_digest(&folder));
                assert!(sources.lines().any(|kept| kept == line), "plugins/{name} has changed: {REPACK}");
                ids.push(package.manifest.id);
                continue;
            }
            // the manifest as packed is the folder's, with the files it lists added
            let text = std::fs::read(folder.join("craft-extension.json")).unwrap();
            let wanted: Value = serde_json::from_slice(&text).unwrap();
            let mut packed: Value = serde_json::from_slice(package.manifest_text()).unwrap();
            packed.as_object_mut().unwrap().remove("files");
            assert_eq!(packed, wanted, "{name}'s manifest has changed: {REPACK}");
            // and so is a filter's code: its one, or each it lists
            let filter = folder.join("filter.wgsl");
            let listed: Vec<&str> = package.manifest.shape.filters.iter().map(|f| f.code.as_str()).collect();
            if package.manifest.holds.contains(&PluginPart::Filter) {
                for path in if listed.is_empty() { vec!["filter.wgsl"] } else { listed } {
                    let wanted = std::fs::read(folder.join(path)).unwrap();
                    assert_eq!(package.file(path), Some(wanted.as_slice()), "{name}'s {path}: {REPACK}");
                }
            } else {
                assert!(!filter.exists() && !folder.join("filters").exists(), "{name}");
            }
            let code = package.file(crate::plugin_run::MODULE).is_some();
            assert_eq!(code, package.manifest.holds.contains(&PluginPart::Hooks), "{name}");
            // its code can't be built here, so the folder as it was packed, all of it, is checked
            let line = format!("{name} {}", source_digest(&folder));
            assert!(sources.lines().any(|kept| kept == line), "plugins/{name} has changed: {REPACK}");
            ids.push(package.manifest.id);
        }
        let mut distinct = ids.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), ids.len(), "{ids:?}");
        // every folder under plugins/ comes with the app but those it says it doesn't, and nothing
        // else does
        let mut folders: Vec<String> = std::fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| root.join(name).join("craft-extension.json").is_file() || is_v2(&root.join(name)))
            .filter(|name| !NOT_BUNDLED.contains(&name.as_str()))
            .collect();
        folders.sort();
        let names: Vec<&str> = BUNDLED.iter().map(|(name, _)| *name).collect();
        assert_eq!(folders, names, "{REPACK}, and list each here");
        assert_eq!(sources.lines().count(), names.len());
    }
}
