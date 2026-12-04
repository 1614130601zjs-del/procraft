//! The artworks as version 2 plugins reach them (`gallery.list`, `document.export`,
//! `gallery.import`: the shared host's `documents`): each listed with what it holds as text (its
//! revision), written out as Share writes its package, and packages brought in as the gallery's
//! Import brings them, new, beside one, or in one's place.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft_plugin_host::documents::{DocumentAccess, DocumentEntry, DocumentError, Exported, Naming, Placing};

use crate::CanvasSession;
use crate::folders::{self, BROUGHT_EXTENSIONS, PACKAGE_EXTENSION, artwork_name, folder_name, revision_of};
use crate::gallery::{ArtworkStore, GalleryEntry};

/// The artworks, as plugin calls reach them: the gallery the app shows (`folders` knows where it
/// is), and the artwork open (a plugin's "the one open").
pub(crate) struct AppDocuments<'a> {
    pub(crate) folders: &'a folders::Folders,
    pub(crate) open: Option<Arc<CanvasSession>>,
}

/// When the file at `path` was last changed, milliseconds since 1970.
fn modified_ms(path: &Path) -> i64 {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let since = modified.and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok());
    since.map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The artwork in `dir` (in stack `stack`, if it is in one) as a plugin is told it; none while it
/// has no file.
fn entry(dir: &Path, stack: Option<&Path>) -> Option<DocumentEntry> {
    let revision = revision_of(dir)?;
    let name = artwork_name(dir);
    Some(DocumentEntry {
        document: folder_name(dir),
        file_name: crate::project::export_file_name(name.clone(), true),
        name,
        extension: PACKAGE_EXTENSION.to_owned(),
        revision,
        open: folders::is_open(dir),
        stack: stack.map(folder_name),
        modified_ms: modified_ms(&dir.join("artwork.json")),
    })
}

impl AppDocuments<'_> {
    fn store(&self) -> Option<ArtworkStore> {
        self.folders.gallery().map(ArtworkStore::reading)
    }

    /// The folder of the artwork `id`: in the gallery, or open.
    fn find(&self, id: &str) -> Option<PathBuf> {
        let root = self.folders.gallery();
        root.and_then(|root| folders::find_artwork(&root, id)).or_else(|| folders::open_dir_named(id))
    }
}

impl DocumentAccess for AppDocuments<'_> {
    fn list(&self) -> Result<Vec<DocumentEntry>, DocumentError> {
        let store = self.store().ok_or_else(|| DocumentError::Unsupported("the gallery wasn't read yet".into()))?;
        let mut listed = Vec::new();
        for shown in store.list(None) {
            match shown {
                GalleryEntry::Artwork { artwork } => listed.extend(entry(Path::new(&artwork.dir), None)),
                GalleryEntry::Stack { dir, artworks, .. } => {
                    let stack = Path::new(&dir);
                    listed.extend(artworks.iter().filter_map(|a| entry(Path::new(&a.dir), Some(stack))));
                }
            }
        }
        Ok(listed)
    }

    fn export(&self, document: Option<&str>, _format: &str, to: &Path) -> Result<Exported, DocumentError> {
        let dir = match document {
            Some(id) => self.find(id).ok_or_else(|| DocumentError::NotFound(format!("no artwork `{id}`")))?,
            None => {
                let open = self.open.as_ref().ok_or_else(|| DocumentError::NotFound("no artwork is open".into()))?;
                folders::dir_of(open)
                    .ok_or_else(|| DocumentError::NotFound("the artwork open isn't saved yet".into()))?
            }
        };
        // what it is as saved, before the package is made: one saved again meanwhile counts as
        // changed, so it is never taken for the package's
        let revision = revision_of(&dir).ok_or_else(|| DocumentError::NotFound("it isn't saved yet".into()))?;
        let session = folders::session_of(&dir);
        // (made from the artwork open, one that changed as it was read is tried again)
        let live = session.as_ref().is_some_and(|s| s.shows_canvas());
        match self.folders.maker().make(session, &dir, to) {
            Ok(true) => Ok(Exported { revision, extension: PACKAGE_EXTENSION.to_owned() }),
            Ok(false) => Err(DocumentError::Busy("something under way on it".into())),
            Err(e) if live => Err(DocumentError::Busy(e)),
            Err(e) => Err(DocumentError::Failed(e)),
        }
    }

    fn import(
        &self,
        from: &Path,
        file: &str,
        placing: Placing<'_>,
        naming: Naming<'_>,
    ) -> Result<DocumentEntry, DocumentError> {
        let store = self.store().ok_or_else(|| DocumentError::Unsupported("the gallery wasn't read yet".into()))?;
        let ext = Path::new(file).extension().map(|x| x.to_string_lossy().to_lowercase());
        if !ext.is_some_and(|x| BROUGHT_EXTENSIONS.contains(&x.as_str())) {
            return Err(DocumentError::Unsupported(format!("{file} isn't an artwork's file")));
        }
        let root = PathBuf::from(store.root());
        let local = |id: &str| {
            folders::find_artwork(&root, id).ok_or_else(|| DocumentError::NotFound(format!("no artwork `{id}`")))
        };
        let (into, old) = match placing {
            Placing::New => (root.clone(), None),
            Placing::Beside(id) => (local(id)?.parent().map_or_else(|| root.clone(), Path::to_path_buf), None),
            Placing::Replace(id) => {
                let old = local(id)?;
                // an open one is never brought in over
                if folders::is_open(&old) {
                    return Err(DocumentError::Busy("it is open".into()));
                }
                (old.parent().map_or_else(|| root.clone(), Path::to_path_buf), Some(old))
            }
        };
        let new = folders::bring_package_named(&store, from, &into, naming).map_err(DocumentError::Failed)?;
        match (&old, placing) {
            (Some(old), _) => {
                store.put_in_place_of(old, &new);
                let _ = std::fs::remove_dir_all(old);
                self.folders.note_brought(|b| b.updated += 1);
            }
            (None, Placing::Beside(_)) => self.folders.note_brought(|b| b.copies += 1),
            (None, _) => self.folders.note_brought(|b| b.added += 1),
        }
        let stack = (into != root).then_some(into.as_path());
        entry(&new, stack).ok_or_else(|| DocumentError::Failed("it came in without its file".into()))
    }
}
