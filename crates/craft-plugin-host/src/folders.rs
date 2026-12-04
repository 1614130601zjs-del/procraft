//! Folders a person grants a plugin, outside the app (a folder a sync app keeps the same on other
//! devices, say): `files.pick_folder` asks the platform's folder picker, and the folder picked is
//! kept for that plugin as a handle of its own; `files.list/read/write/rename { folder, path }`
//! then reach its files, and nothing else. A handle is the plugin's alone, kept with it, and goes
//! when it is revoked on its card or the plugin is removed.
//!
//! - [`FolderAccess`]: the app's way into a folder at a `location` its picker gave (a document
//!   tree's address on Android, a bookmark on the iPad, a path on the desktop): its files listed, a
//!   file written whole, read out whole, renamed. Nothing takes a file away. [`PlainFolderAccess`]
//!   is the desktop's (and the tests').
//! - [`Grants`]: each plugin's folders, kept in `<plugins>/<id>/folders.json`, written whole, and
//!   where each folder's notes are kept (`files.note`: what the plugin keeps of that folder, which
//!   goes when another folder takes its place).
//! - [`call`]: the `files.*` methods with a `folder`, and `files.copy` between the plugin's own
//!   folder and its granted ones, answered through both.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::app::{Answer, ApiError, PluginPlatform, Storage};

/// A file in a folder: its name, size in bytes, and when it was last changed (milliseconds since
/// 1970).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderEntry {
    pub name: String,
    pub size: u64,
    pub modified_ms: i64,
}

/// Why the app's way into a folder couldn't do something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderError {
    /// The folder can't be reached: it is gone, or the app's permission to it was lost.
    Unreachable(String),
    /// Something else went wrong (a write cut short, no room): the folder is as it was.
    Failed(String),
}

impl FolderError {
    fn to_api(&self) -> ApiError {
        match self {
            FolderError::Unreachable(why) => {
                ApiError::new("unreachable", format!("the folder can't be reached: {why}"))
            }
            FolderError::Failed(why) => ApiError::refused(why.clone()),
        }
    }
}

/// The app's way into the folders picked for plugins, each at a `location` its folder picker gave:
/// only what the system's folders need, and nothing that takes a file away.
pub trait FolderAccess: Send + Sync {
    /// The files directly in the folder, its folders and hidden files left out.
    fn list(&self, location: &str) -> Result<Vec<FolderEntry>, FolderError>;
    /// The local file `from` written into the folder as `name`, whole: beside it first and put in
    /// its place only once all of it is there. The file as it is now.
    fn write_whole(&self, location: &str, name: &str, from: &Path) -> Result<FolderEntry, FolderError>;
    /// The folder's file `name` copied whole to the local file `to`.
    fn read_whole(&self, location: &str, name: &str, to: &Path) -> Result<(), FolderError>;
    /// The folder's file `from` named `to`, never over a file there: the file as it is now.
    fn rename(&self, location: &str, from: &str, to: &str) -> Result<FolderEntry, FolderError>;
}

/// Whether `name` is one file's name in a folder: nothing that reaches out of it, nor hidden.
pub fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':', '\0'])
        && !name.chars().any(char::is_control)
}

/// A folder's files as plain files on the device: the desktop's way into a folder, and the tests'.
pub struct PlainFolderAccess;

impl PlainFolderAccess {
    fn entry(path: &Path) -> Option<FolderEntry> {
        let meta = std::fs::metadata(path).ok()?;
        let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        Some(FolderEntry {
            name: path.file_name()?.to_string_lossy().into_owned(),
            size: meta.len(),
            modified_ms: i64::try_from(modified.as_millis()).unwrap_or(i64::MAX),
        })
    }

    /// `from` copied to `to` whole: beside it first, then moved into its place.
    fn copy_whole(from: &Path, to: &Path) -> Result<(), FolderError> {
        let name = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let beside = to.with_file_name(format!(".{name}.{}.partial", std::process::id()));
        let copied = std::fs::copy(from, &beside).and_then(|_| std::fs::rename(&beside, to));
        copied.map_err(|e| {
            let _ = std::fs::remove_file(&beside);
            FolderError::Failed(e.to_string())
        })
    }

