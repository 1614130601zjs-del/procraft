//! Collects the library's bundled brush previews for the release build.

use std::{io, path::PathBuf};

use procraft_core::CanvasSession;
use procraft_engine::zip::{Ready, ZipWriter};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).map(PathBuf::from).ok_or_else(|| {
        io::Error::other("usage: cargo run -p procraft-core --example stock_quick_looks -- <output.zip>")
    })?;
    let session = CanvasSession::new(64, 64);
    if !session.prepare_offscreen() {
        return Err(io::Error::other("could not open an offscreen renderer").into());
    }
    let mut archive = ZipWriter::new();
    archive.add("preview-key", env!("PROCRAFT_PREVIEW_KEY").as_bytes());
    let mut count = 0;
    for set in session.brush_library() {
        eprintln!("Collecting {}", set.name);
        for brush in set.brushes {
            let png = session
                .stock_quick_look_png(brush.set, brush.index)
                .filter(|png| !png.is_empty())
                .ok_or_else(|| io::Error::other(format!("could not prepare {}", brush.name)))?;
            let name = format!("{}/{}/QuickLook/Thumbnail.png", brush.set, brush.index);
            archive.add_ready(&name, Ready::of(&png, false));
            count += 1;
        }
    }
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, archive.finish())?;
    eprintln!("Packed {count} Quick Look PNGs");
    Ok(())
}
