//! A plugin's manifest (`manifest.json`, `docs/plugins/v2.md`): what it is, who made it, the
//! interface its code is built against and the apps it runs in. What an app reads beyond these (a
//! card of controls and actions, settings rows) it reads from the manifest's text itself; fields a
//! later app adds are passed over.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::digest::{Listed, content_digest};
use crate::format::{App, valid_app_id};
use crate::package::{MOST_MANIFEST, Refusal};
use crate::text::{repository, shows_plainly, valid_id, valid_version, version_parts, web_address};

/// What a plugin says it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    /// The oldest version of its packing app it runs on, for a file naming no `apps`.
    pub min_app_version: Option<String>,
    /// The interface its code is built against.
    pub api: u32,
    pub author: String,
    pub description: String,
    pub author_url: Option<String>,
    pub repo: Option<String>,
    pub funding_url: Option<String>,
    /// The apps it runs in, each with the oldest version of it it runs on; empty: it names none
    /// (see [`crate::format::runs_in`]).
    pub apps: BTreeMap<String, String>,
    /// Its settings as `ui.settings` takes them (rows of switch, slider and colour): what its card
    /// shows before it first runs.
    pub settings: Vec<serde_json::Value>,
    /// Its files, as checked.
    pub files: Vec<Listed>,
    /// What its file holds ([`content_digest`]): the app's own plugins are known by it alone.
    pub digest: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Raw {
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    min_app_version: Option<String>,
    api: u32,
    author: String,
    description: String,
    #[serde(default)]
    author_url: Option<String>,
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    funding_url: Option<String>,
    #[serde(default)]
    apps: Option<BTreeMap<String, String>>,
    #[serde(default)]
    settings: Option<Vec<serde_json::Value>>,
}

/// The most apps a manifest names, and settings rows it carries.
const MOST_APPS: usize = 32;
const MOST_SETTINGS: usize = 64;

