//! The version of an artwork its folder held before, kept in the folder (`previous/`, laid out as
//! the artwork is), so a save that wrote something wrong can be undone from the gallery: a GPU
//! that showed and then saved the memory's garbage in the layers (Discord, 12-02: an artwork
//! opened again after a Crop & Resize), or a change regretted after the app had saved it.
//!
//! What is kept is the folder as the first save after each of these finds it, before it writes
//! over it: the artwork opened (the version it was opened as), and a canvas-wide change whose
//! undo history doesn't outlive the run (Crop & Resize, Flatten: the version before it, as last
//! saved). One version is kept, the newest such: each new one takes the old one's place. The
//! layers' pictures, the big files, are linked where the storage can (a save writes each beside its
//! place and renames it over the old, never in place, so a layer it writes again keeps its old
//! file only here), copied where it can't; the rest, small, is copied, so nothing written in place
//! reaches the kept version. The version is made beside its place and put there whole, so a keep
//! cut short leaves the last version as it was. The time-lapse isn't kept: it only grows, and what
//! a save left beside its place isn't either.
//!
//! Restoring puts the kept version back and keeps the one it replaces in its place, so a restore
//! can itself be undone. The gallery shows nothing of it until it is asked for.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The kept version's folder, in the artwork's.
pub(crate) const FOLDER: &str = "previous";
/// A version being made, then the one it replaces as it is put in place, and one being restored:
/// beside it, never read as a version.
const MAKING: &str = "previous.making";
const REPLACED: &str = "previous.replaced";
const RESTORING: &str = "previous.restoring";
/// What the kept version's folder says of it: when it was kept (ms since 1970) and why.
const NOTE: &str = "kept.txt";
/// The artwork's document, in its folder and in the kept version's.
const DOCUMENT: &str = "artwork.json";
/// What the folder holds that no version is made of: the time-lapse (it only grows), the kept
/// version and those being made, and what a save writes beside its place before it goes there.
fn left_out(name: &str) -> bool {
    name == "timelapse" || name == FOLDER || name.starts_with("previous.") || name.ends_with(".tmp")
}

/// What a session's `previous_due` holds: no version due to be kept by the next save, or one due
/// as the artwork was opened, or before Crop & Resize or Flatten.
pub(crate) const NOT_DUE: u8 = 0;
pub(crate) const DUE_OPENED: u8 = 1;
pub(crate) const DUE_CROP: u8 = 2;
pub(crate) const DUE_FLATTEN: u8 = 3;

/// Why a version due as `due` says is kept (none: none is due).
pub(crate) fn due_why(due: u8) -> Option<Why> {
    match due {
        DUE_OPENED => Some(Why::Opened),
        DUE_CROP => Some(Why::Before("Crop & Resize")),
        DUE_FLATTEN => Some(Why::Before("Flatten")),
        _ => None,
    }
}

/// Why a version was kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// As the artwork was opened.
    Opened,
    /// As it was saved last before a canvas-wide change (named).
    Before(&'static str),
    /// The version a restore replaced.
    Restored,
}

impl Why {
    fn said(self) -> String {
        match self {
            Why::Opened => "as it was opened".to_owned(),
            Why::Before(change) => format!("before {change}"),
            Why::Restored => "as it was before a restore".to_owned(),
        }
    }
}

/// The version kept of the artwork in `dir`, if there is one: when it was kept (ms since 1970)
/// and why, as its note says.
pub(crate) fn kept(dir: &Path) -> Option<(u64, String)> {
    let at = dir.join(FOLDER);
    if !at.join(DOCUMENT).is_file() {
        return None;
    }
    let note = fs::read_to_string(at.join(NOTE)).unwrap_or_default();
    let mut lines = note.lines();
    let when = lines.next().and_then(|l| l.trim().parse().ok()).unwrap_or(0);
    Some((when, lines.next().unwrap_or_default().to_owned()))
}

/// Keeps the artwork in `dir` as its folder holds it now, `why`, in place of the version kept
/// before: whole, or (failing) not at all, the last version left as it was. False if the folder
/// holds no artwork yet (nothing to keep).
pub(crate) fn keep(dir: &Path, why: Why) -> io::Result<bool> {
    if !dir.join(DOCUMENT).is_file() {
        return Ok(false);
    }
    let making = dir.join(MAKING);
    let _ = fs::remove_dir_all(&making);
    fs::create_dir_all(&making)?;
    let made = (|| {
        mirror(dir, &making, true)?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        crate::storage::write(making.join(NOTE), format!("{now}\n{}\n", why.said()))
    })();
    if let Err(e) = made {
        let _ = fs::remove_dir_all(&making);
        return Err(e);
    }
    put_in_place(&making, &dir.join(FOLDER))?;
    Ok(true)
}

