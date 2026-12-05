//! Keys of the code that draws what is kept on disk between runs, given to the code as
//! environment variables: a build that draws differently makes them again rather than reading
//! another's.
//!
//! - PROCRAFT_DRAWING_KEY: the big pictures of our shapes and grains (see `src/big_pictures.rs`),
//!   FNV-1a of the code that draws them and the tables it draws from.
//! - PROCRAFT_PREVIEW_KEY: the brushes' sample strokes (see `src/drawn_previews.rs`), FNV-1a of
//!   all the code a stroke is drawn by (the engine's, the GPU's with its shaders, the core's but
//!   its tests) and of the libraries it is built with.
//! - PROCRAFT_COMMIT: the commit the build was made from (CI's `GITHUB_SHA`, else git's), its first
//!   nine digits, and "+" after them where the files differ from it; "unknown" without either. A
//!   shared log says which build it came from: every test build of a version names that version.
//! - PROCRAFT_VERSION: the app's version, the one number a release is tagged with
//!   (procraft.version in android/gradle.properties, as the desktop app reads it too), or a
//!   nightly's whole name (PROCRAFT_APP_VERSION, <version>-nightly.<date>.<n>): version 2 plugins
//!   say the oldest app they run on, and are held to it.

use std::path::{Path, PathBuf};

/// The files whose code or tables the pictures are drawn by.
const DRAWING: [&str; 4] =
    ["../engine/src/textures.rs", "../engine/src/stock_tones.rs", "../engine/src/stock_spectra.rs", "src/stand_ins.rs"];

/// The folders whose code a sample stroke is drawn by, and the file naming the libraries built
/// with.
const PREVIEW_FOLDERS: [&str; 3] = ["../engine/src", "../gpu/src", "src"];
const LOCK: &str = "../../Cargo.lock";
/// Where the app's version is written.
const PROPERTIES: &str = "../../android/gradle.properties";
const QUICK_LOOKS: &str = "../../assets/brushes/quick-look.zip";
const STOCK_ART: [&str; 2] = ["../../assets/stock", "../../assets/stock-sources"];

fn main() {
    let drawing: Vec<PathBuf> = DRAWING.iter().map(PathBuf::from).collect();
    println!("cargo:rustc-env=PROCRAFT_DRAWING_KEY={:016x}", key_of(&drawing));
    let mut previews = Vec::new();
    for folder in PREVIEW_FOLDERS {
        println!("cargo:rerun-if-changed={folder}");
        code_in(Path::new(folder), &mut previews);
    }
    for folder in STOCK_ART {
        println!("cargo:rerun-if-changed={folder}");
        previews.extend(
            std::fs::read_dir(folder)
                .into_iter()
                .flatten()
                .flatten()
                .map(|f| f.path())
                .filter(|p| p.extension().is_some_and(|ext| ext == "png" || ext == "jpg")),
        );
    }
    println!("cargo:rerun-if-changed={QUICK_LOOKS}");
    println!("cargo:rustc-check-cfg=cfg(stock_quick_looks)");
    if Path::new(QUICK_LOOKS).is_file() {
        println!("cargo:rustc-cfg=stock_quick_looks");
    }
    println!("cargo:rerun-if-changed={LOCK}");
    previews.sort();
    previews.push(PathBuf::from(LOCK));
    println!("cargo:rustc-env=PROCRAFT_PREVIEW_KEY={:016x}", key_of(&previews));
    println!("cargo:rerun-if-changed={PROPERTIES}");
    // a nightly's whole name (<version>-nightly.<date>.<n>), which the release workflow and the
    // Android build give as PROCRAFT_APP_VERSION, else gradle.properties' version
    println!("cargo:rerun-if-env-changed=PROCRAFT_APP_VERSION");
    let version = std::env::var("PROCRAFT_APP_VERSION")
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .or_else(|| {
            std::fs::read_to_string(PROPERTIES)
                .ok()
                .and_then(|text| {
                    text.lines().find_map(|l| l.trim().strip_prefix("procraft.version=").map(str::to_owned))
                })
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        })
        .unwrap_or_else(|| std::env::var("CARGO_PKG_VERSION").unwrap_or_default());
    println!("cargo:rustc-env=PROCRAFT_VERSION={version}");
    println!("cargo:rustc-env=PROCRAFT_COMMIT={}", commit());
}

/// The commit the build is made from (see PROCRAFT_COMMIT above).
fn commit() -> String {
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    if let Ok(sha) = std::env::var("GITHUB_SHA")
        && sha.len() >= 9
        && sha.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return sha[..9].to_owned();
    }
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    // (a commit made, or the branch moved, runs this again: git's own record of where HEAD is)
    for path in ["HEAD", "index"] {
        if let Some(at) = git(&["rev-parse", "--git-path", path]) {
            println!("cargo:rerun-if-changed={at}");
        }
    }
    match git(&["rev-parse", "--short=9", "HEAD"]) {
        Some(sha) if !sha.is_empty() => {
            let changed = git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
            if changed { format!("{sha}+") } else { sha }
        }
        _ => "unknown".to_owned(),
    }
}

/// FNV-1a of the files at `paths`, their names with them (the same for a checkout with Windows
/// line ends).
fn key_of(paths: &[PathBuf]) -> u64 {
    let mut key = 0xcbf2_9ce4_8422_2325u64;
    for path in paths {
        println!("cargo:rerun-if-changed={}", path.display());
        let text = std::fs::read(path).unwrap_or_default();
        let name = path.to_string_lossy().replace('\\', "/");
        let artwork = path.extension().is_some_and(|ext| ext == "png" || ext == "jpg");
        for byte in name.bytes().chain(text.into_iter().filter(|&b| artwork || b != b'\r')) {
            key = (key ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    key
}

/// The code under `folder` (Rust and shaders), but tests: into `found`.
fn code_in(folder: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" {
                code_in(&path, found);
            }
        } else if (name.ends_with(".rs") || name.ends_with(".wgsl"))
            && name != "tests.rs"
            && !name.ends_with("_tests.rs")
        {
            found.push(path);
        }
    }
}
