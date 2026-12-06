//! The QuickMenu's actions: what each of its six buttons can be set to, by the name its picker
//! lists, the picker's order, the buttons a menu starts with, and how the buttons are kept. What
//! an action does stays with each app, as it opens their panels and tools.

/// What a QuickMenu button can be set to. The adjustments are listed under Adjustments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum QuickAction {
    None,
    Guide2d,
    ActualSize,
    AddText,
    AlphaLock,
    AnimationAssist,
    BrushScaling,
    ClearLayer,
    CopyPasteMenu,
    Clone,
    Copy,
    CopyCanvas,
    Cut,
    DeleteLayer,
    DrawingAssist,
    DuplicateLayer,
    Erase,
    Eyedropper,
    FillLayer,
    FitCanvas,
    FlipHorizontal,
    FlipVertical,
    Interface,
    GuideIsometric,
    LayerSelect,
    LayerOpacity,
    LayerVisibility,
    Liquify,
    MergeDown,
    NewLayer,
    NextFrame,
    OnionSkin,
    Adjustments,
    Colors,
    Layers,
    PageAssist,
    Paint,
    Paste,
    GuidePerspective,
    PreviousBrush,
    SwapColors,
    PreviousFrame,
    ProjectCanvas,
    QuickshapeOn,
    Quickshape,
    Recolor,
    Redo,
    Reference,
    Brushes,
    SelectLayer,
    Selection,
    CompanionMove,
    CompanionZoom,
    Smudge,
    Solo,
    GuideSymmetry,
    Transform,
    Undo,
    Bloom,
    ChromaticAberration,
    ColorBalance,
    Curves,
    GaussianBlur,
    Glitch,
    GradientMap,
    Halftone,
    Hsb,
    MotionBlur,
    Noise,
    PerspectiveBlur,
    Sharpen,
}

