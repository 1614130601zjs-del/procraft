//! A plugin reaching an app's documents: listed, written out into its folders or handed over, and
//! files brought in as documents, through a fake app of documents in memory.

use std::path::PathBuf;
use std::sync::Mutex;

use super::*;
use crate::app::Storage;
use crate::folders::{Grants, PlainFolderAccess};

struct Files;

impl Storage for Files {}

/// A document of the fake app: its id, name, what it holds, and whether it is open.
#[derive(Clone)]
struct Doc {
    id: String,
    name: String,
    bytes: Vec<u8>,
    open: bool,
    stack: Option<String>,
}

/// An app whose documents are bytes, named, in order; written out as `DOC:<name>:<bytes>`.
#[derive(Default)]
struct Fake {
    docs: Mutex<Vec<Doc>>,
    busy: Mutex<bool>,
}

impl Fake {
    fn with(docs: &[(&str, &str, &str)]) -> Fake {
        let docs = docs
            .iter()
            .map(|(id, name, bytes)| Doc {
                id: (*id).into(),
                name: (*name).into(),
                bytes: bytes.as_bytes().to_vec(),
                open: false,
                stack: None,
            })
            .collect();
        Fake { docs: Mutex::new(docs), busy: Mutex::new(false) }
    }

    fn entry(d: &Doc) -> DocumentEntry {
        DocumentEntry {
            document: d.id.clone(),
            name: d.name.clone(),
            file_name: d.name.replace(' ', "_"),
            extension: "doc".into(),
            revision: format!("{}", d.bytes.len() * 7 + d.bytes.first().copied().unwrap_or(0) as usize),
            open: d.open,
            stack: d.stack.clone(),
            modified_ms: 0,
        }
    }

    fn names(&self) -> Vec<String> {
        self.docs.lock().unwrap().iter().map(|d| d.name.clone()).collect()
    }
}

impl DocumentAccess for Fake {
    fn list(&self) -> Result<Vec<DocumentEntry>, DocumentError> {
        Ok(self.docs.lock().unwrap().iter().map(Fake::entry).collect())
    }

    fn export(&self, document: Option<&str>, format: &str, to: &Path) -> Result<Exported, DocumentError> {
        assert_eq!(format, "document");
        if *self.busy.lock().unwrap() {
            return Err(DocumentError::Busy("a stroke is under way".into()));
        }
        let docs = self.docs.lock().unwrap();
        let doc = match document {
            Some(id) => docs.iter().find(|d| d.id == id),
            None => docs.iter().find(|d| d.open),
        };
        let doc = doc.ok_or_else(|| DocumentError::NotFound("no such document".into()))?;
        let mut bytes = format!("DOC:{}:", doc.name).into_bytes();
        bytes.extend_from_slice(&doc.bytes);
        std::fs::write(to, bytes).map_err(|e| DocumentError::Failed(e.to_string()))?;
        Ok(Exported { revision: Fake::entry(doc).revision, extension: "doc".into() })
    }

