//! A plugin file (`.craft-plugin`, a zip) and a kept plugin's folder: the manifest, `plugin.wasm`,
//! and optionally `assets/…`, a readme, a licence and a changelog. The manifest lists no files: as
//! one is kept, the app writes the list itself (`files.json` beside it), so a kept plugin whose files
//! changed on the disk counts as absent.
//!
//! Every file is checked before anything in it is used: its size, how many entries it holds and how
//! far they unpack, plain safe paths, no links or folders posing as files, no entry shrunk past
//! reason (a zip bomb), the list and each entry's own header naming the same files, and the module
//! checked against the interface without running it.

use std::collections::HashSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::abi::Names;
use crate::digest::{Listed, sha256};
use crate::format::App;
use crate::manifest::Manifest;
use crate::text::{safe_path, sha_digits};
use crate::zip::ZipReader;

/// The manifest's name, in a file and in its folder.
pub const MANIFEST: &str = "manifest.json";
/// The module's name.
pub const MODULE: &str = "plugin.wasm";
/// The list of a kept plugin's files, which the app writes as it keeps one.
pub const FILES: &str = "files.json";
/// What a plugin keeps beside its versions in its home: its own files, its settings and what it
/// stores, the folders granted to it and their notes. An update keeps them, and removing the plugin
/// deletes them.
pub const DATA: &str = "data";
pub const STORAGE: &str = "storage.json";
pub const KEPT_BESIDE: [&str; 4] = [DATA, STORAGE, crate::folders::GRANTS_FILE, crate::folders::NOTES_FOLDER];

/// The most bytes of a plugin file, entries it holds, bytes of one entry, of all of them unpacked,
/// and of its manifest.
pub const MOST_FILE: usize = 32 << 20;
pub const MOST_ENTRIES: usize = 256;
pub const MOST_ENTRY: usize = 16 << 20;
pub const MOST_UNPACKED: usize = 64 << 20;
pub const MOST_MANIFEST: usize = 64 << 10;
/// How far an entry may shrink, from how big: more is a bomb (text never gets near it).
const MOST_RATIO: usize = 100;
const RATIO_FROM: usize = 64 << 10;

/// Why a file can't be taken, in plain words for the import screen ([`Refusal::text`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotAPlugin,
    TooBig,
    Unsafe,
    Mismatch,
    Damaged,
    Described,
    Code,
    Newer,
    OtherApp,
    NewerInstalled,
    NotKept,
}

impl Refusal {
    /// What to tell, naming the app (`app.name`).
    pub fn text(self, app: &App) -> String {
        let name = app.name;
        match self {
            Refusal::NotAPlugin => format!("This isn't a {name} plugin."),
            Refusal::TooBig => "This plugin is too big to import.".to_owned(),
            Refusal::Unsafe => "This plugin file isn't safe to open.".to_owned(),
            Refusal::Mismatch => "This plugin's files don't match its list.".to_owned(),
            Refusal::Damaged => "This plugin file is damaged.".to_owned(),
            Refusal::Described => "This plugin describes itself wrongly.".to_owned(),
            Refusal::Code => format!("This plugin's code can't run in {name}."),
            Refusal::Newer => format!("This plugin needs a newer {name}."),
            Refusal::OtherApp => format!("This plugin is made for another app, not {name}."),
            Refusal::NewerInstalled => "A newer version of this plugin is already imported.".to_owned(),
            Refusal::NotKept => "This plugin couldn't be saved.".to_owned(),
        }
    }
}

/// `bytes` opened as a plugin file, every entry checked by what it claims before any is read, so a
/// bomb costs nothing; `also` names entries taken besides plain safe paths (an app's older manifest).
pub fn open<'a>(bytes: &'a [u8], also: &[&str]) -> Result<ZipReader<'a>, Refusal> {
    if bytes.len() > MOST_FILE {
        return Err(Refusal::TooBig);
    }
    let zip = ZipReader::new(bytes).ok_or(Refusal::NotAPlugin)?;
    let mut seen = HashSet::new();
    let (mut count, mut unpacked) = (0_usize, 0_usize);
    for entry in zip.facts() {
        count += 1;
        unpacked = unpacked.saturating_add(entry.size);
        let manifest = entry.name == MANIFEST || also.contains(&entry.name);
        let manifest_too_big = manifest && entry.size > MOST_MANIFEST;
        if count > MOST_ENTRIES || entry.size > MOST_ENTRY || unpacked > MOST_UNPACKED || manifest_too_big {
            return Err(Refusal::TooBig);
        }
        let shrunk = entry.size >= RATIO_FROM && entry.size / entry.compressed.max(1) > MOST_RATIO;
        let path = manifest || safe_path(entry.name);
        if !entry.plain || entry.encrypted || shrunk || !path || !seen.insert(entry.name.to_ascii_lowercase()) {
            return Err(Refusal::Unsafe);
        }
    }
    if !zip.names_agree() {
        return Err(Refusal::Unsafe);
    }
    Ok(zip)
}

