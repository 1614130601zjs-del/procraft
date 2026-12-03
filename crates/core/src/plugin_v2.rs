//! Version 2 plugins' files (`docs/plugins/v2.md`): a `.procraft-plugin` zip holding `manifest.json`,
//! `plugin.wasm` built against `procraft@1`, and optionally `assets/…` and a readme. Unlike version
//! 1's, the manifest lists no files: as one is kept, the app writes the list itself (`files.json`
//! beside it), so a kept plugin whose files changed on the disk counts as absent, as version 1's do.
//!
//! A version 2 plugin becomes the same [`Manifest`] version 1's do, holding code and nothing else
//! (its commands, menu items and settings come at run time), with [`Manifest::api`] saying which
//! interface its code is built against. Everything that keeps, lists, turns on and removes plugins
//! goes on as it is.

use std::collections::HashSet;
use std::path::Path;

use procraft_engine::zip::ZipReader;
use serde::{Deserialize, Serialize};

use crate::plugin_file::{
    self, Listed, MOST_ENTRY, MOST_MANIFEST, Manifest, OWN_PREFIX, Package, Refusal, Shape, read_capped, safe_path,
    sha_digits, sha256, shows_plainly, valid_id, valid_version, version_parts,
};
use crate::plugin_run::MODULE;
use crate::plugins::PluginPart;

/// The manifest's name in a version 2 plugin, and in its folder.
pub(crate) const MANIFEST: &str = "manifest.json";
/// The list of a kept plugin's files, which the app writes as it keeps one.
pub(crate) const FILES: &str = "files.json";
/// What a version 2 plugin keeps beside its versions in its home: its own files, and its settings
/// and what it stores. An update keeps them, and removing the plugin deletes them.
pub(crate) const DATA: &str = "data";
pub(crate) const STORAGE: &str = "storage.json";
pub(crate) const KEPT_BESIDE: [&str; 2] = [DATA, STORAGE];
/// The newest plugin interface this app gives: `procraft@1`. Every older one stays.
pub(crate) const API: u32 = 1;
/// The most bytes of a module.
pub(crate) const MOST_MODULE: usize = MOST_ENTRY;
/// The app's version, which a plugin's `minAppVersion` is held to.
pub(crate) const APP_VERSION: &str = env!("PROCRAFT_VERSION");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawManifest {
    id: String,
    name: String,
    version: String,
    min_app_version: String,
    api: u32,
    author: String,
    description: String,
    #[serde(default)]
    author_url: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    funding_url: Option<String>,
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
        "permissions": [],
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

/// A web address a manifest gives: http or https, plain, at most 200 characters.
fn web_address(url: &str) -> bool {
    let after = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
    after.is_some_and(|rest| !rest.is_empty())
        && url.len() <= 200
        && shows_plainly(url, 200)
        && !url.chars().any(char::is_whitespace)
}

/// A GitHub repository as `owner/name`.
fn repository(repo: &str) -> bool {
    let plain = |part: &str| {
        !part.is_empty() && part.len() <= 100 && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    let mut parts = repo.split('/');
    matches!((parts.next(), parts.next(), parts.next()), (Some(owner), Some(name), None) if plain(owner) && plain(name))
}

/// `text` as a version 2 manifest, if it holds up and this app can run what it describes; its files
/// are `files`.
pub(crate) fn read_manifest(text: &[u8], files: Vec<Listed>) -> Result<Manifest, Refusal> {
    if text.len() > MOST_MANIFEST {
        return Err(Refusal::TooBig);
    }
    let raw: RawManifest = serde_json::from_slice(text).map_err(|_| Refusal::Described)?;
    let named = |text: &str, most: usize| !text.trim().is_empty() && shows_plainly(text, most);
    if !valid_id(&raw.id) || raw.id.starts_with(OWN_PREFIX) || !valid_version(&raw.version) {
        return Err(Refusal::Described);
    }
    if !named(&raw.name, 60) || !named(&raw.author, 60) || !named(&raw.description, 200) {
        return Err(Refusal::Described);
    }
    let addresses = [&raw.author_url, &raw.funding_url];
    if addresses.iter().any(|url| url.as_deref().is_some_and(|url| !web_address(url))) {
        return Err(Refusal::Described);
    }
    if raw.repo.as_deref().is_some_and(|repo| !repository(repo)) {
        return Err(Refusal::Described);
    }
    // what it needs: an interface this app has, and an app at least this one
    let needs = version_parts(&raw.min_app_version).ok_or(Refusal::Described)?;
    if raw.api == 0 {
        return Err(Refusal::Described);
    }
    if raw.api > API || version_parts(APP_VERSION).is_some_and(|app| needs > app) {
        return Err(Refusal::Newer);
    }
    let card = card_of(text, &files)?;
    let digest = plugin_file::content_digest(text, Some(&files));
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
        id: raw.id,
        name: raw.name,
        holds,
        version: raw.version,
        publisher: raw.author,
        description: raw.description,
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
        files,
        api: raw.api,
        min_app: Some(raw.min_app_version),
        author_url: raw.author_url,
        repo: raw.repo,
        funding_url: raw.funding_url,
    })
}