/// Lets go of the version kept of the artwork in `dir` (the storage full); whether there was one.
pub(crate) fn forget(dir: &Path) -> bool {
    let at = dir.join(FOLDER);
    at.exists() && fs::remove_dir_all(at).is_ok()
}

/// Puts the kept version of the artwork in `dir` back, keeping the version it replaces in its
/// place (a restore undone by restoring again). The artwork mustn't be open. False if no version
/// is kept.
pub(crate) fn restore(dir: &Path) -> io::Result<bool> {
    let kept_at = dir.join(FOLDER);
    if !kept_at.join(DOCUMENT).is_file() {
        return Ok(false);
    }
    // the kept version staged beside the artwork first: keeping the one it replaces takes its place
    let restoring = dir.join(RESTORING);
    let _ = fs::remove_dir_all(&restoring);
    fs::create_dir_all(&restoring)?;
    if let Err(e) = mirror(&kept_at, &restoring, false) {
        let _ = fs::remove_dir_all(&restoring);
        return Err(e);
    }
    let _ = fs::remove_file(restoring.join(NOTE));
    if let Err(e) = keep(dir, Why::Restored) {
        let _ = fs::remove_dir_all(&restoring);
        return Err(e);
    }
    // its files moved into place, the document last (an artwork whose document is there is whole)
    let mut files = Vec::new();
    list_files(&restoring, Path::new(""), &mut files)?;
    let document = Path::new(DOCUMENT);
    files.sort_by_key(|f| f.as_path() == document);
    for file in &files {
        let to = dir.join(file);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(restoring.join(file), &to)?;
    }
    // the layers' files the restored version has no use for go (those of layers added since)
    let layers = dir.join("layers");
    if let Ok(entries) = fs::read_dir(&layers) {
        for entry in entries.flatten() {
            let name = PathBuf::from("layers").join(entry.file_name());
            if entry.path().is_file() && !files.contains(&name) && !left_out(&entry.file_name().to_string_lossy()) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    let _ = fs::remove_dir_all(&restoring);
    Ok(true)
}

/// Every file under `from` (but those [`left_out`] at its top, if `top`, and what a save left
/// beside its place anywhere) into `to` at the same place: a layer's picture linked where the
/// storage can (see [`linked`]), any other copied.
fn mirror(from: &Path, to: &Path, top: bool) -> io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if (top && left_out(&name)) || name.ends_with(".tmp") {
            continue;
        }
        let (source, target) = (entry.path(), to.join(&name));
        if entry.file_type()?.is_dir() {
            fs::create_dir_all(&target)?;
            mirror(&source, &target, false)?;
        } else if !linked(&source) || fs::hard_link(&source, &target).is_err() {
            fs::copy(&source, &target).map_err(crate::storage::noted)?;
        }
    }
    Ok(())
}

/// Whether the artwork's file at `path` is kept by a link to it: a layer's picture (`layers/
/// <id>.png`), which every save writes beside its place and renames over the old (see
/// `project.rs`).
fn linked(path: &Path) -> bool {
    let in_layers = path.parent().and_then(Path::file_name).is_some_and(|p| p == "layers");
    in_layers && path.extension().is_some_and(|e| e == "png")
}

