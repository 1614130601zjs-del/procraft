//! Trust: plugins have full trust, like the app itself. What keeps people safe is knowing which
//! plugins are the app's own (by what their file holds, nothing else), Restricted mode (on by
//! default: only the app's own plugins run) and safe mode (after the app ended while plugins ran in
//! the foreground, the next start asks before starting them again).
//!
//! What is written down lives in the folder plugins are kept in: `restricted` ("on" or "off") and
//! `live` (the ids running in the foreground, a line each).

use std::collections::HashMap;
use std::path::Path;

use crate::app::Storage;
use crate::format::App;
use crate::package::read_capped;
use crate::text::{listed_words, valid_id};

/// Where Restricted mode and the running plugins are written, in the plugins' folder.
pub const RESTRICTED_FILE: &str = "restricted";
pub const LIVE_FILE: &str = "live";

/// The digest of the app's own file of each plugin it comes with, by id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shipped(pub HashMap<String, String>);

impl Shipped {
    /// Whether a file of plugin `id` holding `digest` is the app's own file of it.
    pub fn apps_own(&self, id: &str, digest: Option<&str>) -> bool {
        matches!((self.0.get(id), digest), (Some(own), Some(digest)) if !own.is_empty() && own == digest)
    }

    /// Whether plugin `id`, kept from a file holding `digest`, is from outside the app: whatever its
    /// id or where it came from.
    pub fn community(&self, id: &str, digest: Option<&str>) -> bool {
        !self.apps_own(id, digest)
    }
}

/// Restricted mode as written down in `store`; none if it never was.
pub fn read_restricted(store: &Path) -> Option<bool> {
    let text = read_capped(&store.join(RESTRICTED_FILE), 16)?;
    match String::from_utf8_lossy(&text).trim() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// Restricted mode written down in `store`, whole, so a start never finds it half written.
pub fn write_restricted(storage: &dyn Storage, store: &Path, on: bool) -> std::io::Result<()> {
    storage.write_whole(&store.join(RESTRICTED_FILE), if on { b"on" } else { b"off" })
}

/// Restricted mode as an app comes to it the first time: on, unless plugins from outside the app
/// were kept before (they go on as they were).
pub fn restricted_at_first(any_community: bool) -> bool {
    !any_community
}

/// The plugins noted as running in the foreground when the app last ended, as `store` has them.
pub fn read_live(store: &Path) -> Vec<String> {
    let text = read_capped(&store.join(LIVE_FILE), 64 << 10).unwrap_or_default();
    let ids = String::from_utf8_lossy(&text).lines().map(str::trim).map(str::to_owned).collect::<Vec<_>>();
    ids.into_iter().filter(|id| valid_id(id)).collect()
}

/// Safe mode's state: the plugins held off until the app asks about them, whether the app is in
/// the foreground, and what the note in the folder says now.
#[derive(Debug, Default)]
pub struct SafeMode {
    pub offer: Option<Vec<String>>,
    pub foreground: bool,
    pub noted: Vec<String>,
}

impl SafeMode {
    /// As a start finds it: the plugins noted as running (`live`, as the note says now) that are on
    /// now are held until the app asks about them.
    pub fn at_start(live: Vec<String>, on: impl Fn(&str) -> bool) -> SafeMode {
        let held: Vec<String> = live.iter().filter(|id| on(id)).cloned().collect();
        SafeMode { offer: (!held.is_empty()).then_some(held), foreground: false, noted: live }
    }

    /// Whether plugin `id` waits for the app to ask about safe mode.
    pub fn holds(&self, id: &str) -> bool {
        self.offer.as_ref().is_some_and(|ids| ids.iter().any(|held| held == id))
    }

    /// The note of the plugins `running`, written down in `store` again if it changed: none while
    /// the app is in the background or a question about it is waiting.
    pub fn note(&mut self, storage: &dyn Storage, store: &Path, running: Vec<String>) -> std::io::Result<()> {
        if self.offer.is_some() {
            return Ok(());
        }
        let noted = if self.foreground { running } else { Vec::new() };
        if noted == self.noted {
            return Ok(());
        }
        let path = store.join(LIVE_FILE);
        if noted.is_empty() {
            std::fs::remove_file(&path)
                .or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })?;
        } else {
            storage.write(&path, noted.join("\n").as_bytes())?;
        }
        self.noted = noted;
        Ok(())
    }
}