/// A version 2 plugin file, its entries already checked for what they claim (sizes, paths, how far
/// they shrink): its manifest read and its module checked, nothing run.
pub(crate) fn read_package(zip: &ZipReader<'_>) -> Result<Package, Refusal> {
    let text = zip.read(MANIFEST).ok_or(Refusal::Damaged)?;
    let names: Vec<String> = zip.names().filter(|n| *n != MANIFEST).map(str::to_owned).collect();
    // the list is the app's to write; and code it must have
    if names.iter().any(|n| n == FILES || n == plugin_file::MANIFEST) || !names.iter().any(|n| n == MODULE) {
        return Err(Refusal::Described);
    }
    let mut files = Vec::with_capacity(names.len());
    let mut listed = Vec::with_capacity(names.len());
    for name in names {
        let data = zip.read(&name).ok_or(Refusal::Damaged)?;
        if name == MODULE && (data.len() > MOST_MODULE || !crate::plugin_host::can_load(&data)) {
            return Err(Refusal::Code);
        }
        listed.push(Listed { path: name.clone(), sha256: sha256(&data), size: data.len() });
        files.push((name, data));
    }
    let manifest = read_manifest(&text, listed)?;
    Ok(Package { manifest, text, files })
}

#[derive(Serialize, Deserialize)]
struct ListedFile {
    path: String,
    sha256: String,
    size: usize,
}

/// The list of a kept plugin's `files`, as the app writes it beside them.
pub(crate) fn files_list(files: &[Listed]) -> Vec<u8> {
    let listed: Vec<ListedFile> =
        files.iter().map(|f| ListedFile { path: f.path.clone(), sha256: f.sha256.clone(), size: f.size }).collect();
    serde_json::to_vec_pretty(&listed).unwrap_or_default()
}

/// The version 2 plugin kept in `folder`, holding `found` (its paths), if all of it is as the list
/// written as it was kept says, and it is `id` at `version`.
pub(crate) fn read_folder(folder: &Path, id: &str, version: &str, found: &[String]) -> Option<Manifest> {
    let text = read_capped(&folder.join(MANIFEST), MOST_MANIFEST)?;
    let list = read_capped(&folder.join(FILES), MOST_MANIFEST)?;
    let listed: Vec<ListedFile> = serde_json::from_slice(&list).ok()?;
    // exactly what is listed, besides the manifest and the list
    let mut paths = HashSet::new();
    let fits = listed.iter().all(|f| safe_path(&f.path) && sha_digits(&f.sha256) && paths.insert(f.path.clone()));
    if !fits
        || found.len() != listed.len() + 2
        || !found.iter().all(|f| f == MANIFEST || f == FILES || paths.contains(f))
    {
        return None;
    }
    let mut files = Vec::with_capacity(listed.len());
    for f in listed {
        let data = read_capped(&folder.join(&f.path), f.size)?;
        if data.len() != f.size || sha256(&data) != f.sha256 {
            return None;
        }
        if f.path == MODULE && !crate::plugin_host::can_load(&data) {
            return None;
        }
        files.push(Listed { path: f.path, sha256: f.sha256, size: f.size });
    }
    let manifest = read_manifest(&text, files).ok()?;
    (manifest.id == id && manifest.version == version).then_some(manifest)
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
