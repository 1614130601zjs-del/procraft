//! Storage folder, a plugin for the Craft apps (ProCraft and ToonCraft, one file: its manifest's
//! `apps`): the documents, and the time-lapse videos exported, kept in a folder picked on its card
//! as well as in the app, and what changed there brought into the gallery: a folder a sync app
//! keeps in step between devices, say. It is version 2: everything below is its own work, through
//! the app's generic methods (`docs/plugins/v2.md`).
//!
//! - **Documents kept there** (Keep artworks in a folder, told `document.save`): once a document's
//!   saves stop for a while (at most so long after the first, sooner once it is left), it is written
//!   there as one file, the file Share makes (`document.export`, straight into the folder), named
//!   after it and renamed with it (the file there renamed, never a second written). Whether it
//!   changed goes by its revision, what it holds, not by its being saved: one opened and left as it
//!   was isn't written again. A file there that changed since it was written (another device wrote
//!   it) is never written over: unchanged here, the document waits for it to come in; changed here
//!   too, it goes under a name of its own beside it. Nor is a file it never wrote, or one taken away
//!   from there (or renamed on another device), put back unless the document changed here since.
//! - **Videos put there** (Save time-lapse videos there, told `export.done`): the copy the app hands
//!   it goes there too (`files.copy`), a time-lapse named after its document with `time-lapse`
//!   after it, another video (an animation's, in an app that has them) as the app named it.
//! - **Files brought in** (Bring in changes from the folder, told `gallery.open`): a document's file
//!   there that changed since it was last written or read comes into the gallery
//!   (`gallery.import`): in its document's place if that didn't change meanwhile (and isn't open),
//!   else beside it as a copy; one the gallery never had, or deleted before it changed there, comes
//!   in as a new document. A file renamed there as it was (another device's document renamed) is
//!   followed, not brought in again.
//!
//! Nothing there is ever taken away: the app's way into a folder has no way to. What it wrote and
//! read is noted with the folder (`files.note`), read leniently and written whole; the app drops the
//! notes when another folder is chosen. Notes the app kept for the folder before this was a plugin
//! of its own read the same. A folder that can't be reached is told once, until it can be again.

mod notes;

use procraft_plugin::files::{FolderFile, Place};
use procraft_plugin::gallery::{self, Document, Placing};
use procraft_plugin::serde_json::{Map, Value};
use procraft_plugin::{Error, LogLevel, Plugin, call, events, files, timers, ui};

use notes::{Notes, Plan, Record, Stamp};

/// Its card's controls, by their keys: the folder (granted to it under this key), and the three
/// features.
const FOLDER: &str = "folder";
const KEEP_ARTWORKS: &str = "keep_artworks";
const KEEP_VIDEOS: &str = "keep_videos";
const BRING_IN: &str = "bring_in";

/// How long a document waits after its last save, after it is left, at most after its first save
/// waiting, and before one that was busy is looked at again; milliseconds.
const SETTLE: u32 = 10_000;
const LEFT: u32 = 5_000;
const LONGEST: u32 = 120_000;
const AGAIN: u32 = 2_000;
/// How many times a document is tried again when it was busy each time it was looked at.
const MOST_TRIES: u32 = 30;
/// What a copy brought in beside a document changed on both sides is named after it with, and a
/// video put there after its document.
const COPY_NAMED: &str = "from folder";
const VIDEO_NAMED: &str = "time-lapse";
/// The exports put there (`export.done`'s `kind`): a time-lapse video, and any other video.
const TIME_LAPSE: &str = "time-lapse";
const VIDEO_KINDS: [&str; 2] = [TIME_LAPSE, "video"];
/// What it says, once, when its folder can't be reached, until it can be again.
const UNREACHABLE: &str = "The storage folder can't be reached. Pick the folder again on its card to keep using it.";

/// A document saved since it was last written there: the timers any of which writes it (its
/// last save's, its first's at the longest, its leaving's, a try again's), and how many times it
/// was tried.
struct Waiting {
    document: String,
    settle: Option<u64>,
    others: Vec<u64>,
    tries: u32,
}

/// What a document's turn came to.
#[derive(Debug, PartialEq)]
enum Outcome {
    Done,
    /// Not now: something under way on it.
    NotNow,
    Failed,
}

#[derive(Default)]
struct StorageFolder {
    settings: Map<String, Value>,
    waiting: Vec<Waiting>,
    /// Told that the folder can't be reached, since it was last reached.
    told: bool,
    /// The extensions of the files the app brings in as documents.
    documents: Vec<String>,
}