/// Each action: the name it is kept under (so a button keeps its action when the label changes),
/// its label, and whether it is one of the adjustments.
const ACTIONS: [(QuickAction, &str, &str, bool); 71] = [
    (QuickAction::None, "NONE", crate::message!("No Action"), false),
    (QuickAction::Guide2d, "GUIDE_2D", crate::message!("2D Guide visibility"), false),
    (QuickAction::ActualSize, "ACTUAL_SIZE", crate::message!("Actual size"), false),
    (QuickAction::AddText, "ADD_TEXT", crate::message!("Add Text"), false),
    (QuickAction::AlphaLock, "ALPHA_LOCK", crate::message!("Alpha Lock"), false),
    (QuickAction::AnimationAssist, "ANIMATION_ASSIST", crate::message!("Animation Assist"), false),
    (QuickAction::BrushScaling, "BRUSH_SCALING", crate::message!("Brush scaling"), false),
    (QuickAction::ClearLayer, "CLEAR_LAYER", crate::message!("Clear layer"), false),
    (QuickAction::CopyPasteMenu, "COPY_PASTE_MENU", crate::message!("Clipboard"), false),
    (QuickAction::Clone, "CLONE", crate::message!("Clone"), false),
    (QuickAction::Copy, "COPY", crate::message!("Copy"), false),
    (QuickAction::CopyCanvas, "COPY_CANVAS", crate::message!("Copy canvas"), false),
    (QuickAction::Cut, "CUT", crate::message!("Cut"), false),
    (QuickAction::DeleteLayer, "DELETE_LAYER", crate::message!("Delete layer"), false),
    (QuickAction::DrawingAssist, "DRAWING_ASSIST", crate::message!("Drawing Assist"), false),
    (QuickAction::DuplicateLayer, "DUPLICATE_LAYER", crate::message!("Duplicate layer"), false),
    (QuickAction::Erase, "ERASE", crate::message!("Erase"), false),
    (QuickAction::Eyedropper, "EYEDROPPER", crate::message!("Eyedropper"), false),
    (QuickAction::FillLayer, "FILL_LAYER", crate::message!("Fill layer"), false),
    (QuickAction::FitCanvas, "FIT_CANVAS", crate::message!("Fit canvas"), false),
    (QuickAction::FlipHorizontal, "FLIP_HORIZONTAL", crate::message!("Flip horizontally"), false),
    (QuickAction::FlipVertical, "FLIP_VERTICAL", crate::message!("Flip vertically"), false),
    (QuickAction::Interface, "INTERFACE", crate::message!("Full screen"), false),
    (QuickAction::GuideIsometric, "GUIDE_ISOMETRIC", crate::message!("Isometric Guide visibility"), false),
    (QuickAction::LayerSelect, "LAYER_SELECT", crate::message!("Layer Select"), false),
    (QuickAction::LayerOpacity, "LAYER_OPACITY", crate::message!("Layer opacity"), false),
    (QuickAction::LayerVisibility, "LAYER_VISIBILITY", crate::message!("Layer visibility"), false),
    (QuickAction::Liquify, "LIQUIFY", crate::message!("Liquify"), false),
    (QuickAction::MergeDown, "MERGE_DOWN", crate::message!("Merge down"), false),
    (QuickAction::NewLayer, "NEW_LAYER", crate::message!("New layer"), false),
    (QuickAction::NextFrame, "NEXT_FRAME", crate::message!("Next frame"), false),
    (QuickAction::OnionSkin, "ONION_SKIN", crate::message!("Onion skin"), false),
    (QuickAction::Adjustments, "ADJUSTMENTS", crate::message!("Open Adjustments"), false),
    (QuickAction::Colors, "COLORS", crate::message!("Open Color panel"), false),
    (QuickAction::Layers, "LAYERS", crate::message!("Open Layers panel"), false),
    (QuickAction::PageAssist, "PAGE_ASSIST", crate::message!("Page Assist"), false),
    (QuickAction::Paint, "PAINT", crate::message!("Paint"), false),
    (QuickAction::Paste, "PASTE", crate::message!("Paste"), false),
    (QuickAction::GuidePerspective, "GUIDE_PERSPECTIVE", crate::message!("Perspective Guide visibility"), false),
    (QuickAction::PreviousBrush, "PREVIOUS_BRUSH", crate::message!("Previous brush"), false),
    (QuickAction::SwapColors, "SWAP_COLORS", crate::message!("Previous color"), false),
    (QuickAction::PreviousFrame, "PREVIOUS_FRAME", crate::message!("Previous frame"), false),
    (QuickAction::ProjectCanvas, "PROJECT_CANVAS", crate::message!("Project canvas"), false),
    (QuickAction::QuickshapeOn, "QUICKSHAPE_ON", crate::message!("QuickShape"), false),
    (QuickAction::Quickshape, "QUICKSHAPE", crate::message!("QuickShape stroke"), false),
    (QuickAction::Recolor, "RECOLOR", crate::message!("Recolor"), false),
    (QuickAction::Redo, "REDO", crate::message!("Redo"), false),
    (QuickAction::Reference, "REFERENCE", crate::message!("Reference"), false),
    (QuickAction::Brushes, "BRUSHES", crate::message!("Select brush"), false),
    (QuickAction::SelectLayer, "SELECT_LAYER", crate::message!("Select layer contents"), false),
    (QuickAction::Selection, "SELECTION", crate::message!("Selection tool"), false),
    (QuickAction::CompanionMove, "COMPANION_MOVE", crate::message!("Single touch move"), false),
    (QuickAction::CompanionZoom, "COMPANION_ZOOM", crate::message!("Single touch zoom"), false),
    (QuickAction::Smudge, "SMUDGE", crate::message!("Smudge"), false),
    (QuickAction::Solo, "SOLO", crate::message!("Solo visibility"), false),
    (QuickAction::GuideSymmetry, "GUIDE_SYMMETRY", crate::message!("Symmetry Guide visibility"), false),
    (QuickAction::Transform, "TRANSFORM", crate::message!("Transform tool"), false),
    (QuickAction::Undo, "UNDO", crate::message!("Undo"), false),
    (QuickAction::Bloom, "BLOOM", crate::message!("Bloom"), true),
    (QuickAction::ChromaticAberration, "CHROMATIC_ABERRATION", crate::message!("Chromatic Aberration"), true),
    (QuickAction::ColorBalance, "COLOR_BALANCE", crate::message!("Color Balance"), true),
    (QuickAction::Curves, "CURVES", crate::message!("Curves"), true),
    (QuickAction::GaussianBlur, "GAUSSIAN_BLUR", crate::message!("Gaussian Blur"), true),
    (QuickAction::Glitch, "GLITCH", crate::message!("Glitch"), true),
    (QuickAction::GradientMap, "GRADIENT_MAP", crate::message!("Gradient Map"), true),
    (QuickAction::Halftone, "HALFTONE", crate::message!("Halftone"), true),
    (QuickAction::Hsb, "HSB", crate::message!("Hue, Saturation, Brightness"), true),
    (QuickAction::MotionBlur, "MOTION_BLUR", crate::message!("Motion Blur"), true),
    (QuickAction::Noise, "NOISE", crate::message!("Noise"), true),
    (QuickAction::PerspectiveBlur, "PERSPECTIVE_BLUR", crate::message!("Perspective Blur"), true),
    (QuickAction::Sharpen, "SHARPEN", crate::message!("Sharpen"), true),
];