    fn folder(location: &str) -> Result<PathBuf, FolderError> {
        let folder = PathBuf::from(location);
        if folder.is_dir() { Ok(folder) } else { Err(FolderError::Unreachable(format!("{location} isn't there"))) }
    }

    fn named(name: &str) -> Result<(), FolderError> {
        if plain_name(name) { Ok(()) } else { Err(FolderError::Failed(format!("{name} isn't a file's name"))) }
    }
}

impl FolderAccess for PlainFolderAccess {
    fn list(&self, location: &str) -> Result<Vec<FolderEntry>, FolderError> {
        let folder = Self::folder(location)?;
        let entries = std::fs::read_dir(&folder).map_err(|e| FolderError::Unreachable(e.to_string()))?;
        let mut listed: Vec<FolderEntry> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
            .filter_map(|p| Self::entry(&p))
            .collect();
        listed.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(listed)
    }

    fn write_whole(&self, location: &str, name: &str, from: &Path) -> Result<FolderEntry, FolderError> {
        let folder = Self::folder(location)?;
        Self::named(name)?;
        let to = folder.join(name);
        Self::copy_whole(from, &to)?;
        Self::entry(&to).ok_or_else(|| FolderError::Failed(format!("{name} wasn't written")))
    }

    fn read_whole(&self, location: &str, name: &str, to: &Path) -> Result<(), FolderError> {
        let folder = Self::folder(location)?;
        Self::named(name)?;
        Self::copy_whole(&folder.join(name), to)
    }

    fn rename(&self, location: &str, from: &str, to: &str) -> Result<FolderEntry, FolderError> {
        let folder = Self::folder(location)?;
        Self::named(from)?;
        Self::named(to)?;
        let old = folder.join(from);
        if !old.is_file() {
            return Err(FolderError::Failed(format!("{from} isn't there")));
        }
        // never over a file there (names alike but for case are one, as most folders take them)
        let entries = std::fs::read_dir(&folder).map_err(|e| FolderError::Unreachable(e.to_string()))?;
        let taken = entries.filter_map(Result::ok).any(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name != from && name.eq_ignore_ascii_case(to)
        });
        if taken {
            return Err(FolderError::Failed(format!("{to} is there already")));
        }
        let new = folder.join(to);
        std::fs::rename(&old, &new).map_err(|e| FolderError::Failed(e.to_string()))?;
        Self::entry(&new).ok_or_else(|| FolderError::Failed(format!("{to} wasn't found once renamed")))
    }
}

/// The file a plugin's folders are kept in, in its own folder.
pub const GRANTS_FILE: &str = "folders.json";

/// The most folders one plugin may be granted.
pub const MOST_GRANTS: usize = 16;

/// The most bytes one `files.read` or `files.write` of a granted folder moves.
pub const MOST_FILE: usize = 256 << 20;

/// A folder granted: where the picker said it is, and what to call it on the plugin's card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub location: String,
    pub label: String,
}

/// The most bytes of a folder's notes.
pub const MOST_NOTE: usize = 16 << 20;

/// The folder in a plugin's own where the notes of the folders it picked are kept.
pub const NOTES_FOLDER: &str = "folder-notes";

/// A plugin's folders, by their handles (`f1`, `f2`, …), kept in its folder; and where each one's
/// notes are kept. Two are the same if they grant the same folders.
#[derive(Clone, Debug, Default)]
pub struct Grants {
    folders: BTreeMap<String, Grant>,
    /// Where the notes of a folder granted another way are kept, by its handle.
    notes: BTreeMap<String, PathBuf>,
    /// The plugin's own folder, where the notes of those it picked are kept.
    home: Option<PathBuf>,
}

impl PartialEq for Grants {
    fn eq(&self, other: &Grants) -> bool {
        self.folders == other.folders
    }
}

impl Eq for Grants {}

