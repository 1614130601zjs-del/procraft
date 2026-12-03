//! View tools: how the canvas shows on the screen, four features each with a switch of its own and
//! its controls under it. Value check: Values only shows the canvas in greys ([`values`]).
//! Reference windows: more than one Reference window open at once ([`references`]). Rotation reset:
//! Reset rotation turns the canvas upright, and pinching can keep its turn and its fit
//! ([`rotation`]). Smooth when zoomed: the canvas smoothed between its pixels however far it is
//! zoomed in ([`smooth`]). What is saved, exported and picked stays as it is. It's a plugin made of
//! those features, not part of the app: `tools/pack_plugin.py` makes a `.procraft-plugin` file of it.
//!
//! A version 2 plugin (`docs/plugins/v2.md`), its card its manifest's. As it starts and as its card
//! changes, it works out what each feature that is on asks of the app: Values only through the
//! `view_look` door (answered by [`values`] in the copy of this code behind its doors, told the
//! card's values by place), and the others as values of the app's own it holds (Reference windows,
//! the gesture locks, smoothing). Reset rotation comes as a command, and turns the canvas.

mod references;
mod rotation;
mod smooth;
mod values;

/// The controls by their place in the manifest, as they start: each feature's switch off.
const STARTS: [f32; 10] = [0.0, 0.0, 1.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 0.0];
static CONTROLS: kit::Controls<10> = kit::Controls::new(STARTS);
kit::controls!(CONTROLS);

/// Value check's switch, then its own: Values only, and its contrast.
pub const VALUE_CHECK: usize = 0;
pub const VALUES: usize = 1;
pub const CONTRAST: usize = 2;
/// Reference windows' switch, then its own: how many windows at once.
pub const REFERENCE_WINDOWS: usize = 3;
pub const WINDOWS: usize = 4;
/// Rotation reset's switch, then its own: where Reset rotation turns to (0 upright, 1 the nearest
/// right angle), whether pinching keeps the turn, and whether a quick pinch keeps from fitting.
pub const ROTATION_RESET: usize = 5;
pub const TO: usize = 6;
pub const LOCK: usize = 7;
pub const NO_FIT: usize = 8;
/// Smooth when zoomed's switch, with nothing of its own under it.
pub const SMOOTH_ZOOM: usize = 9;

/// The card's controls by key, in their place in the manifest.
const KEYS: [&str; 10] = [
    "value_check",
    "values",
    "contrast",
    "reference_windows",
    "windows",
    "rotation_reset",
    "to",
    "lock",
    "no_fit",
    "smooth_zoom",
];

/// The card as it is now, told to this copy's controls as the copy behind the doors is told them.
fn read_card() -> procraft_plugin::Result<()> {
    let values = procraft_plugin::ui::setting_values()?;
    for (at, key) in KEYS.iter().enumerate() {
        let value = match values.get(*key) {
            Some(procraft_plugin::serde_json::Value::Bool(on)) => f32::from(u8::from(*on)),
            Some(value) => value.as_f64().unwrap_or(0.0) as f32,
            None => continue,
        };
        procraft_control(at as i32, value);
    }
    Ok(())
}

/// The app's switch `key` held on, or let go.
fn hold_switch(key: &str, on: bool) -> procraft_plugin::Result<()> {
    if on { procraft_plugin::app::hold(key, true.into()) } else { procraft_plugin::app::release(key) }
}

/// What each feature that is on asks of the app, as the card is now.
fn follow() -> procraft_plugin::Result<()> {
    use procraft_plugin::{app, doors};
    read_card()?;
    if CONTROLS.on(VALUE_CHECK) { doors::open("view_look")? } else { doors::close("view_look")? }
    if CONTROLS.on(REFERENCE_WINDOWS) {
        app::hold("reference.windows", references::procraft_reference_windows().into())?;
    } else {
        app::release("reference.windows")?;
    }
    hold_switch("gesture.keep_turn", rotation::procraft_gesture_lock(rotation::TURN) != 0)?;
    hold_switch("gesture.keep_fit", rotation::procraft_gesture_lock(rotation::FIT) != 0)?;
    hold_switch("view.smooth", smooth::procraft_view_smooth() != 0)
}

#[derive(Default)]
struct ViewTools;

impl procraft_plugin::Plugin for ViewTools {
    fn start(&mut self) -> procraft_plugin::Result<()> {
        follow()
    }

    fn setting(&mut self, _key: &str, _value: procraft_plugin::serde_json::Value) {
        let _ = follow();
    }

    fn command(&mut self, name: &str, _args: procraft_plugin::serde_json::Value) {
        if name == "reset" {
            let _ = read_card();
            rotation::reset_rotation();
        }
    }
}

procraft_plugin::export!(ViewTools);

/// Each feature's switch, in order: what comes after one, up to the next, is its own.
#[cfg(test)]
const FEATURES: [usize; 4] = [VALUE_CHECK, REFERENCE_WINDOWS, ROTATION_RESET, SMOOTH_ZOOM];

/// The tests one at a time, as they share the controls.
#[cfg(test)]
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A test's turn on `feature`: its controls as they start, then its switch on. The other features'
/// controls are left as they are.
#[cfg(test)]
fn fresh(feature: usize) -> std::sync::MutexGuard<'static, ()> {
    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let end = FEATURES.iter().copied().find(|&next| next > feature).unwrap_or(STARTS.len());
    for (at, start) in STARTS.iter().enumerate().take(end).skip(feature) {
        procraft_control(at as i32, *start);
    }
    procraft_control(feature as i32, 1.0);
    turn
}