fn log(level: LogLevel, text: &str) {
    procraft_plugin::log(level, text);
}

impl StorageFolder {
    fn on(&self, key: &str) -> bool {
        self.settings.get(key).and_then(Value::as_bool) == Some(true)
    }

    /// Whether `feature` is on, with a folder picked.
    fn working(&self, feature: &str) -> bool {
        self.on(feature) && self.on(FOLDER)
    }

    /// Told what each feature needs, and nothing else: a feature off costs nothing.
    fn subscribe(&self) {
        let wanted = [
            (events::DOCUMENT_SAVE, KEEP_ARTWORKS),
            (events::DOCUMENT_CLOSE, KEEP_ARTWORKS),
            (events::EXPORT_DONE, KEEP_VIDEOS),
            (events::GALLERY_OPEN, BRING_IN),
        ];
        // (one at a time: an app without one of them never tells it)
        for (event, feature) in wanted {
            let _ = if self.on(feature) { events::subscribe(&[event]) } else { events::unsubscribe(&[event]) };
        }
    }

    /// The folder reached: the next time it can't be, it is told again.
    fn reached(&mut self) {
        self.told = false;
    }

    /// The folder couldn't be reached: told once, until it is reached again.
    fn unreachable(&mut self, why: &Error) {
        log(LogLevel::Warning, &format!("the folder: {why}"));
        if !std::mem::replace(&mut self.told, true) {
            let _ = ui::notice(UNREACHABLE);
        }
    }

    /// What a call on the folder that failed with `e` comes to: told if it can't be reached.
    fn failed(&mut self, what: &str, e: &Error) {
        if e.code == "unreachable" {
            self.unreachable(e);
        } else {
            log(LogLevel::Warning, &format!("{what}: {e}"));
        }
    }

    /// The folder's files, the folder reached or told.
    fn list(&mut self) -> Option<Vec<FolderFile>> {
        match files::folder_list(FOLDER) {
            Ok(listed) => {
                self.reached();
                Some(listed)
            }
            Err(e) => {
                self.failed("listing the folder", &e);
                None
            }
        }
    }

    fn notes(&self) -> Notes {
        Notes::read(&files::note(FOLDER).unwrap_or(Value::Null))
    }

    fn keep_notes(&self, notes: &Notes) {
        if let Err(e) = files::set_note(FOLDER, &notes.to_json()) {
            log(LogLevel::Warning, &format!("noting the folder: {e}"));
        }
    }

    // ---- documents kept there

    /// Document `document` was saved: written there once its saves stop for a while.
    fn saved(&mut self, document: &str) {
        let after = |ms: u32| timers::after(ms).ok();
        match self.waiting.iter_mut().find(|w| w.document == document) {
            Some(waiting) => {
                if let Some(timer) = waiting.settle.take() {
                    let _ = timers::cancel(timer);
                }
                waiting.settle = after(SETTLE);
            }
            None => {
                let (settle, longest) = (after(SETTLE), after(LONGEST));
                let others = longest.into_iter().collect();
                self.waiting.push(Waiting { document: document.to_owned(), settle, others, tries: 0 });
            }
        }
    }

    /// Document `document` was left: what waits for it goes before long.
    fn left(&mut self, document: &str) {
        if let Some(waiting) = self.waiting.iter_mut().find(|w| w.document == document) {
            waiting.others.extend(timers::after(LEFT).ok());
        }
    }

    /// Timer `timer` came: the document it waits for written there, tried again before long if it
    /// was busy.
    fn timer_came(&mut self, timer: u64) {
        let Some(at) = self.waiting.iter().position(|w| w.settle == Some(timer) || w.others.contains(&timer)) else {
            return;
        };
        let waiting = self.waiting.remove(at);
        for other in waiting.settle.iter().chain(&waiting.others).filter(|t| **t != timer) {
            let _ = timers::cancel(*other);
        }
        if self.keep(&waiting.document) == Outcome::NotNow && waiting.tries < MOST_TRIES {
            // saved again meanwhile: that one waits, as soon as this would have
            let again = timers::after(AGAIN).ok();
            match self.waiting.iter_mut().find(|w| w.document == waiting.document) {
                Some(newer) => newer.others.extend(again),
                None => self.waiting.push(Waiting {
                    document: waiting.document,
                    settle: None,
                    others: again.into_iter().collect(),
                    tries: waiting.tries + 1,
                }),
            }
        }
    }

