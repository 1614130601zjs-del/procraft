//! What it wrote to the folder and read from it, by file name (`files.note`), and what a save or a
//! rename does there, worked out from those notes and the folder's files as they are.

use std::collections::BTreeMap;

use procraft_plugin::files::FolderFile;
use procraft_plugin::serde_json::{Map, Value, json};

/// A file's size and when it was last changed (milliseconds since 1970), as it was last seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    pub modified: i64,
}

impl Stamp {
    pub fn of(entry: &FolderFile) -> Stamp {
        Stamp { size: entry.size, modified: entry.modified }
    }
}

/// What it last knew of one of the folder's files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    /// The file as it last wrote or read it.
    pub stamp: Option<Stamp>,
    /// The document it is a copy of, by the app's id for it, and that document's revision when the
    /// two were the same: none for a file that is no document's now (it comes in again if it
    /// changes).
    pub artwork: Option<String>,
    pub revision: Option<String>,
    /// The document's name (as a file's) as it was written there under it or brought in from it:
    /// the document renamed since, the file is renamed with it.
    pub named: Option<String>,
    /// A video it put there.
    pub video: bool,
}

/// What a save of a document does in the folder ([`Notes::file_for`]).
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// Nothing: the folder has it as it is.
    Nothing,
    /// Its file written under this name.
    Write(String),
    /// Its file renamed from `from` to `to` (it was written under the name `was`), then written
    /// there.
    Rename { from: String, to: String, was: String },
}

/// What it wrote to the folder and read from it, by file name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notes {
    pub files: BTreeMap<String, Record>,
}

impl Notes {
    /// The notes kept, read leniently: a field that doesn't read is left out, an entry with nothing
    /// that reads goes, and notes that don't read at all are none (every file in the folder is then
    /// the folder's own, so nothing there is written over).
    ///
    /// The app's own notes from before (when it did this itself) read the same: what a document was
    /// as `artwork_changes`, or its file's `artwork_size` and `artwork_modified_ns`, which are the
    /// app's revisions of it written out.
    pub fn read(note: &Value) -> Notes {
        let mut files = BTreeMap::new();
        let entries = note.get("files").and_then(Value::as_object);
        for (name, entry) in entries.into_iter().flatten() {
            let number = |k: &str| entry.get(k).and_then(Value::as_i64);
            let text = |k: &str| entry.get(k).and_then(Value::as_str).map(str::to_owned);
            let stamp =
                (|| Some(Stamp { size: u64::try_from(number("size")?).ok()?, modified: number("modified_ms")? }))();
            let before = || {
                if let Some(n) = entry.get("artwork_changes").and_then(Value::as_u64) {
                    return Some(n.to_string());
                }
                Some(format!("{}:{}", u64::try_from(number("artwork_size")?).ok()?, number("artwork_modified_ns")?))
            };
            let record = Record {
                stamp,
                artwork: text("artwork"),
                revision: text("revision").or_else(before),
                named: text("named"),
                video: entry.get("video").and_then(Value::as_bool).unwrap_or(false),
            };
            if record.stamp.is_some() || record.artwork.is_some() {
                files.insert(name.clone(), record);
            }
        }
        Notes { files }
    }

    pub fn to_json(&self) -> Value {
        let files: Map<String, Value> = self
            .files
            .iter()
            .map(|(name, r)| {
                let mut entry = Map::new();
                if let Some(s) = r.stamp {
                    entry.insert("size".into(), s.size.into());
                    entry.insert("modified_ms".into(), s.modified.into());
                }
                if let Some(a) = &r.artwork {
                    entry.insert("artwork".into(), a.clone().into());
                }
                if let Some(v) = &r.revision {
                    entry.insert("revision".into(), v.clone().into());
                }
                if let Some(n) = &r.named {
                    entry.insert("named".into(), n.clone().into());
                }
                if r.video {
                    entry.insert("video".into(), true.into());
                }
                (name.clone(), Value::Object(entry))
            })
            .collect();
        json!({ "files": files })
    }

    /// Whether a file named `name` is taken, in `listing` or here (names alike but for case are
    /// one, as most folders take them).
    pub fn taken(&self, listing: &[FolderFile], name: &str) -> bool {
        let same = |other: &str| other.eq_ignore_ascii_case(name);
        listing.iter().any(|e| same(&e.name)) || self.files.keys().any(|k| same(k))
    }

    /// Whether `entry` is as it last wrote or read it.
    pub fn unchanged(&self, entry: &FolderFile) -> bool {
        self.files.get(&entry.name).and_then(|r| r.stamp) == Some(Stamp::of(entry))
    }

