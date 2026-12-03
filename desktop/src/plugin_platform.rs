//! What version 2 plugins ask of the desktop app (crates/core plugins/v2.rs): a repaint when one
//! changed something the interface shows, from a plugin's thread. Requests and pickers come with
//! the plugin list (docs/plugins/v2.md, step 2): until then they answer that the desktop can't.

use procraft_core::{PluginPlatform, PluginRequest, PluginResponse};

pub struct DesktopPlatform(pub egui::Context);

impl PluginPlatform for DesktopPlatform {
    fn wake(&self) {
        self.0.request_repaint();
    }

    fn fetch(&self, _request: PluginRequest) -> PluginResponse {
        PluginResponse {
            status: 0,
            headers: Vec::new(),
            body: Vec::new(),
            error: Some("the desktop app can't make requests for plugins yet".to_owned()),
        }
    }

    fn pick_file(&self, _plugin: String, _request: u64, _accept: Vec<String>) -> bool {
        false
    }
}