impl Grants {
    /// Plugin `id`'s grants as kept under `store` (none if there are none, or they don't read).
    pub fn read(store: &Path, id: &str) -> Grants {
        let text = std::fs::read_to_string(store.join(id).join(GRANTS_FILE)).unwrap_or_default();
        let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let mut folders = BTreeMap::new();
        if let Some(map) = value.as_object() {
            for (handle, grant) in map.iter().take(MOST_GRANTS) {
                let location = grant.get("location").and_then(Value::as_str);
                let label = grant.get("label").and_then(Value::as_str).unwrap_or_default();
                if let Some(location) = location.filter(|l| !l.is_empty()) {
                    folders.insert(handle.clone(), Grant { location: location.to_owned(), label: label.to_owned() });
                }
            }
        }
        Grants { folders, notes: BTreeMap::new(), home: Some(store.join(id)) }
    }

    /// Kept for plugin `id` under `store`, whole.
    pub fn write(&self, storage: &dyn Storage, store: &Path, id: &str) -> std::io::Result<()> {
        let map: serde_json::Map<String, Value> = self
            .folders
            .iter()
            .map(|(h, g)| (h.clone(), json!({ "location": g.location, "label": g.label })))
            .collect();
        let text = serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_default();
        storage.write_whole(&store.join(id).join(GRANTS_FILE), text.as_bytes())
    }

    /// The folder at `location` granted, called `label`: its handle (the one it had, if it was
    /// granted before); none past [`MOST_GRANTS`].
    pub fn grant(&mut self, location: &str, label: &str) -> Option<String> {
        if let Some((handle, _)) = self.folders.iter().find(|(_, g)| g.location == location) {
            return Some(handle.clone());
        }
        if self.folders.len() >= MOST_GRANTS {
            return None;
        }
        let handle = (1..).map(|n| format!("f{n}")).find(|h| !self.folders.contains_key(h))?;
        self.folders.insert(handle.clone(), Grant { location: location.to_owned(), label: label.to_owned() });
        Some(handle)
    }

    /// Folder `handle` taken back; whether it was granted.
    pub fn revoke(&mut self, handle: &str) -> bool {
        self.folders.remove(handle).is_some()
    }

    /// A folder granted another way, under `handle` of the app's choosing (a folder control on the
    /// plugin's card, by its key), in place of any there.
    pub fn insert(&mut self, handle: &str, grant: Grant) {
        self.folders.insert(handle.to_owned(), grant);
    }

    /// The same, its notes kept at `notes` (where the app keeps what it notes of that folder, gone
    /// when another folder is chosen).
    pub fn insert_noted(&mut self, handle: &str, grant: Grant, notes: PathBuf) {
        self.folders.insert(handle.to_owned(), grant);
        self.notes.insert(handle.to_owned(), notes);
    }

    /// Where folder `handle`'s notes are kept: where the app said, or in the plugin's own folder
    /// for one it picked; none for a folder not granted, or with nowhere to keep them. (Revoking
    /// a folder, the app deletes them too.)
    pub fn notes_path(&self, handle: &str) -> Option<PathBuf> {
        self.folders.get(handle)?;
        if let Some(path) = self.notes.get(handle) {
            return Some(path.clone());
        }
        let home = self.home.as_ref()?;
        crate::text::safe_path(handle).then(|| home.join(NOTES_FOLDER).join(format!("{handle}.json")))
    }

    /// Folder `handle`, if it is granted.
    pub fn get(&self, handle: &str) -> Option<&Grant> {
        self.folders.get(handle)
    }

    /// Every folder granted, by handle.
    pub fn all(&self) -> impl Iterator<Item = (&str, &Grant)> {
        self.folders.iter().map(|(h, g)| (h.as_str(), g))
    }

    /// The grants as `files.folders` answers them.
    pub fn to_json(&self) -> Value {
        Value::Array(self.all().map(|(h, g)| json!({ "folder": h, "label": g.label })).collect())
    }
}

/// What the `files.*` methods with a `folder` need of the app: the plugin's grants, the app's way
/// into folders, a folder of the plugin's own for files on their way in and out, the plugin's own
/// folder (`files.*` without a `folder`: its `data/`), and how files are written whole.
pub struct FolderCall<'a> {
    pub grants: &'a Grants,
    pub access: Option<&'a dyn FolderAccess>,
    pub scratch: &'a Path,
    pub data: Option<&'a Path>,
    pub storage: &'a dyn Storage,
}

