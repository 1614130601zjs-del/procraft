//! Version 2 plugins' files (`docs/plugins/v2.md`): a `.craft-plugin` zip (`.procraft-plugin` too) holding
//! `manifest.json`, `plugin.wasm` built against `craft@1` (`procraft@1` too), and optionally `assets/…`
//! and a readme. The format is the Craft apps' (craft-plugin-host reads and checks it). Unlike version
//! 1's, the manifest lists no files: as one is kept, the app writes the list itself (`files.json`
//! beside it), so a kept plugin whose files changed on the disk counts as absent, as version 1's do.
//!
//! A version 2 plugin becomes the same [`Manifest`] version 1's do, holding code and nothing else
//! (its commands, menu items and settings come at run time), with [`Manifest::api`] saying which
//! interface its code is built against. Everything that keeps, lists, turns on and removes plugins
//! goes on as it is.

use std::path::Path;

use craft_plugin_host::format::App;
use craft_plugin_host::zip::ZipReader;

use crate::plugin_file::{self, Listed, Manifest, Package, Refusal, Shape, read_capped, safe_path};
use crate::plugin_run::MODULE;
use crate::plugins::PluginPart;

pub(crate) use craft_plugin_host::abi::API;
/// The manifest's name in a version 2 plugin and its folder, the list of a kept plugin's files the
/// app writes, and what a plugin keeps beside its versions in its home (its own files, its settings
/// and what it stores: an update keeps them, removing the plugin deletes them).
pub(crate) use craft_plugin_host::package::{DATA, FILES, KEPT_BESIDE, MANIFEST, STORAGE};
/// The most bytes of a module.
pub(crate) const MOST_MODULE: usize = plugin_file::MOST_ENTRY;
/// The app's version, which a plugin's `minAppVersion` (or its `apps`' entry for this app) is held to.
pub(crate) const APP_VERSION: &str = env!("PROCRAFT_VERSION");

/// This app, as the plugin host knows it.
pub(crate) fn app() -> App {
    App::new("procraft", "ProCraft", APP_VERSION)
}

impl From<craft_plugin_host::package::Refusal> for Refusal {
    fn from(refusal: craft_plugin_host::package::Refusal) -> Refusal {
        use craft_plugin_host::package::Refusal as Host;
        match refusal {
            Host::NotAPlugin => Refusal::NotAPlugin,
            Host::TooBig => Refusal::TooBig,
            Host::Unsafe => Refusal::Unsafe,
            Host::Mismatch => Refusal::Mismatch,
            Host::Damaged => Refusal::Damaged,
            Host::Described => Refusal::Described,
            Host::Code => Refusal::Code,
            Host::Newer => Refusal::Newer,
            Host::OtherApp => Refusal::OtherApp,
            Host::NewerInstalled => Refusal::NewerInstalled,
            Host::NotKept => Refusal::NotKept,
        }
    }
}

/// What a version 2 manifest may carry of a version 1 manifest's card, as written there
/// (`docs/plugins.md`): its controls (features, switches under them, places, presses, what is kept
/// with each artwork), actions, filters, layer kinds, brush engines, set of brushes, menu, and the
/// plugins it takes the place of. The app shows and keeps them as it does version 1's; the plugin
/// is told their values (`settings.get`, `setting` messages, and its doors by place).
const CARD: [&str; 11] = [
    "controls",
    "brush_controls",
    "actions",
    "kinds",
    "layer_kinds",
    "brush_engines",
    "filters",
    "replaces",
    "takes",
    "brushes",
    "menu",
];

/// The card version 2 manifest `text` carries, if it carries one, read as version 1's is: the
/// manifest version 1 would have, with the same id, name, version, author and description, its
/// `files`, and what of the card it gives.
fn card_of(text: &[u8], files: &[Listed]) -> Result<Option<Manifest>, Refusal> {
    let value: serde_json::Value = serde_json::from_slice(text).map_err(|_| Refusal::Described)?;
    let given = value.as_object().ok_or(Refusal::Described)?;
    if !CARD.iter().any(|key| given.contains_key(*key)) {
        return Ok(None);
    }
    let field = |name: &str| given.get(name).cloned().unwrap_or(serde_json::Value::Null);
    let has = |path: &str| files.iter().any(|f| f.path == path);
    let studio = given
        .get("brush_engines")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|engines| engines.iter().any(|e| e.get("studio").is_some()));
    // (full trust: a brush engine's studio is a panel of its own, which version 1 asks a permission for)
    let permissions: Vec<&str> = if studio { vec!["panel"] } else { Vec::new() };
    let mut holds = vec!["hooks"];
    if given.contains_key("filters") || has(plugin_file::FILTER_CODE) {
        holds.push("filter");
    }
    if has(plugin_file::BRUSH_SET) {
        holds.push("brushes");
    }
    let listed: Vec<serde_json::Value> =
        files.iter().map(|f| serde_json::json!({ "path": f.path, "sha256": f.sha256, "size": f.size })).collect();
    let serde_json::Value::Object(mut v1) = serde_json::json!({
        "schema": 1,
        "id": field("id"),
        "name": field("name"),
        "version": field("version"),
        "holds": holds,
        "publisher": { "name": field("author") },
        "description": field("description"),
        "experimental": false,
        "compat": { "procraft": { "interface": plugin_file::INTERFACE } },
        "permissions": permissions,
        "hooks": [],
        "files": listed,
    }) else {
        return Err(Refusal::Described);
    };
    for key in CARD {
        if let Some(part) = given.get(key) {
            v1.insert(key.into(), part.clone());
        }
    }
    // the hooks its features name, read as version 1 reads them (a version 2 plugin opens doors
    // and holds values as it runs instead: the hooks read here go unused); one standing for its
    // code when none does, as version 1 refuses code that steps in nowhere
    let mut hooks: Vec<serde_json::Value> = Vec::new();
    let named = given.get("controls").and_then(serde_json::Value::as_array).into_iter().flatten();
    for hook in named.filter_map(|c| c.get("hooks")).filter_map(serde_json::Value::as_array).flatten() {
        if !hooks.contains(hook) {
            hooks.push(hook.clone());
        }
    }
    if hooks.is_empty() {
        hooks.push("stroke_kept".into());
    }
    v1.insert("hooks".into(), serde_json::Value::Array(hooks));
    let text = serde_json::to_vec(&serde_json::Value::Object(v1)).map_err(|_| Refusal::Described)?;
    plugin_file::read_manifest(&text).map(Some)
}