    /// The file named `base` with `ext`, or with a number after it from 2 (`sep` between them), that
    /// no file there or here has.
    pub fn fresh_name(&self, listing: &[FolderFile], base: &str, sep: &str, ext: &str) -> String {
        let first = format!("{base}.{ext}");
        if !self.taken(listing, &first) {
            return first;
        }
        (2u32..).map(|n| format!("{base}{sep}{n}.{ext}")).find(|name| !self.taken(listing, name)).unwrap_or(first)
    }

    /// What a save of document `id` (now at `revision`, named `base` as a file, `ext` its file's
    /// extension) does in a folder listed as `listing`:
    /// - its file there as it was left: written over if the document changed since, renamed first
    ///   if the document was, else left as it is (nothing written: a sync app would carry the same
    ///   picture to every device again, newer by its time);
    /// - its file there written since (another device): left to be brought in, unless the document
    ///   changed here too, when it goes under a name of its own beside it;
    /// - its file gone (taken away, or renamed on another device): not put back, unless the
    ///   document changed here since, when it goes under a name of its own;
    /// - none yet: under a name of its own (named after it, unless a file there or noted has that).
    ///
    /// A file it lets go of is no document's from then on: never written over, and brought in if
    /// it changes.
    pub fn file_for(&mut self, listing: &[FolderFile], id: &str, base: &str, ext: &str, revision: &str) -> Plan {
        let fresh = |notes: &Notes| Plan::Write(notes.fresh_name(listing, base, "_", ext));
        let mine = self
            .files
            .iter()
            .find(|(_, r)| !r.video && r.artwork.as_deref() == Some(id))
            .map(|(n, r)| (n.clone(), r.clone()));
        let Some((mine, record)) = mine else { return fresh(self) };
        // nothing changed here since the two were the same
        let same_here = record.revision.as_deref() == Some(revision);
        match listing.iter().find(|e| e.name == mine) {
            Some(entry) if self.unchanged(entry) => {
                let renamed = match &record.named {
                    Some(named) => named != base,
                    // (noted before names were)
                    None => !named_after(&mine, base, "_", ext),
                };
                if renamed {
                    let to = self.fresh_name(listing, base, "_", ext);
                    let was = record.named.clone().unwrap_or_else(|| base.to_owned());
                    if !to.eq_ignore_ascii_case(&mine) {
                        return Plan::Rename { from: mine, to, was };
                    }
                }
                if same_here { Plan::Nothing } else { Plan::Write(mine) }
            }
            _ => {
                // nothing changed here: written there since, it comes in over this one; gone, it
                // isn't put back (nor, kept as its, at the next save as it was)
                if same_here {
                    return Plan::Nothing;
                }
                if let Some(r) = self.files.get_mut(&mine) {
                    r.artwork = None;
                    r.revision = None;
                }
                fresh(self)
            }
        }
    }

    /// Files of a document's renamed in the folder as they were, by another device whose document
    /// was renamed (a sync app carries a rename across as one, its size and time kept), followed:
    /// the note of the file goes with it, and nothing comes in. Only where it can be told for sure:
    /// a file noted gone, and one file it never had there just as that one was.
    pub fn follow_renames(&mut self, listing: &[FolderFile], files: &[&FolderFile]) {
        let gone: Vec<String> = self
            .files
            .iter()
            .filter(|(name, r)| r.artwork.is_some() && !r.video && !listing.iter().any(|e| &e.name == *name))
            .map(|(name, _)| name.clone())
            .collect();
        let new: Vec<&FolderFile> = files.iter().copied().filter(|e| !self.files.contains_key(&e.name)).collect();
        for entry in &new {
            let stamp = Some(Stamp::of(entry));
            let was: Vec<String> =
                gone.iter().filter(|g| self.files.get(*g).is_some_and(|r| r.stamp == stamp)).cloned().collect();
            let newcomers = new.iter().filter(|e| Some(Stamp::of(e)) == stamp).count();
            if let ([was], 1) = (was.as_slice(), newcomers)
                && let Some(record) = self.files.remove(was)
            {
                self.files.insert(entry.name.clone(), record);
            }
        }
    }
}