    fn import(
        &self,
        from: &Path,
        file: &str,
        placing: Placing<'_>,
        naming: Naming<'_>,
    ) -> Result<DocumentEntry, DocumentError> {
        if !file.ends_with(".doc") {
            return Err(DocumentError::Unsupported(format!("{file} is no document")));
        }
        let read = std::fs::read(from).map_err(|e| DocumentError::Failed(e.to_string()))?;
        let text = String::from_utf8(read).map_err(|_| DocumentError::Failed("damaged".into()))?;
        let rest = text.strip_prefix("DOC:").ok_or_else(|| DocumentError::Failed("damaged".into()))?;
        let (came, bytes) = rest.split_once(':').ok_or_else(|| DocumentError::Failed("damaged".into()))?;
        let name = match naming {
            Naming::AsItCame => came.to_owned(),
            Naming::Named(name) => name.to_owned(),
            Naming::Suffixed(suffix) => format!("{came} ({suffix})"),
        };
        let mut docs = self.docs.lock().unwrap();
        let id = format!("d{}", docs.len() + 100);
        let mut doc = Doc { id, name, bytes: bytes.as_bytes().to_vec(), open: false, stack: None };
        match placing {
            Placing::New => docs.push(doc.clone()),
            Placing::Beside(other) => {
                let at = docs.iter().position(|d| d.id == other).ok_or(DocumentError::NotFound(other.into()))?;
                doc.stack.clone_from(&docs[at].stack);
                docs.insert(at + 1, doc.clone());
            }
            Placing::Replace(other) => {
                let at = docs.iter().position(|d| d.id == other).ok_or(DocumentError::NotFound(other.into()))?;
                if docs[at].open {
                    return Err(DocumentError::Busy("it is open".into()));
                }
                doc.stack.clone_from(&docs[at].stack);
                docs[at] = doc.clone();
            }
        }
        Ok(Fake::entry(&doc))
    }
}

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("craft-documents-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A plugin's folders: its own `data/`, and one granted folder (`f1`).
struct Folders {
    store: PathBuf,
    folder: PathBuf,
    grants: Grants,
}

impl Folders {
    fn new(name: &str) -> Folders {
        let (store, folder) = (dir(&format!("{name}-store")), dir(&format!("{name}-folder")));
        let mut grants = Grants::default();
        assert_eq!(grants.grant(&folder.to_string_lossy(), "Sync").as_deref(), Some("f1"));
        Folders { store, folder, grants }
    }

    fn data(&self) -> PathBuf {
        self.store.join("data")
    }

    fn scratch(&self) -> PathBuf {
        self.store.join("scratch")
    }
}

impl Drop for Folders {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store);
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

macro_rules! at {
    ($f:expr, $data:ident, $scratch:ident) => {
        FolderCall {
            grants: &$f.grants,
            access: Some(&PlainFolderAccess),
            scratch: &$scratch,
            data: Some($data.as_path()),
            storage: &Files,
        }
    };
}

#[test]
fn documents_are_listed_as_the_gallery_has_them_one_or_all() {
    let app = Fake::with(&[("a1", "Cat", "meow"), ("a2", "Dog walk", "woof")]);
    let f = Folders::new("list");
    let (data, scratch) = (f.data(), f.scratch());
    let at = at!(f, data, scratch);
    let all = call("gallery.list", &json!({}), Some(&app), &at).unwrap();
    assert_eq!(all.as_array().map(Vec::len), Some(2));
    assert_eq!(
        all[1],
        json!({ "document": "a2", "name": "Dog walk", "file_name": "Dog_walk", "extension": "doc",
                "revision": "147", "open": false, "stack": null, "modified": 0 })
    );
    let one = call("gallery.list", &json!({ "document": "a1" }), Some(&app), &at).unwrap();
    assert_eq!(one.as_array().map(|a| a[0]["name"].clone()), Some(json!("Cat")));
    assert_eq!(call("gallery.list", &json!({ "document": "zz" }), Some(&app), &at), Ok(json!([])));
    assert_eq!(
        call("gallery.list", &json!({ "document": 3 }), Some(&app), &at).map_err(|e| e.code),
        Err("bad_arguments")
    );
    // an app with no documents to reach
    assert_eq!(call("gallery.list", &json!({}), None, &at).map_err(|e| e.code), Err("unsupported"));
}

#[test]
fn a_document_is_written_into_a_granted_folder_or_its_own_or_handed_over() {
    let app = Fake::with(&[("a1", "Cat", "meow")]);
    let f = Folders::new("export");
    let (data, scratch) = (f.data(), f.scratch());
    let at = at!(f, data, scratch);
    // straight into the folder, never through the plugin
    let args = json!({ "document": "a1", "to": { "folder": "f1", "path": "Cat.doc" } });
    let written = call("document.export", &args, Some(&app), &at).unwrap();
    assert_eq!(written["name"], "Cat.doc");
    assert_eq!((written["revision"].as_str(), written["extension"].as_str()), (Some("137"), Some("doc")));
    assert_eq!(written["size"], 12);
    assert_eq!(std::fs::read(f.folder.join("Cat.doc")).unwrap(), b"DOC:Cat:meow");
    // into its own folder
    let args = json!({ "document": "a1", "to": { "path": "out/Cat.doc" } });
    assert_eq!(call("document.export", &args, Some(&app), &at).unwrap()["size"], 12);
    assert_eq!(std::fs::read(data.join("out").join("Cat.doc")).unwrap(), b"DOC:Cat:meow");
    // handed over
    let handed = call("document.export", &json!({ "document": "a1" }), Some(&app), &at).unwrap();
    assert_eq!(handed["data"].as_str().and_then(crate::text::base64_decode), Some(b"DOC:Cat:meow".to_vec()));
    // none open, none such, a format it doesn't write, busy
    assert_eq!(call("document.export", &json!({}), Some(&app), &at).map_err(|e| e.code), Err("not_found"));
    let none = json!({ "document": "zz" });
    assert_eq!(call("document.export", &none, Some(&app), &at).map_err(|e| e.code), Err("not_found"));
    let png = json!({ "document": "a1", "format": "png" });
    assert_eq!(call("document.export", &png, Some(&app), &at).map_err(|e| e.code), Err("unsupported"));
    *app.busy.lock().unwrap() = true;
    let busy = call(
        "document.export",
        &json!({ "document": "a1", "to": { "folder": "f1", "path": "B.doc" } }),
        Some(&app),
        &at,
    );
    assert_eq!(busy.map_err(|e| e.code), Err("busy"));
    assert!(!f.folder.join("B.doc").exists(), "nothing written while busy");
    // nothing out of a folder
    let out = json!({ "document": "a1", "to": { "folder": "f1", "path": "../Cat.doc" } });
    assert_eq!(call("document.export", &out, Some(&app), &at).map_err(|e| e.code), Err("bad_arguments"));
    assert!(std::fs::read_dir(&scratch).map(|d| d.count()).unwrap_or(0) == 0, "no file left on its way");
}

#[test]
fn a_file_comes_in_as_a_new_document_beside_another_or_in_its_place() {
    let app = Fake::with(&[("a1", "Cat", "meow"), ("a2", "Dog", "woof")]);
    let f = Folders::new("import");
    let (data, scratch) = (f.data(), f.scratch());
    let at = at!(f, data, scratch);
    std::fs::write(f.folder.join("Bird.doc"), b"DOC:Bird:tweet").unwrap();
    std::fs::write(f.folder.join("Cat.doc"), b"DOC:Cat:purr").unwrap();
    // new, from the folder
    let new = call("gallery.import", &json!({ "folder": "f1", "path": "Bird.doc" }), Some(&app), &at).unwrap();
    assert_eq!((new["name"].as_str(), new["file_name"].as_str()), (Some("Bird"), Some("Bird")));
    assert!(new["document"].as_str().is_some() && new["revision"].as_str().is_some());
    // beside another, named after it came with a suffix
    let args = json!({ "folder": "f1", "path": "Cat.doc", "beside": "a1", "suffix": "from folder" });
    let copy = call("gallery.import", &args, Some(&app), &at).unwrap();
    assert_eq!(copy["name"], "Cat (from folder)");
    // in another's place
    let args = json!({ "folder": "f1", "path": "Cat.doc", "replace": "a1" });
    call("gallery.import", &args, Some(&app), &at).unwrap();
    assert_eq!(app.names(), ["Cat", "Cat (from folder)", "Dog", "Bird"]);
    assert_eq!(app.docs.lock().unwrap()[0].bytes, b"purr");
    // handed over, named
    let handed = json!({ "data": crate::text::base64_encode(b"DOC:Fish:blub"), "file": "x.doc", "name": "Goldfish" });
    assert_eq!(call("gallery.import", &handed, Some(&app), &at).unwrap()["name"], "Goldfish");
    // from its own folder
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("Ant.doc"), b"DOC:Ant:tick").unwrap();
    assert_eq!(call("gallery.import", &json!({ "path": "Ant.doc" }), Some(&app), &at).unwrap()["name"], "Ant");
    // open: not in its place
    app.docs.lock().unwrap()[2].open = true;
    let open = json!({ "folder": "f1", "path": "Cat.doc", "replace": "a2" });
    assert_eq!(call("gallery.import", &open, Some(&app), &at).map_err(|e| e.code), Err("busy"));
    // what isn't a document, isn't there, or asks two things
    std::fs::write(f.folder.join("clip.mp4"), b"video").unwrap();
    let video = json!({ "folder": "f1", "path": "clip.mp4" });
    assert_eq!(call("gallery.import", &video, Some(&app), &at).map_err(|e| e.code), Err("unsupported"));
    let none = json!({ "folder": "f1", "path": "None.doc" });
    assert_eq!(call("gallery.import", &none, Some(&app), &at).map_err(|e| e.code), Err("not_found"));
    let both = json!({ "folder": "f1", "path": "Cat.doc", "replace": "a1", "beside": "a2" });
    assert_eq!(call("gallery.import", &both, Some(&app), &at).map_err(|e| e.code), Err("bad_arguments"));
    let unnamed = json!({ "data": crate::text::base64_encode(b"DOC:A:b") });
    assert_eq!(call("gallery.import", &unnamed, Some(&app), &at).map_err(|e| e.code), Err("bad_arguments"));
    assert!(std::fs::read_dir(&scratch).map(|d| d.count()).unwrap_or(0) == 0, "no file left on its way");
    // nothing in the folder was taken away
    let mut left: Vec<String> =
        std::fs::read_dir(&f.folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    left.sort();
    assert_eq!(left, ["Bird.doc", "Cat.doc", "clip.mp4"]);
}
