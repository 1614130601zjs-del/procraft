//! An example ProCraft plugin, built against `procraft@1`:
//!
//! - a command, "Add a Hello layer", in the Layers panel: a new layer named Hello with a frame painted
//!   round it in the paint colour, the canvas fitted to the window, and a panel opened;
//! - the panel: a slider for the frame's width and a button that paints it again;
//! - its settings on its card: whether it counts strokes, and the frame's width;
//! - an event: each stroke ended is counted, kept between starts.
//!
//! Build it with `python tools/pack_plugin_v2.py sdk/examples/hello-panel --out <folder>`.

use procraft_plugin::serde_json::{Value, json};
use procraft_plugin::{Plugin, Result, brush, commands, document, events, layers, pixels, storage, ui};

#[derive(Default)]
struct HelloPanel {
    /// The frame's width, canvas pixels.
    frame: u32,
    counting: bool,
    /// The Hello layer it made last.
    layer: Option<u64>,
}

impl HelloPanel {
    fn settings(&mut self) {
        let values = ui::setting_values().unwrap_or_default();
        self.counting = values.get("count_strokes").and_then(Value::as_bool).unwrap_or(true);
        self.frame = values.get("frame").and_then(Value::as_f64).map_or(4, |w| w.round().clamp(1.0, 64.0) as u32);
    }

    /// A frame `self.frame` wide painted round `layer`, in the paint colour.
    fn paint_frame(&self, layer: u64) -> Result<()> {
        let info = document::info()?;
        let (w, h) = (info.width, info.height);
        let rgb = brush::colour()?;
        let pixel = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 255];
        let side = self.frame.min(w / 2).min(h / 2).max(1);
        let row = |width: u32, height: u32| pixel.repeat((width * height) as usize);
        pixels::write(layer, 0, 0, w, side, &row(w, side))?;
        pixels::write(layer, 0, (h - side) as i32, w, side, &row(w, side))?;
        pixels::write(layer, 0, 0, side, h, &row(side, h))?;
        pixels::write(layer, (w - side) as i32, 0, side, h, &row(side, h))?;
        Ok(())
    }

    fn show_panel(&self) {
        let _ = ui::Panel::new("hello", "Hello")
            .slider("frame", "Frame", 1.0, 64.0, 1.0, self.frame as f32, " px")
            .button("repaint", "Paint the frame again")
            .text("Paints on the Hello layer.")
            .show();
    }

    fn add(&self, key: &str, by: i64) {
        let now = storage::get(key).ok().flatten().and_then(|v| v.as_i64()).unwrap_or(0);
        let _ = storage::set(key, json!(now + by));
    }
}

impl Plugin for HelloPanel {
    fn start(&mut self) -> Result<()> {
        commands::register("hello", "Add a Hello layer")?;
        commands::register("panel", "Hello panel")?;
        ui::menu_item("hello", "Add a Hello layer", "hello", ui::Place::Layers)?;
        ui::menu_item("panel", "Open the Hello panel", "panel", ui::Place::Card)?;
        ui::settings(&[
            ui::Setting::switch("count_strokes", "Count strokes", true),
            ui::Setting::slider("frame", "Frame", 1.0, 64.0, 1.0, 4.0, " px"),
        ])?;
        events::subscribe(&[events::STROKE_END, events::DOCUMENT_OPEN])?;
        self.settings();
        Ok(())
    }

    fn command(&mut self, name: &str, _args: Value) {
        match name {
            "hello" => {
                let Ok(layer) = layers::add(Some("Hello")) else { return };
                self.layer = Some(layer);
                let _ = storage::set("hello_layer", json!(layer));
                let painted = self.paint_frame(layer).is_ok();
                let _ = storage::set("painted", json!(painted));
                // one of the app's own commands, as if tapped
                let _ = commands::run("view.fit", Value::Null);
                self.show_panel();
            }
            "panel" => self.show_panel(),
            _ => {}
        }
    }

    fn panel(&mut self, _panel: &str, key: Option<&str>, value: f64) {
        match key {
            Some("frame") => self.frame = value.round().clamp(1.0, 64.0) as u32,
            Some("repaint") => {
                if let Some(layer) = self.layer {
                    let _ = self.paint_frame(layer);
                }
                self.add("repainted", 1);
            }
            _ => {}
        }
    }

    fn setting(&mut self, _key: &str, _value: Value) {
        self.settings();
    }

    fn event(&mut self, event: &str, _fields: Value) {
        match event {
            events::STROKE_END if self.counting => self.add("strokes", 1),
            events::DOCUMENT_OPEN => self.add("opened", 1),
            _ => {}
        }
    }
}

procraft_plugin::export!(HelloPanel);