    /// Document `id` written there as the file Share makes, if it changed since it last was.
    fn keep(&mut self, id: &str) -> Outcome {
        if !self.working(KEEP_ARTWORKS) {
            return Outcome::Done;
        }
        let document = match gallery::get(id) {
            Ok(Some(document)) => document,
            // gone, or never saved
            Ok(None) => return Outcome::Done,
            Err(e) if e.code == "unsupported" => return Outcome::NotNow,
            Err(e) => {
                log(LogLevel::Warning, &format!("finding {id}: {e}"));
                return Outcome::Failed;
            }
        };
        let Some(listing) = self.list() else { return Outcome::Failed };
        let read = self.notes();
        let mut notes = read.clone();
        let base = document.file_name.clone();
        let (file, named) = match notes.file_for(&listing, id, &base, &document.extension, &document.revision) {
            Plan::Nothing => {
                if notes != read {
                    self.keep_notes(&notes);
                }
                return Outcome::Done;
            }
            Plan::Write(file) => (file, base),
            Plan::Rename { from, to, was } => match files::folder_rename(FOLDER, &from, &to) {
                Ok(entry) => {
                    log(LogLevel::Info, &format!("{from} renamed {} in the folder", entry.name));
                    if let Some(mut record) = notes.files.remove(&from) {
                        record.stamp = Some(Stamp::of(&entry));
                        notes.files.insert(entry.name.clone(), record);
                    }
                    self.keep_notes(&notes);
                    (entry.name, base)
                }
                Err(e) if e.code == "unreachable" => {
                    self.unreachable(&e);
                    return Outcome::Failed;
                }
                // a folder that can't rename it: written on under the name it has, never as a
                // second file (and renamed when it next can be)
                Err(e) => {
                    log(LogLevel::Warning, &format!("renaming {from} in the folder: {e}"));
                    (from, was)
                }
            },
        };
        match procraft_plugin::document::export(Some(id), &Place::Folder(FOLDER.to_owned(), file)) {
            Ok(written) => {
                log(LogLevel::Info, &format!("{} kept in the folder", written.name));
                let record = Record {
                    stamp: Some(Stamp { size: written.size, modified: written.modified }),
                    artwork: Some(id.to_owned()),
                    // what it was as the plan was made, before it was written: saved again
                    // meanwhile, it counts as changed
                    revision: Some(document.revision),
                    named: Some(named),
                    video: false,
                };
                notes.files.insert(written.name, record);
                self.keep_notes(&notes);
                Outcome::Done
            }
            Err(e) if e.code == "busy" => Outcome::NotNow,
            Err(e) => {
                self.failed("writing a document into the folder", &e);
                Outcome::Failed
            }
        }
    }

    // ---- videos put there

    /// A video exported, handed over as `file` in its own folder: put in the folder, over the one
    /// put there before under its name if that is as it was put, else under a name of its own;
    /// then let go of. A time-lapse goes under its document's name with `time-lapse` after it,
    /// any other video (an animation's) under the name the app gave it.
    fn exported(&mut self, fields: &Value) {
        let text = |key: &str| fields.get(key).and_then(Value::as_str).map(str::to_owned);
        let Some(file) = text("file") else { return };
        let kind = text("kind").unwrap_or_default();
        if VIDEO_KINDS.contains(&kind.as_str()) && self.working(KEEP_VIDEOS) {
            let named = text("file_name").or_else(|| text("name")).unwrap_or_else(|| "Untitled".to_owned());
            let base = if kind == TIME_LAPSE { format!("{named} {VIDEO_NAMED}") } else { named };
            let ext = text("extension").unwrap_or_else(|| "mp4".to_owned());
            self.keep_video(&file, &base, &ext);
        }
        let _ = files::delete(&file);
    }

    fn keep_video(&mut self, file: &str, base: &str, ext: &str) {
        let Some(listing) = self.list() else { return };
        let mut notes = self.notes();
        let first = format!("{base}.{ext}");
        let ours = notes.files.get(&first).is_some_and(|r| r.video)
            && listing.iter().find(|e| e.name == first).is_none_or(|e| notes.unchanged(e));
        let to =
            if ours || !notes.taken(&listing, &first) { first } else { notes.fresh_name(&listing, base, " ", ext) };
        match files::copy(&Place::Own(file.to_owned()), &Place::Folder(FOLDER.to_owned(), to)) {
            Ok(entry) => {
                let record = Record { stamp: Some(Stamp::of(&entry)), video: true, ..Record::default() };
                notes.files.insert(entry.name, record);
                self.keep_notes(&notes);
            }
            Err(e) => self.failed("putting a video in the folder", &e),
        }
    }

