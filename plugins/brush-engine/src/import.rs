//! Importing: a `.brush` (one brush), a `.brushset` (a set of them, each in a folder of its own) or a
//! `.brushlibrary` (sets of `.brush` files) becomes the brushes in it, each a record of its name, its
//! data and its preview. A brush's data is its own `.brush` file: its settings, its pictures and its
//! dual brush's second, as the file holds them, so that loading it reads it as ProCraft does.

use procraft_engine::brushfile;
use procraft_engine::brushlibrary;
use procraft_engine::zip::{Ready, ZipReader, ZipWriter};

use crate::rec::Record;

/// The preview a brush file carries, by its name in the file.
const THUMBNAIL: &str = "QuickLook/Thumbnail.png";

/// The brushes of the file called `name` holding `bytes`, as an import answers them: a field 1 for
/// each, its name (field 1), its data (field 2) and its preview, if it has one (field 3).
pub fn import(name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut out = Record::new();
    for (name, data) in brushes(name, bytes) {
        let thumbnail = ZipReader::new(&data).and_then(|zip| zip.read(THUMBNAIL)).filter(|t| t.starts_with(b"\x89PNG"));
        let mut one = Record::new();
        one.field(1, name.as_bytes()).field(2, &data);
        if let Some(t) = &thumbnail {
            one.field(3, t);
        }
        out.field(1, &one.bytes());
    }
    out.bytes()
}

/// The brushes in a file (its name aside, which only says what it may be): each its name and its own
/// `.brush` file. None from a file that holds none.
pub fn brushes(_name: &str, bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let Some(zip) = ZipReader::new(bytes) else { return Vec::new() };
    let names: Vec<String> = zip.names().map(str::to_owned).collect();
    // a set: each brush in its folder, in the set's order
    if let Some((_, folders)) = brushfile::set_folders(&zip) {
        return folders
            .iter()
            .filter_map(|folder| {
                let data = folder_as_brush(&zip, &names, folder)?;
                Some((brushfile::read(&data)?.name, data))
            })
            .collect();
    }
    // a library: its sets' brush files, as the zip lists them
    if brushlibrary::is_library(names.iter().map(String::as_str)) {
        return library_brushes(&names)
            .iter()
            .filter_map(|path| {
                let data = zip.read(path)?;
                Some((brushfile::read(&data)?.name, data))
            })
            .collect();
    }
    // one brush
    match brushfile::read(bytes) {
        Some(file) => vec![(file.name, bytes.to_vec())],
        None => Vec::new(),
    }
}

/// The brush files of a library, as the zip lists them: each `<set>/<name>.brush`.
fn library_brushes(names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|n| n.split_once('/').is_some_and(|(_, file)| !file.contains('/') && file.ends_with(".brush")))
        .cloned()
        .collect()
}

/// The brush in `folder/` of a set as a `.brush` file of its own: every file under it, at the same
/// place under the file's top, stored (its pictures are packed already); none if it holds no brush.
fn folder_as_brush(zip: &ZipReader<'_>, names: &[String], folder: &str) -> Option<Vec<u8>> {
    let prefix = format!("{folder}/");
    let mut out = ZipWriter::new();
    let mut any = false;
    for name in names {
        let Some(inner) = name.strip_prefix(&prefix) else { continue };
        if inner.is_empty() || inner.ends_with('/') {
            continue;
        }
        let Some(data) = zip.read(name) else { continue };
        any |= inner == "Brush.archive";
        out.add_ready(inner, Ready::of(&data, false));
    }
    any.then(|| out.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    use procraft_engine::brush::Brush;

    fn brush_file(name: &str) -> Vec<u8> {
        let brush = Brush { name: name.into(), ..Brush::round_pen() };
        brushfile::write(&brush, "", &crate::look::tests::pictures())
    }

    #[test]
    fn a_set_s_brushes_come_each_as_a_brush_file_of_its_own() {
        let one = Brush { name: "Ink".into(), ..Brush::round_pen() };
        let two = Brush { name: "Chalk".into(), ..Brush::round_pen() };
        let set = brushfile::write_set(
            "Mine",
            &[(&one, "", crate::look::tests::pictures()), (&two, "", crate::look::tests::pictures())],
            |i| format!("B{i}"),
        );
        let made = brushes("Mine.brushset", &set);
        let names: Vec<&str> = made.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Ink", "Chalk"]);
        for (name, data) in &made {
            assert_eq!(&brushfile::read(data).unwrap().name, name);
        }
    }

    #[test]
    fn one_brush_comes_as_it_is_and_anything_else_as_none() {
        let file = brush_file("Pencil");
        let made = brushes("Pencil.brush", &file);
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].0, "Pencil");
        assert_eq!(made[0].1, file);
        assert!(brushes("x.brush", b"not a zip").is_empty());
        let record = import("Pencil.brush", &file);
        let fields: Vec<(u16, &[u8])> = crate::rec::fields(&record).collect();
        assert_eq!(fields.len(), 1);
    }
}
