//! A plugin's granted folders: kept with it, reached through the app's way into folders, and
//! nothing else.

use super::*;

struct Files;

impl Storage for Files {}

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("craft-folders-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn grants_are_kept_with_the_plugin_each_folder_once() {
    let store = dir("grants");
    let mut grants = Grants::read(&store, "jane.sync");
    assert_eq!(grants, Grants::default());
    let first = grants.grant("/a/folder", "Folder").unwrap();
    assert_eq!(grants.grant("/a/folder", "Again"), Some(first.clone()), "a folder granted again keeps its handle");
    let second = grants.grant("content://tree/x", "Drive").unwrap();
    assert_ne!(first, second);
    grants.write(&Files, &store, "jane.sync").unwrap();
    let read = Grants::read(&store, "jane.sync");
    assert_eq!(read, grants);
    assert_eq!(read.to_json(), json!([{ "folder": "f1", "label": "Folder" }, { "folder": "f2", "label": "Drive" }]));
    assert!(grants.revoke(&first) && !grants.revoke(&first));
    // one granted on its card, under the control's key
    grants.insert("folder", Grant { location: "/card/folder".into(), label: "Folder".into() });
    assert_eq!(grants.get("folder").map(|g| g.location.as_str()), Some("/card/folder"));
    assert!(grants.revoke("folder"));
    for n in 0..MOST_GRANTS {
        let _ = grants.grant(&format!("/many/{n}"), "Many");
    }
    assert_eq!(grants.all().count(), MOST_GRANTS);
    assert_eq!(grants.grant("/one/more", "More"), None);
    // a file that doesn't read is none
    std::fs::write(store.join("jane.sync").join(GRANTS_FILE), "{ not json").unwrap();
    assert_eq!(Grants::read(&store, "jane.sync"), Grants::default());
    let _ = std::fs::remove_dir_all(&store);
}

#[test]
fn a_granted_folder_s_files_are_listed_written_read_and_renamed_and_only_its_own() {
    let (store, folder) = (dir("store"), dir("folder"));
    let mut grants = Grants::default();
    let handle = grants.grant(&folder.to_string_lossy(), "Sync").unwrap();
    let scratch = store.join("jane.sync").join("scratch");
    let at = FolderCall { grants: &grants, access: Some(&PlainFolderAccess), scratch: &scratch };
    let on = |args: Value| {
        let mut args = args;
        args["folder"] = json!(handle);
        args
    };
    assert_eq!(call("files.list", &on(json!({})), &at), Ok(json!([])));
    let written =
        call("files.write", &on(json!({ "path": "Cat.art", "data": crate::text::base64_encode(b"cat") })), &at)
            .unwrap();
    assert_eq!((written["name"].as_str(), written["size"].as_u64()), (Some("Cat.art"), Some(3)));
    assert_eq!(std::fs::read(folder.join("Cat.art")).unwrap(), b"cat");
    let read = call("files.read", &on(json!({ "path": "Cat.art" })), &at).unwrap();
    assert_eq!(read["data"].as_str().and_then(crate::text::base64_decode), Some(b"cat".to_vec()));
    let renamed = call("files.rename", &on(json!({ "path": "Cat.art", "to": "Dog.art" })), &at).unwrap();
    assert_eq!(renamed["name"], "Dog.art");
    let listed = call("files.list", &on(json!({})), &at).unwrap();
    assert_eq!(listed.as_array().map(Vec::len), Some(1));
    // nothing reaches out of the folder, or past what is granted
    for path in ["../out", "a/b", ".hidden", "", "c:x"] {
        let refused = call("files.write", &on(json!({ "path": path, "data": "" })), &at);
        assert_eq!(refused.map_err(|e| e.code), Err("bad_arguments"), "{path:?}");
    }
    assert_eq!(call("files.read", &on(json!({ "path": "None.art" })), &at).map_err(|e| e.code), Err("not_found"));
    let elsewhere = call("files.list", &json!({ "folder": "f9" }), &at);
    assert_eq!(elsewhere.map_err(|e| e.code), Err("not_found"));
    assert_eq!(call("files.folders", &json!({}), &at), Ok(json!([{ "folder": handle, "label": "Sync" }])));
    // no file left on its way
    assert!(std::fs::read_dir(&scratch).map(|d| d.count()).unwrap_or(0) == 0);
    // an app with no way into folders, a folder gone
    let none = FolderCall { grants: &grants, access: None, scratch: &scratch };
    assert_eq!(call("files.list", &on(json!({})), &none).map_err(|e| e.code), Err("unsupported"));
    let _ = std::fs::remove_dir_all(&folder);
    assert_eq!(call("files.list", &on(json!({})), &at).map_err(|e| e.code), Err("unreachable"));
    let _ = std::fs::remove_dir_all(&store);
}

#[test]
fn file_names_in_a_folder_reach_nothing_else() {
    for name in ["Cat.procraft", "a b (2).png", "émoji ✓.txt"] {
        assert!(plain_name(name), "{name}");
    }
    for name in ["", ".", "..", ".x", "a/b", "a\\b", "c:", "a\0b", "a\nb"] {
        assert!(!plain_name(name), "{name:?}");
    }
    assert!(!plain_name(&"x".repeat(256)));
}