/// Whether `file` is named `base` with `ext`, or with a number after it (`sep` between).
fn named_after(file: &str, base: &str, sep: &str, ext: &str) -> bool {
    let Some(stem) = file.strip_suffix(&format!(".{ext}")) else { return false };
    stem == base
        || stem
            .strip_prefix(base)
            .and_then(|rest| rest.strip_prefix(sep))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64, modified: i64) -> FolderFile {
        FolderFile { name: name.to_owned(), size, modified }
    }

    fn mine(name: &str, stamp: (u64, i64), revision: &str, named: &str) -> (String, Record) {
        let record = Record {
            stamp: Some(Stamp { size: stamp.0, modified: stamp.1 }),
            artwork: Some("a1".into()),
            revision: Some(revision.into()),
            named: Some(named.into()),
            video: false,
        };
        (name.to_owned(), record)
    }

    #[test]
    fn notes_read_leniently_and_the_app_s_own_from_before_read_the_same() {
        let before = json!({ "location": "/x", "files": {
            "Cat.procraft": { "size": 10, "modified_ms": 5, "artwork": "a1", "artwork_changes": 3, "named": "Cat" },
            "Dog.procraft": { "size": 7, "modified_ms": 6, "artwork": "a2", "artwork_size": 99, "artwork_modified_ns": 123 },
            "Cat time-lapse.mp4": { "size": 1, "modified_ms": 2, "video": true },
            "junk": { "size": "big" },
            "half": { "artwork": "a3", "size": -1 },
        }});
        let notes = Notes::read(&before);
        assert_eq!(notes.files["Cat.procraft"].revision.as_deref(), Some("3"));
        assert_eq!(notes.files["Dog.procraft"].revision.as_deref(), Some("99:123"));
        assert!(notes.files["Cat time-lapse.mp4"].video);
        assert!(!notes.files.contains_key("junk"));
        assert_eq!(notes.files["half"].stamp, None);
        // written and read again, the same
        assert_eq!(Notes::read(&notes.to_json()), notes);
        assert_eq!(Notes::read(&Value::Null), Notes::default());
        assert_eq!(Notes::read(&json!("nonsense")), Notes::default());
    }

    #[test]
    fn a_save_writes_renames_or_leaves_the_file_as_what_changed_where_says() {
        let listing = [file("Cat.procraft", 10, 5), file("Other.procraft", 3, 3)];
        let notes = |entries: Vec<(String, Record)>| Notes { files: entries.into_iter().collect() };
        // new: named after it, never over a file there
        let mut n = Notes::default();
        assert_eq!(n.file_for(&listing, "a1", "Bird", "procraft", "1"), Plan::Write("Bird.procraft".into()));
        assert_eq!(n.file_for(&listing, "a1", "Other", "procraft", "1"), Plan::Write("Other_2.procraft".into()));
        // as it was left, the same here: nothing; changed here: over it
        let mut n = notes(vec![mine("Cat.procraft", (10, 5), "4", "Cat")]);
        assert_eq!(n.file_for(&listing, "a1", "Cat", "procraft", "4"), Plan::Nothing);
        assert_eq!(n.file_for(&listing, "a1", "Cat", "procraft", "5"), Plan::Write("Cat.procraft".into()));
        // renamed here: the file renamed
        let plan = n.file_for(&listing, "a1", "Lion", "procraft", "4");
        assert_eq!(plan, Plan::Rename { from: "Cat.procraft".into(), to: "Lion.procraft".into(), was: "Cat".into() });
        // written there since (another device): left to come in, unless changed here too
        let mut n = notes(vec![mine("Cat.procraft", (10, 1), "4", "Cat")]);
        assert_eq!(n.file_for(&listing, "a1", "Cat", "procraft", "4"), Plan::Nothing);
        assert_eq!(n.file_for(&listing, "a1", "Cat", "procraft", "5"), Plan::Write("Cat_2.procraft".into()));
        assert_eq!(n.files["Cat.procraft"].artwork, None, "let go of: no document's now");
        // gone from there: not put back unless changed here
        let mut n = notes(vec![mine("Gone.procraft", (1, 1), "4", "Gone")]);
        assert_eq!(n.file_for(&listing, "a1", "Gone", "procraft", "4"), Plan::Nothing);
        assert_eq!(n.file_for(&listing, "a1", "Gone", "procraft", "5"), Plan::Write("Gone_2.procraft".into()));
    }

    #[test]
    fn a_file_renamed_there_as_it_was_is_followed_only_when_it_is_sure() {
        let (old, _) = mine("Cat.procraft", (10, 5), "4", "Cat");
        let start = || Notes { files: [mine(&old, (10, 5), "4", "Cat")].into_iter().collect() };
        let renamed = [file("Lion.procraft", 10, 5)];
        let mut n = start();
        n.follow_renames(&renamed, &renamed.iter().collect::<Vec<_>>());
        assert!(n.files.contains_key("Lion.procraft") && !n.files.contains_key("Cat.procraft"));
        // two just like it: no telling which
        let two = [file("Lion.procraft", 10, 5), file("Tiger.procraft", 10, 5)];
        let mut n = start();
        n.follow_renames(&two, &two.iter().collect::<Vec<_>>());
        assert!(n.files.contains_key("Cat.procraft"));
    }
}