/// The buttons a QuickMenu starts with, clockwise from the top.
const DEFAULTS: [QuickAction; 6] = [
    QuickAction::NewLayer,
    QuickAction::FlipHorizontal,
    QuickAction::Copy,
    QuickAction::MergeDown,
    QuickAction::ClearLayer,
    QuickAction::FlipVertical,
];

fn entry(action: QuickAction) -> (QuickAction, &'static str, &'static str, bool) {
    ACTIONS.iter().copied().find(|e| e.0 == action).unwrap_or(ACTIONS[0])
}

/// What an action's row and button say.
#[uniffi::export]
pub fn quick_action_label(action: QuickAction) -> String {
    crate::tr(entry(action).2).to_owned()
}

/// Whether the action is one of the adjustments (listed under Adjustments).
#[uniffi::export]
pub fn quick_action_adjusts(action: QuickAction) -> bool {
    entry(action).3
}

/// The picker's rows: the actions by name (as written, capitals first), `None` for Adjustments.
#[uniffi::export]
pub fn quick_actions_listed() -> Vec<Option<QuickAction>> {
    let mut rows: Vec<(&str, Option<QuickAction>)> =
        ACTIONS.iter().filter(|e| !e.3).map(|e| (e.2, Some(e.0))).collect();
    rows.push(("Adjustments", None));
    rows.sort_by(|a, b| a.0.cmp(b.0));
    rows.into_iter().map(|r| r.1).collect()
}

/// The rows under Adjustments, by name.
#[uniffi::export]
pub fn quick_adjustments_listed() -> Vec<QuickAction> {
    let mut rows: Vec<(&str, QuickAction)> = ACTIONS.iter().filter(|e| e.3).map(|e| (e.2, e.0)).collect();
    rows.sort_by(|a, b| a.0.cmp(b.0));
    rows.into_iter().map(|r| r.1).collect()
}

/// The QuickMenu's buttons as kept in `saved` (see [`quick_menu_saved`]), or as a menu starts when
/// nothing is kept or it is not six. A name not known any more is No Action.
#[uniffi::export]
pub fn quick_menu_slots(saved: Option<String>) -> Vec<QuickAction> {
    let slots: Option<Vec<QuickAction>> = saved
        .map(|s| s.split(',').map(|n| ACTIONS.iter().find(|e| e.1 == n).map_or(QuickAction::None, |e| e.0)).collect());
    slots.filter(|s| s.len() == DEFAULTS.len()).unwrap_or_else(|| DEFAULTS.to_vec())
}

/// The QuickMenu's buttons as kept: their names, joined with commas.
#[uniffi::export]
pub fn quick_menu_saved(slots: Vec<QuickAction>) -> String {
    slots.iter().map(|&a| entry(a).1).collect::<Vec<_>>().join(",")
}

/// The pen's side buttons, as Pen buttons sets them.
const PEN_BUTTONS: usize = 2;

/// What the pen's two side buttons (the first, the second) are set to do, as kept in `saved` (see
/// [`pen_button_actions_saved`]): a QuickMenu action each, or `None` to do what Gesture controls
/// say, as they start. A name not known any more is `None`.
#[uniffi::export]
pub fn pen_button_actions(saved: Option<String>) -> Vec<Option<QuickAction>> {
    let mut actions: Vec<Option<QuickAction>> = saved
        .unwrap_or_default()
        .split(',')
        .take(PEN_BUTTONS)
        .map(|n| ACTIONS.iter().find(|e| e.1 == n).map(|e| e.0))
        .collect();
    actions.resize(PEN_BUTTONS, None);
    actions
}

