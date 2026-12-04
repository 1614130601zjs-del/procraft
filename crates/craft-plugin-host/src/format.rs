//! One plugin format for every Craft app, the older names each app gave it read as the same, for
//! good:
//!
//! - the file: `.craft-plugin` (a zip); `.procraft-plugin` and `.tooncraft-plugin` are the same;
//! - the interface a module imports: `craft@1`; `procraft@1` and `tooncraft@1` are its other names,
//!   linked to the same functions; and the exports a module gives (`craft_start`, `procraft_start`,
//!   `tooncraft_start`, …), one prefix a module;
//! - the apps it runs in: the manifest's `apps` (`{ "procraft": "0.0.8", "tooncraft": "0.3.0" }`,
//!   the oldest version of each). A file without `apps` runs where it always did: in the app whose
//!   name its module uses (`procraft@1` in ProCraft), or with the neutral names in any app.

use std::collections::BTreeMap;

/// The plugin file's extension, and every name it is read under.
pub const EXTENSION: &str = "craft-plugin";
pub const EXTENSIONS: [&str; 3] = ["craft-plugin", "procraft-plugin", "tooncraft-plugin"];

/// The names of the format: the neutral one first, then each app's own (its id).
pub const FAMILIES: [&str; 3] = ["craft", "procraft", "tooncraft"];

/// Whether `name` (a file's name or path) is a plugin file's, by its extension.
pub fn is_plugin_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    EXTENSIONS.iter().any(|ext| lower.strip_suffix(ext).is_some_and(|stem| stem.ends_with('.') && stem.len() > 1))
}

/// The interface module `family` names for version `version`: `craft@1`, `procraft@1`, …
pub fn interface(family: &str, version: u32) -> String {
    format!("{family}@{version}")
}

/// An app the plugins run in: its id (as `apps` names it and `app.info` tells), its name in words,
/// its version, and what it calls its documents (in the words plugins' trust is told in).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub id: &'static str,
    pub name: &'static str,
    pub version: String,
    pub documents: &'static str,
}

impl App {
    /// The app, its documents called artworks ([`App::calling_documents`] for another word).
    pub fn new(id: &'static str, name: &'static str, version: impl Into<String>) -> App {
        App { id, name, version: version.into(), documents: "artworks" }
    }

    /// The same, its documents called `documents` (plural, lower case: `projects`).
    pub fn calling_documents(self, documents: &'static str) -> App {
        App { documents, ..self }
    }

    /// The ids no plugin may take: those starting with any family's name, as the apps' own.
    pub fn own_id(id: &str) -> bool {
        FAMILIES.iter().any(|family| id.strip_prefix(family).is_some_and(|rest| rest.starts_with('.')))
    }
}

/// Whether an app id is one `apps` may name: lowercase letters and digits, as the families are.
pub fn valid_app_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

/// Where a plugin runs: whether `app` runs a plugin naming `apps` (empty: it named none) whose
/// module uses `family`'s names.
pub fn runs_in(apps: &BTreeMap<String, String>, family: &str, app: &App) -> Result<(), crate::package::Refusal> {
    use crate::package::Refusal;
    if apps.is_empty() {
        // as it always did: its own app's, or anyone's with the neutral names
        return if family == FAMILIES[0] || family == app.id { Ok(()) } else { Err(Refusal::OtherApp) };
    }
    let needs = apps.get(app.id).ok_or(Refusal::OtherApp)?;
    let needs = crate::text::version_parts(needs).ok_or(Refusal::Described)?;
    match crate::text::version_parts(&app.version) {
        Some(version) if needs > version => Err(Refusal::Newer),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::Refusal;

    #[test]
    fn every_name_of_the_file_is_read_as_one() {
        for name in ["a.craft-plugin", "dir/A.PROCRAFT-PLUGIN", "b.tooncraft-plugin"] {
            assert!(is_plugin_file(name), "{name}");
        }
        for name in ["craft-plugin", ".craft-plugin", "a.zip", "a.craft-plugins", "a-craft-plugin"] {
            assert!(!is_plugin_file(name), "{name}");
        }
        assert_eq!(interface("craft", 1), "craft@1");
    }

    #[test]
    fn a_plugin_runs_in_the_apps_it_names_from_the_version_it_names() {
        let procraft = App::new("procraft", "ProCraft", "0.0.8-beta");
        let tooncraft = App::new("tooncraft", "ToonCraft", "0.3.0");
        let apps: BTreeMap<String, String> =
            [("procraft".to_owned(), "0.0.8".to_owned()), ("tooncraft".to_owned(), "0.4.0".to_owned())].into();
        assert_eq!(runs_in(&apps, "craft", &procraft), Ok(()));
        assert_eq!(runs_in(&apps, "procraft", &procraft), Ok(()));
        assert_eq!(runs_in(&apps, "craft", &tooncraft), Err(Refusal::Newer));
        let only: BTreeMap<String, String> = [("tooncraft".to_owned(), "0.1.0".to_owned())].into();
        assert_eq!(runs_in(&only, "craft", &procraft), Err(Refusal::OtherApp));
        assert_eq!(runs_in(&only, "procraft", &tooncraft), Ok(()));
    }

    #[test]
    fn a_plugin_naming_no_apps_runs_where_it_always_did() {
        let procraft = App::new("procraft", "ProCraft", "0.0.8");
        let tooncraft = App::new("tooncraft", "ToonCraft", "0.3.0");
        let none = BTreeMap::new();
        assert_eq!(runs_in(&none, "procraft", &procraft), Ok(()));
        assert_eq!(runs_in(&none, "procraft", &tooncraft), Err(Refusal::OtherApp));
        assert_eq!(runs_in(&none, "tooncraft", &tooncraft), Ok(()));
        assert_eq!(runs_in(&none, "craft", &tooncraft), Ok(()));
        assert!(App::own_id("procraft.grid") && App::own_id("craft.x") && App::own_id("tooncraft.y"));
        assert!(!App::own_id("crafty.x") && !App::own_id("jane.procraft"));
    }
}