/// A plugin file read and checked: its manifest, the manifest's text, every file it holds, and the
/// names its module uses.
#[derive(Clone, Debug)]
pub struct Package {
    pub manifest: Manifest,
    pub text: Vec<u8>,
    pub files: Vec<(String, Vec<u8>)>,
    pub names: Names,
}

/// A plugin file `zip`, already [`open`]ed: its manifest read for `app` and its module checked,
/// nothing run. `older` names an app's older manifest, which a file of this format can't hold.
pub fn read(zip: &ZipReader<'_>, app: &App, older: &[&str]) -> Result<Package, Refusal> {
    let text = zip.read(MANIFEST).ok_or(Refusal::Damaged)?;
    let entries: Vec<String> = zip.names().filter(|n| *n != MANIFEST).map(str::to_owned).collect();
    // the list is the app's to write; and code it must have
    let older_held = entries.iter().any(|n| older.contains(&n.as_str()));
    if older_held || entries.iter().any(|n| n == FILES) || !entries.iter().any(|n| n == MODULE) {
        return Err(Refusal::Described);
    }
    let mut files = Vec::with_capacity(entries.len());
    let mut listed = Vec::with_capacity(entries.len());
    let mut names = None;
    for name in entries {
        let data = zip.read(&name).ok_or(Refusal::Damaged)?;
        if name == MODULE {
            names = (data.len() <= MOST_ENTRY).then(|| crate::abi::can_load(&data)).flatten();
            if names.is_none() {
                return Err(Refusal::Code);
            }
        }
        listed.push(Listed { path: name.clone(), sha256: sha256(&data), size: data.len() });
        files.push((name, data));
    }
    let manifest = crate::manifest::read(&text, listed, app)?;
    let names = names.ok_or(Refusal::Code)?;
    crate::format::runs_in(&manifest.apps, names.family, app)?;
    Ok(Package { manifest, text, files, names })
}

#[derive(Serialize, Deserialize)]
struct ListedFile {
    path: String,
    sha256: String,
    size: usize,
}

/// The list of a kept plugin's `files`, as the app writes it beside them.
pub fn files_list(files: &[Listed]) -> Vec<u8> {
    let listed: Vec<ListedFile> =
        files.iter().map(|f| ListedFile { path: f.path.clone(), sha256: f.sha256.clone(), size: f.size }).collect();
    serde_json::to_vec_pretty(&listed).unwrap_or_default()
}

/// `path`, if it is a plain file of at most `most` bytes.
pub fn read_capped(path: &Path, most: usize) -> Option<Vec<u8>> {
    let facts = std::fs::symlink_metadata(path).ok()?;
    if !facts.is_file() || facts.len() > most as u64 {
        return None;
    }
    std::fs::read(path).ok()
}

/// A kept plugin read and checked: its manifest, the manifest's text and the names its module uses.
#[derive(Clone, Debug)]
pub struct Kept {
    pub manifest: Manifest,
    pub text: Vec<u8>,
    pub names: Names,
}

