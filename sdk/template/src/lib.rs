//! A ProCraft plugin. Rename it in `Cargo.toml` and `manifest.json`, then build it with
//! `python tools/pack_plugin_v2.py <this folder> --out <folder>` and import the `.procraft-plugin`
//! file on the Plugins page (Restricted mode off).

use procraft_plugin::serde_json::Value;
use procraft_plugin::{Plugin, Result, commands, ui};

#[derive(Default)]
struct YourPlugin;

impl Plugin for YourPlugin {
    fn start(&mut self) -> Result<()> {
        commands::register("hello", "Say hello")?;
        ui::menu_item("hello", "Say hello", "hello", ui::Place::Card)?;
        Ok(())
    }

    fn command(&mut self, name: &str, _args: Value) {
        if name == "hello" {
            let _ = ui::notice("Hello from your plugin");
        }
    }
}

procraft_plugin::export!(YourPlugin);