/// `text` as a version 2 manifest, if it holds up and this app can run what it describes; its files
/// are `files`. (Files and folders are read whole: [`read_package`], [`read_folder`].)
#[cfg(test)]
pub(crate) fn read_manifest(text: &[u8], files: Vec<Listed>) -> Result<Manifest, Refusal> {
    let read = craft_plugin_host::manifest::read(text, files, &app())?;
    from_host(text, read)
}

/// The manifest the host read from `text`, as the app keeps one: the card it carries read as
/// version 1's is.
fn from_host(text: &[u8], read: craft_plugin_host::manifest::Manifest) -> Result<Manifest, Refusal> {
    let card = card_of(text, &read.files)?;
    let digest = read.digest;
    let (holds, controls, brush_controls, actions, kinds, layer_kinds, brush_engines, shape) = match card {
        Some(card) => (
            card.holds,
            card.controls,
            card.brush_controls,
            card.actions,
            card.kinds,
            card.layer_kinds,
            card.brush_engines,
            Shape { digest, card: true, ..card.shape },
        ),
        None => (
            vec![PluginPart::Hooks],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Shape { digest, ..Shape::default() },
        ),
    };
    Ok(Manifest {
        id: read.id,
        name: read.name,
        holds,
        version: read.version,
        publisher: read.author,
        description: read.description,
        experimental: false,
        interface: 0,
        hooks: Vec::new(),
        controls,
        brush_controls,
        actions,
        kinds,
        layer_kinds,
        brush_engines,
        permissions: Vec::new(),
        shape,
        files: read.files,
        api: read.api,
        min_app: read.min_app_version,
        author_url: read.author_url,
        repo: read.repo,
        funding_url: read.funding_url,
    })
}

/// A version 2 plugin file, its entries already checked for what they claim (sizes, paths, how far
/// they shrink): its manifest read and its module checked, nothing run.
pub(crate) fn read_package(zip: &ZipReader<'_>) -> Result<Package, Refusal> {
    let package = craft_plugin_host::package::read(zip, &app(), &[plugin_file::MANIFEST])?;
    let manifest = from_host(&package.text, package.manifest)?;
    Ok(Package { manifest, text: package.text, files: package.files })
}

/// The list of a kept plugin's `files`, as the app writes it beside them.
pub(crate) fn files_list(files: &[Listed]) -> Vec<u8> {
    craft_plugin_host::package::files_list(files)
}

/// The version 2 plugin kept in `folder`, holding `found` (its paths), if all of it is as the list
/// written as it was kept says, and it is `id` at `version`.
pub(crate) fn read_folder(folder: &Path, id: &str, version: &str, found: &[String]) -> Option<Manifest> {
    let kept = craft_plugin_host::package::read_folder(folder, id, version, found, &app())?;
    from_host(&kept.text, kept.manifest).ok()
}

/// The module of the version 2 plugin `id` at `version` in `dir`, if all of it holds up as it did.
pub(crate) fn read_code(dir: &Path, id: &str, version: &str) -> Option<Vec<u8>> {
    let folder = dir.join(id).join(version);
    let manifest = plugin_file::read_folder(&folder, id, version)?;
    (manifest.api > 0).then_some(())?;
    read_capped(&folder.join(MODULE), MOST_MODULE)
}