/// The pen's buttons as kept: their actions' names (empty for Gesture controls'), joined with
/// commas.
#[uniffi::export]
pub fn pen_button_actions_saved(actions: Vec<Option<QuickAction>>) -> String {
    actions.iter().take(PEN_BUTTONS).map(|a| a.map_or("", |a| entry(a).1)).collect::<Vec<_>>().join(",")
}

/// The plugins' actions (`<id>.<key>`) the pen's two buttons are set to run, as kept in `saved`
/// (see [`pen_buttons_saved`]), `None` for a button set otherwise (interface 11).
#[uniffi::export]
pub fn pen_button_plugin_actions(saved: Option<String>) -> Vec<Option<String>> {
    let mut actions: Vec<Option<String>> = saved
        .unwrap_or_default()
        .split(',')
        .take(PEN_BUTTONS)
        .map(|n| n.strip_prefix(PEN_PLUGIN).filter(|key| !key.is_empty()).map(str::to_owned))
        .collect();
    actions.resize(PEN_BUTTONS, None);
    actions
}

/// The pen's buttons as kept: for each, its plugin's action (`plugin:` and its key) if it has one,
/// else its QuickMenu action's name (empty for Gesture controls'), joined with commas. An app
/// without plugins' actions there reads one as Gesture controls'.
#[uniffi::export]
pub fn pen_buttons_saved(actions: Vec<Option<QuickAction>>, plugin_actions: Vec<Option<String>>) -> String {
    (0..PEN_BUTTONS)
        .map(|k| match plugin_actions.get(k).cloned().flatten().filter(|key| !key.contains(',')) {
            Some(key) => format!("{PEN_PLUGIN}{key}"),
            None => actions.get(k).copied().flatten().map_or(String::new(), |a| entry(a).1.to_owned()),
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// What marks a pen button's plugin action where it is kept.
const PEN_PLUGIN: &str = "plugin:";

/// What a pen button can be set to, in order: `None` (what Gesture controls say) first, then the
/// actions by name, then the adjustments by name. Select brush is left out, as a button here keeps
/// no brush.
#[uniffi::export]
pub fn pen_button_choices() -> Vec<Option<QuickAction>> {
    let actions = quick_actions_listed().into_iter().flatten().filter(|&a| a != QuickAction::Brushes);
    std::iter::once(None).chain(actions.map(Some)).chain(quick_adjustments_listed().into_iter().map(Some)).collect()
}

/// One of the QuickMenu's menus: its name (shown in the middle) and its six buttons, each with
/// the key of the brush it is set to (see `CanvasSession::quick_brush`) when it is Select brush,
/// else 0 (a Select brush button with none opens the brush library).
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct QuickMenuSet {
    pub name: String,
    pub slots: Vec<QuickAction>,
    pub brushes: Vec<u64>,
}

/// How a button set to a brush is kept: this, then the brush's key.
const BRUSH_KEPT: &str = "BRUSH:";

/// A menu's buttons as kept (see [`quick_menus_saved`]): their actions and brushes' keys, or none
/// when they are not six.
fn menu_slots(saved: &str) -> Option<(Vec<QuickAction>, Vec<u64>)> {
    let slots: Vec<(QuickAction, u64)> = saved
        .split(',')
        .map(|n| match n.strip_prefix(BRUSH_KEPT).and_then(|k| k.parse::<u64>().ok()) {
            Some(key) => (QuickAction::Brushes, key),
            None => (ACTIONS.iter().find(|e| e.1 == n).map_or(QuickAction::None, |e| e.0), 0),
        })
        .collect();
    (slots.len() == DEFAULTS.len()).then(|| slots.into_iter().unzip())
}

fn menu_name(n: usize) -> String {
    format!("QuickMenu {n}")
}

/// The QuickMenu's menus as kept in `saved` (see [`quick_menus_saved`]), oldest first. With none
/// kept there is one, "QuickMenu 1", with the buttons kept before there were several (`single`,
/// see [`quick_menu_slots`]).
#[uniffi::export]
pub fn quick_menus(saved: Option<String>, single: Option<String>) -> Vec<QuickMenuSet> {
    let menus: Vec<QuickMenuSet> = saved
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (name, slots) = line.split_once('\t')?;
            let (slots, brushes) = menu_slots(slots).unwrap_or_else(|| (DEFAULTS.to_vec(), vec![0; DEFAULTS.len()]));
            (!name.trim().is_empty()).then(|| QuickMenuSet { name: name.to_owned(), slots, brushes })
        })
        .collect();
    if menus.is_empty() {
        vec![QuickMenuSet { name: menu_name(1), slots: quick_menu_slots(single), brushes: vec![0; DEFAULTS.len()] }]
    } else {
        menus
    }
}

/// The menus as kept: a line each, the name and the buttons (see [`quick_menu_saved`]) split by a
/// tab.
#[uniffi::export]
pub fn quick_menus_saved(menus: Vec<QuickMenuSet>) -> String {
    let slot = |(i, &a): (usize, &QuickAction), brushes: &[u64]| match brushes.get(i).copied().unwrap_or(0) {
        key if a == QuickAction::Brushes && key != 0 => format!("{BRUSH_KEPT}{key}"),
        _ => entry(a).1.to_owned(),
    };
    menus
        .iter()
        .map(|m| {
            let slots: Vec<String> = m.slots.iter().enumerate().map(|s| slot(s, &m.brushes)).collect();
            format!("{}\t{}", m.name.replace(['\t', '\n', '\r'], " "), slots.join(","))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The menus with a new one after them: "QuickMenu N", N one more than there are (or the next
/// not taken), its six buttons No Action.
#[uniffi::export]
pub fn quick_menu_added(menus: Vec<QuickMenuSet>) -> Vec<QuickMenuSet> {
    let mut n = menus.len() + 1;
    while menus.iter().any(|m| m.name == menu_name(n)) {
        n += 1;
    }
    let mut menus = menus;
    menus.push(QuickMenuSet {
        name: menu_name(n),
        slots: vec![QuickAction::None; DEFAULTS.len()],
        brushes: vec![0; DEFAULTS.len()],
    });
    menus
}

/// The menus with menu `index` named `name` (its spaces at the ends dropped, tabs and line breaks
/// as spaces); a name left empty, or an index not there, leaves them as they are.
#[uniffi::export]
pub fn quick_menu_renamed(menus: Vec<QuickMenuSet>, index: u32, name: String) -> Vec<QuickMenuSet> {
    let name = name.replace(['\t', '\n', '\r'], " ");
    let name = name.trim();
    let mut menus = menus;
    if let Some(menu) = menus.get_mut(index as usize)
        && !name.is_empty()
    {
        menu.name = name.to_owned();
    }
    menus
}

/// Which menu is active once menu `removed` has gone, `active` having been: the same one, or the
/// one before the active one when that went (the first when the first went).
#[uniffi::export]
pub fn quick_menu_active_after(active: u32, removed: u32) -> u32 {
    if removed < active || (removed == active && active > 0) { active - 1 } else { active }
}

/// The ring as the apps draw it, in points from its middle: a button's width and height, and
/// where the six buttons' centres are, clockwise from the top.
pub const QUICK_BUTTON: (f32, f32) = (171.0, 48.0);
pub const QUICK_SLOTS: [(f32, f32); 6] =
    [(0.0, -69.0), (191.0, -39.0), (191.0, 39.0), (0.0, 69.0), (-191.0, 39.0), (-191.0, -39.0)];

/// How long a button is held before its Set Action opens, and the middle before the menus' list
/// does, ms: either opens while still held. Let go sooner, it was a tap.
pub const QUICK_HOLD_MS: u32 = 250;

/// How far the touch that opened the menu goes from where it opened it (points) before it aims at
/// a button. (Every button is further than this from the ring's middle: the nearest, the top's and
/// the bottom's, 45. It keeps a ring moved to stay on the screen, with a button where the touch
/// opened it, from aiming at that button before the touch moves.)
const AIM_REACH: f32 = 40.0;

/// The ways each button is aimed at: from and to, in degrees anticlockwise from the right (up on
/// the screen up), and the button. The top and the bottom take a quarter turn each, the four at
/// the sides an eighth each, from level up or down. A way on a border goes to the first listed.
const AIM_WAYS: [(f32, f32, usize); 6] =
    [(45.0, 135.0, 0), (135.0, 180.0, 5), (180.0, 225.0, 4), (225.0, 315.0, 3), (315.0, 360.0, 2), (0.0, 45.0, 1)];

/// How long a QuickMenu button, or its middle, is held before what it opens shows (see
/// [`QUICK_HOLD_MS`]).
#[uniffi::export]
pub fn quick_menu_hold_ms() -> u32 {
    QUICK_HOLD_MS
}

/// The button the touch that opened the QuickMenu aims at, being at (`x`, `y`) points from the
/// ring's middle, having opened it at (`from_x`, `from_y`) (the middle, unless the ring was moved
/// to stay on the screen): none until it has gone [`AIM_REACH`] from there; then the button it is
/// on, else the one its way from there points to (a flick). The button aimed at shows as pressed,
/// and the touch let go taps it; let go aiming at none, the menu stays open.
#[uniffi::export]
pub fn quick_menu_aim(x: f32, y: f32, from_x: f32, from_y: f32) -> Option<u32> {
    let (dx, dy) = (x - from_x, y - from_y);
    // (a point not a number goes nowhere)
    let gone = dx.hypot(dy);
    if gone.is_nan() || gone <= AIM_REACH {
        return None;
    }
    let (half_w, half_h) = (QUICK_BUTTON.0 / 2.0, QUICK_BUTTON.1 / 2.0);
    if let Some(on) = QUICK_SLOTS.iter().position(|&(cx, cy)| (x - cx).abs() <= half_w && (y - cy).abs() <= half_h) {
        return u32::try_from(on).ok();
    }
    // in (0, 360]: straight right is 360
    let mut way = (-dy).atan2(dx).to_degrees();
    if way <= 0.0 {
        way += 360.0;
    }
    AIM_WAYS.iter().find(|&&(from, to, _)| from <= way && way <= to).and_then(|&(_, _, slot)| u32::try_from(slot).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_is_named_once() {
        for (i, e) in ACTIONS.iter().enumerate() {
            assert!(ACTIONS.iter().skip(i + 1).all(|f| f.0 != e.0 && f.1 != e.1), "{e:?}");
        }
    }

    #[test]
    fn the_picker_lists_by_name_with_adjustments_among_them() {
        let rows = quick_actions_listed();
        let labels: Vec<String> = rows.iter().map(|r| r.map_or("Adjustments".into(), quick_action_label)).collect();
        let mut sorted = labels.clone();
        sorted.sort();
        assert_eq!(labels, sorted);
        assert_eq!(labels.first().map(String::as_str), Some("2D Guide visibility"));
        assert!(rows.contains(&None));
        assert!(!rows.contains(&Some(QuickAction::Bloom)));
        assert_eq!(quick_adjustments_listed().first(), Some(&QuickAction::Bloom));
        assert_eq!(quick_adjustments_listed().len(), 13);
    }

    #[test]
    fn the_buttons_are_kept_by_name() {
        assert_eq!(quick_menu_slots(None), DEFAULTS.to_vec());
        let kept = "UNDO,GUIDE_2D,NONE,GAUSSIAN_BLUR,GONE,REDO";
        let slots = quick_menu_slots(Some(kept.into()));
        assert_eq!(slots[1], QuickAction::Guide2d);
        assert_eq!(slots[4], QuickAction::None);
        assert_eq!(quick_menu_saved(slots), "UNDO,GUIDE_2D,NONE,GAUSSIAN_BLUR,NONE,REDO");
        // not six: as a menu starts
        assert_eq!(quick_menu_slots(Some("UNDO,REDO".into())), DEFAULTS.to_vec());
    }

    #[test]
    fn the_menus_are_kept_by_name_and_the_first_takes_the_buttons_kept_before() {
        let first = quick_menus(None, Some("UNDO,GUIDE_2D,NONE,GAUSSIAN_BLUR,NONE,REDO".into()));
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].name, "QuickMenu 1");
        assert_eq!(first[0].slots[0], QuickAction::Undo);
        assert_eq!(quick_menus(None, None)[0].slots, DEFAULTS.to_vec());
        let two = quick_menu_added(first);
        assert_eq!(two[1].name, "QuickMenu 2");
        assert_eq!(two[1].slots, vec![QuickAction::None; 6]);
        let kept = quick_menus_saved(two.clone());
        assert_eq!(quick_menus(Some(kept), None), two);
        // a name taken is skipped
        let gone = vec![two[1].clone()];
        assert_eq!(quick_menu_added(gone)[1].name, "QuickMenu 3");
    }

    #[test]
    fn a_button_set_to_a_brush_keeps_its_key() {
        let mut menus = quick_menus(None, None);
        menus[0].slots[2] = QuickAction::Brushes;
        menus[0].brushes[2] = 7;
        menus[0].slots[3] = QuickAction::Brushes;
        let kept = quick_menus_saved(menus.clone());
        assert!(kept.contains(",BRUSH:7,BRUSHES,"), "{kept}");
        assert_eq!(quick_menus(Some(kept), None), menus);
    }

    #[test]
    fn the_pen_buttons_start_as_gesture_controls_say_and_are_kept_by_name() {
        assert_eq!(pen_button_actions(None), vec![None, None]);
        assert_eq!(pen_button_actions(Some(String::new())), vec![None, None]);
        let kept = pen_button_actions_saved(vec![None, Some(QuickAction::Undo)]);
        assert_eq!(kept, ",UNDO");
        assert_eq!(pen_button_actions(Some(kept)), vec![None, Some(QuickAction::Undo)]);
        assert_eq!(pen_button_actions(Some("REDO,GONE,UNDO".into())), vec![Some(QuickAction::Redo), None]);
        let choices = pen_button_choices();
        assert_eq!(choices.first(), Some(&None));
        assert!(choices.contains(&Some(QuickAction::Undo)) && choices.contains(&Some(QuickAction::Redo)));
        assert!(choices.contains(&Some(QuickAction::Bloom)));
        assert!(!choices.contains(&Some(QuickAction::Brushes)));
        assert_eq!(choices.len(), ACTIONS.len());
    }

    #[test]
    fn a_menu_is_renamed_and_kept_by_its_new_name() {
        let menus = quick_menu_added(quick_menus(None, None));
        let renamed = quick_menu_renamed(menus.clone(), 1, "  Inking\ttools \n".into());
        assert_eq!(renamed[1].name, "Inking tools");
        assert_eq!((renamed[0].clone(), renamed[1].slots.clone()), (menus[0].clone(), menus[1].slots.clone()));
        assert_eq!(quick_menus(Some(quick_menus_saved(renamed.clone())), None), renamed);
        // left empty, or a menu not there: as they were
        assert_eq!(quick_menu_renamed(menus.clone(), 1, "   ".into()), menus);
        assert_eq!(quick_menu_renamed(menus.clone(), 5, "Gone".into()), menus);
        // a name taken by a renamed menu is skipped by the next one added
        let taken = quick_menu_renamed(menus, 0, "QuickMenu 3".into());
        assert_eq!(quick_menu_added(taken)[2].name, "QuickMenu 4");
    }

    #[test]
    fn a_pen_button_set_to_a_plugin_s_action_is_kept_by_its_key_and_read_as_none_by_the_rest() {
        let key = "org.example.palette.open";
        let kept = pen_buttons_saved(vec![Some(QuickAction::Undo), None], vec![None, Some(key.to_owned())]);
        assert_eq!(kept, "UNDO,plugin:org.example.palette.open");
        // the QuickMenu's actions read it as Gesture controls', the plugins' as its key
        assert_eq!(pen_button_actions(Some(kept.clone())), vec![Some(QuickAction::Undo), None]);
        assert_eq!(pen_button_plugin_actions(Some(kept)), vec![None, Some(key.to_owned())]);
        assert_eq!(pen_button_plugin_actions(None), vec![None, None]);
        assert_eq!(pen_button_plugin_actions(Some("plugin:,REDO".into())), vec![None, None]);
        // a plugin's action comes before an action of the QuickMenu's for the same button
        let both = pen_buttons_saved(vec![Some(QuickAction::Redo)], vec![Some(key.to_owned())]);
        assert_eq!(both, "plugin:org.example.palette.open,");
        // as before with none
        assert_eq!(pen_buttons_saved(vec![None, Some(QuickAction::Undo)], vec![]), ",UNDO");
    }

    #[test]
    fn the_touch_that_opened_the_menu_aims_at_the_button_it_is_on() {
        // on each button, at its middle and near its ends, whichever way it came
        for (i, &(cx, cy)) in QUICK_SLOTS.iter().enumerate() {
            let i = Some(i as u32);
            assert_eq!(quick_menu_aim(cx, cy, 0.0, 0.0), i);
            assert_eq!(quick_menu_aim(cx + 84.0, cy - 23.0, 0.0, 0.0), i);
            assert_eq!(quick_menu_aim(cx - 84.0, cy + 23.0, 0.0, 0.0), i);
        }
        // the top button's right end, though its way from the middle is an eighth's
        assert_eq!(quick_menu_aim(80.0, -50.0, 0.0, 0.0), Some(0));
        // still on the middle, or near where it opened the menu: none (a tap leaves it open)
        assert_eq!(quick_menu_aim(0.0, 0.0, 0.0, 0.0), None);
        assert_eq!(quick_menu_aim(30.0, 20.0, 0.0, 0.0), None);
        assert_eq!(quick_menu_aim(39.0, 0.0, 0.0, 0.0), None);
    }

    #[test]
    fn a_flick_aims_at_the_button_its_way_points_to() {
        // just past 40 points each way: the top and bottom a quarter turn each, the sides an eighth
        let at = |degrees: f32| {
            let r = degrees.to_radians();
            quick_menu_aim(41.0 * r.cos(), -41.0 * r.sin(), 0.0, 0.0)
        };
        let ways = [(90.0, 0), (46.0, 0), (134.0, 0), (30.0, 1), (1.0, 1), (-1.0, 2), (-30.0, 2)];
        let more = [(-89.0, 3), (-46.0, 3), (-134.0, 3), (-150.0, 4), (-179.0, 4), (179.0, 5), (150.0, 5)];
        for (way, slot) in ways.into_iter().chain(more) {
            assert_eq!(at(way), Some(slot), "{way}°");
        }
        // straight up, down and right (on a border: level right is the lower right's)
        assert_eq!(quick_menu_aim(0.0, -41.0, 0.0, 0.0), Some(0));
        assert_eq!(quick_menu_aim(0.0, 41.0, 0.0, 0.0), Some(3));
        assert_eq!(quick_menu_aim(41.0, 0.0, 0.0, 0.0), Some(2));
        // short of the reach, no way counts
        assert_eq!(quick_menu_aim(0.0, -40.0, 0.0, 0.0), None);
        // nothing numbered aims nowhere
        assert_eq!(quick_menu_aim(f32::NAN, 0.0, 0.0, 0.0), None);
        assert_eq!(quick_menu_aim(f32::INFINITY, f32::NAN, 0.0, 0.0), None);
    }

    #[test]
    fn a_ring_moved_onto_the_screen_aims_from_where_the_touch_opened_it() {
        // opened near the left edge, the ring drawn 400 points to its right: the touch still where
        // it opened the menu aims at nothing, and its way goes from there
        let from = (-400.0, 0.0);
        assert_eq!(quick_menu_aim(from.0, from.1, from.0, from.1), None);
        assert_eq!(quick_menu_aim(from.0 + 5.0, from.1 - 60.0, from.0, from.1), Some(0));
        // the way from the middle would have been the upper left's
        assert_eq!(quick_menu_aim(from.0 + 5.0, from.1 - 60.0, 0.0, 0.0), Some(5));
        // on a button, that button, wherever it opened the menu
        assert_eq!(quick_menu_aim(191.0, 39.0, from.0, from.1), Some(2));
        // opened near the top edge, on where the top button is drawn once the ring moves down: not
        // aimed at until the touch has gone 40 points, then (still on it) it is
        let from = (30.0, -60.0);
        assert_eq!(quick_menu_aim(from.0, from.1, from.0, from.1), None);
        assert_eq!(quick_menu_aim(60.0, -80.0, from.0, from.1), None);
        assert_eq!(quick_menu_aim(75.0, -80.0, from.0, from.1), Some(0));
    }

    #[test]
    fn a_hold_opens_what_it_lists_in_a_quarter_second() {
        assert_eq!(quick_menu_hold_ms(), 250);
    }

    #[test]
    fn deleting_a_menu_keeps_the_active_one_or_takes_the_one_before() {
        assert_eq!(quick_menu_active_after(1, 1), 0);
        assert_eq!(quick_menu_active_after(2, 0), 1);
        assert_eq!(quick_menu_active_after(0, 1), 0);
        assert_eq!(quick_menu_active_after(0, 0), 0);
    }
}