/// The files under `dir` (as paths from it, `at` the folder looked in so far), into `files`.
fn list_files(dir: &Path, at: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir.join(at))? {
        let entry = entry?;
        let path = at.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            list_files(dir, &path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

/// The version made in `made` put in `place`, the one there before let go once it is.
fn put_in_place(made: &Path, place: &Path) -> io::Result<()> {
    let replaced = place.with_file_name(REPLACED);
    let _ = fs::remove_dir_all(&replaced);
    let had = place.exists();
    if had {
        fs::rename(place, &replaced)?;
    }
    if let Err(e) = fs::rename(made, place) {
        // the last version put back as it was
        if had {
            let _ = fs::rename(&replaced, place);
        }
        let _ = fs::remove_dir_all(made);
        return Err(e);
    }
    let _ = fs::remove_dir_all(&replaced);
    Ok(())
}

/// Whether the folder named `name`, in an artwork's folder, is a kept version or one being made
/// (not an artwork of its own, whatever it holds).
pub(crate) fn is_version_folder(name: &str) -> bool {
    name == FOLDER || name.starts_with("previous.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("procraft-previous-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("layers")).unwrap();
        dir
    }

    fn write(dir: &Path, name: &str, text: &str) {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(dir: &Path, name: &str) -> Option<String> {
        fs::read_to_string(dir.join(name)).ok()
    }

    /// The version kept as the folder held it, files the save then writes again kept as they were
    /// (linked files keep the old contents once a save puts a new file in their place); restored,
    /// it is the artwork again, every file as kept, a layer added since gone, and the version it
    /// replaced kept in its place, so restoring again undoes the restore. The time-lapse and what
    /// a save left beside its place are no part of a version.
    #[test]
    fn a_kept_version_comes_back_whole_and_the_one_it_replaced_is_kept() {
        let dir = folder("kept");
        assert!(!keep(&dir, Why::Opened).unwrap(), "nothing to keep before a first save");
        write(&dir, DOCUMENT, "doc 1");
        write(&dir, "thumbnail.png", "thumb 1");
        write(&dir, "layers/1.png", "layer 1, first");
        write(&dir, "layers/2.png", "layer 2, first");
        write(&dir, "timelapse/1.jpg", "frame");
        write(&dir, "layers/1.png.7.tmp", "staged");
        assert!(keep(&dir, Why::Opened).unwrap());
        assert_eq!(kept(&dir).map(|k| k.1), Some("as it was opened".to_owned()));
        assert!(!dir.join(FOLDER).join("timelapse").exists());
        assert!(!dir.join(FOLDER).join("layers/1.png.7.tmp").exists());
        // a save: new files put in place as a save does (written beside, renamed over), a layer added
        for (name, text) in [("layers/1.png", "layer 1, garbage"), (DOCUMENT, "doc 2"), ("layers/3.png", "layer 3")] {
            write(&dir, &format!("{name}.9.tmp"), text);
            fs::rename(dir.join(format!("{name}.9.tmp")), dir.join(name)).unwrap();
        }
        assert_eq!(read(&dir.join(FOLDER), "layers/1.png").as_deref(), Some("layer 1, first"));
        assert!(restore(&dir).unwrap());
        assert_eq!(read(&dir, DOCUMENT).as_deref(), Some("doc 1"));
        assert_eq!(read(&dir, "layers/1.png").as_deref(), Some("layer 1, first"));
        assert_eq!(read(&dir, "layers/2.png").as_deref(), Some("layer 2, first"));
        assert_eq!(read(&dir, "thumbnail.png").as_deref(), Some("thumb 1"));
        assert_eq!(read(&dir, "layers/3.png"), None, "a layer added since goes");
        assert_eq!(read(&dir, "timelapse/1.jpg").as_deref(), Some("frame"), "the time-lapse stays");
        assert_eq!(read(&dir, NOTE), None);
        assert!(!dir.join(RESTORING).exists() && !dir.join(MAKING).exists() && !dir.join(REPLACED).exists());
        // the version it replaced kept: restored again, the restore is undone
        assert_eq!(kept(&dir).map(|k| k.1), Some("as it was before a restore".to_owned()));
        assert!(restore(&dir).unwrap());
        assert_eq!(read(&dir, DOCUMENT).as_deref(), Some("doc 2"));
        assert_eq!(read(&dir, "layers/1.png").as_deref(), Some("layer 1, garbage"));
        assert_eq!(read(&dir, "layers/3.png").as_deref(), Some("layer 3"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// One version kept, the newest: a new one takes the old one's place, whole; with no version
    /// kept there is nothing to restore and nothing changes.
    #[test]
    fn one_version_is_kept_the_newest() {
        let dir = folder("newest");
        assert!(!restore(&dir).unwrap(), "nothing kept, nothing restored");
        write(&dir, DOCUMENT, "doc 1");
        assert!(keep(&dir, Why::Opened).unwrap());
        write(&dir, DOCUMENT, "doc 2");
        assert!(keep(&dir, Why::Before("Crop & Resize")).unwrap());
        assert_eq!(read(&dir.join(FOLDER), DOCUMENT).as_deref(), Some("doc 2"));
        assert_eq!(kept(&dir).map(|k| k.1), Some("before Crop & Resize".to_owned()));
        assert!(kept(&dir).is_some_and(|k| k.0 > 0), "when it was kept");
        let entries: Vec<String> =
            fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(entries.iter().filter(|n| is_version_folder(n)).count(), 1, "{entries:?}");
        // let go (the storage full): none kept, nothing to restore
        assert!(forget(&dir));
        assert!(kept(&dir).is_none() && !forget(&dir));
        assert!(!restore(&dir).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    /// A keep that can't be made (its folder's place taken by a file) leaves the version kept
    /// before as it was, and nothing made half beside it.
    #[test]
    fn a_keep_that_fails_leaves_the_last_version_as_it_was() {
        let dir = folder("fails");
        write(&dir, DOCUMENT, "doc 1");
        assert!(keep(&dir, Why::Opened).unwrap());
        write(&dir, DOCUMENT, "doc 2");
        // the place a version is made in taken by a file that can't go
        let blocker = dir.join(MAKING);
        fs::write(&blocker, "in the way").unwrap();
        assert!(keep(&dir, Why::Before("Flatten")).is_err());
        assert_eq!(read(&dir.join(FOLDER), DOCUMENT).as_deref(), Some("doc 1"));
        let _ = fs::remove_dir_all(&dir);
    }
}
