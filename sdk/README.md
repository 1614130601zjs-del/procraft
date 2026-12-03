# ProCraft plugin SDK

Write plugins for ProCraft in Rust. A plugin is one `.wasm` file that runs the same on Android, the
iPad, Windows, macOS and Linux. It can do anything the app can do: run any of the app's commands,
read and change the artwork, show panels and menu items, keep settings and files, and use the
network.

- [`procraft-plugin/`](procraft-plugin): the crate. Safe Rust over the `procraft@1` interface.
- [`template/`](template): a plugin to start from.
- [`examples/hello-panel/`](examples/hello-panel): a command, a menu item, a panel, settings and
  an event.

The whole design is in [`docs/plugins/v2.md`](../docs/plugins/v2.md).

**Other languages.** The interface is described once, language-neutrally, in WIT:
[`docs/plugins/procraft-plugin.wit`](../docs/plugins/procraft-plugin.wit) (`procraft:plugin@1`).
Any language that builds a WebAssembly module can implement it through the small core ABI that
file's header describes. A C header (`procraft_plugin.h`, for C, C++ and Zig) and a JavaScript and
TypeScript path come next; see "Languages" in the design.

## Updates don't break plugins

A plugin you build today keeps working on every later ProCraft:

- The interface it imports, `procraft@1`, stays for good. If an incompatible change is ever needed,
  it comes as `procraft@2`, and the app goes on giving `procraft@1` too.
- Methods, their arguments, events, message fields and command names are only ever added. A reply
  may gain fields; the crate passes over fields it doesn't know.
- A command or method that gets a new name keeps its old one. A deprecated one goes on working;
  the crate marks it so you see it when you build.
- Your manifest says the oldest app it needs (`minAppVersion`), so an older app never offers a
  plugin it can't run.
- The app's tests load plugins built against every interface it has shipped, on every change.

## Start a plugin

1. Install Rust (rustup.rs) and the WebAssembly target: `rustup target add wasm32-unknown-unknown`.
2. Copy `template/` somewhere of your own. Point its `procraft-plugin` dependency at this folder
   (or, once it's published, at the crate's version).
3. Edit `manifest.json`: an `id` of your own (`yourname.plugin-name`), a name, an author, a
   description, and `minAppVersion` the ProCraft you test on.
4. Build and pack it: `python tools/pack_plugin_v2.py <your folder> --out <somewhere>` from a copy
   of the ProCraft repository. That writes `<id>.procraft-plugin`.
5. In ProCraft: Actions › Prefs › Plugins, turn Restricted mode off, Import the file, and turn it on.

```rust
use procraft_plugin::serde_json::Value;
use procraft_plugin::{commands, layers, ui, Plugin, Result};

#[derive(Default)]
struct MyPlugin;

impl Plugin for MyPlugin {
    fn start(&mut self) -> Result<()> {
        commands::register("hello", "Add a Hello layer")?;
        ui::menu_item("hello", "Add a Hello layer", "hello", ui::Place::Layers)?;
        Ok(())
    }

    fn command(&mut self, name: &str, _args: Value) {
        if name == "hello" {
            let _ = layers::add(Some("Hello"));
        }
    }
}

procraft_plugin::export!(MyPlugin);
```

## What the crate has

| Module | |
|---|---|
| `commands` | `list`, `run` any of the app's commands by name (`layer.new`, `view.fit`, …), `register` your own |
| `document`, `layers`, `pixels`, `selection` | The artwork open: its layers, their pixels, the selection |
| `brush` | The brush's size and opacity, the paint colour, the tool |
| `ui` | Menu items, panels, notices, your settings |
| `events` | `stroke.end`, `layer.add`, `layer.change`, `document.open`, `document.save`, `colour.change`, `tool.change` |
| `storage`, `files` | What you keep, your own folder, files you ship in `assets/`, files the person picks |
| `timers`, `http` | Timers, and HTTP requests |
| `app` | The app's version and platform |

Everything that reaches your plugin comes to one of `Plugin`'s methods, one at a time on a thread of
its own: you need no locks, and nothing you do holds up the app. What one message changes in the
artwork is one step undo takes back.
