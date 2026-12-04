//! The shared plugin crates copied into this app (`tools/sync_craft_plugins.py`) are as they were
//! copied: each copy's files match the digest its `VENDORED` names, so a change is made in the
//! craft-plugins repository and synced, never in the copy alone. With `CRAFT_PLUGINS` naming that
//! repository, the copy is also checked against it as it is now.

use std::path::{Path, PathBuf};

/// Each shared crate, and where its copy lives here (as the sync script has them).
const CRATES: [(&str, &str); 2] =
    [("craft-plugin-sdk", "sdk/procraft-plugin"), ("craft-plugin-host", "crates/craft-plugin-host")];

fn files(folder: &Path, at: &str, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(folder.join(at)).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        if name.starts_with('.') || name == "VENDORED" || name == "target" {
            continue;
        }
        let path = if at.is_empty() { name } else { format!("{at}/{name}") };
        if entry.file_type().unwrap().is_dir() { files(folder, &path, found) } else { found.push(path) }
    }
}

/// As the sync script works it out: each file's path, size and bytes (line ends as LF), in order.
fn digest(folder: &Path) -> String {
    let mut found = Vec::new();
    files(folder, "", &mut found);
    found.sort();
    let mut all = Vec::new();
    for path in found {
        let text = std::fs::read(folder.join(&path)).unwrap();
        let mut data = Vec::with_capacity(text.len());
        let mut bytes = text.iter().peekable();
        while let Some(&b) = bytes.next() {
            if b == b'\r' && bytes.peek() == Some(&&b'\n') {
                continue;
            }
            data.push(b);
        }
        all.extend_from_slice(format!("{path}\n{}\n", data.len()).as_bytes());
        all.extend_from_slice(&data);
    }
    crate::plugin_file::sha256(&all)
}

#[test]
fn each_shared_crate_s_copy_is_as_it_was_synced() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, here) in CRATES {
        let copy = root.join(here);
        let noted = std::fs::read_to_string(copy.join("VENDORED")).unwrap();
        let fields: Vec<&str> = noted.split_whitespace().collect();
        assert_eq!(fields.get(1).copied(), Some(name), "{noted}");
        let made = digest(&copy);
        assert_eq!(
            fields.get(3).copied(),
            Some(made.as_str()),
            "{here} was changed here: change craft-plugins and run python tools/sync_craft_plugins.py"
        );
        if let Some(shared) = std::env::var_os("CRAFT_PLUGINS").map(PathBuf::from) {
            assert_eq!(digest(&shared.join(name)), made, "{here} differs from craft-plugins: sync it");
        }
    }
}
