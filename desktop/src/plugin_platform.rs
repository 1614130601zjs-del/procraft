//! What plugins ask of the desktop app (crates/core plugins/v2.rs): the window drawn again when
//! one changed something the interface shows, from a plugin's thread (a version 2 plugin's, or the
//! one a plugin's code compiled on, the plugin now on). Requests and pickers come with the plugin
//! list (docs/plugins/v2.md, step 2): until then they answer that the desktop can't.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use procraft_core::{PluginPlatform, PluginRequest, PluginResponse};
use winit::event_loop::EventLoopProxy;

pub struct DesktopPlatform(pub egui::Context);

/// The window's event loop, woken as a plugin wakes the app (see [`wake_window_with`]).
static WINDOW: OnceLock<Mutex<EventLoopProxy<()>>> = OnceLock::new();

/// Whether a plugin woke the app since the window last drew for it.
static WOKEN: AtomicBool = AtomicBool::new(false);

/// A plugin's wake comes to the window through `wake`: egui's own repaint asked from another thread
/// doesn't wake a window waiting for events, so what the plugin changed (the library's strokes in
/// its colour, say) would show only at the next input.
pub fn wake_window_with(wake: EventLoopProxy<()>) {
    let _ = WINDOW.set(Mutex::new(wake));
}

/// Whether a plugin woke the app since this was last asked: the window is then drawn again.
pub fn take_woken() -> bool {
    WOKEN.swap(false, Ordering::AcqRel)
}

impl PluginPlatform for DesktopPlatform {
    fn wake(&self) {
        self.0.request_repaint();
        WOKEN.store(true, Ordering::Release);
        if let Some(window) = WINDOW.get() {
            let _ = window.lock().unwrap_or_else(|e| e.into_inner()).send_event(());
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_waking_the_app_has_the_window_drawn_again() {
        DesktopPlatform(egui::Context::default()).wake();
        assert!(take_woken());
    }
}