/// What safe mode asks, naming the plugins held (`names`) in `app`.
pub fn safe_mode_question(app: &App, names: &[String]) -> String {
    format!(
        "{} closed unexpectedly while these plugins were on: {}. Start with them turned off? You can turn each on again on the Plugins page.",
        app.name,
        listed_words(names, "some plugins")
    )
}

/// What a plugin from outside the app says while Restricted mode keeps it off.
pub const RESTRICTED_NOTE: &str = "Restricted mode is on, so plugins from outside the app don't run. Turn it off at the top of this page to use this one.";

/// What turning Restricted mode off asks first.
pub fn full_access_warning(app: &App) -> String {
    format!(
        "Plugins can do anything {} can do, including reading and changing your {} and using the internet. Only turn on plugins from people you trust.",
        app.name, app.documents
    )
}

/// What a plugin's card says of the trust it has.
pub fn full_access_sentence(app: &App) -> String {
    format!(
        "This plugin can do anything {} can do, including reading and changing your {}, reading and writing its own files and using the internet. Only turn it on if you trust who made it.",
        app.name, app.documents
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::FileStorage;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("craft-host-trust-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_app_s_own_plugin_is_known_by_what_its_file_holds_and_nothing_else() {
        let shipped = Shipped([("app.brushes".to_owned(), "aa".to_owned())].into());
        assert!(shipped.apps_own("app.brushes", Some("aa")));
        assert!(shipped.community("app.brushes", Some("ab")));
        assert!(shipped.community("app.brushes", None));
        assert!(shipped.community("jane.brushes", Some("aa")));
        assert!(Shipped([("x.y".to_owned(), String::new())].into()).community("x.y", Some("")));
    }

    #[test]
    fn restricted_mode_reads_only_on_and_off_and_is_written_whole() {
        let dir = folder("restricted");
        assert_eq!(read_restricted(&dir), None);
        write_restricted(&FileStorage, &dir, false).unwrap();
        assert_eq!(read_restricted(&dir), Some(false));
        write_restricted(&FileStorage, &dir, true).unwrap();
        assert_eq!(read_restricted(&dir), Some(true));
        std::fs::write(dir.join(RESTRICTED_FILE), "maybe").unwrap();
        assert_eq!(read_restricted(&dir), None);
        // nothing left beside it
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        assert!(restricted_at_first(false) && !restricted_at_first(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn safe_mode_holds_what_ran_as_the_app_ended_and_notes_only_in_the_foreground() {
        let dir = folder("live");
        let mut safe = SafeMode::default();
        safe.note(&FileStorage, &dir, vec!["a.b".into()]).unwrap();
        assert!(read_live(&dir).is_empty(), "in the background, nothing is noted");
        safe.foreground = true;
        safe.note(&FileStorage, &dir, vec!["a.b".into(), "c.d".into()]).unwrap();
        assert_eq!(read_live(&dir), ["a.b", "c.d"]);
        // the next start: those still on are held until asked
        let next = SafeMode::at_start(read_live(&dir), |id| id == "c.d");
        assert!(next.holds("c.d") && !next.holds("a.b"));
        let mut asked = next;
        asked.foreground = true;
        asked.note(&FileStorage, &dir, Vec::new()).unwrap();
        assert_eq!(read_live(&dir), ["a.b", "c.d"], "while asking, the note stays");
        asked.offer = None;
        asked.note(&FileStorage, &dir, Vec::new()).unwrap();
        assert!(!dir.join(LIVE_FILE).exists());
        assert!(SafeMode::at_start(Vec::new(), |_| true).offer.is_none());
        let app = App::new("procraft", "ProCraft", "0.0.8");
        let question = safe_mode_question(&app, &["Grid".to_owned(), "Dots".to_owned()]);
        assert!(question.starts_with("ProCraft closed unexpectedly while these plugins were on: Grid and Dots."));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn trust_is_told_in_the_app_s_own_words_for_its_documents() {
        let pro = App::new("procraft", "ProCraft", "0.0.8");
        assert!(
            full_access_warning(&pro)
                .contains("anything ProCraft can do, including reading and changing your artworks")
        );
        let toon = App::new("tooncraft", "ToonCraft", "0.3.0").calling_documents("projects");
        assert!(
            full_access_sentence(&toon)
                .contains("anything ToonCraft can do, including reading and changing your projects,")
        );
    }
}
