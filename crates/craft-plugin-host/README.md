# craft-plugin-host

The app side of the Craft apps' plugin system: what every app does the same way, kept here once and
copied into each app (ProCraft: `crates/craft-plugin-host`) by its `tools/sync_craft_plugins.py`.

- `format`: one format. Files are `.craft-plugin` (`.procraft-plugin` and `.tooncraft-plugin` read
  the same), modules import `craft@1` (`procraft@1`, `tooncraft@1` link to the same functions), and a
  manifest's `apps` names the apps it runs in with the oldest version of each.
- `package`, `manifest`, `zip`, `digest`, `text`: plugin files and kept folders, checked before
  anything in them is used.
- `abi`: the version 2 interface a module is built against.
- `trust`: the app's own plugins known by what their file holds, Restricted mode, safe mode.
- `runtime`: the engines, behind one interface shaped like wasmi's. wasmi everywhere; with the
  `jit` feature, wasmtime with Cranelift on 64-bit Android, Linux, macOS and Windows on x64 (not
  Windows on ARM, where wasmtime's support is young), its compiled modules kept on disk
  (`runtime::set_cache_dir`). The interpreter checks every module, both engines take the same
  features, and fuel is counted in the interpreter's steps on both, so a file runs, is refused or is
  stopped the same on every device. `CRAFT_PLUGIN_ENGINE=interpreter` runs everything on the
  interpreter. On Android the compiler checks bounds in its code rather than through signals (the
  app's runtime has handlers of its own).
- `app`: the traits an app implements (`ArtworkAccess`, `AppCommands`, `PluginPlatform`, `Storage`)
  and the values of its features plugins may hold (`AppValue`).
- `stop`: why a plugin stopped (`Stop`), in the words its card shows, and a panic counted as a crash.
- `doors`: the doors there are (`DOORS`, only ever added to; each app answers its own list), the copy
  of a plugin's code a door goes through (`DoorCopy`: its own memory, told the plugin's settings,
  exports under its module's prefix, calling nothing of the app's, capped), and which plugin answers
  each door (`OpenDoors`).
- `brushes`: brush engines behind the `brush_engine` door: the engines a plugin declares, the
  records each call is handed and answers, looks and dabs read back app-neutrally, and the calls on
  a door copy. Laying the dabs is each app's own.
- `records`: the field records doors hand back and forth.
- `events`: every event a plugin may subscribe to, its name and bit, the same in every app.
- `folders`: folders a person grants a plugin (`Grants`, kept with it), the app's way into them
  (`FolderAccess`; `PlainFolderAccess` on the desktop), the `files.*` methods with a `folder`,
  each folder's notes (`files.note`), and `files.copy` between the plugin's own folder and those.
- `documents`: the app's documents as a plugin reaches them (`DocumentAccess`): `gallery.list`,
  `document.export` (the file Share makes, into a folder or handed over) and `gallery.import`.

Nothing here names an app's document, interface or bindings.

## Checks

```
cargo fmt --all --check
cargo clippy --all-targets --features jit -- -D warnings
cargo test --features jit
cargo test                       # the interpreter alone, as on the iPad
```