/// The plugin kept in `folder`, holding `found` (its paths), if all of it is as the list written
/// as it was kept says, it is `id` at `version`, and `app` runs it.
pub fn read_folder(folder: &Path, id: &str, version: &str, found: &[String], app: &App) -> Option<Kept> {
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
    let mut names = None;
    for f in listed {
        let data = read_capped(&folder.join(&f.path), f.size)?;
        if data.len() != f.size || sha256(&data) != f.sha256 {
            return None;
        }
        if f.path == MODULE {
            names = Some(crate::abi::can_load(&data)?);
        }
        files.push(Listed { path: f.path, sha256: f.sha256, size: f.size });
    }
    let manifest = crate::manifest::read(&text, files, app).ok()?;
    let names = names?;
    crate::format::runs_in(&manifest.apps, names.family, app).ok()?;
    (manifest.id == id && manifest.version == version).then_some(Kept { manifest, text, names })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::manifest::tests::{app, manifest_json};
    use crate::zip::pack;

    fn plugin(family: &str, manifest: &serde_json::Value, more: &[(&str, &[u8])]) -> Vec<u8> {
        let module = crate::abi::tests::module(family, "");
        let text = manifest.to_string();
        let mut entries: Vec<(&str, &[u8])> = vec![(MANIFEST, text.as_bytes()), (MODULE, &module)];
        entries.extend_from_slice(more);
        pack(&entries)
    }

    fn read_bytes(bytes: &[u8], app: &App) -> Result<Package, Refusal> {
        read(&open(bytes, &[])?, app, &[])
    }

    #[test]
    fn a_plugin_file_reads_with_its_files_and_the_names_its_module_uses() {
        let bytes = plugin("procraft", &manifest_json(), &[("assets/panel.html", b"<p>hi</p>")]);
        let package = read_bytes(&bytes, &app()).unwrap();
        assert_eq!(package.manifest.id, "jane.grid-tools");
        assert_eq!(package.names.family, "procraft");
        let paths: Vec<&str> = package.manifest.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, [MODULE, "assets/panel.html"]);
        assert_eq!(package.files.len(), 2);
    }

    #[test]
    fn a_file_for_another_app_or_holding_what_it_mustn_t_is_refused() {
        let tooncraft = App::new("tooncraft", "ToonCraft", "0.3.0");
        let bytes = plugin("procraft", &manifest_json(), &[]);
        assert_eq!(read_bytes(&bytes, &tooncraft).unwrap_err(), Refusal::OtherApp);
        let mut both = manifest_json();
        both["apps"] = json!({ "procraft": "0.0.1", "tooncraft": "0.3.0" });
        assert!(read_bytes(&plugin("procraft", &both, &[]), &tooncraft).is_ok());
        assert!(read_bytes(&plugin("craft", &manifest_json(), &[]), &tooncraft).is_ok());
        // the list is the app's; code it must have, that loads
        assert_eq!(
            read_bytes(&plugin("craft", &manifest_json(), &[(FILES, b"[]")]), &app()).unwrap_err(),
            Refusal::Described
        );
        let no_code = pack(&[(MANIFEST, manifest_json().to_string().as_bytes())]);
        assert_eq!(read_bytes(&no_code, &app()).unwrap_err(), Refusal::Described);
        let bad_code = pack(&[(MANIFEST, manifest_json().to_string().as_bytes()), (MODULE, b"\0asm junk")]);
        assert_eq!(read_bytes(&bad_code, &app()).unwrap_err(), Refusal::Code);
        // an app's older manifest beside it
        let older = plugin("craft", &manifest_json(), &[("plugin.json", b"{}")]);
        assert_eq!(
            read(&open(&older, &["plugin.json"]).unwrap(), &app(), &["plugin.json"]).unwrap_err(),
            Refusal::Described
        );
    }

    #[test]
    fn unsafe_files_are_refused_before_anything_is_read() {
        assert_eq!(open(b"not a zip", &[]).err(), Some(Refusal::NotAPlugin));
        assert_eq!(open(&vec![0; MOST_FILE + 1], &[]).err(), Some(Refusal::TooBig));
        let many: Vec<(String, &[u8])> = (0..=MOST_ENTRIES).map(|i| (format!("f{i}.txt"), &b"x"[..])).collect();
        let many: Vec<(&str, &[u8])> = many.iter().map(|(n, d)| (n.as_str(), *d)).collect();
        assert_eq!(open(&pack(&many), &[]).err(), Some(Refusal::TooBig));
        for name in ["../x", "/abs", "a\\b", ".hidden", "dir/"] {
            assert_eq!(open(&pack(&[(name, b"x")]), &[]).err(), Some(Refusal::Unsafe), "{name}");
        }
        // twice, by case
        assert_eq!(open(&pack(&[("a.txt", b"x"), ("A.txt", b"y")]), &[]).err(), Some(Refusal::Unsafe));
        // a bomb
        let zeros = vec![0_u8; 8 << 20];
        assert_eq!(open(&pack(&[("z.bin", &zeros)]), &[]).err(), Some(Refusal::Unsafe));
        let big = vec![b'{'; MOST_MANIFEST + 1];
        assert_eq!(open(&pack(&[(MANIFEST, &big)]), &[]).err(), Some(Refusal::TooBig));
    }

    #[test]
    fn a_kept_folder_reads_only_as_its_list_says() {
        let dir = std::env::temp_dir().join(format!("craft-host-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bytes = plugin("procraft", &manifest_json(), &[("assets/a.txt", b"a")]);
        let package = read_bytes(&bytes, &app()).unwrap();
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join(MANIFEST), &package.text).unwrap();
        std::fs::write(dir.join(FILES), files_list(&package.manifest.files)).unwrap();
        for (name, data) in &package.files {
            std::fs::write(dir.join(name), data).unwrap();
        }
        let found: Vec<String> = [MANIFEST, FILES, MODULE, "assets/a.txt"].map(str::to_owned).to_vec();
        let kept = read_folder(&dir, "jane.grid-tools", "1.2.0", &found, &app()).unwrap();
        assert_eq!(
            (kept.manifest.digest, kept.names, kept.text),
            (package.manifest.digest, package.names, package.text)
        );
        assert!(read_folder(&dir, "jane.grid-tools", "1.2.1", &found, &app()).is_none());
        // a file changed on the disk
        std::fs::write(dir.join("assets/a.txt"), b"b").unwrap();
        assert!(read_folder(&dir, "jane.grid-tools", "1.2.0", &found, &app()).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refusals_name_the_app() {
        let app = App::new("tooncraft", "ToonCraft", "0.3.0");
        assert_eq!(Refusal::Newer.text(&app), "This plugin needs a newer ToonCraft.");
        assert_eq!(Refusal::OtherApp.text(&app), "This plugin is made for another app, not ToonCraft.");
    }
}
