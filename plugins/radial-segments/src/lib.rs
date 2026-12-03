//! Radial symmetry segments: the Drawing Guide's radial symmetry makes as many parts as its slider
//! says (2 to 32), not only eight. A version 2 plugin (`docs/plugins/v2.md`): it holds the app's value
//! `guide.radial_segments` while it runs, and the app's radial symmetry draws that many; drawing the
//! copies stays the app's. Its slider is its manifest's card, kept by the app.
//! `python tools/pack_plugin.py --bundle` packs it with the others.

use procraft_plugin::serde_json::Value;
use procraft_plugin::{Plugin, Result, app, ui};

/// The app's value it holds, and its slider's key.
const SEGMENTS: &str = "guide.radial_segments";
const PARTS: &str = "parts";

/// How many parts a slider at `value` makes: a whole number from 2 to 32 (one between steps goes
/// down).
fn parts(value: f64) -> i64 {
    if value.is_finite() { (value as i64).clamp(2, 32) } else { 8 }
}

#[derive(Default)]
struct RadialSegments;

fn hold(value: f64) -> Result<()> {
    app::hold(SEGMENTS, Value::from(parts(value)))
}

impl Plugin for RadialSegments {
    fn start(&mut self) -> Result<()> {
        let now = ui::setting_values()?.get(PARTS).and_then(Value::as_f64).unwrap_or(8.0);
        hold(now)
    }

    fn setting(&mut self, key: &str, value: Value) {
        if key == PARTS {
            let _ = hold(value.as_f64().unwrap_or(8.0));
        }
    }
}

procraft_plugin::export!(RadialSegments);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_makes_two_to_thirty_two_parts() {
        assert_eq!(parts(8.0), 8);
        assert_eq!(parts(2.0), 2);
        assert_eq!(parts(32.0), 32);
        assert_eq!(parts(1.0), 2);
        assert_eq!(parts(40.0), 32);
        assert_eq!(parts(12.7), 12);
        assert_eq!(parts(f64::NAN), 8);
    }
}