/// A file of the package's `assets/` folder of plugin `id` at `version` in `dir`.
pub(crate) fn read_asset(dir: &Path, id: &str, version: &str, path: &str) -> Option<Vec<u8>> {
    if !safe_path(path) {
        return None;
    }
    let inside = format!("assets/{path}");
    let folder = dir.join(id).join(version);
    let manifest = plugin_file::read_folder(&folder, id, version)?;
    let listed = manifest.files.iter().find(|f| f.path == inside)?;
    read_capped(&folder.join(&inside), listed.size)
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::{Value, json};

    use super::*;
    use craft_plugin_host::text::{repository, web_address};

    /// A manifest that holds up.
    pub(crate) fn manifest_json() -> Value {
        json!({
            "id": "jane.grid-tools",
            "name": "Grid Tools",
            "version": "1.2.0",
            "minAppVersion": "0.0.1",
            "api": 1,
            "author": "Jane Doe",
            "authorUrl": "https://example.com/jane",
            "repo": "jane/procraft-grid-tools",
            "description": "Adds grid layers, and a panel to set their spacing."
        })
    }

    fn read(value: &Value) -> Result<Manifest, Refusal> {
        read_manifest(value.to_string().as_bytes(), Vec::new())
    }

    fn with(field: &str, value: Value) -> Result<Manifest, Refusal> {
        let mut m = manifest_json();
        m[field] = value;
        read(&m)
    }

    fn without(field: &str) -> Result<Manifest, Refusal> {
        let mut m = manifest_json();
        m.as_object_mut().unwrap().remove(field);
        read(&m)
    }

    #[test]
    fn a_manifest_reads_as_code_and_nothing_else() {
        let m = read(&manifest_json()).unwrap();
        assert_eq!((m.id.as_str(), m.name.as_str(), m.version.as_str()), ("jane.grid-tools", "Grid Tools", "1.2.0"));
        assert_eq!(m.api, 1);
        assert_eq!(m.holds, [PluginPart::Hooks]);
        assert!(m.hooks.is_empty() && m.controls.is_empty() && m.actions.is_empty() && m.permissions.is_empty());
        assert_eq!(m.publisher, "Jane Doe");
        assert_eq!(m.min_app.as_deref(), Some("0.0.1"));
        assert_eq!(m.author_url.as_deref(), Some("https://example.com/jane"));
        assert_eq!(m.repo.as_deref(), Some("jane/procraft-grid-tools"));
        assert!(!m.experimental);
    }

    #[test]
    fn what_a_later_app_adds_to_a_manifest_is_passed_over() {
        let mut m = manifest_json();
        m["fundingUrl"] = json!("https://example.com/support");
        m["somethingNew"] = json!({ "any": [1, 2] });
        assert_eq!(read(&m).unwrap().funding_url.as_deref(), Some("https://example.com/support"));
        // the optional fields may go
        for field in ["authorUrl", "repo"] {
            assert!(without(field).is_ok(), "{field}");
        }
    }

    #[test]
    fn a_manifest_missing_what_it_must_say_or_saying_it_wrongly_is_refused() {
        for field in ["id", "name", "version", "minAppVersion", "api", "author", "description"] {
            assert_eq!(without(field).unwrap_err(), Refusal::Described, "{field}");
        }
        let wrong = [
            ("id", json!("nodots")),
            ("id", json!("Jane.Grid")),
            ("id", json!("procraft.grid")),
            ("id", json!("jane.grid.stopped")),
            ("version", json!("1.2")),
            ("version", json!("1.2.0-beta")),
            ("minAppVersion", json!("soon")),
            ("api", json!(0)),
            ("api", json!("1")),
            ("name", json!(" ")),
            ("name", json!("a\u{202e}b")),
            ("author", json!("")),
            ("description", json!("x".repeat(201))),
            ("authorUrl", json!("javascript:alert(1)")),
            ("authorUrl", json!("https://")),
            ("repo", json!("jane")),
            ("repo", json!("jane/grid/tools")),
            ("repo", json!("jane/gr id")),
        ];
        for (field, value) in wrong {
            assert_eq!(with(field, value.clone()).unwrap_err(), Refusal::Described, "{field}: {value}");
        }
        // a field given twice says two things to two readers
        let text = manifest_json().to_string().replacen('{', r#"{"id": "other.one","#, 1);
        assert_eq!(read_manifest(text.as_bytes(), Vec::new()).unwrap_err(), Refusal::Described);
        assert_eq!(read_manifest(b"not json", Vec::new()).unwrap_err(), Refusal::Described);
    }

    #[test]
    fn a_manifest_needing_a_newer_app_or_interface_says_so() {
        assert_eq!(with("api", json!(API + 1)).unwrap_err(), Refusal::Newer);
        assert_eq!(with("minAppVersion", json!("999.0.0")).unwrap_err(), Refusal::Newer);
        // this app's own version runs it
        let app = APP_VERSION.split('-').next().unwrap();
        assert!(with("minAppVersion", json!(app)).is_ok(), "{APP_VERSION}");
    }

    #[test]
    fn web_addresses_and_repositories_are_plain() {
        assert!(web_address("https://example.com") && web_address("http://a.b/c?d=e"));
        assert!(!web_address("ftp://example.com") && !web_address("https://exa mple.com"));
        assert!(repository("jane/grid-tools") && repository("Jane_1/grid.tools"));
        assert!(!repository("/grid") && !repository("jane/") && !repository("jane/grid/x"));
    }
}