    // ---- files brought in

    /// The gallery opened: the documents' files in the folder that changed since they were last
    /// written or read, or that it never had, come in.
    fn bring_in(&mut self) {
        if !self.working(BRING_IN) {
            return;
        }
        let Some(listing) = self.list() else { return };
        let documents: Vec<Document> = match gallery::list() {
            Ok(documents) => documents,
            Err(e) => {
                log(LogLevel::Warning, &format!("reading the gallery: {e}"));
                return;
            }
        };
        let read = self.notes();
        let mut notes = read.clone();
        let theirs: Vec<&FolderFile> = listing.iter().filter(|e| self.brings(&e.name)).collect();
        notes.follow_renames(&listing, &theirs);
        for entry in theirs {
            if notes.unchanged(entry) {
                continue;
            }
            let record = notes.files.get(&entry.name).cloned().unwrap_or_default();
            let local = record.artwork.as_deref().and_then(|id| documents.iter().find(|d| d.document == id));
            // the gallery's copy, if it is as it was when the two were the same (what it holds, not
            // its being saved since), and isn't open
            let unchanged = local.is_some_and(|d| record.revision.as_deref() == Some(d.revision.as_str()) && !d.open);
            let from = Place::Folder(FOLDER.to_owned(), entry.name.clone());
            let made = match (local, unchanged) {
                // newer there, the same here: it comes in over the gallery's copy, in its place
                (Some(old), true) => {
                    gallery::import(&from, Placing::Replace(&old.document), None).map(|new| brought_record(entry, &new))
                }
                // changed on both sides: both kept, what came as a copy beside the gallery's
                (Some(old), false) => gallery::import(&from, Placing::Beside(&old.document), Some(COPY_NAMED))
                    .map(|_| Record { stamp: Some(Stamp::of(entry)), ..record.clone() }),
                // one the gallery doesn't have
                (None, _) => gallery::import(&from, Placing::New, None).map(|new| brought_record(entry, &new)),
            };
            match made {
                Ok(record) => {
                    notes.files.insert(entry.name.clone(), record);
                }
                Err(e) if e.code == "unreachable" => {
                    self.unreachable(&e);
                    break;
                }
                Err(e) => log(LogLevel::Warning, &format!("bringing {} in from the folder: {e}", entry.name)),
            }
        }
        if notes != read {
            self.keep_notes(&notes);
        }
    }

    /// Whether a file named `name` is one the app brings in as a document.
    fn brings(&self, name: &str) -> bool {
        let ext = name.rsplit_once('.').map(|(_, x)| x.to_lowercase());
        !name.starts_with('.') && ext.is_some_and(|x| self.documents.contains(&x))
    }
}

/// What is noted of the folder's file `entry` once it came in as document `new`: the two the same
/// as they are now.
fn brought_record(entry: &FolderFile, new: &Document) -> Record {
    Record {
        stamp: Some(Stamp::of(entry)),
        artwork: Some(new.document.clone()),
        revision: Some(new.revision.clone()),
        named: Some(new.file_name.clone()),
        video: false,
    }
}

impl Plugin for StorageFolder {
    fn start(&mut self) -> procraft_plugin::Result<()> {
        let info = call("app.info", &Value::Null)?;
        let listed = info.get("document_extensions").and_then(Value::as_array);
        self.documents = listed.into_iter().flatten().filter_map(Value::as_str).map(str::to_lowercase).collect();
        self.settings = ui::setting_values()?;
        self.subscribe();
        Ok(())
    }

    fn event(&mut self, event: &str, fields: Value) {
        let document = fields.get("document").and_then(Value::as_str);
        match (event, document) {
            (events::DOCUMENT_SAVE, Some(document)) if self.on(KEEP_ARTWORKS) => self.saved(document),
            (events::DOCUMENT_CLOSE, Some(document)) => self.left(document),
            (events::EXPORT_DONE, _) => self.exported(&fields),
            (events::GALLERY_OPEN, _) => self.bring_in(),
            _ => {}
        }
    }

    fn setting(&mut self, key: &str, value: Value) {
        // another folder (or none): its own told afresh
        if key == FOLDER {
            self.told = false;
        }
        self.settings.insert(key.to_owned(), value);
        self.subscribe();
    }

    fn timer(&mut self, timer: u64) {
        self.timer_came(timer);
    }
}

procraft_plugin::export!(StorageFolder);