fn base64_of(args: &Value) -> Result<Vec<u8>, ApiError> {
    let text = args.get("data").and_then(Value::as_str).ok_or_else(|| ApiError::bad("`data` (base64) is missing"))?;
    crate::text::base64_decode(text).ok_or_else(|| ApiError::bad("`data` isn't base64"))
}

fn named<'v>(args: &'v Value, key: &str) -> Result<&'v str, ApiError> {
    let name = args.get(key).and_then(Value::as_str).ok_or_else(|| ApiError::bad(format!("`{key}` is missing")))?;
    if plain_name(name) {
        Ok(name)
    } else {
        Err(ApiError::bad(format!("`{name}` isn't one file's name in the folder")))
    }
}

fn entry_json(e: &FolderEntry) -> Value {
    json!({ "name": e.name, "size": e.size, "modified": e.modified_ms })
}

/// A file on its way, in the plugin's scratch folder, gone when dropped.
pub struct Passing(PathBuf);

impl Passing {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Passing {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A file on its way, named in `scratch` (made if it isn't there), gone when dropped.
pub fn passing(scratch: &Path) -> Result<Passing, ApiError> {
    std::fs::create_dir_all(scratch).map_err(|e| ApiError::refused(format!("no room for the file: {e}")))?;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(Passing(scratch.join(format!(".passing-{}-{n}", std::process::id()))))
}

/// Where a method's file is: `{ path }` in the plugin's own folder, or `{ folder, path }` in one
/// of its granted folders.
pub enum Place<'a> {
    Own(PathBuf),
    Folder { location: &'a str, name: &'a str, access: &'a dyn FolderAccess },
}

impl<'a> Place<'a> {
    /// The place `args` gives (`folder` and `path`), checked: never out of its folder.
    pub fn of(args: &'a Value, at: &FolderCall<'a>) -> Result<Place<'a>, ApiError> {
        match args.get("folder").and_then(Value::as_str) {
            Some(handle) => {
                let grant = at
                    .grants
                    .get(handle)
                    .ok_or_else(|| ApiError::not_found(format!("no folder `{handle}` granted")))?;
                let access =
                    at.access.ok_or_else(|| ApiError::unsupported("this app can't reach folders outside it"))?;
                Ok(Place::Folder { location: &grant.location, name: named(args, "path")?, access })
            }
            None => {
                let path =
                    args.get("path").and_then(Value::as_str).ok_or_else(|| ApiError::bad("`path` is missing"))?;
                if !crate::text::safe_path(path) {
                    return Err(ApiError::bad("a path is plain names, `/` between them, inside the plugin's folder"));
                }
                let data = at.data.ok_or_else(|| ApiError::unsupported("no plugin folder"))?;
                Ok(Place::Own(data.join(path)))
            }
        }
    }

    /// The file's name, by which its kind is told.
    pub fn name(&self) -> String {
        match self {
            Place::Own(path) => path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            Place::Folder { name, .. } => (*name).to_owned(),
        }
    }

    /// The file, as a local file to read: its own, or one read out whole into `scratch` (gone with
    /// the [`Passing`]).
    pub fn local(&self, scratch: &Path) -> Result<(PathBuf, Option<Passing>), ApiError> {
        match self {
            Place::Own(path) if path.is_file() => Ok((path.clone(), None)),
            Place::Own(_) => Err(ApiError::not_found("no such file")),
            Place::Folder { location, name, access } => {
                let file = passing(scratch)?;
                access.read_whole(location, name, &file.0).map_err(|e| match e {
                    FolderError::Failed(_)
                        if !access.list(location).is_ok_and(|l| l.iter().any(|e| e.name == *name)) =>
                    {
                        ApiError::not_found(format!("no file `{name}` there"))
                    }
                    e => e.to_api(),
                })?;
                Ok((file.0.clone(), Some(file)))
            }
        }
    }

    /// The local file `from` written here, whole: what it is now (`name`, `size`, and in a folder
    /// `modified`; `path` in its own).
    pub fn write_from(&self, from: &Path, storage: &dyn Storage) -> Answer {
        match self {
            Place::Own(path) => {
                let bytes = std::fs::read(from).map_err(|e| ApiError::refused(e.to_string()))?;
                storage
                    .write_whole(path, &bytes)
                    .map_err(|e| ApiError::refused(format!("it couldn't be written: {e}")))?;
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                Ok(json!({ "name": name, "size": bytes.len() }))
            }
            Place::Folder { location, name, access } => {
                let written = access.write_whole(location, name, from).map_err(|e| e.to_api())?;
                Ok(entry_json(&written))
            }
        }
    }
}

/// `files.copy { from, to }`: a file copied whole between the plugin's own folder and its granted
/// ones (each `{ path }` or `{ folder, path }`), never through the plugin's memory.
fn copy(args: &Value, at: &FolderCall<'_>) -> Answer {
    let from = args.get("from").ok_or_else(|| ApiError::bad("`from` is missing"))?;
    let to = args.get("to").ok_or_else(|| ApiError::bad("`to` is missing"))?;
    let (from, to) = (Place::of(from, at)?, Place::of(to, at)?);
    let (local, _passing) = from.local(at.scratch)?;
    to.write_from(&local, at.storage)
}

/// `files.note { folder }`: what the plugin keeps of a granted folder (any JSON, `null` if
/// nothing); `files.set_note { folder, note }` keeps it whole (`null` lets it go). The notes go
/// when another folder takes its place.
fn note(method: &str, args: &Value, at: &FolderCall<'_>) -> Answer {
    let handle = args.get("folder").and_then(Value::as_str).ok_or_else(|| ApiError::bad("`folder` is missing"))?;
    at.grants.get(handle).ok_or_else(|| ApiError::not_found(format!("no folder `{handle}` granted")))?;
    let path = at.grants.notes_path(handle).ok_or_else(|| ApiError::unsupported("no notes are kept of that folder"))?;
    if method == "files.note" {
        let read = std::fs::read(&path).ok().filter(|b| b.len() <= MOST_NOTE);
        let note: Value = read.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
        return Ok(json!({ "note": note }));
    }
    let note = args.get("note").ok_or_else(|| ApiError::bad("`note` is missing"))?;
    if note.is_null() {
        let _ = std::fs::remove_file(&path);
        return Ok(json!({}));
    }
    let bytes = serde_json::to_vec(note).unwrap_or_default();
    if bytes.len() > MOST_NOTE {
        return Err(ApiError::new("too_big", format!("a folder's notes are at most {MOST_NOTE} bytes")));
    }
    at.storage.write_whole(&path, &bytes).map_err(|e| ApiError::refused(format!("it couldn't be kept: {e}")))?;
    Ok(json!({}))
}

/// `files.pick_folder`: the platform's folder picker shown for plugin `plugin`'s request `request`
/// (its number, answered at once as `{ request }`); the folder picked comes back to the plugin later
/// as a `folder_picked` message ([`picked`]). `unsupported` where the app can't show one.
pub fn pick_folder(platform: Option<&dyn PluginPlatform>, plugin: &str, request: u64) -> Answer {
    if !platform.is_some_and(|p| p.pick_folder(plugin, request)) {
        return Err(ApiError::unsupported("this app can't show a folder picker to plugins yet"));
    }
    Ok(json!({ "request": request }))
}

/// The folder at `location` (called `label`) picked for plugin `id`'s request `request`, or none if
/// the picker was cancelled (or the grant couldn't be kept): granted to the plugin, kept in its
/// folder under `store`, and the message the app tells it, `{ "type": "folder_picked", "request",
/// "folder": <handle or null>, "label" }`. A folder granted before keeps its handle.
pub fn picked(storage: &dyn Storage, store: &Path, id: &str, request: u64, picked: Option<(&str, &str)>) -> Value {
    let granted = picked.filter(|(location, _)| !location.is_empty()).and_then(|(location, label)| {
        let mut grants = Grants::read(store, id);
        let handle = grants.grant(location, label)?;
        grants.write(storage, store, id).ok()?;
        Some((handle, label.to_owned()))
    });
    match granted {
        Some((folder, label)) => {
            json!({ "type": "folder_picked", "request": request, "folder": folder, "label": label })
        }
        None => json!({ "type": "folder_picked", "request": request, "folder": null }),
    }
}

/// Folder `handle` taken back from plugin `id` (on its card), with its notes; whether it was
/// granted. The grants left are kept whole.
pub fn revoke(storage: &dyn Storage, store: &Path, id: &str, handle: &str) -> bool {
    let mut grants = Grants::read(store, id);
    let notes = grants.notes_path(handle);
    if !grants.revoke(handle) || grants.write(storage, store, id).is_err() {
        return false;
    }
    if let Some(notes) = notes {
        let _ = std::fs::remove_file(notes);
    }
    true
}

/// Folder `handle` of plugin `id` picked again on its card, at `location` (called `label`): the
/// plugin keeps its handle, now reaching that folder (its permission given again, or another folder
/// in its place). What it noted of another folder goes. Whether it was granted and is kept.
pub fn regrant(storage: &dyn Storage, store: &Path, id: &str, handle: &str, location: &str, label: &str) -> bool {
    let mut grants = Grants::read(store, id);
    let Some(before) = grants.get(handle).cloned() else { return false };
    if location.is_empty() {
        return false;
    }
    let notes = grants.notes_path(handle).filter(|_| before.location != location);
    grants.insert(handle, Grant { location: location.to_owned(), label: label.to_owned() });
    if grants.write(storage, store, id).is_err() {
        return false;
    }
    if let Some(notes) = notes {
        let _ = std::fs::remove_file(notes);
    }
    true
}

/// Method `method` (`files.list`, `files.read`, `files.write`, `files.rename`, `files.note`,
/// `files.set_note`) with `args` naming one of the plugin's granted folders (`folder`): its answer.
/// `files.folders` lists the grants, and `files.copy` copies a file between folders.
pub fn call(method: &str, args: &Value, at: &FolderCall<'_>) -> Answer {
    match method {
        "files.folders" => return Ok(at.grants.to_json()),
        "files.copy" => return copy(args, at),
        "files.note" | "files.set_note" => return note(method, args, at),
        _ => {}
    }
    let handle = args.get("folder").and_then(Value::as_str).ok_or_else(|| ApiError::bad("`folder` is missing"))?;
    let grant = at.grants.get(handle).ok_or_else(|| ApiError::not_found(format!("no folder `{handle}` granted")))?;
    let access = at.access.ok_or_else(|| ApiError::unsupported("this app can't reach folders outside it"))?;
    let location = grant.location.as_str();
    match method {
        "files.list" => {
            let listed = access.list(location).map_err(|e| e.to_api())?;
            Ok(Value::Array(listed.iter().map(entry_json).collect()))
        }
        "files.read" => {
            let name = named(args, "path")?;
            let size = access.list(location).map_err(|e| e.to_api())?.into_iter().find(|e| e.name == name);
            let size = size.ok_or_else(|| ApiError::not_found(format!("no file `{name}` there")))?.size;
            if size > MOST_FILE as u64 {
                return Err(ApiError::new("too_big", format!("`{name}` is over {MOST_FILE} bytes")));
            }
            let file = passing(at.scratch)?;
            access.read_whole(location, name, &file.0).map_err(|e| e.to_api())?;
            let bytes = std::fs::read(&file.0).map_err(|e| ApiError::refused(e.to_string()))?;
            Ok(json!({ "data": crate::text::base64_encode(&bytes) }))
        }
        "files.write" => {
            let name = named(args, "path")?;
            let bytes = base64_of(args)?;
            if bytes.len() > MOST_FILE {
                return Err(ApiError::new("too_big", format!("over {MOST_FILE} bytes")));
            }
            let file = passing(at.scratch)?;
            std::fs::write(&file.0, &bytes).map_err(|e| ApiError::refused(format!("no room for the file: {e}")))?;
            let written = access.write_whole(location, name, &file.0).map_err(|e| e.to_api())?;
            Ok(entry_json(&written))
        }
        "files.rename" => {
            let (from, to) = (named(args, "path")?, named(args, "to")?);
            let renamed = access.rename(location, from, to).map_err(|e| e.to_api())?;
            Ok(entry_json(&renamed))
        }
        _ => Err(ApiError::unknown_method(method)),
    }
}

#[cfg(test)]
mod tests;