/// `text` as a manifest, if it holds up and `app` can run what it describes (by its interface and,
/// where it names them, its apps); its files are `files`. Which app's names its module uses is
/// asked after ([`crate::format::runs_in`]).
pub fn read(text: &[u8], files: Vec<Listed>, app: &App) -> Result<Manifest, Refusal> {
    if text.len() > MOST_MANIFEST {
        return Err(Refusal::TooBig);
    }
    let raw: Raw = serde_json::from_slice(text).map_err(|_| Refusal::Described)?;
    let named = |text: &str, most: usize| !text.trim().is_empty() && shows_plainly(text, most);
    if !valid_id(&raw.id) || App::own_id(&raw.id) || !valid_version(&raw.version) {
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
    let apps = raw.apps.unwrap_or_default();
    let apps_hold = apps.len() <= MOST_APPS && apps.iter().all(|(id, v)| valid_app_id(id) && valid_version(v));
    if !apps_hold || raw.settings.as_ref().is_some_and(|rows| rows.len() > MOST_SETTINGS) {
        return Err(Refusal::Described);
    }
    // what it needs: an interface this app has, and an app at least this one (the one its apps
    // name for this app, or, naming none, its minimum)
    let needs = match (&raw.min_app_version, apps.get(app.id)) {
        (_, Some(version)) => version_parts(version),
        (Some(min), None) if apps.is_empty() => version_parts(min),
        (_, None) if !apps.is_empty() => raw.min_app_version.as_deref().map_or(Some([0; 3]), version_parts),
        _ => None,
    }
    .ok_or(Refusal::Described)?;
    if raw.api == 0 {
        return Err(Refusal::Described);
    }
    if raw.api > crate::abi::API || version_parts(&app.version).is_some_and(|version| needs > version) {
        return Err(Refusal::Newer);
    }
    let digest = content_digest(text, Some(&files));
    Ok(Manifest {
        id: raw.id,
        name: raw.name,
        version: raw.version,
        min_app_version: raw.min_app_version,
        api: raw.api,
        author: raw.author,
        description: raw.description,
        author_url: raw.author_url,
        repo: raw.repo,
        funding_url: raw.funding_url,
        apps,
        settings: raw.settings.unwrap_or_default(),
        files,
        digest,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::{Value, json};

    use super::*;

    pub(crate) fn app() -> App {
        App::new("procraft", "ProCraft", "0.0.8-beta")
    }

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
            "repo": "jane/craft-grid-tools",
            "description": "Adds grid layers, and a panel to set their spacing."
        })
    }

    fn read_json(value: &Value) -> Result<Manifest, Refusal> {
        read(value.to_string().as_bytes(), Vec::new(), &app())
    }

    fn with(field: &str, value: Value) -> Result<Manifest, Refusal> {
        let mut m = manifest_json();
        m[field] = value;
        read_json(&m)
    }

    fn without(field: &str) -> Result<Manifest, Refusal> {
        let mut m = manifest_json();
        m.as_object_mut().unwrap().remove(field);
        read_json(&m)
    }

    #[test]
    fn a_manifest_reads_as_written() {
        let m = read_json(&manifest_json()).unwrap();
        assert_eq!((m.id.as_str(), m.name.as_str(), m.version.as_str()), ("jane.grid-tools", "Grid Tools", "1.2.0"));
        assert_eq!((m.api, m.author.as_str(), m.min_app_version.as_deref()), (1, "Jane Doe", Some("0.0.1")));
        assert_eq!(m.author_url.as_deref(), Some("https://example.com/jane"));
        assert_eq!(m.repo.as_deref(), Some("jane/craft-grid-tools"));
        assert!(m.apps.is_empty() && m.settings.is_empty());
        assert_eq!(m.digest, content_digest(manifest_json().to_string().as_bytes(), Some(&[])));
    }

    #[test]
    fn what_a_later_app_adds_is_passed_over_and_the_optional_fields_may_go() {
        let mut m = manifest_json();
        m["fundingUrl"] = json!("https://example.com/support");
        m["somethingNew"] = json!({ "any": [1, 2] });
        m["settings"] = json!([{ "key": "size", "kind": "slider" }]);
        let read = read_json(&m).unwrap();
        assert_eq!(read.funding_url.as_deref(), Some("https://example.com/support"));
        assert_eq!(read.settings.len(), 1);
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
            ("id", json!("craft.grid")),
            ("id", json!("tooncraft.grid")),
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
            ("repo", json!("jane")),
            ("apps", json!({ "Pro Craft": "1.0.0" })),
            ("apps", json!({ "procraft": "soon" })),
            ("apps", json!(["procraft"])),
        ];
        for (field, value) in wrong {
            assert_eq!(with(field, value.clone()).unwrap_err(), Refusal::Described, "{field}: {value}");
        }
        let text = manifest_json().to_string().replacen('{', r#"{"id": "other.one","#, 1);
        assert_eq!(read(text.as_bytes(), Vec::new(), &app()).unwrap_err(), Refusal::Described);
        assert_eq!(read(b"not json", Vec::new(), &app()).unwrap_err(), Refusal::Described);
        assert_eq!(read(&vec![b' '; MOST_MANIFEST + 1], Vec::new(), &app()).unwrap_err(), Refusal::TooBig);
    }

    #[test]
    fn a_manifest_needing_a_newer_app_or_interface_says_so() {
        assert_eq!(with("api", json!(crate::abi::API + 1)).unwrap_err(), Refusal::Newer);
        assert_eq!(with("minAppVersion", json!("999.0.0")).unwrap_err(), Refusal::Newer);
        assert!(with("minAppVersion", json!("0.0.8")).is_ok());
        // the version its apps name for this app counts, its minimum not
        let mut m = manifest_json();
        m["apps"] = json!({ "procraft": "0.0.8", "tooncraft": "9.0.0" });
        m["minAppVersion"] = json!("999.0.0");
        assert_eq!(read_json(&m).unwrap().apps.len(), 2);
        m["apps"] = json!({ "procraft": "0.1.0" });
        assert_eq!(read_json(&m).unwrap_err(), Refusal::Newer);
        // naming apps, it needn't give a minimum
        let mut m = manifest_json();
        m.as_object_mut().unwrap().remove("minAppVersion");
        m["apps"] = json!({ "tooncraft": "0.3.0" });
        assert!(read_json(&m).is_ok());
    }
}
