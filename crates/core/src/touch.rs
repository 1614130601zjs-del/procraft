//! The canvas's touches, the same for every app: what a pen, a finger or the mouse does on the
//! canvas, fed the platform's pointers and handing back what the app should do about them.
//!
//! A pen, a finger or the mouse paints (or does what Touch and Pen are set to); a finger held
//! still picks a colour (or does what Touch and hold is set to); a stroke held still snaps to a
//! shape, and a finger down meanwhile makes it perfect; two and three fingers tapped undo and redo,
//! and held still keep going; two fingers move, zoom and turn the canvas, and a quick pinch in fits
//! it; three fingers scrubbed clear the layer and swiped down do what Three-finger swipe is set to;
//! four fingers tapped do what Four-finger tap is. The modify button tapped makes the next touch
//! pick a colour; held, a touch does what □ + Touch (□ + Pen) is set to. A snapped shape being
//! edited has its handles, outline and body dragged. With a panel open over the canvas a touch waits:
//! a tap only closes the panel; a drag fades it and goes on from where it came down.
//!
//! Some pens' touches begin while they are still held near the glass, at no pressure: once a pen
//! has given a pressure, one touching at none hovers (its cursor follows it) until it presses, and
//! its touch begins there. One not yet known to give a pressure that touches at none waits a moment
//! for one; none coming, it is taken for a pen that gives none, and paints at full pressure.
//!
//! Positions are window pixels and times the platform's event clock (milliseconds).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

mod box_pinch;
pub(crate) mod mail;
mod pen;

pub use pen::{HoverCursor, PenHover, PenPreferred, SqueezePhase};

use crate::adjust::PerspectiveKind;
use crate::adjust_menu::Adjustment;
use crate::adjusting::{CLONE_PUCK_RADIUS, CLONE_PUCK_SLOP, DIRECTIONAL_INNER, DIRECTIONAL_REACH, POSITIONAL_GRAB};
use crate::pour::{PourTarget, pour_target};
use crate::{CanvasSession, PenSample, PointerKind, ToolKind};

/// A tap: down and up within this, moving no further than [`TAP_SLOP`] points.
const TAP_MS: f64 = 300.0;
/// Liquify held still works on from this long after it stops, as measured; moved less than this
/// (points) it counts as still. Time passes for it, and for what it set going, this often.
const LIQUIFY_HELD_WAIT_MS: f64 = 110.0;
const LIQUIFY_HELD_STEP_MS: f64 = 16.0;
const LIQUIFY_HELD_SLOP: f32 = 3.0;
const TAP_SLOP: f32 = 24.0;
/// How far from an item (points) a tap of the selection tool on a plugin's layer still takes it.
const TAP_REACH: f32 = 6.0;
/// Each of the fingers tapped together stays short of this (points) from where it landed, and
/// two of them short of moving the canvas ([`VIEW_SLOP`]).
const FINGERS_TAP_SLOP: f32 = 15.0;
/// A touch on the canvas with a panel open moved this far (points) is a drag, not a tap.
const PANEL_SLOP: f32 = 10.0;

/// How soon the host is asked to tick again while a stroke's end left to the frames is still to be
/// told to the app (see [`CanvasSession::lift_told`]; ms): a frame takes it within a refresh.
const LIFT_TICK_MS: f64 = 4.0;

/// How long a tick leaves a stroke's end to the frames before taking it itself (ms): past any
/// frame's wait, should none come (the window gone as the pen lifted).
const LIFT_WAIT_MS: f64 = 250.0;
/// Fingers together on the canvas leave the view as it is until they have gone this far between
/// them (points) from where they landed, so a tap doesn't nudge it: measured over 8, under 12.
const VIEW_SLOP: f32 = 10.0;
/// The single touch companion's Zoom: a drag this far (points) up zooms the canvas in e times.
pub const COMPANION_ZOOM_DISTANCE: f32 = 180.0;

/// The single touch companion's mode: a lone press dragged on the canvas zooms it (up in, about
/// where it went down) or moves it, instead of painting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum CompanionMode {
    Zoom,
    Move,
}
/// Two (three) fingers held still go on undoing (redoing) every this often.
const RAPID_REPEAT_MS: f64 = 120.0;
/// A pen held over the canvas and not heard from for this long (seconds) has gone.
const PEN_HOVER_STALE_S: f32 = 0.5;
/// A finger landing this soon (seconds) after the system said the pen was no longer held over the
/// canvas is still taken by Hover's touch: a system may end the pen's hover as a finger lands,
/// just before it (one device's input at a time), and Galaxy tablets are said to let no finger
/// through at all while the S Pen is held over the glass, only as it leaves.
const HOVER_TOUCH_GRACE_S: f32 = 0.2;
/// After the pen leaves (lifts, or stops being held over the canvas), a finger landing alone is
/// still taken for the hand that held it for this long (seconds).
const PEN_GONE_S: f32 = 0.5;

/// Says in the log, once a run each, how a finger landed with Hover's touch on: while the pen was
/// held over the canvas (`hovering`), or not (`taken` all the same, its hover having ended just
/// now), the pen last heard of then at `heard`. Whether a tablet lets a finger through while its
/// pen is held over the glass then shows in a report's log.
fn tell_hover_touch(hovering: bool, taken: bool, heard: Option<std::time::Instant>) {
    static WHILE_HOVERING: AtomicBool = AtomicBool::new(false);
    static NOT_HOVERING: AtomicBool = AtomicBool::new(false);
    if hovering {
        if !WHILE_HOVERING.swap(true, Ordering::Relaxed) {
            log::info!("Hover's touch: a finger landed while the pen was held over the canvas");
        }
        return;
    }
    if NOT_HOVERING.swap(true, Ordering::Relaxed) {
        return;
    }
    let taken = if taken { "taken" } else { "not taken" };
    match heard {
        Some(at) => log::info!(
            "Hover's touch: a finger landed with the pen not held over the canvas, last heard of {} ms before ({taken})",
            at.elapsed().as_millis()
        ),
        None => log::info!("Hover's touch: a finger landed with no pen held over the canvas yet ({taken})"),
    }
}

/// A pen has given a pressure over nothing since the app started: each artwork's touches begin
/// knowing it.
static PEN_PRESSURE: AtomicBool = AtomicBool::new(false);
/// A pen not yet known to give a pressure that touches at none waits this long (its input's
/// milliseconds) for one: one coming then begins its stroke there, as for a pen known to give one
/// (some pens' touches begin above the glass); none by then, or none as it lifts, and it is taken
/// for a pen that gives none, which paints at full pressure from where it touched.
const PEN_PRESSURE_WAIT_MS: f64 = 150.0;
/// While the pen is near, fingers landing within this long (milliseconds) of each other make a
/// gesture, as long as a gesture takes fingers joining it; one landing alone is a hand resting on
/// the screen. Hands tap two fingers up to 200 apart, so a shorter wait lost taps after the pen.
const TOGETHER_MS: f64 = 250.0;
/// A finger's stroke shows the brush's outline (Brush cursor, while painting) only once it has
/// been down this long (milliseconds) alone: a pinch's second finger lands sooner, and the
/// outline flashed under the first as each pinch began (see
/// [`CanvasSession::painting_outline_shows`]).
const FINGER_CURSOR_MS: f64 = 150.0;
/// Two fingers parting while they close faster than this (their spread, as a part of where it
/// started, a second) fit the canvas if it is pinched smaller than it fits; the speed is taken
/// over this long (milliseconds) before they part.
const QUICK_PINCH_SPEED: f32 = -2.5;
const QUICK_PINCH_WINDOW_MS: f64 = 40.0;
/// A freehand path closed into a selection: the undo step that did it, and the path and its steps
/// as they were (canvas pixels), to open it again as it was.
#[derive(Clone, Debug)]
struct ClosedFreehand {
    step: u64,
    path: Vec<(f32, f32)>,
    steps: Vec<(usize, bool)>,
}

/// Three fingers scrubbed clear the layer: this many legs, each farther than [`SCRUB_LEG`]
/// (points) from where the last one counted, and each after the first turned more than a right
/// angle from it, in any direction across the screen.
const SCRUB_LEGS: i32 = 3;
const SCRUB_LEG: f32 = 40.0;
/// Three fingers swiped down this far (points), mostly straight.
const SWIPE_DOWN: f32 = 70.0;
/// A touch waited on to be held still keeps still while it has gone less than this (points, all
/// told) since the wait began: each time it has gone this far, the wait starts again. So a touch
/// drawing small circles never keeps still, however near it stays to where it began.
const STILL: f32 = 3.0;
/// A finger that has gone this far (points, all told) since it came down is no hold.
const HOLD_REACH: f32 = 15.0;
/// A stroke waits to be held still (draw and hold) only once it has gone this far (points, all
/// told): a dot or a small scribble held never snaps to a shape.
const QUICKSHAPE_FROM: f32 = 15.0;
/// Draw and hold measures how far a stroke goes by its steadied point: where the samples of the
/// last this long (ms) are on average, followed only once it is more than [`STEADY_REACH`] points
/// away (and then by that much less), a delivery of samples at a time. A pen held still whose
/// samples wobble a pixel or two (a digitizer's noise, several samples a frame) keeps still so; a
/// stroke drawn on, however slowly or in however small circles, still goes as far.
const STEADY_MS: f64 = 30.0;
const STEADY_REACH: f32 = 0.6;
/// A snapped shape being edited: a handle within this takes a drag, and its outline within this.
const QUICKSHAPE_GRAB: f32 = 22.0;
/// A shape's node stays where it is until the finger has gone this far (points), and then goes as
/// it does, that far behind it.
const NODE_SLOP: f32 = 10.0;
/// A fill's touch slid past this (points) changes its threshold, this much more gently than a
/// selection's.
const POUR_SLOP: f32 = 15.0;
pub(crate) const POUR_SLIDE_GENTLER: f32 = 2.7;

/// A transform's touch moved this far (points) drags what it took (a selection's too).
const TRANSFORM_SLOP: f32 = 15.0;
/// A touch on perspective blur's puck moved this far (points) drags it.
const PUCK_SLOP: f32 = 10.0;
/// A touch on the guide editor's canvas moved this far (points) drags the handle it took; less,
/// and it was a tap (on a handle, its menu; elsewhere, a perspective guide's new point).
const GUIDE_SLOP: f32 = 10.0;
/// A tap this near a freehand selection's first point closes it; its points are added this far
/// apart (points).
const FREEHAND_CLOSE: f32 = 22.0;
const FREEHAND_STEP: f32 = 2.0;
/// How far above a finger (or a mouse) the eyedropper's loupe is centred (points), so the finger
/// doesn't hide it; a pen's is centred on its tip (see [`CanvasSession::pick_loupe_lift`]).
pub const LOUPE_LIFT: f32 = 40.0;

/// How the selection tool selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SelectKind {
    Automatic,
    Freehand,
    Rectangle,
    Ellipse,
}

/// The selection tool is open: how it selects, whether a new selection adds to the one there is
/// or takes away from it, and where a colour selection's threshold starts (0..1).
#[derive(Clone, Copy, Debug, PartialEq, uniffi::Record)]
pub struct SelectTouch {
    pub kind: SelectKind,
    pub join: crate::SelectionJoin,
    pub threshold: f32,
}

/// A transform is open: touches work its box (a warp's control points shown as the advanced mesh
/// has them, or only its corners).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct TransformTouch {
    pub advanced_mesh: bool,
}

/// What Continue filling fills with: a colour (sRGB, 0..1) and the threshold it starts at.
#[derive(Clone, Copy, Debug, PartialEq, uniffi::Record)]
pub struct Fill {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub threshold: f32,
}

/// What a way of touching is set to do (Gesture controls).
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum GestureAction {
    Smudge,
    Erase,
    Assisted,
    Eyedropper,
    QuickShape,
    QuickMenu,
    FullScreen,
    ClearLayer,
    CopyPaste,
    LayerSelect,
}

/// A pointer's move within an input event: which, and its input since the last.
#[derive(Clone, Debug, uniffi::Record)]
pub struct TouchMove {
    pub id: u64,
    pub samples: Vec<PenSample>,
}

/// The gesture settings the touches follow: what each way of touching does, and the delays.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct TouchSettings {
    /// One finger paints as the pen does.
    pub finger_paint: bool,
    /// One finger, not painting, moves the canvas once past a tap's slop.
    pub one_finger_pan: bool,
    /// Two- and three-finger taps undo and redo (off, they still do while a transform, the
    /// selection tool or liquify is open).
    pub undo_taps: bool,
    /// Two fingers turn the canvas as they zoom it.
    pub rotate: bool,
    /// One finger paints a model, and turns it with the modify button held (else it turns it).
    pub model_finger_paint: bool,
    /// Pausing at the end of a stroke snaps it to a shape.
    pub draw_and_hold: bool,
    pub touch: Option<GestureAction>,
    pub pen: Option<GestureAction>,
    pub hold: Option<GestureAction>,
    pub modify_touch: Option<GestureAction>,
    pub modify_pen: Option<GestureAction>,
    pub four_tap: Option<GestureAction>,
    pub three_swipe: Option<GestureAction>,
    /// The pen's first and second buttons (the first, set to nothing, switches to the eraser and
    /// back).
    pub pen_button: Option<GestureAction>,
    pub pen_second_button: Option<GestureAction>,
    /// Three fingers rubbed back and forth clear the layer.
    pub scrub: bool,
    /// The pen's barrel rolled turns Liquify's twirl.
    pub liquify_roll: bool,
    /// While the pen hovers over the canvas, a finger dragged across moves the brush's opacity and
    /// two pinched its size.
    pub hover_touch: bool,
    pub hold_ms: f64,
    pub quickshape_ms: f64,
    pub rapid_undo_ms: f64,
    /// A mouse, or a touchpad moving the pointer, does what a finger is set to do (a tablet's
    /// way): with painting with a finger off it paints nothing, on a shown model it turns the
    /// model, and an adjustment's Pencil leaves it to drag the amount. Off, it paints as the pen
    /// does (a desktop's drawing tool). Either way it has no pressure and is never taken for a
    /// hand resting by the pen.
    #[uniffi(default = false)]
    pub pointer_follows_touch: bool,
    /// What the pen's first and second buttons are set to do in Pen buttons, a QuickMenu action
    /// each, in place of what Gesture controls say; `None`, what Gesture controls say.
    #[uniffi(default = None)]
    pub pen_button_does: Option<crate::QuickAction>,
    #[uniffi(default = None)]
    pub pen_second_button_does: Option<crate::QuickAction>,
    /// A plugin's action (`<id>.<key>`, placed at the pen) Pen buttons set the pen's first and
    /// second buttons to run, in place of the rest; `None`, as above. The app sets one only while
    /// its plugin is on.
    #[uniffi(default = None)]
    pub pen_button_runs: Option<String>,
    #[uniffi(default = None)]
    pub pen_second_button_runs: Option<String>,
}

impl Default for TouchSettings {
    /// As the app ships.
    fn default() -> TouchSettings {
        TouchSettings {
            finger_paint: true,
            one_finger_pan: false,
            undo_taps: true,
            rotate: true,
            model_finger_paint: false,
            draw_and_hold: true,
            touch: None,
            pen: None,
            hold: Some(GestureAction::Eyedropper),
            modify_touch: Some(GestureAction::Eyedropper),
            modify_pen: Some(GestureAction::Eyedropper),
            four_tap: Some(GestureAction::FullScreen),
            three_swipe: Some(GestureAction::CopyPaste),
            pen_button: None,
            pen_second_button: None,
            scrub: true,
            liquify_roll: true,
            hover_touch: false,
            hold_ms: 400.0,
            quickshape_ms: 650.0,
            rapid_undo_ms: 650.0,
            pointer_follows_touch: false,
            pen_button_does: None,
            pen_second_button_does: None,
            pen_button_runs: None,
            pen_second_button_runs: None,
        }
    }
}

/// What the touches ask of the app (the canvas itself they paint and move on their own).
#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum TouchCommand {
    Undo,
    Redo,
    /// A pen button set to a QuickMenu action in Pen buttons (other than Undo and Redo, which come
    /// as themselves) was pressed with the pen at (x, y): the app does it, as the QuickMenu's
    /// button would.
    Run {
        action: crate::QuickAction,
        x: f32,
        y: f32,
    },
    /// A pen button set to a plugin's action in Pen buttons was pressed with the pen at (x, y): the
    /// app runs it there ([`crate::Plugins::run_action_at`]).
    RunPlugin {
        key: String,
        x: f32,
        y: f32,
    },
    ClearLayer,
    ToggleBars,
    /// The canvas settles to fit the window.
    Fit,
    CopyPaste,
    QuickMenu {
        x: f32,
        y: f32,
    },
    /// The touch that opened the QuickMenu (Touch, □ + Touch, □ + Pen, Touch and hold) is still
    /// down, now at (x, y): the app shows the button it aims at ([`crate::quick_menu_aim`]) as
    /// pressed. Other touches landing meanwhile are the menu's: the canvas does nothing with them.
    QuickMenuAim {
        x: f32,
        y: f32,
    },
    /// That touch lifted at (x, y): the app taps the button it aims at, if any (none, the menu
    /// stays open). Called off (`run` false), it taps none.
    QuickMenuLetGo {
        x: f32,
        y: f32,
        run: bool,
    },
    LayerSelect {
        x: f32,
        y: f32,
    },
    /// The last stroke becomes a shape.
    QuickShapeLast,
    /// The eyedropper is under (x, y); then it lets go (its colour taken) or is called off.
    Pick {
        x: f32,
        y: f32,
    },
    PickDone,
    PickCancel,
    /// The stroke held still snapped to a shape; the shape changed (dragged, a finger down); the
    /// shape was let go of as it is.
    ShapeSnapped,
    ShapeChanged,
    ShapeEnded,
    /// A stroke finished.
    StrokeEnded,
    /// The view moved (two fingers).
    ViewMoved,
    /// The view moves into place on its own for a moment (let go near a right angle, it turns onto
    /// it): what is drawn over the canvas follows it.
    ViewSettles,
    /// The brush's outline is at (x, y), or goes.
    Cursor {
        x: f32,
        y: f32,
    },
    CursorGone,
    /// A pen known to give a pressure touches at none: it is held near the glass, hovering at
    /// (x, y) until it presses (one not known to give a pressure waits so for a moment, then
    /// paints at full pressure). The app shows it as it shows the pen hovering (the touches have
    /// been told it hovers); [`TouchCommand::CursorGone`] follows if it lifts away unpressed.
    PenHovers {
        x: f32,
        y: f32,
    },
    /// A stroke began on a text layer, which takes no paint until it is rasterized.
    TextLayer,
    /// The brush's size or opacity changed (Hover's touch): its sliders show it again.
    BrushChanged,
    /// A pen gesture chose another tool (the eraser and back, the previous tool): the top bar
    /// lights it, and its sliders and brush show it.
    ToolChanged,
    /// Recolor's reticle dragged to window pixel (`x`, `y`)
    /// ([`CanvasSession::recolor_move_to`]), or a tap there starting it again
    /// ([`CanvasSession::recolor_tap`]): the app moves it, at once or on its fill thread.
    RecolorMoved {
        x: f32,
        y: f32,
    },
    RecolorTapped {
        x: f32,
        y: f32,
    },
    /// Continue filling: the touch, once it is one finger's (let go, or slid past the slop; a
    /// second finger landing first leaves it unmade), fills where it landed: the app pours `fill`
    /// there (`pour_begin`), on a thread of its own if it has one (a whole layer's fill takes a
    /// while on a large canvas), the touch's own work going on meanwhile; this touch's fill ends
    /// with [`TouchCommand::PourEnd`]. (On a plugin's layer, whose plugin says at once whether it
    /// takes the fill, the touch pours itself.)
    PourAt {
        x: f32,
        y: f32,
        fill: Fill,
    },
    /// Continue filling: a touch slid the fill's threshold to this (keep it for the next, and redo
    /// the fill with it, `pour_threshold`, when next drawing: it redoes the whole fill, so once a
    /// frame at most; one coming just before [`TouchCommand::PourEnd`] is redone before it ends);
    /// the touch's fill ends (`pour_end`: `keep` makes it an undo step, else it is taken back, by a
    /// second finger), after what was asked of it before, on the thread it was poured on; and the
    /// fill was let go of (kept, at the threshold it was let go at).
    FillThreshold {
        threshold: f32,
    },
    PourEnd {
        keep: bool,
    },
    Filled,
    /// A transform's touch came down (its popovers close); the box as it now is; the node held and
    /// where (window pixels), and let go of there (a rotate or box-turning node springs back); a
    /// node tapped, whose numbers are typed beside it (`angle` for the rotate node, else the size),
    /// at (`x`, `y`), on the box's `right` side or its left.
    TransformTouched,
    TransformMoved {
        transform: Option<crate::TransformBox>,
    },
    TransformHeld {
        handle: crate::TransformHandle,
        x: f32,
        y: f32,
    },
    TransformLetGo {
        handle: crate::TransformHandle,
        x: f32,
        y: f32,
    },
    TransformNumeric {
        angle: bool,
        x: f32,
        y: f32,
        right: bool,
    },
    /// The selection tool: a rectangle or ellipse being dragged out between two window points; a
    /// colour selection's threshold slid (shown with [`CanvasSession::show_colour_selection`]
    /// while not `done`, kept for the next when it is); the freehand path changed (see
    /// [`CanvasSession::freehand_path`]); a selection made.
    SelectionDrag {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    },
    SelectionThreshold {
        x: f32,
        y: f32,
        threshold: f32,
        done: bool,
    },
    FreehandChanged,
    SelectionChanged,
    /// An adjustment open: its amount changed (see [`CanvasSession::adjustment_shown`]); a tap at
    /// window point (`x`, `y`) asks for its menu.
    AdjustChanged,
    AdjustMenu {
        x: f32,
        y: f32,
    },
    /// The colour panel opens (or closes); the brush library: what the pen's own settings on the
    /// platform ask its double-tap or squeeze to show ([`crate::PenPreferred`]).
    ShowColours,
    ShowBrushes,
    /// A touch held for an open panel ([`CanvasSession::set_touch_panel_open`]) became a drag: the
    /// panel fades away, and the touch goes on. It was a tap: the panel closes, and nothing else
    /// happens. (Held still, it does what a hold does, the panel staying.)
    PanelFades,
    PanelTapped,
    /// The guide editor ([`CanvasSession::set_touch_guide_editing`]): a touch came down on its
    /// canvas (its popovers close); what it took was dragged, or a tap gave a perspective guide a
    /// new point. Either way the guide reads anew.
    GuideTouched,
    GuideChanged,
    /// A tap on one of the guide editor's handles, at window point (`x`, `y`): a perspective
    /// guide's point (`point`, its place) offers Delete ([`CanvasSession::remove_vanishing_point`]),
    /// the centre of the others Reset ([`CanvasSession::reset_guide_place`]).
    GuideNodeTapped {
        point: Option<u32>,
        x: f32,
        y: f32,
    },
    /// Crop and Resize ([`CanvasSession::set_touch_cropping`]): its frame moved or was let go
    /// (read it again with [`CanvasSession::crop_shown`]).
    CropChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    None,
    /// A picture being placed on a model follows the touch.
    Picture,
    Pen,
    Finger,
    /// Down, doing nothing (a touch that only waits for a hold, or did its thing).
    Idle,
    Gesture,
    Pick,
    /// An edited shape's handle dragged; its outline dragged (turning and resizing it); itself moved.
    Shape(u32),
    ShapePin,
    ShapeMove,
    /// Continue filling: the touch fills where it landed once it is one finger's, and slides the
    /// threshold.
    Pour,
    /// A transform's touch: it took a node (or the content), and drags it once past the slop.
    Transform,
    /// The selection tool's touch.
    Select,
    /// An adjustment open: the touch drags its amount (or a motion blur, or chromatic aberration's
    /// fringes) across the canvas; a tap opens its menu.
    Adjust,
    /// Cloning, the source dragged.
    Puck,
    /// Layer Opacity: the touch drags the layer's opacity across the canvas.
    Opacity,
    /// Recolor is on: the touch drags its reticle about, or (a tap) starts it again where it lands.
    Recolor,
    /// The companion's Zoom or Move: the press zooms or moves the canvas; others meanwhile do
    /// nothing.
    Companion,
    /// A finger on a shown model: it turns the model.
    Turn,
    /// Hover's touch: a finger dragging the opacity, two pinching the size.
    Hover,
    /// A panel is open: the touch waits to be a tap or a drag, doing nothing yet.
    Held,
    /// The guide editor's touch: it drags the guide's handle it took, if any.
    Guide,
    /// Crop and Resize's touch: it drags the part of the frame it took.
    Crop,
    /// The touch that opened the QuickMenu: it aims at the menu's buttons as it moves and taps the
    /// one it aims at as it lifts (the app tells which). Others landing meanwhile are on the menu,
    /// so they do nothing here.
    QuickMenu,
}

/// A drag on perspective blur's puck: it moves the puck (held this far from its centre, window
/// pixels) or turns its arrow.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PuckDrag {
    Move(f32, f32),
    Turn,
}

#[derive(Clone, Copy, Debug)]
struct Down {
    id: u64,
    at: (f32, f32),
    /// Where it landed.
    from: (f32, f32),
}

/// A touch waiting for an open panel: its kind, its first input, and its input since.
struct Held {
    kind: PointerKind,
    first: Vec<PenSample>,
    moves: Vec<PenSample>,
}

/// The touches' state: kept by the session, apart from the canvas's (they call into it).
pub(crate) struct Touches {
    settings: TouchSettings,
    /// A stroke's end left to the frames, the app still to be told of it (see
    /// [`CanvasSession::stroke_lift`]): when its pen lifted, and when the host last asked after it
    /// (its clock, ms).
    lift_wait: Option<(f64, f64)>,
    /// When the airbrush's stroke held still next dabs, as last seen (the host's clock, ms): told
    /// while something holds the canvas.
    airbrush_next: Option<f64>,
    mode: Mode,
    down: Vec<Down>,
    stroke_pointer: u64,
    /// The tool chosen before this stroke used another (Touch set to erase), to put back after.
    tool_before: Option<ToolKind>,
    /// The tool the pen's button left for the eraser, to go back to.
    tool_before_eraser: Option<ToolKind>,
    /// The pen's button held down to erase (Erase's Pen button): see [`pen::HeldEraser`].
    held_eraser: Option<pen::HeldEraser>,
    /// A pen button's quick press, held to erase and set to an action too, let go: its action and
    /// where, done at the next tick.
    pen_press_due: Option<(crate::QuickAction, (f32, f32))>,
    assisted: bool,
    down_at: (f32, f32),
    /// When the last finger of a tap landed (the only one, until another does), when the first
    /// of them lifted, how many there were, and how far they have gone (see
    /// [`CanvasSession::note_fingers_moved`]).
    tap_start: f64,
    /// When a finger's stroke may show the brush's outline (see [`FINGER_CURSOR_MS`]), and whether
    /// the stroke's last sample came then or later.
    cursor_from: f64,
    outline_shows: bool,
    tap_lifted: Option<f64>,
    tap_pointers: usize,
    tap_moved: f32,
    /// The fingers down have tapped, or held still until they repeat: nothing more until all
    /// are up.
    tap_done: bool,
    /// The two fingers' spread as a part of where it started, and its recent values with their
    /// times (the first at or before the speed's window).
    gesture_scale: f32,
    /// The fingers have gone far enough to move the view ([`VIEW_SLOP`]).
    view_moving: bool,
    /// Others of the fingers moving in this event are still to be told of.
    more_to_come: bool,
    pinch: Vec<(f64, f32)>,
    /// A plugin keeps two-finger gestures from turning the canvas, as it said when the last finger
    /// landed (the gesture lock's hook).
    turn_locked: bool,
    /// A plugin keeps a quick pinch in from fitting the canvas, as it said then too.
    fit_locked: bool,
    gesture_pair: Option<(u64, u64)>,
    last: (f32, f32, f32, f32),
    /// Where the scrub's last leg counted, the way it went (radians), and the legs counted so
    /// far (-1: no scrub this gesture).
    scrub_from: (f32, f32),
    scrub_angle: f32,
    scrub_legs: i32,
    swipe_start: (f32, f32),
    swiped: bool,
    /// How far the touch waited on for a hold or draw and hold has gone.
    travel: Travel,
    hold_due: Option<f64>,
    quickshape_due: Option<f64>,
    rapid_due: Option<f64>,
    /// The modify button: tapped, the next touch picks a colour; held, touches do what it sets.
    pick_next: bool,
    /// The eyedropper open now was opened by a pen (its loupe on the pen's tip).
    pick_pen: bool,
    modify_held: bool,
    modify_used: bool,
    /// The touch made while the modify button is held, and what it does.
    modify_pointer: Option<(u64, GestureAction)>,
    /// A snapped shape's handles show.
    shape_editing: bool,
    shape_dragged: bool,
    shape_last: (f32, f32),
    /// Continue filling is on: each touch fills; the fill's threshold as slid, and the touch's
    /// last place and time.
    filling: Option<Fill>,
    /// The selection tool is open; its touch has moved past the slop; the colour selection's
    /// threshold as slid; the freehand path (canvas pixels).
    selecting: Option<SelectTouch>,
    select_moved: bool,
    /// An adjustment's touch went past the slop (it is not a tap), and has begun displacing;
    /// liquify's brush, when it last moved and when time last passed for it, and whether a pen
    /// holds it.
    adjust_moved: bool,
    adjust_displacing: bool,
    liquify_ms: f64,
    liquify_tick_ms: f64,
    liquify_pen: bool,
    /// Where the pen's barrel last was (radians), once the stroke has read it.
    liquify_roll: Option<f32>,
    /// Where liquify's brush came to rest and when, how long (seconds) it has worked on there, and
    /// when it next does.
    liquify_rest: (f32, f32),
    liquify_rest_ms: f64,
    liquify_held: f32,
    liquify_due: Option<f64>,
    /// Where on the clone source it was taken (window pixels from its centre).
    puck_grab: (f32, f32),
    /// What the touch does to perspective blur's puck, and whether it has started.
    puck_drag: Option<PuckDrag>,
    puck_dragging: bool,
    select_threshold: f32,
    freehand: Vec<(f32, f32)>,
    /// The freehand path's steps while it is open, each a touch that added to it (a stretch drawn,
    /// or a point tapped): how long the path was before it, and whether it was tapped. Undo takes
    /// the last back, a step at a time, before anything else; those taken back (the newest last)
    /// redo puts back, until a new step lets go of them. Whether the selection's touch began its
    /// step yet.
    freehand_steps: Vec<(usize, bool)>,
    freehand_undone: Vec<(Vec<(f32, f32)>, bool)>,
    freehand_stepped: bool,
    /// The freehand path last closed into a selection, with the undo step that closed it: undone
    /// with the tool open, the path opens again as it was, to take back a step at a time. Once
    /// opened again so, kept in `freehand_reopened` until redo closes it again.
    freehand_closed: Option<ClosedFreehand>,
    freehand_reopened: Option<ClosedFreehand>,
    /// Where the pen (or a pointer) hovers over the canvas while the selection tool is open (window
    /// pixels): an open freehand path's last point shows a line to it.
    select_hover: Option<(f32, f32)>,
    /// A transform is open; what its touch took, and whether it has started dragging it.
    transforming: Option<TransformTouch>,
    transform_handle: crate::TransformHandle,
    transform_grabbed: bool,
    /// Two fingers came down with one on the box: what it holds is theirs, once they've gone a
    /// little way (until then they may yet be a tap); then where they took it.
    box_pinch: Option<Option<[(f32, f32); 2]>>,
    pour_moved: bool,
    pour_last: (f32, f64),
    /// Continue filling's touch's fill, not asked for yet: where it landed, with what, and what it
    /// lands on. It waits to be one finger's, let go (a tap) or slid past the slop, as the
    /// reference's one-finger tap fills as it ends; a second finger landing first (a pinch) leaves
    /// it unmade, where a whole layer's fill made and taken back held the pinch up.
    pour_waiting: Option<((f32, f32), Fill, PourTarget)>,
    /// Layer Opacity is on: the layer a drag changes and its opacity as dragged; whether the
    /// touch has changed it yet.
    layer_opacity: Option<(u64, f32)>,
    opacity_moved: bool,
    /// Recolor's touch: past a tap's slop, and where the reticle was (window pixels) as it went down.
    recolor_dragged: bool,
    recolor_from: (f32, f32),
    /// The companion's Zoom or Move, while on, and where its press last was.
    companion: Option<CompanionMode>,
    companion_last: (f32, f32),
    /// Where the finger turning a model last was.
    turn_last: (f32, f32),
    /// The lone finger set to move the canvas: where it last was, and whether it has moved past
    /// a tap's slop (it moves the canvas from then on).
    pan_last: Option<(f32, f32)>,
    panned: bool,
    /// When the pen was last told held over the canvas (none: it has left), and Hover's touch:
    /// where its finger last was (window x) and how far apart two fingers last were.
    pen_hovering: Option<std::time::Instant>,
    /// When the system last said the pen was no longer held over the canvas (see
    /// [`HOVER_TOUCH_GRACE_S`]).
    hover_ended: Option<std::time::Instant>,
    /// The pen on the canvas, when it last lifted (its input's time, milliseconds), and when it was
    /// last no longer held over it.
    pen_pointer: Option<u64>,
    pen_lifted_ms: Option<f64>,
    pen_left: Option<std::time::Instant>,
    /// While the pen is near: a finger that landed alone, waiting for another to land with it (its
    /// kind and first input), and the hand's touches, which do nothing until they lift.
    palm_wait: Option<(u64, PointerKind, Vec<PenSample>)>,
    palms: Vec<u64>,
    /// A pen has given a pressure over nothing (in this artwork, or another since the app
    /// started): from then on a pen touching at none is held near the glass, not pressing. One
    /// not yet known to waits [`PEN_PRESSURE_WAIT_MS`] for one (see `pen_waiting`).
    pen_pressure: bool,
    /// A pen not known to give a pressure touched at none for [`PEN_PRESSURE_WAIT_MS`]: pens give
    /// none, and paint at full pressure, until one gives a pressure.
    pen_no_pressure: bool,
    /// The pen touching at no pressure, hovering until it presses: its pointer and kind.
    pen_unpressed: Option<(u64, PointerKind)>,
    /// That pen not known to give a pressure: its input while it waits for one, and when the wait
    /// runs out (its input's milliseconds).
    pen_waiting: Vec<PenSample>,
    pen_wait_due: Option<f64>,
    /// The log has said a pen's touch lifted without ever pressing.
    unpressed_told: bool,
    hover_x: f32,
    hover_spread: f32,
    /// The pen's own gestures: where it hovers, and a squeeze held.
    pen: pen::PenState,
    /// A panel is open over the canvas, and the touch waiting for it to go.
    panel_open: bool,
    held: Option<Held>,
    /// The guide editor is open, what its touch took, and whether the touch has gone past
    /// [`GUIDE_SLOP`].
    guide_editing: bool,
    guide_grab: Option<crate::guide::GuideGrab>,
    guide_moved: bool,
    /// Crop and Resize is open: a touch drags its frame, fingers move the view.
    cropping: bool,
    /// Window pixels a point: how far a touch has to go.
    scale: f32,
    /// Window pixels a point of the interface: how near a touch has to be to a handle it draws.
    handle_scale: f32,
}

impl Default for Touches {
    fn default() -> Touches {
        Touches {
            settings: TouchSettings::default(),
            airbrush_next: None,
            mode: Mode::None,
            down: Vec::new(),
            stroke_pointer: 0,
            tool_before: None,
            tool_before_eraser: None,
            held_eraser: None,
            pen_press_due: None,
            assisted: false,
            down_at: (0.0, 0.0),
            tap_start: 0.0,
            cursor_from: 0.0,
            outline_shows: true,
            tap_lifted: None,
            tap_pointers: 0,
            tap_moved: 0.0,
            tap_done: false,
            gesture_scale: 1.0,
            view_moving: false,
            more_to_come: false,
            pinch: Vec::new(),
            turn_locked: false,
            fit_locked: false,
            gesture_pair: None,
            last: (0.0, 0.0, 0.0, 0.0),
            scrub_from: (0.0, 0.0),
            scrub_angle: 0.0,
            scrub_legs: 0,
            swipe_start: (0.0, 0.0),
            swiped: false,
            travel: Travel::default(),
            hold_due: None,
            quickshape_due: None,
            rapid_due: None,
            lift_wait: None,
            pick_next: false,
            pick_pen: false,
            modify_held: false,
            modify_used: false,
            modify_pointer: None,
            shape_editing: false,
            shape_dragged: false,
            shape_last: (0.0, 0.0),
            filling: None,
            selecting: None,
            select_moved: false,
            adjust_moved: false,
            adjust_displacing: false,
            liquify_ms: 0.0,
            liquify_tick_ms: 0.0,
            liquify_pen: false,
            liquify_roll: None,
            liquify_rest: (0.0, 0.0),
            liquify_rest_ms: 0.0,
            liquify_held: 0.0,
            liquify_due: None,
            puck_grab: (0.0, 0.0),
            puck_drag: None,
            puck_dragging: false,
            select_threshold: 0.5,
            freehand: Vec::new(),
            freehand_steps: Vec::new(),
            freehand_undone: Vec::new(),
            freehand_stepped: false,
            freehand_closed: None,
            freehand_reopened: None,
            select_hover: None,
            transforming: None,
            transform_handle: crate::TransformHandle::Move,
            transform_grabbed: false,
            box_pinch: None,
            pour_moved: false,
            pour_last: (0.0, 0.0),
            pour_waiting: None,
            layer_opacity: None,
            opacity_moved: false,
            recolor_dragged: false,
            recolor_from: (0.0, 0.0),
            companion: None,
            companion_last: (0.0, 0.0),
            turn_last: (0.0, 0.0),
            pan_last: None,
            panned: false,
            pen_hovering: None,
            hover_ended: None,
            pen_pointer: None,
            pen_lifted_ms: None,
            pen_left: None,
            palm_wait: None,
            palms: Vec::new(),
            pen_pressure: PEN_PRESSURE.load(Ordering::Relaxed),
            pen_no_pressure: false,
            pen_unpressed: None,
            pen_waiting: Vec::new(),
            pen_wait_due: None,
            unpressed_told: false,
            hover_x: 0.0,
            hover_spread: 0.0,
            pen: pen::PenState::default(),
            panel_open: false,
            held: None,
            guide_editing: false,
            guide_grab: None,
            guide_moved: false,
            cropping: false,
            scale: 1.0,
            handle_scale: 1.0,
        }
    }
}

/// How far a touch waited on to be held still has gone (window pixels): all told, since a hold's
/// wait last began and since draw and hold's did; and where it was last. For draw and hold, its
/// samples of the last [`STEADY_MS`] and its steadied point.
#[derive(Clone, Debug, Default)]
struct Travel {
    last: (f32, f32),
    all: f32,
    hold: f32,
    shape: f32,
    recent: std::collections::VecDeque<(f64, f32, f32)>,
    steady: Option<(f32, f32)>,
}

impl Travel {
    /// The steadied point moved on by a delivery of `samples` (see [`STEADY_MS`]), `reach` window
    /// pixels being [`STEADY_REACH`]: how far it went.
    fn steady_step(&mut self, samples: &[PenSample], reach: f32) -> f32 {
        let Some(newest) = samples.last() else { return 0.0 };
        self.recent.extend(samples.iter().map(|s| (s.time_ms, s.x, s.y)));
        // (a time that isn't a number keeps this delivery alone)
        let from = newest.time_ms - STEADY_MS;
        while self.recent.len() > samples.len()
            && self.recent.front().is_none_or(|(t, ..)| from.is_nan() || t.is_nan() || *t <= from)
        {
            self.recent.pop_front();
        }
        let n = self.recent.len().max(1) as f32;
        let (sx, sy) = self.recent.iter().fold((0.0f32, 0.0f32), |(x, y), s| (x + s.1, y + s.2));
        let mean = (sx / n, sy / n);
        let steady = self.steady.unwrap_or(mean);
        if !(mean.0.is_finite() && mean.1.is_finite() && steady.0.is_finite() && steady.1.is_finite()) {
            return 0.0;
        }
        let off = dist(mean, steady);
        let moved = if off > reach {
            let k = (off - reach) / off;
            (steady.0 + (mean.0 - steady.0) * k, steady.1 + (mean.1 - steady.1) * k)
        } else {
            steady
        };
        self.steady = Some(moved);
        dist(moved, steady)
    }
}

impl Touches {
    /// When the touches' own waits next run out (a hold, draw and hold, a repeat, liquify held, a
    /// pen waited on for its pressure, a pen button's press let go: at once), if any is on.
    fn due(&self) -> Option<f64> {
        let press = self.pen_press_due.map(|_| 0.0);
        [self.hold_due, self.quickshape_due, self.rapid_due, self.liquify_due, self.pen_wait_due, press]
            .into_iter()
            .flatten()
            .reduce(f64::min)
    }

    /// Whether pointer `id` lays the stroke under way: the pen or finger painting it, or the touch
    /// made while the modify button is held to smudge, erase or draw assisted.
    fn strokes(&self, id: u64) -> bool {
        match self.modify_pointer {
            Some((pointer, purpose)) => {
                pointer == id
                    && matches!(purpose, GestureAction::Smudge | GestureAction::Erase | GestureAction::Assisted)
            }
            None => matches!(self.mode, Mode::Pen | Mode::Finger) && self.stroke_pointer == id,
        }
    }

    /// The selection's touch adds to the freehand path (`tapped`: a point tapped): its step begins,
    /// once a touch, and the steps taken back are let go.
    fn freehand_step(&mut self, tapped: bool) {
        if !self.freehand_stepped {
            self.freehand_stepped = true;
            self.freehand_steps.push((self.freehand.len(), tapped));
            self.freehand_undone.clear();
        }
    }

    /// The freehand path let go of (closed into a selection, or the tool closed), its steps with
    /// it; the path it was. (What closed it may still open it again: see `freehand_closed`.)
    fn take_freehand(&mut self) -> Vec<(f32, f32)> {
        self.freehand_steps.clear();
        self.freehand_undone.clear();
        std::mem::take(&mut self.freehand)
    }

    /// The touch waited on to be held still came down at `at`: nothing gone yet, and draw and hold
    /// waits until it has gone far enough.
    fn travel_from(&mut self, at: (f32, f32)) {
        self.travel = Travel { last: at, steady: Some(at), ..Travel::default() };
        self.quickshape_due = None;
    }

    /// The touch waited on went on through `samples` (one delivery of them). A hold's wait starts
    /// again each time it has gone [`STILL`] since it began, and is given up once it has gone
    /// [`HOLD_REACH`] all told; with `shapes` (a stroke that may snap to a shape), draw and hold
    /// waits only once it has gone [`QUICKSHAPE_FROM`] all told, starting again each time its
    /// steadied point has gone [`STILL`] since, as of the delivery (see [`STEADY_MS`]). True if
    /// draw and hold's wait began again. (It summed every sample's step: a pen's samples, several
    /// a frame, each a little off, went 3 points in a fraction of a second held still, so a stroke
    /// snapped only at the shortest delays, and then as it was drawn.)
    fn travelled(&mut self, samples: &[PenSample], shapes: bool) -> bool {
        let (still, reach, from) = (STILL * self.scale, HOLD_REACH * self.scale, QUICKSHAPE_FROM * self.scale);
        for s in samples {
            let at = (s.x, s.y);
            let step = dist(at, std::mem::replace(&mut self.travel.last, at));
            let travel = &mut self.travel;
            travel.all += step;
            if self.hold_due.is_some() {
                travel.hold += step;
                if travel.all > reach {
                    self.hold_due = None;
                } else if travel.hold > still {
                    travel.hold = 0.0;
                    self.hold_due = Some(s.time_ms + self.settings.hold_ms);
                }
            }
        }
        if !shapes {
            return false;
        }
        let step = self.travel.steady_step(samples, STEADY_REACH * self.scale);
        let Some(newest) = samples.last().filter(|_| self.travel.all > from) else { return false };
        self.travel.shape += step;
        if self.travel.shape <= still {
            return false;
        }
        self.travel.shape = 0.0;
        self.quickshape_due = Some(newest.time_ms + self.settings.quickshape_ms);
        true
    }
}

/// Where a pointer's samples end up, and when.
fn last_of(samples: &[PenSample]) -> Option<&PenSample> {
    samples.last()
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// Centre, distance and angle of two points.
fn pair(a: (f32, f32), b: (f32, f32)) -> (f32, f32, f32, f32) {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, dist(a, b), (b.1 - a.1).atan2(b.0 - a.0))
}

/// How much an amount dragged across the screen changes for a step of `dx` points over `ms`: more
/// for faster drags (the speed taken per 60 Hz frame), 200 points at a steady pace moving it most
/// of the way.
pub(crate) fn drag_step(dx: f32, ms: f64) -> f32 {
    let frames = (ms.max(1.0) / 1000.0 * 60.0).max(0.06) as f32;
    let speed = dx.abs() / frames;
    (speed / 30.0).powf(0.86) * dx / 200.0
}

/// How far the pen's barrel has turned since `last` (radians), the short way round, and it now at
/// `now`. A pen with no barrel to read stays at 0, so turns nothing.
fn barrel_turn(last: &mut Option<f32>, now: f32) -> f32 {
    let Some(before) = last.replace(now) else { return 0.0 };
    let turn = (now - before).rem_euclid(std::f32::consts::TAU);
    if turn > std::f32::consts::PI { turn - std::f32::consts::TAU } else { turn }
}

/// A liquify stroke's points, (x, y, pressure, milliseconds since the last) each, the first since
/// `since`: a finger's (or a mouse's) at full pressure.
fn liquify_points(pen: bool, samples: &[PenSample], mut since: f64) -> Vec<f32> {
    let mut points = Vec::with_capacity(samples.len() * 4);
    for s in samples {
        points.extend([s.x, s.y, if pen { s.pressure } else { 1.0 }, (s.time_ms - since) as f32]);
        since = s.time_ms;
    }
    points
}

fn is_pen(kind: PointerKind) -> bool {
    matches!(kind, PointerKind::Stylus | PointerKind::StylusEraser)
}

/// Whether a touch of `kind` does what a finger is set to: a finger's, and the mouse's where it
/// follows Touch (see [`TouchSettings::pointer_follows_touch`]).
fn as_finger(kind: PointerKind, settings: &TouchSettings) -> bool {
    kind == PointerKind::Finger || (kind == PointerKind::Mouse && settings.pointer_follows_touch)
}

impl CanvasSession {
    fn touches(&self) -> std::sync::MutexGuard<'_, Touches> {
        self.shared.touches.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether the selection tool is open (its touches select).
    pub(crate) fn selection_tool_open(&self) -> bool {
        self.touches().selecting.is_some()
    }

    /// Undo (`undo`) or redo with the selection tool's freehand path open: its last step (a
    /// stretch drawn or a point tapped) taken back, the rest of the path still open, or the last
    /// taken back put back. The step's name; none with no step to take back (or put back), when
    /// undo and redo go on to the artwork's own steps.
    pub(crate) fn step_freehand(&self, undo: bool) -> Option<String> {
        let mut t = self.touches();
        // (only with the selection tool open)
        t.selecting?;
        let tapped = if undo {
            let (len, tapped) = t.freehand_steps.pop()?;
            let len = len.min(t.freehand.len());
            let taken = t.freehand.split_off(len);
            t.freehand_undone.push((taken, tapped));
            tapped
        } else {
            let (points, tapped) = t.freehand_undone.pop()?;
            let len = t.freehand.len();
            t.freehand_steps.push((len, tapped));
            t.freehand.extend(points);
            tapped
        };
        Some(if tapped { "draw polygon" } else { "draw selection" }.to_owned())
    }

    /// Undo with the selection tool open and no freehand path open, the step that closed the last
    /// one into a selection next: that step is undone, and the path opens again as it was, its
    /// steps to take back one at a time. The step's name; none otherwise.
    pub(crate) fn reopen_freehand(&self) -> Option<String> {
        {
            let t = self.touches();
            t.selecting?;
            if !t.freehand.is_empty() {
                return None;
            }
            let step = self.shared.lock().canvas.as_deref().and_then(procraft_gpu::Canvas::undo_step);
            if step.is_none() || t.freehand_closed.as_ref().map(|c| c.step) != step {
                return None;
            }
        }
        let name = self.undo_step();
        let mut t = self.touches();
        let closed = t.freehand_closed.take()?;
        t.freehand.clone_from(&closed.path);
        t.freehand_steps.clone_from(&closed.steps);
        t.freehand_undone.clear();
        t.freehand_reopened = Some(closed);
        name
    }

    /// Redo with a freehand path opened again by undo, and as it was then, its closing step next:
    /// the path closes into its selection again. The step's name; none otherwise.
    pub(crate) fn reclose_freehand(&self) -> Option<String> {
        {
            let t = self.touches();
            t.selecting?;
            let reopened = t.freehand_reopened.as_ref()?;
            let step = self.shared.lock().canvas.as_deref().and_then(procraft_gpu::Canvas::redo_step);
            if step != Some(reopened.step) || t.freehand != reopened.path || !t.freehand_undone.is_empty() {
                return None;
            }
        }
        let name = self.redo_step();
        let mut t = self.touches();
        t.take_freehand();
        t.freehand_closed = t.freehand_reopened.take();
        name
    }

    /// Whether undo, and redo, have a step of the open freehand path to take back or put back.
    pub(crate) fn freehand_steps_left(&self) -> (bool, bool) {
        let t = self.touches();
        let open = t.selecting.is_some();
        (open && !t.freehand_steps.is_empty(), open && !t.freehand_undone.is_empty())
    }

    /// Whether the pen is near enough that a hand's touches are taken for its: on the canvas, held
    /// over it (unless Hover's touch takes fingers then), or just gone (lifted before `now_ms`, an
    /// input's time, or no longer held over it).
    fn pen_near(t: &Touches, now_ms: Option<f64>) -> bool {
        let hovering = t.pen_hovering.is_some_and(|at| at.elapsed().as_secs_f32() < PEN_HOVER_STALE_S);
        let left = t.pen_left.is_some_and(|at| at.elapsed().as_secs_f32() < PEN_GONE_S);
        let gone_ms = f64::from(PEN_GONE_S) * 1000.0;
        let lifted = now_ms.zip(t.pen_lifted_ms).is_some_and(|(now, lifted)| (0.0..gone_ms).contains(&(now - lifted)));
        t.pen_pointer.is_some() || (!t.settings.hover_touch && (hovering || left || lifted))
    }

    /// Whether the pen down holds a snapped shape (the stroke it drew, or a drag on its outline): a
    /// finger landing then snaps it, as it would beside a finger's stroke, rather than being taken
    /// for the hand.
    fn pen_holds_shape(&self, t: &Touches) -> bool {
        t.pen_pointer.is_some_and(|pen| pen == t.stroke_pointer)
            && matches!(t.mode, Mode::Pen | Mode::ShapePin)
            && self.shared.lock().shape.as_ref().is_some_and(|edit| edit.is_held())
    }

    /// What the touches down are doing is taken back (a hand resting on the screen, the pen come
    /// to it), and they are left alone until they lift; `keep` stays.
    fn hand_aside<'a>(
        &'a self,
        mut t: std::sync::MutexGuard<'a, Touches>,
        keep: Option<u64>,
        out: &mut Vec<TouchCommand>,
    ) -> std::sync::MutexGuard<'a, Touches> {
        let mode = std::mem::replace(&mut t.mode, Mode::None);
        t.held = None;
        let hand: Vec<u64> = t.down.iter().map(|d| d.id).filter(|id| Some(*id) != keep).collect();
        t.palms.extend(hand);
        t.down.retain(|d| Some(d.id) == keep);
        t.hold_due = None;
        t.quickshape_due = None;
        t.rapid_due = None;
        match mode {
            Mode::Finger => {
                self.end_stroke_tools(&mut t);
                drop(t);
                self.stroke_cancel();
                t = self.touches();
            }
            Mode::Pick => {
                t.pick_next = false;
                out.push(TouchCommand::PickCancel);
            }
            _ => {}
        }
        out.push(TouchCommand::CursorGone);
        t
    }

    /// The tool a stroke borrows (or the one it gives back): not counted as one chosen.
    fn put_tool(&self, tool: ToolKind) {
        self.shared.set_in_turn(crate::Set::Tool(tool));
    }

    /// The stroke's pen lifted after `samples` (the host's clock at `now_ms`): it ends, and the
    /// app is told (`out`); or its end is left to the next frame (see
    /// [`CanvasSession::stroke_lift`]), and the app is told with the first input or tick after
    /// one took it ([`CanvasSession::lift_told`]).
    fn lift_stroke(&self, samples: Vec<PenSample>, now_ms: f64, out: &mut Vec<TouchCommand>) {
        if self.stroke_lift(samples) {
            out.push(TouchCommand::StrokeEnded);
        } else {
            self.touches().lift_wait = Some((now_ms, now_ms));
        }
    }

    /// Whether the pointers moving (`ids`) are only the open stroke's, its input waiting for the
    /// frames (see [`crate::Shared::pen_waits_for_frames`]): the move is put by for the next
    /// frame, the canvas never asked for.
    pub(crate) fn moves_for_frames(&self, ids: impl Iterator<Item = u64>) -> bool {
        if !self.shared.pen_waits_for_frames() {
            return false;
        }
        let t = self.touches();
        let mut ids = ids.filter(|id| t.down.iter().any(|d| d.id == *id)).peekable();
        t.pen_unpressed.is_none() && ids.peek().is_some() && ids.all(|id| t.strokes(id))
    }

    /// Whether pointer `id` lifting now only leaves its stroke's end to the frames (see
    /// [`CanvasSession::stroke_lift`]), the canvas never asked for: the stroke's own pointer, the
    /// only one down, its input waiting for the frames.
    pub(crate) fn lift_for_frames(&self, id: u64) -> bool {
        if !self.shared.pen_waits_for_frames() {
            return false;
        }
        let t = self.touches();
        t.pen_unpressed.is_none() && t.down.len() == 1 && t.down.iter().all(|d| d.id == id) && t.strokes(id)
    }

    /// What the app is told of a stroke's end left to the frames, as an input is taken (`tick`:
    /// the host's clock, for a tick; `moves`: it is a move): [`TouchCommand::StrokeEnded`] once a
    /// frame has taken the end, and plugins told the stroke was kept, before anything else is
    /// taken. Moves wait for the frame, as ticks do for [`LIFT_WAIT_MS`] (asked for every
    /// [`LIFT_TICK_MS`] by [`CanvasSession::touch_deadline`]); any other input, or a tick past
    /// that wait (no frame came: the window gone), takes the canvas, which ends the stroke first.
    pub(crate) fn lift_told(&self, tick: Option<f64>, moves: bool) -> Vec<TouchCommand> {
        if !self.shared.lift_untold() {
            return Vec::new();
        }
        if self.shared.lift_waits() {
            let waits = match (tick, self.touches().lift_wait.as_mut()) {
                (Some(ms), Some((since, seen))) => {
                    *seen = seen.max(ms);
                    ms - *since < LIFT_WAIT_MS
                }
                _ => moves,
            };
            if waits {
                return Vec::new();
            }
            drop(self.shared.lock());
        }
        self.lift_ended_told()
    }

    /// [`CanvasSession::lift_told`], of an end a frame has taken; nothing while it waits for one.
    /// The canvas is never asked for.
    pub(crate) fn lift_ended_told(&self) -> Vec<TouchCommand> {
        let Some(kept) = self.shared.take_lift_ended() else { return Vec::new() };
        self.touches().lift_wait = None;
        if kept {
            self.tell_plugins(crate::plugin_run::Hook::StrokeKept);
        }
        vec![TouchCommand::StrokeEnded]
    }

    /// Whether a tick at `ms` only asked after a stroke's end left to the frames (`told`: the app
    /// was told of it just now), nothing else of the touches' being due: it is done, the canvas
    /// never waited for (the frame taking the end holds it meanwhile). The asking is noted, for
    /// when to ask next.
    pub(crate) fn lift_tick_only(&self, ms: f64, told: bool) -> bool {
        let mut t = self.touches();
        let nothing_else = t.due().is_none_or(|due| due > ms) && t.airbrush_next.is_none_or(|due| due > ms);
        match t.lift_wait.as_mut() {
            Some((since, seen)) => {
                *seen = seen.max(ms);
                nothing_else && ms - *since < LIFT_WAIT_MS
            }
            None => nothing_else && told,
        }
    }

    /// Where a pen's `samples` (as [`Self::pen_input`] left them) press: the first with a pressure
    /// over nothing, none while it touches at none.
    fn pen_presses(samples: &[PenSample]) -> Option<usize> {
        samples.iter().position(|s| s.pressure > 0.0)
    }

    /// A pen's `samples` as the touches take them. A pressure that is no number is none (or full,
    /// for an endless one). One with a pressure over nothing makes pens known to give one, from
    /// now on and in each artwork opened after. From a pen taken for one that gives none, those at
    /// none are at full pressure, as a finger's are.
    fn pen_input(t: &mut Touches, samples: &mut [PenSample]) {
        for s in samples.iter_mut().filter(|s| !s.pressure.is_finite()) {
            s.pressure = if s.pressure > 0.0 { 1.0 } else { 0.0 };
        }
        if !t.pen_pressure && samples.iter().any(|s| s.pressure > 0.0) {
            t.pen_pressure = true;
            t.pen_no_pressure = false;
            PEN_PRESSURE.store(true, Ordering::Relaxed);
        }
        if t.pen_no_pressure && !t.pen_pressure {
            // (none that is no number is left by now)
            for s in samples.iter_mut().filter(|s| s.pressure <= 0.0) {
                s.pressure = 1.0;
            }
        }
    }

    /// The pen not known to give a pressure, touching at none, has waited
    /// [`PEN_PRESSURE_WAIT_MS`] for one (or lifted first, `lifts`): it is taken for a pen that
    /// gives none. Its touch begins where it came down, at full pressure, and goes on with what it
    /// did meanwhile.
    fn pen_without_pressure(&self, id: u64, kind: PointerKind, lifts: bool) -> Vec<TouchCommand> {
        let mut held = {
            let mut t = self.touches();
            t.pen_unpressed = None;
            t.pen_wait_due = None;
            t.pen_no_pressure = true;
            std::mem::take(&mut t.pen_waiting)
        };
        log::info!(
            "a pen touched at no pressure for {PEN_PRESSURE_WAIT_MS} ms (or lifted first) and none has given one: \
             taken for a pen that gives none, it paints at full pressure"
        );
        if held.is_empty() {
            return self.pen_hover_ends();
        }
        let rest = held.split_off(1);
        let mut out = self.take_new_down(id, kind, held.clone());
        if lifts {
            // a tap: a dot where it touched
            out.extend(self.take_up(id, if rest.is_empty() { held } else { rest }));
        } else if !rest.is_empty() {
            out.extend(self.take_move(id, rest));
        }
        out
    }

    /// The predicted samples of the stroke (see [`CanvasSession::stroke_predict`]): a pen's taken
    /// for one that gives no pressure go at full pressure, as its own do.
    pub(crate) fn pen_predicted(&self, mut samples: Vec<PenSample>) -> Vec<PenSample> {
        let mut t = self.touches();
        if t.pen_pointer.is_some() && t.pen_no_pressure && !t.pen_pressure {
            Self::pen_input(&mut t, &mut samples);
        }
        samples
    }

    /// The pen touching at no pressure is at `at`: it hovers there, as one held over the canvas.
    fn pen_hovers_at(&self, at: (f32, f32)) -> Vec<TouchCommand> {
        let mut out = self.set_touch_pen_hovering(true);
        out.push(TouchCommand::PenHovers { x: at.0, y: at.1 });
        out
    }

    /// The pen touching at no pressure lifted (or was taken back) without pressing: it no longer
    /// hovers, and its cursor goes.
    fn pen_hover_ends(&self) -> Vec<TouchCommand> {
        let mut out = self.set_touch_pen_hovering(false);
        out.push(TouchCommand::CursorGone);
        out
    }

    /// More input from pen `id` touching at no pressure (`lifts`: its last). Where it presses its
    /// touch begins, as if it had come down there, and goes on with the rest; until then it hovers.
    /// A pen not known to give a pressure that waits past [`PEN_PRESSURE_WAIT_MS`] (or lifts) is
    /// taken for one that gives none (see [`Self::pen_without_pressure`]).
    fn unpressed_input(
        &self,
        id: u64,
        kind: PointerKind,
        mut samples: Vec<PenSample>,
        lifts: bool,
    ) -> Vec<TouchCommand> {
        let mut t = self.touches();
        Self::pen_input(&mut t, &mut samples);
        let Some(from) = Self::pen_presses(&samples) else {
            if let Some(due) = t.pen_wait_due {
                t.pen_waiting.extend(samples);
                let at = t.pen_waiting.last().map(|s| (s.x, s.y, s.time_ms));
                drop(t);
                if lifts || at.is_some_and(|(_, _, ms)| ms >= due) {
                    return self.pen_without_pressure(id, kind, lifts);
                }
                return at.map_or_else(Vec::new, |(x, y, _)| self.pen_hovers_at((x, y)));
            }
            if lifts {
                t.pen_unpressed = None;
                // (held near the glass and taken away; or a pen that gives none after one that did)
                if !std::mem::replace(&mut t.unpressed_told, true) {
                    log::info!("a pen's touch lifted without ever pressing: taken for the pen held near the glass");
                }
                drop(t);
                return self.pen_hover_ends();
            }
            drop(t);
            return samples.last().map_or_else(Vec::new, |s| self.pen_hovers_at((s.x, s.y)));
        };
        t.pen_unpressed = None;
        t.pen_waiting.clear();
        t.pen_wait_due = None;
        drop(t);
        let rest = samples.split_off(from + 1);
        let pressed = samples.split_off(from);
        let mut out = self.take_new_down(id, kind, pressed.clone());
        if lifts {
            // a tap whose pressure came only as it lifted: a dot where it pressed
            out.extend(self.lifted(id, if rest.is_empty() { pressed } else { rest }, false));
        } else if !rest.is_empty() {
            out.extend(self.take_move(id, rest));
        }
        out
    }
}

/// The selection tool's mark where a pointer hovers: four short bars round a gap, each from
/// [`SELECT_MARK_GAP`] to [`SELECT_MARK_REACH`] points from where it points.
const SELECT_MARK_GAP: f32 = 4.5;
const SELECT_MARK_REACH: f32 = 10.0;

/// The selection tool's hover mark as line segments about where it points (x0, y0, x1, y1 each,
/// in points): the apps draw them thin and dark over a light edge, so it shows on any colour.
#[uniffi::export]
pub fn select_mark_segments() -> Vec<f32> {
    let (a, b) = (SELECT_MARK_GAP, SELECT_MARK_REACH);
    vec![-b, 0.0, -a, 0.0, a, 0.0, b, 0.0, 0.0, -b, 0.0, -a, 0.0, a, 0.0, b]
}

#[uniffi::export]
impl CanvasSession {
    /// The gesture settings the touches follow from now on.
    pub fn set_touch_settings(&self, settings: TouchSettings) {
        self.tell_touches(false, move |s| s.touches().settings = settings);
    }

    /// The modify button tapped: whether the next touch picks a colour.
    pub fn set_pick_next(&self, on: bool) {
        self.touches().pick_next = on;
    }

    pub fn pick_next(&self) -> bool {
        self.touches().pick_next
    }

    /// How far above the point it picks the eyedropper's loupe is centred (points), for the one
    /// just opened: opened by a pen, none (the colour aimed at is the one in its middle, under
    /// the tip); by a finger or a mouse, [`LOUPE_LIFT`], clear of it.
    pub fn pick_loupe_lift(&self) -> f32 {
        if self.touches().pick_pen { 0.0 } else { LOUPE_LIFT }
    }

    /// The modify button is held (or let go). Let go, true if a touch used it meanwhile (so its
    /// tap does nothing).
    pub fn set_modify_held(&self, held: bool) -> bool {
        let mut t = self.touches();
        t.modify_held = held;
        let used = t.modify_used;
        if !held {
            t.modify_used = false;
        }
        used
    }

    /// The selection tool open (each touch selects, as `how` says) or not.
    pub fn set_touch_selecting(&self, how: Option<SelectTouch>) {
        // (closing, it takes the canvas)
        let closing = how.is_none() && self.touches().selecting.is_some();
        self.tell_touches(closing, move |s| s.touch_selecting(how));
    }

    /// The colour selection being slid, shown at `threshold` from window point (`x`, `y`) where it
    /// went down: called once a frame with the last [`TouchCommand::SelectionThreshold`] not
    /// `done`. Once the touch has lifted it does nothing, as the lift made the selection.
    pub fn show_colour_selection(&self, x: f32, y: f32, threshold: f32) {
        let join = {
            let t = self.touches();
            if t.mode != Mode::Select {
                return;
            }
            match t.selecting {
                Some(how) if how.kind == SelectKind::Automatic => how.join,
                _ => return,
            }
        };
        self.select_colour_at((x, y), threshold, join, true);
    }

    /// The freehand selection's path drawn so far, in window pixels (x, y pairs). While it is open
    /// and nothing touches, with the pen (or a pointer) hovering, it runs on from its last point to
    /// where that hovers, as a rope the next tap pulls tight.
    pub fn freehand_path(&self) -> Vec<f32> {
        let (points, rope) = {
            let t = self.touches();
            let rope = t.select_hover.filter(|_| !t.freehand.is_empty() && t.mode != Mode::Select);
            (t.freehand.clone(), rope)
        };
        let st = self.shared.lock();
        let Some(view) = st.view else { return Vec::new() };
        let mut path: Vec<f32> = points
            .iter()
            .flat_map(|&(x, y)| {
                let p = view.to_screen().apply(procraft_engine::geom::Vec2::new(x, y));
                [p.x, p.y]
            })
            .collect();
        if let Some((x, y)) = rope {
            path.extend([x, y]);
        }
        path
    }

    /// Where a pointer hovers over the canvas (window pixels), or that it hovers no more (`on`
    /// false): with the selection tool open, an open freehand path's rope follows it. True if the
    /// path as shown changed (the app reads it again).
    pub fn set_select_hover(&self, x: f32, y: f32, on: bool) -> bool {
        let mut t = self.touches();
        let at = (on && x.is_finite() && y.is_finite() && t.selecting.is_some()).then_some((x, y));
        let changed = at != t.select_hover && !t.freehand.is_empty();
        t.select_hover = at;
        changed
    }

    /// Whether the selection tool shows its own mark where a pointer hovers (its fine cross with a
    /// gap in the middle), in place of the brush's outline: while it is open.
    pub fn select_hover_mark(&self) -> bool {
        self.touches().selecting.is_some()
    }

    /// Whether the brush's outline shows where a stroke paints now ([`TouchCommand::Cursor`], with
    /// Brush cursor set to show while painting): a finger's only once it has painted alone for
    /// [`FINGER_CURSOR_MS`], as a pinch's first finger may yet turn out to be; a pen's or a
    /// pointer's at once.
    pub fn painting_outline_shows(&self) -> bool {
        let t = self.touches();
        t.mode != Mode::Finger || t.outline_shows
    }

    /// Whether touches lay a stroke now: a pen's (or a pointer's) from its start, a finger's once
    /// it has painted alone for [`FINGER_CURSOR_MS`] (a pinch's first finger may yet turn out to
    /// be one). Automatic Full Screen follows it ([`crate::auto_bars_step`]).
    pub fn laying_stroke(&self) -> bool {
        let t = self.touches();
        t.mode == Mode::Pen || (t.mode == Mode::Finger && t.outline_shows)
    }

    /// The selection tool closes: a freehand path still open is closed into the selection. With
    /// Color Fill on (`colour_fill`), what is selected is then filled with the paint colour and the
    /// selection ends with it, as one undo step that brings the selection back when undone; but a
    /// path that had to be closed here is left unfilled, the selection kept. True if the selection
    /// or the layer changed (the app reads them again).
    pub fn close_selection_tool(&self, colour_fill: bool) -> bool {
        let open = self.touches().freehand.len() >= 3;
        self.close_freehand();
        // the shapes' paths, and the feather's line, show only while the tool is open
        {
            let mut st = self.shared.lock();
            st.settle_shapes();
            st.feather_edge = false;
        }
        if !colour_fill || open {
            return open;
        }
        let mut guard = self.shared.lock();
        let st = &mut *guard;
        let filled = st.colour_fill_and_end();
        if filled {
            self.shared.frame(st);
        }
        filled
    }

    /// Closes the freehand path into a selection (fewer than three points are dropped).
    pub fn close_freehand(&self) {
        let (steps, path, join) = {
            let mut t = self.touches();
            let steps = t.freehand_steps.clone();
            (steps, t.take_freehand(), t.selecting.map_or(crate::SelectionJoin::Add, |s| s.join))
        };
        if path.len() < 3 {
            return;
        }
        let window: Vec<f32> = {
            let st = self.shared.lock();
            let Some(view) = st.view else { return };
            path.iter()
                .flat_map(|&(x, y)| {
                    let p = view.to_screen().apply(procraft_engine::geom::Vec2::new(x, y));
                    [p.x, p.y]
                })
                .collect()
        };
        let made = || self.shared.lock().canvas.as_deref().map_or(0, procraft_gpu::Canvas::steps_made);
        let before = made();
        self.close_polygon(window, join);
        // the step that closed it, to open it again by undo while the tool is open
        let step = self.shared.lock().canvas.as_deref().and_then(procraft_gpu::Canvas::undo_step);
        let mut t = self.touches();
        t.freehand_reopened = None;
        t.freehand_closed = step.filter(|_| made() > before).map(|step| ClosedFreehand { step, path, steps });
    }

    /// A transform open (each touch works its box) or not.
    pub fn set_touch_transforming(&self, transforming: Option<TransformTouch>) {
        self.tell_touches(false, move |s| s.touches().transforming = transforming);
    }

    /// The guide editor open (or not): a touch drags the guide's handle it lands on, and a tap on
    /// one shows its menu; a tap elsewhere gives a perspective guide a point (up to three); two
    /// fingers move, zoom and turn the canvas as ever (a quick pinch in fitting it to the whole
    /// window), and nothing else: nothing paints, and fingers tapped, held, scrubbed or swiped do
    /// nothing.
    pub fn set_touch_guide_editing(&self, editing: bool) {
        self.tell_touches(false, move |s| {
            let mut t = s.touches();
            t.guide_editing = editing;
            t.guide_grab = None;
        });
    }

    /// Crop and Resize open (or not): a touch drags the part of the frame it lands on (a corner,
    /// a side or the whole frame, see [`CanvasSession::crop_press`]); a second finger takes the
    /// frame back to where that touch found it, and two fingers move, zoom and turn the canvas
    /// with the frame on it. Nothing else: nothing paints, no quick pinch fits the canvas and no
    /// turn settles onto a right angle, and fingers tapped, held, scrubbed or swiped do nothing.
    pub fn set_touch_cropping(&self, cropping: bool) {
        self.tell_touches(false, move |s| s.touches().cropping = cropping);
    }

    /// Continue filling on (each touch on the canvas fills with `fill`) or off.
    pub fn set_touch_filling(&self, fill: Option<Fill>) {
        self.tell_touches(false, move |s| s.touches().filling = fill);
    }

    /// Layer Opacity on for layer `id` (a drag across the canvas changes its opacity, each drag
    /// one undo step) or off.
    pub fn set_touch_layer_opacity(&self, id: Option<u64>) {
        let start = id.and_then(|id| self.layers().into_iter().find(|l| l.id == id)).map(|l| (l.id, l.opacity));
        self.touches().layer_opacity = start;
    }

    /// The pen is held over the canvas (or not): with Hover's touch on, a finger then sets the
    /// brush rather than painting. Told again with each of the pen's moves: a pen not heard from
    /// for [`PEN_HOVER_STALE_S`] has gone (a system may not say when it leaves).
    ///
    /// The pen coming near a hand already on the screen (a finger alone, painting or waiting) takes
    /// back what it was doing and leaves it alone until it lifts, as a tablet made for a pen does.
    pub fn set_touch_pen_hovering(&self, hovering: bool) -> Vec<TouchCommand> {
        let mut out = Vec::new();
        let mut t = self.touches();
        let was_near = Self::pen_near(&t, None);
        let now = std::time::Instant::now();
        if hovering {
            t.pen_hovering = Some(now);
            t.hover_ended = None;
        } else if t.pen_hovering.take().is_some() {
            t.pen_left = Some(now);
            t.hover_ended = Some(now);
        }
        let lone = matches!(t.mode, Mode::Finger | Mode::Idle | Mode::Pick | Mode::Held);
        if hovering && !was_near && Self::pen_near(&t, None) && !t.down.is_empty() && t.modify_pointer.is_none() && lone
        {
            drop(self.hand_aside(t, None, &mut out));
        }
        out
    }

    /// The single touch companion's Zoom or Move on (a lone press dragged on the canvas zooms or
    /// moves it), or off.
    pub fn set_touch_companion(&self, mode: Option<CompanionMode>) {
        self.tell_touches(false, move |s| s.touches().companion = mode);
    }

    /// A panel is open over the canvas (or not): a touch landing on the canvas waits, until a tap
    /// only closes the panel ([`TouchCommand::PanelTapped`]) or a drag fades it
    /// ([`TouchCommand::PanelFades`]) and does what it would have from where it came down. Held
    /// still, it does what a hold does; more fingers landing move the canvas: both leave the
    /// panel up.
    pub fn set_touch_panel_open(&self, open: bool) {
        self.tell_touches(false, move |s| s.touches().panel_open = open);
    }

    /// Layer Opacity's layer's opacity as dragged, while it is on.
    pub fn touch_layer_opacity(&self) -> Option<f32> {
        self.touches().layer_opacity.map(|(_, opacity)| opacity)
    }

    /// The snapped shape's handles show (its bar tapped), or not.
    pub fn set_shape_editing(&self, editing: bool) {
        self.touches().shape_editing = editing;
    }

    /// When the touches next need [`CanvasSession::touch_tick`] (a hold, a repeat, an airbrush's
    /// next dab), if ever.
    ///
    /// Asked after every input, it never waits on the canvas: while something holds it, the
    /// airbrush's next dab is as last seen, and input kept meanwhile (see [`mail`]) asks for a tick
    /// a frame on, which takes it once the canvas is free. The canvas is looked at only for an
    /// airbrush's stroke, and not once its end is left to the frames (no dab comes after the lift).
    pub fn touch_deadline(&self) -> Option<f64> {
        let seen = if self.shared.lift_waits() || !self.shared.airbrush_on() {
            Some(None)
        } else {
            self.shared.try_lock().map(|st| st.airbrush.map(|(_, _, next)| next))
        };
        let (due, airbrush) = {
            let mut t = self.touches();
            if let Some(seen) = seen {
                t.airbrush_next = seen;
            }
            // (a stroke's end left to the frames: asked after again shortly, to tell the app)
            let lift = t.lift_wait.map(|(_, seen)| seen + LIFT_TICK_MS);
            let due = [t.due(), lift].into_iter().flatten().reduce(f64::min);
            (due, t.airbrush_next)
        };
        [due, airbrush, self.kept_input_due()].into_iter().flatten().reduce(f64::min)
    }

    /// An airbrush's stroke whose pen holds still is handed the pen again, as it last was, now.
    fn airbrush_tick(&self, now_ms: f64) {
        let again = {
            let mut st = self.shared.lock();
            match st.airbrush.as_mut() {
                // (the pen's samples still waiting for the frame: it is moving, and the frame takes
                // them; it is handed again only holding still, as the frames leave it)
                Some((every, _, next))
                    if *next <= now_ms && self.shared.pen_waits_for_frames() && self.shared.input_waiting() =>
                {
                    *next = now_ms + *every;
                    None
                }
                Some((every, last, next)) if *next <= now_ms => {
                    *next = now_ms + *every;
                    Some(PenSample { time_ms: now_ms, ..*last })
                }
                _ => None,
            }
        };
        if let Some(sample) = again {
            self.stroke_add(vec![sample]);
        }
    }

    /// A pointer goes down on the canvas (`samples` its first input).
    ///
    /// While the pen is near (on the canvas, held over it, or just gone), a finger landing alone
    /// is a hand resting on the screen and does nothing until it lifts; fingers landing within
    /// [`TOGETHER_MS`] of each other make a gesture as ever.
    ///
    /// A pen known to give a pressure that touches at none is held near the glass: it hovers
    /// ([`TouchCommand::PenHovers`]) until it presses, and its touch begins there. One not known to
    /// give a pressure does so for [`PEN_PRESSURE_WAIT_MS`]; none coming, it paints from where it
    /// touched, at full pressure.
    pub fn touch_down(&self, id: u64, kind: PointerKind, samples: Vec<PenSample>) -> Vec<TouchCommand> {
        self.take_input(mail::Input::Down(id, kind, samples))
    }

    /// A pointer goes down on the canvas, taken as a touch.
    fn touch_down_now(&self, id: u64, kind: PointerKind, samples: Vec<PenSample>) -> Vec<TouchCommand> {
        let Some(first) = last_of(&samples).copied() else { return Vec::new() };
        let mut out = Vec::new();
        let mut t = self.touches();
        let hooks;
        (t.scale, t.handle_scale, hooks) = {
            let st = self.shared.lock();
            (st.display_scale, st.interface_scale(), st.hooks.clone())
        };
        let at = (first.x, first.y);
        t.down.retain(|d| d.id != id);
        t.down.push(Down { id, at, from: at });
        // a plugin locking the turn or the fit: the fingers landing now don't turn the canvas, or
        // fit it with a quick pinch in
        let locked = |part| hooks.as_ref().is_some_and(|hooks| hooks.gesture_lock(part));
        (t.turn_locked, t.fit_locked) = (locked(crate::hooks::GESTURE_TURN), locked(crate::hooks::GESTURE_FIT));
        // the QuickMenu's touch held, a touch landing is on the menu (held on a button, its Set
        // Action opens): it is no second finger of a gesture, which would turn, zoom or undo
        if t.mode == Mode::QuickMenu {
            return out;
        }
        // the guide editor: a touch takes a handle, more fingers move the view (and so in Crop and
        // Resize, the touch taking the frame)
        if t.guide_editing || t.cropping {
            if t.down.len() == 1 {
                self.first_down(&mut t, kind, first, &samples, &mut out);
            } else {
                self.another_down(&mut t, kind, first.time_ms, &mut out);
            }
            return out;
        }
        // a plugin pinning panels open: the canvas takes the touch as if none were
        let pinned = t.panel_open && hooks.is_some_and(|hooks| hooks.pin_panels());
        // the companion's Zoom or Move takes a lone press, and others while it is held do nothing
        if t.mode == Mode::Companion {
            return out;
        }
        if t.companion.is_some() && t.down.len() == 1 {
            t.stroke_pointer = id;
            t.down_at = at;
            t.companion_last = at;
            t.mode = Mode::Companion;
            return out;
        }
        // a touch made while the modify button is held does what □ + Touch (□ + Pen) is set to
        if t.modify_held && t.modify_pointer.is_none() && (t.down.len() == 1 || t.mode == Mode::None) {
            // on a model painted with a finger, the button held makes a finger turn it
            if as_finger(kind, &t.settings) && t.settings.model_finger_paint && self.shared.lock().scene_shown() {
                t.modify_used = true;
                t.stroke_pointer = id;
                t.turn_last = (first.x, first.y);
                t.down_at = t.turn_last;
                t.mode = Mode::Turn;
                return out;
            }
            let purpose = if is_pen(kind) { t.settings.modify_pen } else { t.settings.modify_touch };
            // the QuickMenu opened so is aimed at by the touch, as one Touch opens
            if purpose == Some(GestureAction::QuickMenu) {
                t.modify_used = true;
                drop(t);
                self.end_shape(&mut out);
                Self::quick_menu_touch(&mut self.touches(), id, (first.x, first.y), &mut out);
                return out;
            }
            if let Some(purpose) = purpose {
                t.modify_used = true;
                t.modify_pointer = Some((id, purpose));
                drop(t);
                self.end_shape(&mut out);
                self.modify_begins(purpose, kind, &samples, &mut out);
                return out;
            }
        }
        // the pen landing while only fingers are down (a hand resting on the screen) draws as it
        // would alone: what the fingers were doing is taken back, and they are left alone until
        // lifted
        if is_pen(kind)
            && t.down.len() > 1
            && t.modify_pointer.is_none()
            && matches!(t.mode, Mode::Finger | Mode::Idle | Mode::Gesture | Mode::Pick | Mode::Held)
        {
            t = self.hand_aside(t, Some(id), &mut out);
        }
        if t.down.len() == 1 && t.panel_open && !pinned {
            Self::wait_for_panel(&mut t, kind, first, samples);
        } else if t.down.len() == 1 {
            self.first_down(&mut t, kind, first, &samples, &mut out);
        } else {
            self.another_down(&mut t, kind, first.time_ms, &mut out);
        }
        out
    }

    /// Pointers down move together, as one input event has them: the view goes by all of them at
    /// once, never by a spread that only some of them have got to.
    pub fn touch_moves(&self, moves: Vec<TouchMove>) -> Vec<TouchCommand> {
        self.take_input(mail::Input::Moves(moves))
    }

    /// A pointer down moves (`samples` its input since the last).
    pub fn touch_move(&self, id: u64, samples: Vec<PenSample>) -> Vec<TouchCommand> {
        self.take_input(mail::Input::Move(id, samples))
    }

    /// A pointer lifts (`samples` its last input).
    pub fn touch_up(&self, id: u64, samples: Vec<PenSample>) -> Vec<TouchCommand> {
        self.take_input(mail::Input::Up(id, samples))
    }

    /// The platform took back one pointer (it was a hand resting on the screen): what it alone
    /// was doing is taken back, and the touch it was part of is no tap.
    pub fn touch_cancel_one(&self, id: u64) -> Vec<TouchCommand> {
        self.take_input(mail::Input::CancelOne(id))
    }

    /// The platform called the touches off: what they were doing is taken back.
    pub fn touch_cancel(&self) -> Vec<TouchCommand> {
        self.take_input(mail::Input::Cancel)
    }

    /// The pointers the platform has down on the canvas now, as an event of its lists them (told
    /// as one lands): any other the touches still hold lost its lift on the way, and is let go as
    /// one the platform took back. A lift lost so left two fingers held, undoing on and on.
    pub fn touch_pointers(&self, ids: Vec<u64>) -> Vec<TouchCommand> {
        self.take_input(mail::Input::Pointers(ids))
    }

    /// Runs the waits (a hold, a repeat, an airbrush's next dab) that have run out by `now_ms`.
    pub fn touch_tick(&self, now_ms: f64) -> Vec<TouchCommand> {
        self.take_input(mail::Input::Tick(now_ms))
    }
}

// what the entry points above take, in order (see `mail`)
impl CanvasSession {
    /// [`CanvasSession::set_touch_selecting`], as the touches take it.
    fn touch_selecting(&self, how: Option<SelectTouch>) {
        let mut t = self.touches();
        let closing = t.selecting.is_some() && how.is_none();
        // another way of selecting chosen: the freehand shapes waiting are settled as they joined
        let another = matches!((t.selecting, how), (Some(was), Some(now)) if was.kind != now.kind);
        t.selecting = how;
        if how.is_none() {
            t.take_freehand();
            t.select_hover = None;
        }
        drop(t);
        // the tool closed: the shapes' paths go (a selection it opens with has none)
        if closing || another {
            let mut guard = self.shared.lock();
            let st = &mut *guard;
            if st.settle_shapes() {
                self.shared.frame(st);
            }
        }
    }

    /// [`CanvasSession::touch_down`], as the touches take it (see [`mail`]). A pointer going down
    /// that the touches still hold (platforms number pointers afresh, so a new touch takes an old
    /// one's number) lost its last lift on the way: what that held is let go first, so the lift of
    /// this touch lifts it, not a hand's touch long gone.
    pub(crate) fn take_down(&self, id: u64, kind: PointerKind, samples: Vec<PenSample>) -> Vec<TouchCommand> {
        if samples.is_empty() {
            return Vec::new();
        }
        let lost = Self::holds(&self.touches(), id);
        let mut out = if lost { self.let_go_lost(id) } else { Vec::new() };
        out.extend(self.take_new_down(id, kind, samples));
        out
    }

    /// [`CanvasSession::touch_pointers`], as the touches take it (see [`mail`]).
    pub(crate) fn take_pointers(&self, ids: &[u64]) -> Vec<TouchCommand> {
        let lost: Vec<u64> = {
            let t = self.touches();
            let mut held: Vec<u64> = t
                .down
                .iter()
                .map(|d| d.id)
                .chain(t.palms.iter().copied())
                .chain(t.palm_wait.as_ref().map(|(waiting, _, _)| *waiting))
                .chain(t.pen_pointer)
                .chain(t.pen_unpressed.map(|(pen, _)| pen))
                .filter(|id| !ids.contains(id))
                .collect();
            held.sort_unstable();
            held.dedup();
            held
        };
        lost.into_iter().flat_map(|id| self.let_go_lost(id)).collect()
    }

    /// Whether the touches hold anything under pointer `id`: a touch down, a hand's touch, the
    /// pen on the canvas or touching at no pressure.
    fn holds(t: &Touches, id: u64) -> bool {
        t.down.iter().any(|d| d.id == id)
            || t.palms.contains(&id)
            || t.palm_wait.as_ref().is_some_and(|(waiting, _, _)| *waiting == id)
            || t.pen_pointer == Some(id)
            || t.pen_unpressed.is_some_and(|(pen, _)| pen == id)
    }

    /// Pointer `id`'s lift never came: whatever the touches hold under it is let go, as one the
    /// platform took back. The pen's is not taken for one just lifted (when it went is not known).
    fn let_go_lost(&self, id: u64) -> Vec<TouchCommand> {
        static TOLD: AtomicBool = AtomicBool::new(false);
        if !TOLD.swap(true, Ordering::Relaxed) {
            log::info!("a touch's lift never came: let go as the next input showed it gone");
        }
        {
            let mut t = self.touches();
            t.palms.retain(|palm| *palm != id);
            if t.palm_wait.as_ref().is_some_and(|(waiting, _, _)| *waiting == id) {
                t.palm_wait = None;
            }
            if t.pen_pointer == Some(id) {
                t.pen_pointer = None;
            }
        }
        self.lifted(id, Vec::new(), true)
    }

    /// A pointer goes down that the touches hold nothing of (see [`Self::take_down`]).
    fn take_new_down(&self, id: u64, kind: PointerKind, mut samples: Vec<PenSample>) -> Vec<TouchCommand> {
        let Some(first) = last_of(&samples).copied() else { return Vec::new() };
        let mut t = self.touches();
        // a pen button held to erase is held, not pressed, once a touch comes meanwhile
        if let Some(held) = t.held_eraser.as_mut() {
            held.touched();
        }
        if is_pen(kind) {
            Self::pen_input(&mut t, &mut samples);
            // on the glass it hovers no more: the lasso's line to it goes until it hovers again
            t.select_hover = None;
            t.pen_unpressed = None;
            t.pen_waiting.clear();
            t.pen_wait_due = None;
            let Some(from) = Self::pen_presses(&samples) else {
                t.pen_unpressed = Some((id, kind));
                // one not known to give a pressure waits a moment for one, keeping what it does
                if !t.pen_pressure {
                    t.pen_wait_due = samples.first().map(|s| s.time_ms + PEN_PRESSURE_WAIT_MS);
                    t.pen_waiting = samples;
                }
                drop(t);
                return self.pen_hovers_at((first.x, first.y));
            };
            samples.drain(..from);
            t.pen_pointer = Some(id);
            // a finger waiting for another is the hand's
            if let Some((waiting, _, _)) = t.palm_wait.take() {
                t.palms.push(waiting);
            }
        } else if kind == PointerKind::Finger
            && !t.modify_held
            && Self::pen_near(&t, Some(first.time_ms))
            && (t.pen_pointer.is_some() || t.down.is_empty())
            && !self.pen_holds_shape(&t)
        {
            let waiting = t.palm_wait.take();
            match waiting {
                _ if t.pen_pointer.is_some() => t.palms.push(id),
                None => t.palm_wait = Some((id, kind, samples)),
                Some((other, other_kind, other_samples)) => {
                    let landed = last_of(&other_samples).map_or(f64::MIN, |s| s.time_ms);
                    if first.time_ms - landed <= TOGETHER_MS {
                        drop(t);
                        let mut out = self.touch_down_now(other, other_kind, other_samples);
                        out.extend(self.touch_down_now(id, kind, samples));
                        return out;
                    }
                    t.palms.extend([other, id]);
                }
            }
            return Vec::new();
        } else if let Some((other, other_kind, other_samples)) = t.palm_wait.take() {
            // the pen gone meanwhile (its time run out): a finger left waiting still makes a
            // gesture with one landing together with it, else it was the hand's
            let landed = last_of(&other_samples).map_or(f64::MIN, |s| s.time_ms);
            if kind == PointerKind::Finger && first.time_ms - landed <= TOGETHER_MS {
                drop(t);
                let mut out = self.touch_down_now(other, other_kind, other_samples);
                out.extend(self.touch_down_now(id, kind, samples));
                return out;
            }
            t.palms.push(other);
        }
        drop(t);
        self.touch_down_now(id, kind, samples)
    }

    /// [`CanvasSession::touch_moves`], as the touches take it (see [`mail`]).
    pub(crate) fn take_moves(&self, moves: Vec<TouchMove>) -> Vec<TouchCommand> {
        let mut out = Vec::new();
        // the last that counts: a resting finger the pen put aside moves in the event too
        let last = {
            let t = self.touches();
            moves.iter().rposition(|m| t.down.iter().any(|d| d.id == m.id)).unwrap_or(0)
        };
        for (i, step) in moves.into_iter().enumerate() {
            self.touches().more_to_come = i < last;
            out.extend(self.take_move(step.id, step.samples));
        }
        self.touches().more_to_come = false;
        out
    }

    /// [`CanvasSession::touch_move`], as the touches take it (see [`mail`]).
    pub(crate) fn take_move(&self, id: u64, mut samples: Vec<PenSample>) -> Vec<TouchCommand> {
        let Some(last) = last_of(&samples).copied() else { return Vec::new() };
        let mut out = Vec::new();
        let mut t = self.touches();
        // the pen touching at no pressure hovers on, or presses
        if let Some((unpressed, kind)) = t.pen_unpressed
            && unpressed == id
        {
            drop(t);
            return self.unpressed_input(id, kind, samples, false);
        }
        if t.pen_pointer == Some(id) {
            Self::pen_input(&mut t, &mut samples);
        }
        let at = (last.x, last.y);
        let Some(d) = t.down.iter_mut().find(|d| d.id == id) else { return out };
        d.at = at;
        if let Some((pointer, purpose)) = t.modify_pointer {
            if pointer == id {
                match purpose {
                    GestureAction::Eyedropper => out.push(TouchCommand::Pick { x: at.0, y: at.1 }),
                    GestureAction::Smudge | GestureAction::Erase | GestureAction::Assisted => self.stroke_add(samples),
                    _ => {}
                }
            }
            return out;
        }
        let slop = TAP_SLOP * t.scale;
        match t.mode {
            Mode::Pen | Mode::Finger if id == t.stroke_pointer => {
                // the stroke's input waiting for the frames, the move is put by for the next, the
                // canvas never asked for (see `Shared::pen_waits_for_frames`)
                let for_frames = self.shared.pen_waits_for_frames();
                // moving on restarts the waits for a hold and for draw and hold (none while a shape
                // it snapped to is being held; with the input waiting for the frames, draw and
                // hold's wait runs out to find the shape held, and does nothing)
                let shapes = t.settings.draw_and_hold;
                if t.travelled(&samples, shapes) && !for_frames && self.shared.lock().shape.is_some() {
                    t.quickshape_due = None;
                }
                t.outline_shows = last.time_ms >= t.cursor_from;
                drop(t);
                if for_frames {
                    self.stroke_move_for_frames(at, samples);
                } else {
                    self.clone_stroke_at(at, false);
                    self.stroke_add(samples);
                }
                out.push(TouchCommand::Cursor { x: at.0, y: at.1 });
            }
            Mode::Held if id == t.stroke_pointer => {
                t.travelled(&samples, false);
                if let Some(held) = t.held.as_mut() {
                    held.moves.extend(samples);
                }
                if dist(at, t.down_at) > PANEL_SLOP * t.scale {
                    self.held_goes_on(t, true, &mut out);
                }
            }
            Mode::Puck if id == t.stroke_pointer => {
                let (gx, gy) = t.puck_grab;
                drop(t);
                self.adjustment_clone_move(at.0 - gx, at.1 - gy);
                out.push(TouchCommand::AdjustChanged);
            }
            Mode::Pick => out.push(TouchCommand::Pick { x: at.0, y: at.1 }),
            Mode::QuickMenu if id == t.stroke_pointer => out.push(TouchCommand::QuickMenuAim { x: at.0, y: at.1 }),
            Mode::Companion if id == t.stroke_pointer => {
                let last = std::mem::replace(&mut t.companion_last, at);
                let (dx, dy) = (at.0 - last.0, at.1 - last.1);
                let (from, zoom, scale) = (t.down_at, t.companion == Some(CompanionMode::Zoom), t.scale);
                drop(t);
                if zoom {
                    let k = (-dy / (COMPANION_ZOOM_DISTANCE * scale)).exp();
                    self.view_gesture(from.0, from.1, 0.0, 0.0, k, 0.0);
                } else {
                    self.view_gesture(at.0, at.1, dx, dy, 1.0, 0.0);
                }
                out.push(TouchCommand::ViewMoved);
            }
            Mode::Hover => {
                if let (Some(a), Some(b)) = (t.down.first(), t.down.get(1)) {
                    // pinched: the size grows and shrinks with how far apart they are (the first
                    // finger followed, so it drags the opacity on from where it is once alone)
                    let spread = dist(a.at, b.at);
                    if id == t.stroke_pointer {
                        t.hover_x = at.0;
                    }
                    let last = std::mem::replace(&mut t.hover_spread, spread);
                    if last > 1.0 && spread > 1.0 {
                        drop(t);
                        let mut st = self.shared.lock();
                        let sliders = st.sliders_mut();
                        sliders.size = (sliders.size * spread / last).clamp(0.0, 1.0);
                        out.push(TouchCommand::BrushChanged);
                    }
                } else if id == t.stroke_pointer {
                    // across the window, from none to full opacity
                    let dx = at.0 - std::mem::replace(&mut t.hover_x, at.0);
                    drop(t);
                    let mut st = self.shared.lock();
                    let width = st.window_size.0.max(1) as f32;
                    let sliders = st.sliders_mut();
                    sliders.opacity = (sliders.opacity + dx / width).clamp(0.0, 1.0);
                    out.push(TouchCommand::BrushChanged);
                }
            }
            Mode::Picture if id == t.stroke_pointer => {
                let last = std::mem::replace(&mut t.turn_last, at);
                drop(t);
                self.model_picture_move(at.0 - last.0, at.1 - last.1, 1.0, 0.0);
            }
            Mode::Turn if id == t.stroke_pointer => {
                let last = std::mem::replace(&mut t.turn_last, at);
                t.travelled(&samples, false);
                drop(t);
                self.turn_model(at.0 - last.0, at.1 - last.1);
            }
            Mode::Recolor if id == t.stroke_pointer => {
                // past a tap's slop, the reticle follows the touch
                if !t.recolor_dragged && dist(at, t.down_at) > TAP_SLOP * t.scale {
                    t.recolor_dragged = true;
                }
                if t.recolor_dragged {
                    // as far from where it was as the touch went from where it came down
                    let (from, down) = (t.recolor_from, t.down_at);
                    out.push(TouchCommand::RecolorMoved { x: from.0 + at.0 - down.0, y: from.1 + at.1 - down.1 });
                }
            }
            Mode::Opacity if id == t.stroke_pointer => {
                // the opacity follows the drag across, faster the faster it goes
                let (last_x, last_ms) = t.pour_last;
                t.pour_last = (at.0, last.time_ms);
                let step = drag_step((at.0 - last_x) / t.scale, last.time_ms - last_ms);
                if let Some((layer, opacity)) = t.layer_opacity.filter(|_| step != 0.0) {
                    let opacity = (opacity + step).clamp(0.0, 1.0);
                    t.layer_opacity = Some((layer, opacity));
                    t.opacity_moved = true;
                    drop(t);
                    self.set_layer_opacity(layer, opacity, false);
                }
            }
            Mode::Select if id == t.stroke_pointer => {
                drop(t);
                self.select_step(at, last.time_ms, false, &mut out);
            }
            Mode::Adjust if id == t.stroke_pointer => {
                if dist(at, t.down_at) > TAP_SLOP * t.scale {
                    t.adjust_moved = true;
                }
                // a drag on perspective blur's puck moves it or turns its arrow, once past the slop
                if let Some(drag) = t.puck_drag {
                    let begins = !t.puck_dragging && dist(at, t.down_at) > PUCK_SLOP * t.scale;
                    if begins {
                        t.puck_dragging = true;
                        t.adjust_moved = true;
                    }
                    let dragging = t.puck_dragging;
                    drop(t);
                    if begins {
                        self.perspective_grabbed();
                    }
                    if dragging {
                        self.shared.lock().adjust_dragged = true;
                        match drag {
                            PuckDrag::Move(gx, gy) => self.perspective_move(at.0 - gx, at.1 - gy),
                            PuckDrag::Turn => self.perspective_turn(at.0, at.1),
                        }
                        out.push(TouchCommand::AdjustChanged);
                    }
                    return out;
                }
                let (from, (last_x, last_ms)) = (t.down_at, t.pour_last);
                t.pour_last = (at.0, last.time_ms);
                let start = !std::mem::replace(&mut t.adjust_displacing, true);
                let step = drag_step((at.0 - last_x) / t.scale, last.time_ms - last_ms);
                drop(t);
                let (open, displacing) = {
                    let mut st = self.shared.lock();
                    st.adjust_dragged = true;
                    (st.adjust.open().map(|o| o.0), st.adjust.displacing())
                };
                if open == Some(Adjustment::Liquify) {
                    // the brush liquifies along the drag
                    let mut t = self.touches();
                    if dist(at, t.liquify_rest) > LIQUIFY_HELD_SLOP * t.scale {
                        t.liquify_rest = at;
                        t.liquify_rest_ms = last.time_ms;
                        t.liquify_held = 0.0;
                    }
                    let pen = t.liquify_pen;
                    let rolled = pen && t.settings.liquify_roll;
                    let turn = if rolled { barrel_turn(&mut t.liquify_roll, last.roll) } else { 0.0 };
                    let points = liquify_points(pen, &samples, t.liquify_ms);
                    t.liquify_ms = last.time_ms;
                    drop(t);
                    self.adjustment_liquify_stroke(points, false, pen);
                    if turn != 0.0 {
                        self.adjustment_liquify_rolled(at.0, at.1, turn);
                    }
                    out.push(TouchCommand::AdjustChanged);
                    return out;
                }
                match open {
                    // a filter layer's point or angle follows the drag, once past the slop
                    Some(Adjustment::Plugin) if self.filter_layer_touched() => {
                        if !self.touches().adjust_moved || !self.filter_layer_drag(from, at) {
                            return out;
                        }
                    }
                    // a motion blur follows the drag: along it, longer the further it goes
                    Some(Adjustment::MotionBlur) => self.adjustment_motion(at.0 - from.0, at.1 - from.1),
                    // displacing, the drag moves the fringes
                    Some(_) if displacing => self.adjustment_chroma_drag(at.0 - from.0, at.1 - from.1, start),
                    // across the canvas the amount follows the drag, faster the faster it goes
                    Some(a) if crate::adjust_menu::adjustment_swiped(a) => self.adjustment_amount_by(step),
                    _ => return out,
                }
                out.push(TouchCommand::AdjustChanged);
            }
            Mode::Transform if id == t.stroke_pointer => {
                let handle = t.transform_handle;
                if !t.transform_grabbed && dist(at, t.down_at) > TRANSFORM_SLOP * t.scale {
                    // the drag counts from where it was recognised, as the slop is used up
                    t.transform_grabbed = true;
                    self.transform_grab(handle, at.0, at.1);
                }
                if t.transform_grabbed {
                    drop(t);
                    let transform = self.transform_drag(at.0, at.1);
                    out.push(TouchCommand::TransformMoved { transform });
                    out.push(TouchCommand::TransformHeld { handle, x: at.0, y: at.1 });
                }
            }
            Mode::Pour if id == t.stroke_pointer => {
                // slid past the slop it is one finger's: its fill is made, and the slide moves its
                // threshold
                if dist(at, t.down_at) > POUR_SLOP * t.scale {
                    self.pour_now(&mut t, &mut out);
                }
                if let Some(threshold) = Self::pour_slide(&mut t, at, last.time_ms) {
                    out.push(TouchCommand::FillThreshold { threshold });
                }
            }
            Mode::Crop if id == t.stroke_pointer => {
                drop(t);
                self.crop_drag(at.0, at.1);
                out.push(TouchCommand::CropChanged);
            }
            Mode::Guide if id == t.stroke_pointer => {
                // the handle stays put until the touch has gone far enough not to be a tap
                if !t.guide_moved && dist(at, t.down_at) > GUIDE_SLOP * t.scale {
                    t.guide_moved = true;
                }
                if let Some(grab) = t.guide_grab.filter(|_| t.guide_moved) {
                    drop(t);
                    self.guide_drag(grab, at.0, at.1);
                    out.push(TouchCommand::GuideChanged);
                }
            }
            Mode::Idle => {
                // (a hold is waited for with one finger down alone)
                if t.hold_due.is_some() {
                    t.travelled(&samples, false);
                }
                // the lone finger set to move the canvas moves it, from where it went down
                if let Some(last) = t.pan_last.filter(|_| id == t.stroke_pointer && t.down.len() == 1)
                    && (t.panned || dist(at, t.down_at) > slop)
                {
                    t.panned = true;
                    t.pan_last = Some(at);
                    drop(t);
                    self.view_gesture(at.0, at.1, at.0 - last.0, at.1 - last.1, 1.0, 0.0);
                    out.push(TouchCommand::ViewMoved);
                }
            }
            Mode::Gesture if t.more_to_come => {}
            Mode::Gesture => {
                Self::note_fingers_moved(&mut t);
                if t.down.len() >= 3 {
                    Self::scrub(&mut t, &mut out);
                } else if t.tap_pointers >= 3 {
                    // three fingers' gesture (a swipe, a scrub, a tap) never moves the canvas, nor
                    // do the two left down as the others lift first
                } else if t.box_pinch.is_some() {
                    self.pinch_box(&mut t, &mut out);
                } else if self.move_gesture(&mut t, last.time_ms) {
                    out.push(TouchCommand::ViewMoved);
                }
            }
            Mode::Shape(i) => {
                let began = !t.shape_dragged && dist(at, t.down_at) > NODE_SLOP * t.scale;
                if began {
                    // from here on, the node's way from the finger
                    t.shape_dragged = true;
                    t.shape_last = (t.shape_last.0 - at.0, t.shape_last.1 - at.1);
                }
                if t.shape_dragged {
                    let grip = t.shape_last;
                    drop(t);
                    if began {
                        self.quickshape_step();
                    }
                    self.quickshape_move_handle(i, at.0 + grip.0, at.1 + grip.1);
                    out.push(TouchCommand::ShapeChanged);
                }
            }
            Mode::ShapePin | Mode::ShapeMove if id == t.stroke_pointer => {
                // only a drag past its slop turns or moves it: a turn past a tap's, from where it
                // landed; a move past a node's, from where it got that far (the way there not added
                // back: the shape goes that far behind it, as a node does)
                let pin = t.mode == Mode::ShapePin;
                let reach = if pin { slop } else { NODE_SLOP * t.scale };
                let began = !t.shape_dragged && dist(at, t.down_at) > reach;
                if began && !pin {
                    t.shape_last = at;
                }
                t.shape_dragged |= began;
                if t.shape_dragged {
                    let from = t.shape_last;
                    t.shape_last = at;
                    drop(t);
                    if began {
                        self.quickshape_step();
                    }
                    if pin {
                        self.quickshape_pin(at.0, at.1, false);
                    } else if !began {
                        self.quickshape_move(from.0, from.1, at.0, at.1);
                    }
                    out.push(TouchCommand::ShapeChanged);
                }
            }
            _ => {}
        }
        out
    }

    /// [`CanvasSession::touch_up`], as the touches take it (see [`mail`]).
    pub(crate) fn take_up(&self, id: u64, mut samples: Vec<PenSample>) -> Vec<TouchCommand> {
        let unpressed = self.touches().pen_unpressed.filter(|(unpressed, _)| *unpressed == id);
        if let Some((_, kind)) = unpressed {
            return self.unpressed_input(id, kind, samples, true);
        }
        {
            let mut t = self.touches();
            if t.pen_pointer == Some(id) {
                Self::pen_input(&mut t, &mut samples);
            }
        }
        self.lifted(id, samples, false)
    }

    /// [`CanvasSession::touch_cancel_one`], as the touches take it (see [`mail`]).
    pub(crate) fn take_cancel_one(&self, id: u64) -> Vec<TouchCommand> {
        self.lifted(id, Vec::new(), true)
    }

    /// [`CanvasSession::touch_cancel`], as the touches take it (see [`mail`]).
    pub(crate) fn take_cancel(&self) -> Vec<TouchCommand> {
        let (ids, unpressed): (Vec<u64>, bool) = {
            let mut t = self.touches();
            t.palms.clear();
            t.palm_wait = None;
            if t.pen_pointer.take().is_some() {
                t.pen_left = Some(std::time::Instant::now());
            }
            t.pen_waiting.clear();
            t.pen_wait_due = None;
            (t.down.iter().map(|d| d.id).collect(), t.pen_unpressed.take().is_some())
        };
        let mut out = if unpressed { self.pen_hover_ends() } else { Vec::new() };
        for id in ids {
            out.extend(self.lifted(id, Vec::new(), true));
        }
        out
    }

    /// [`CanvasSession::touch_tick`], as the touches take it (see [`mail`]).
    pub(crate) fn take_tick(&self, now_ms: f64) -> Vec<TouchCommand> {
        self.airbrush_tick(now_ms);
        let mut out = Vec::new();
        self.pen_press_done(&mut out);
        // a pen not known to give a pressure, held still at none past its wait: one that gives none
        let waited = {
            let mut t = self.touches();
            match (t.pen_wait_due, t.pen_unpressed) {
                (Some(due), Some(pen)) if due <= now_ms => Some(pen),
                (Some(_), None) => {
                    t.pen_wait_due = None;
                    None
                }
                _ => None,
            }
        };
        if let Some((id, kind)) = waited {
            out.extend(self.pen_without_pressure(id, kind, false));
        }
        let mut t = self.touches();
        // a finger waiting for a panel held still: the hold goes on below, the panel staying
        if t.mode == Mode::Held && t.hold_due.is_some_and(|due| due <= now_ms) {
            self.held_goes_on(t, false, &mut out);
            t = self.touches();
        }
        // liquify held still works on as the time passes, and what it set going goes on
        if t.liquify_due.is_some_and(|due| due <= now_ms) {
            t.liquify_due = None;
            let passed = ((now_ms - t.liquify_tick_ms) / 1000.0) as f32;
            t.liquify_tick_ms = now_ms;
            let held = (t.mode == Mode::Adjust).then(|| {
                let to = ((now_ms - t.liquify_rest_ms - LIQUIFY_HELD_WAIT_MS) / 1000.0).max(0.0) as f32;
                (t.liquify_rest, std::mem::replace(&mut t.liquify_held, to), to)
            });
            drop(t);
            let worked =
                held.is_some_and(|(at, from, to)| to > from && self.adjustment_liquify_held(at.0, at.1, from, to));
            let going = self.adjustment_liquify_tick(passed);
            t = self.touches();
            if going || held.is_some() {
                t.liquify_due = Some(now_ms + LIQUIFY_HELD_STEP_MS);
            }
            if worked || going {
                out.push(TouchCommand::AdjustChanged);
            }
        }
        if t.quickshape_due.is_some_and(|due| due <= now_ms) {
            t.quickshape_due = None;
            if matches!(t.mode, Mode::Pen | Mode::Finger) && t.settings.draw_and_hold {
                t.hold_due = None;
                drop(t);
                if self.quickshape_hold().is_some() {
                    out.push(TouchCommand::ShapeSnapped);
                }
                t = self.touches();
            }
        }
        if t.hold_due.is_some_and(|due| due <= now_ms) {
            t.hold_due = None;
            if matches!(t.mode, Mode::Finger | Mode::Idle | Mode::Turn)
                && let Some(purpose) = t.settings.hold
            {
                let painting = t.mode == Mode::Finger;
                let at = t.down_at;
                t.mode = if purpose == GestureAction::Eyedropper { Mode::Pick } else { Mode::Idle };
                // the QuickMenu opened by the finger held: it goes on to aim at its buttons
                if purpose == GestureAction::QuickMenu
                    && let [held] = t.down.as_slice()
                {
                    t.stroke_pointer = held.id;
                    t.mode = Mode::QuickMenu;
                }
                t.pick_pen = false;
                let tool = t.tool_before.take();
                drop(t);
                if painting {
                    self.stroke_cancel();
                    out.push(TouchCommand::CursorGone);
                }
                if let Some(before) = tool {
                    self.put_tool(before);
                }
                Self::act(purpose, at, &mut out);
                t = self.touches();
            }
        }
        if t.rapid_due.is_some_and(|due| due <= now_ms) {
            t.rapid_due = None;
            // two fingers held still keep undoing, three redoing; held so, they are no tap
            let still = t.tap_moved < FINGERS_TAP_SLOP * t.scale;
            if t.mode == Mode::Gesture && still && t.down.len() == t.tap_pointers && self.undo_taps_allowed(&t) {
                match t.down.len() {
                    2 => out.push(TouchCommand::Undo),
                    3 => out.push(TouchCommand::Redo),
                    _ => return out,
                }
                t.tap_done = true;
                t.rapid_due = Some(now_ms + RAPID_REPEAT_MS);
            }
        }
        out
    }
}

impl CanvasSession {
    /// What a drag from window point `at` does to perspective blur's puck, if it takes it at all
    /// (`scale`: window pixels a point).
    fn perspective_drag_at(&self, at: (f32, f32), scale: f32) -> Option<PuckDrag> {
        let (kind, puck, arrow) = self.perspective_puck_at()?;
        let (dx, dy) = (at.0 - puck.0, at.1 - puck.1);
        let far = dx.hypot(dy) / scale.max(1e-6);
        let moves = Some(PuckDrag::Move(dx, dy));
        match kind {
            PerspectiveKind::Positional => moves.filter(|_| far < POSITIONAL_GRAB),
            PerspectiveKind::Directional if far <= DIRECTIONAL_INNER => moves,
            // the arrow's side (within a right angle of it) turns it
            PerspectiveKind::Directional if far <= DIRECTIONAL_REACH => {
                if dx * arrow.cos() + dy * arrow.sin() > 0.0 {
                    Some(PuckDrag::Turn)
                } else {
                    moves
                }
            }
            PerspectiveKind::Directional => None,
        }
    }

    /// Layer Opacity's touch lifted (or another came down): what it dragged is one undo step.
    fn opacity_lifted(&self, t: &mut Touches) {
        if let Some((layer, opacity)) = t.layer_opacity.filter(|_| std::mem::take(&mut t.opacity_moved)) {
            self.set_layer_opacity(layer, opacity, true);
        }
    }

    /// The first pointer down with a panel open: it waits to be a tap or a drag.
    fn wait_for_panel(t: &mut Touches, kind: PointerKind, first: PenSample, samples: Vec<PenSample>) {
        t.down_at = (first.x, first.y);
        t.pan_last = None;
        t.tap_start = first.time_ms;
        t.tap_lifted = None;
        t.tap_pointers = 1;
        t.tap_moved = 0.0;
        t.tap_done = false;
        t.stroke_pointer = t.down.first().map_or(0, |d| d.id);
        t.held = Some(Held { kind, first: samples, moves: Vec::new() });
        t.mode = Mode::Held;
        t.travel_from(t.down_at);
        if !is_pen(kind) && t.settings.hold.is_some() {
            t.hold_due = Some(first.time_ms + t.settings.hold_ms);
        }
    }

    /// The touch waiting for a panel is no tap: it does what it would have done from where it came
    /// down, then its input since; a drag first fades the panel (`fades`), a hold leaves it up.
    fn held_goes_on(&self, mut t: std::sync::MutexGuard<'_, Touches>, fades: bool, out: &mut Vec<TouchCommand>) {
        let Some(held) = t.held.take() else { return };
        let Some(first) = last_of(&held.first).copied() else { return };
        let id = t.stroke_pointer;
        t.mode = Mode::None;
        t.hold_due = None;
        if fades {
            out.push(TouchCommand::PanelFades);
        }
        self.first_down(&mut t, held.kind, first, &held.first, out);
        drop(t);
        if !held.moves.is_empty() {
            out.extend(self.take_move(id, held.moves));
        }
    }

    fn first_down(
        &self,
        t: &mut Touches,
        kind: PointerKind,
        first: PenSample,
        samples: &[PenSample],
        out: &mut Vec<TouchCommand>,
    ) {
        let at = (first.x, first.y);
        let now = first.time_ms;
        t.down_at = at;
        t.pan_last = None;
        t.tap_start = now;
        t.tap_lifted = None;
        t.tap_pointers = 1;
        t.tap_moved = 0.0;
        t.tap_done = false;
        let id = t.down.first().map_or(0, |d| d.id);
        // the guide editor: the touch takes the handle it lands on, and nothing else (a tap adds a
        // perspective guide's point when it lifts)
        if t.guide_editing {
            t.stroke_pointer = id;
            t.mode = Mode::Guide;
            t.guide_moved = false;
            t.guide_grab = self.guide_grab(at.0, at.1, t.handle_scale);
            out.push(TouchCommand::GuideTouched);
            return;
        }
        // Crop and Resize: the touch takes the part of the frame it lands on
        if t.cropping {
            t.stroke_pointer = id;
            t.mode = Mode::Crop;
            self.crop_press(at.0, at.1);
            out.push(TouchCommand::CropChanged);
            return;
        }
        // the modify button was tapped (or the pen is squeezed for the eyedropper, and touches):
        // this touch picks a colour
        if t.pick_next || (is_pen(kind) && t.pen.squeeze_takes_touch()) {
            t.mode = Mode::Pick;
            t.pick_pen = is_pen(kind);
            out.push(TouchCommand::Pick { x: at.0, y: at.1 });
            return;
        }
        // Hover: with the pen held over the canvas (or its hover ended by the system just now, see
        // `HOVER_TOUCH_GRACE_S`), a finger drags the opacity and a pinch the size
        let hovering = t.pen_hovering.is_some_and(|at| at.elapsed().as_secs_f32() < PEN_HOVER_STALE_S);
        let just_ended =
            t.pen_pointer.is_none() && t.hover_ended.is_some_and(|at| at.elapsed().as_secs_f32() < HOVER_TOUCH_GRACE_S);
        if kind == PointerKind::Finger && t.settings.hover_touch {
            tell_hover_touch(hovering, just_ended, t.pen_hovering.or(t.hover_ended));
        }
        if kind == PointerKind::Finger
            && (hovering || just_ended)
            && t.settings.hover_touch
            && self.shared.lock().shape.is_none()
        {
            t.stroke_pointer = id;
            t.hover_x = at.0;
            t.hover_spread = 0.0;
            t.mode = Mode::Hover;
            return;
        }
        if t.layer_opacity.is_some() {
            // Layer Opacity: the touch drags the layer's opacity
            t.stroke_pointer = id;
            t.pour_last = (at.0, now);
            t.opacity_moved = false;
            t.mode = Mode::Opacity;
            return;
        }
        if self.shared.lock().recolor.is_some() {
            // Recolor: the touch moves its reticle, or a tap starts it again
            t.stroke_pointer = id;
            t.recolor_dragged = false;
            t.recolor_from = self.recolor_point().and_then(|p| Some((*p.first()?, *p.get(1)?))).unwrap_or(at);
            t.mode = Mode::Recolor;
            return;
        }
        // In Edit Shape, handles and the outline keep their drags. Anywhere else moves the shape.
        let shape = if t.shape_editing { self.shared.lock().shape_info() } else { None };
        if let Some(info) = shape {
            let grab = QUICKSHAPE_GRAB * t.handle_scale;
            let handle = info
                .handles
                .as_chunks::<2>()
                .0
                .iter()
                .enumerate()
                .map(|(i, &[x, y])| (i, (x, y), dist((x, y), at)))
                .filter(|(.., d)| *d <= grab)
                .min_by(|a, b| a.2.total_cmp(&b.2));
            if let Some((i, node, _)) = handle {
                t.mode = Mode::Shape(i as u32);
                t.shape_dragged = false;
                t.shape_last = node;
                return;
            }
            t.stroke_pointer = id;
            t.shape_dragged = false;
            t.shape_last = at;
            if self.quickshape_near_edge(at.0, at.1, grab) {
                t.mode = Mode::ShapePin;
                self.quickshape_pin(at.0, at.1, true);
                out.push(TouchCommand::ShapeChanged);
            } else {
                t.mode = Mode::ShapeMove;
            }
            return;
        }
        self.end_shape_with(t, out);
        let adjusting = self.shared.lock().adjust.open();
        let draws = is_pen(kind) || (kind == PointerKind::Mouse && !t.settings.pointer_follows_touch);
        if let Some((open, pencil)) = adjusting
            && (open == Adjustment::Clone || (pencil && draws))
        {
            t.stroke_pointer = id;
            if let Some(puck) = self.clone_puck_at()
                && dist(puck, at) <= (CLONE_PUCK_RADIUS + CLONE_PUCK_SLOP) * t.handle_scale
            {
                // the clone source is dragged
                t.puck_grab = (at.0 - puck.0, at.1 - puck.1);
                t.mode = Mode::Puck;
                return;
            }
            // cloning, and the pen (or a mouse, a desktop's drawing tool) painting an adjustment
            // on, paint (no eyedropper); the clone source follows the brush
            t.mode = if is_pen(kind) { Mode::Pen } else { Mode::Finger };
            t.travel_from(at);
            self.clone_stroke_at(at, true);
            self.stroke_begin(kind, samples.to_vec());
            return;
        }
        // an adjustment open otherwise: the touch drags it (or liquifies) and nothing paints
        if let Some((open, _)) = adjusting {
            t.stroke_pointer = id;
            t.adjust_moved = false;
            t.adjust_displacing = false;
            t.pour_last = (at.0, now);
            t.mode = Mode::Adjust;
            // perspective blur: a touch on its puck moves the puck or turns its arrow
            t.puck_drag = self.perspective_drag_at(at, t.handle_scale);
            t.puck_dragging = false;
            if open == Adjustment::Liquify {
                t.liquify_ms = now;
                t.liquify_tick_ms = now;
                t.liquify_pen = is_pen(kind);
                t.liquify_roll = None;
                t.liquify_rest = at;
                t.liquify_rest_ms = now;
                t.liquify_held = 0.0;
                t.liquify_due = Some(now + LIQUIFY_HELD_STEP_MS);
                self.adjustment_liquify_stroke(liquify_points(t.liquify_pen, samples, now), true, t.liquify_pen);
                out.push(TouchCommand::AdjustChanged);
            }
            return;
        }
        // a picture being placed on a model is moved by what lands on it (a pen or mouse, anywhere);
        // otherwise a finger turns the model under it
        let placing = self.shared.lock().scene_picture_under(at);
        if placing == Some(true) || (placing.is_some() && !as_finger(kind, &t.settings)) {
            t.stroke_pointer = id;
            t.turn_last = at;
            t.mode = Mode::Picture;
            return;
        }
        // on a shown model a finger still turns it while a selection is drawn with the pen
        if t.selecting.is_some() && !self.finger_turns_model(kind, t) {
            t.stroke_pointer = id;
            t.select_moved = false;
            t.freehand_stepped = false;
            t.pour_last = (at.0, now);
            t.select_threshold = t.selecting.map_or(0.5, |s| s.threshold);
            t.mode = Mode::Select;
            return;
        }
        // a transform: the touch takes the node it lands on (or the content), nothing paints
        if let Some(how) = t.transforming {
            t.stroke_pointer = id;
            t.transform_grabbed = false;
            t.transform_handle = self.transform_handle_at(at, how);
            t.mode = Mode::Transform;
            out.push(TouchCommand::TransformTouched);
            return;
        }
        // Continue filling: the touch fills where it lands (the app pours, see `PourAt`); slid, it
        // changes the threshold
        if let Some(fill) = t.filling {
            t.stroke_pointer = id;
            t.pour_moved = false;
            t.pour_last = (at.0, now);
            t.pour_waiting = None;
            t.mode = match self.pour_target_at(at) {
                PourTarget::Text => {
                    out.push(TouchCommand::TextLayer);
                    Mode::Idle
                }
                // filled once it is one finger's (see `pour_waiting`)
                target @ (PourTarget::Layer | PourTarget::Plugin) => {
                    t.pour_waiting = Some((at, fill, target));
                    Mode::Pour
                }
                PourTarget::Nothing => Mode::Idle,
            };
            return;
        }
        // on a shown model a finger turns it, unless set to paint; the pen paints. Held still, it
        // does what a hold does anywhere
        let on_model = as_finger(kind, &t.settings) && self.shared.lock().scene_shown();
        if on_model && !t.settings.model_finger_paint {
            t.stroke_pointer = id;
            t.turn_last = at;
            t.mode = Mode::Turn;
            t.travel_from(at);
            if t.settings.hold.is_some() {
                t.hold_due = Some(now + t.settings.hold_ms);
            }
            return;
        }
        let pen = is_pen(kind);
        // what this kind of touch is set to do; the pen's button held to erase, the pen erases
        // with the eraser it borrowed whatever its strokes would borrow otherwise
        let mut does = if pen { t.settings.pen } else { t.settings.touch };
        if pen && t.held_eraser.is_some() && matches!(does, Some(GestureAction::Smudge | GestureAction::Erase)) {
            does = None;
        }
        if !pen {
            match does {
                Some(GestureAction::Eyedropper) => {
                    t.mode = Mode::Pick;
                    t.pick_pen = false;
                    out.push(TouchCommand::Pick { x: at.0, y: at.1 });
                    return;
                }
                // the QuickMenu opens under the finger, which goes on to aim at its buttons
                Some(GestureAction::QuickMenu) => {
                    Self::quick_menu_touch(t, id, at, out);
                    return;
                }
                Some(
                    a @ (GestureAction::CopyPaste
                    | GestureAction::FullScreen
                    | GestureAction::LayerSelect
                    | GestureAction::QuickShape),
                ) => {
                    t.mode = Mode::Idle;
                    Self::act(a, at, out);
                    return;
                }
                _ => {}
            }
        }
        // a finger set not to paint (a mouse, a desktop's drawing tool, paints as the pen does
        // unless it follows Touch)
        if as_finger(kind, &t.settings) && does.is_none() && !t.settings.finger_paint && !on_model {
            t.mode = Mode::Idle;
            // set to move the canvas: it does once it moves past a tap's slop
            if t.settings.one_finger_pan {
                t.stroke_pointer = id;
                t.pan_last = Some(at);
                t.panned = false;
            }
            t.travel_from(at);
            if t.settings.hold.is_some() {
                t.hold_due = Some(now + t.settings.hold_ms);
            }
            return;
        }
        t.stroke_pointer = id;
        t.mode = if pen { Mode::Pen } else { Mode::Finger };
        let other = match does {
            Some(GestureAction::Erase) => Some(ToolKind::Erase),
            Some(GestureAction::Smudge) => Some(ToolKind::Smudge),
            _ => None,
        };
        if let Some(tool) = other {
            t.tool_before = Some(self.swap_tool(tool));
        }
        t.assisted = does == Some(GestureAction::Assisted);
        if t.assisted {
            self.set_stroke_assist(true);
        }
        if self.current_is_text() {
            out.push(TouchCommand::TextLayer);
        }
        self.stroke_begin(kind, samples.to_vec());
        // a finger's outline waits: it may yet be a pinch's first
        let finger = kind == PointerKind::Finger;
        t.cursor_from = if finger { now + FINGER_CURSOR_MS } else { now };
        t.outline_shows = !finger;
        out.push(TouchCommand::Cursor { x: at.0, y: at.1 });
        if t.mode == Mode::Finger && t.settings.hold.is_some() {
            t.hold_due = Some(now + t.settings.hold_ms);
        }
        // draw and hold waits until the stroke has gone far enough
        t.travel_from(at);
    }

    /// Whether a touch of `kind` on the screen turns a shown model.
    fn finger_turns_model(&self, kind: PointerKind, t: &Touches) -> bool {
        as_finger(kind, &t.settings) && !t.settings.model_finger_paint && self.shared.lock().scene_shown()
    }

    fn another_down(&self, t: &mut Touches, kind: PointerKind, now: f64, out: &mut Vec<TouchCommand>) {
        // Hover's second finger: the two pinch the brush's size from how far apart they now are
        if t.mode == Mode::Hover {
            if let (Some(a), Some(b)) = (t.down.first(), t.down.get(1)) {
                t.hover_spread = dist(a.at, b.at);
            }
            return;
        }
        // fingers landing after the others tapped or repeated do nothing until all are up
        if t.tap_done {
            t.mode = Mode::Idle;
            t.rapid_due = None;
            return;
        }
        t.hold_due = None;
        t.quickshape_due = None;
        t.pan_last = None;
        // a finger down while the stroke is held as a snapped shape switches it (an ellipse a
        // circle, and back at the next), and it stays so as the finger lifts
        let snapped = self.shared.lock().shape.is_some();
        if matches!(t.mode, Mode::Pen | Mode::Finger | Mode::ShapePin) && snapped {
            if kind == PointerKind::Finger {
                self.quickshape_finger(true);
                out.push(TouchCommand::ShapeChanged);
            }
            return;
        }
        // (a pen waiting for a panel is a pen: fingers landing leave it to draw)
        let pen_held = t.held.as_ref().is_some_and(|h| is_pen(h.kind));
        if matches!(t.mode, Mode::Pen | Mode::Pick) || pen_held {
            return;
        }
        t.held = None;
        // a second finger takes back the fill the first one made, and a transform's drag (a move
        // of what the box holds is kept when the fingers go on to take it); it keeps the opacity
        // dragged so far
        // (one not yet made is left unmade)
        if t.mode == Mode::Pour && t.pour_waiting.take().is_none() {
            out.push(TouchCommand::PourEnd { keep: false });
        }
        if t.mode == Mode::Opacity {
            self.opacity_lifted(t);
        }
        // a colour selection under way is kept as it was slid; a shape being dragged out goes
        if t.mode == Mode::Select {
            let start = t.down_at;
            let (moved, how, threshold) = (t.select_moved, t.selecting, t.select_threshold);
            if let Some(how) = how {
                match how.kind {
                    SelectKind::Automatic if moved => {
                        self.select_colour_at(start, threshold, how.join, false);
                        out.push(TouchCommand::SelectionThreshold { x: start.0, y: start.1, threshold, done: true });
                        out.push(TouchCommand::SelectionChanged);
                    }
                    SelectKind::Rectangle | SelectKind::Ellipse => out.push(TouchCommand::SelectionChanged),
                    _ => {}
                }
            }
        }
        self.second_finger_on_box(t, out);
        if t.mode == Mode::Crop {
            self.crop_cancel_drag();
            out.push(TouchCommand::CropChanged);
        }
        out.push(TouchCommand::CursorGone);
        if t.mode == Mode::Finger {
            self.stroke_cancel();
        }
        // a drag of the adjustment ends (what was drawn smaller as it followed is drawn whole)
        if t.mode == Mode::Adjust {
            self.adjust_drag_ended();
        }
        // so is a liquify stroke under way, what it did and all: two fingers tapped undo the last
        // stroke before it, three redo, and nothing undone is lost to it
        if t.mode == Mode::Adjust && self.take_back_liquify() {
            t.liquify_due = None;
            out.push(TouchCommand::AdjustChanged);
        }
        self.end_stroke_tools(t);
        if matches!(
            t.mode,
            Mode::Finger
                | Mode::Adjust
                | Mode::Idle
                | Mode::Pour
                | Mode::Transform
                | Mode::Select
                | Mode::Recolor
                | Mode::Turn
                | Mode::Picture
                | Mode::Held
                | Mode::Guide
                | Mode::Crop
        ) {
            t.gesture_scale = 1.0;
            t.pinch.clear();
            t.pinch.push((now, 1.0));
        }
        if t.mode != Mode::Gesture {
            t.view_moving = false;
        }
        t.mode = Mode::Gesture;
        // a tap's time counts from when its last finger landed; those down already have gone as
        // far as they have
        if t.down.len() > t.tap_pointers {
            t.tap_start = now;
            t.tap_pointers = t.down.len();
        }
        Self::note_fingers_moved(t);
        Self::follow_fingers(t);
        if t.down.len() == 3 {
            let c = Self::centre(t);
            t.swipe_start = c;
            t.swiped = false;
            t.scrub_from = c;
            t.scrub_angle = 0.0;
            t.scrub_legs = if t.settings.scrub { 0 } else { -1 };
        }
        t.rapid_due = Some(now + t.settings.rapid_undo_ms);
        // in the guide editor (and Crop and Resize) the fingers only move the view: the handle taken
        // stays where it was dragged, and they neither repeat, clear the layer nor swipe
        if t.guide_editing || t.cropping {
            t.guide_grab = None;
            t.rapid_due = None;
            t.scrub_legs = -1;
            t.swiped = true;
        }
    }

    fn lifted(&self, id: u64, samples: Vec<PenSample>, cancelled: bool) -> Vec<TouchCommand> {
        let mut out = Vec::new();
        let mut t = self.touches();
        // the pen touching at no pressure, taken back: it hovers no more
        if t.pen_unpressed.is_some_and(|(unpressed, _)| unpressed == id) {
            t.pen_unpressed = None;
            t.pen_waiting.clear();
            t.pen_wait_due = None;
            drop(t);
            return self.pen_hover_ends();
        }
        if t.pen_pointer == Some(id) {
            t.pen_pointer = None;
            match last_of(&samples) {
                Some(last) => t.pen_lifted_ms = Some(last.time_ms),
                None => t.pen_left = Some(std::time::Instant::now()),
            }
        }
        // the hand's touches lift as they landed: doing nothing
        if t.palm_wait.as_ref().is_some_and(|(waiting, _, _)| *waiting == id) {
            t.palm_wait = None;
            return out;
        }
        if let Some(i) = t.palms.iter().position(|palm| *palm == id) {
            t.palms.remove(i);
            return out;
        }
        let Some(i) = t.down.iter().position(|d| d.id == id) else { return out };
        let gone = t.down.remove(i);
        let now = last_of(&samples).map_or(t.tap_start, |s| s.time_ms);
        // the QuickMenu's touch lifted: the app taps the button it aims at there
        let quick_menu_let_go = TouchCommand::QuickMenuLetGo {
            x: last_of(&samples).map_or(gone.at.0, |s| s.x),
            y: last_of(&samples).map_or(gone.at.1, |s| s.y),
            run: !cancelled,
        };
        // the touch made while the modify button is held ends
        if let Some((pointer, purpose)) = t.modify_pointer
            && pointer == id
        {
            t.modify_pointer = None;
            if t.down.is_empty() {
                t.mode = Mode::None;
            }
            drop(t);
            match purpose {
                GestureAction::Eyedropper => {
                    out.push(if cancelled { TouchCommand::PickCancel } else { TouchCommand::PickDone })
                }
                GestureAction::Smudge | GestureAction::Erase | GestureAction::Assisted => {
                    if cancelled {
                        self.stroke_cancel();
                        out.push(TouchCommand::StrokeEnded);
                    } else {
                        self.lift_stroke(samples, now, &mut out);
                    }
                    self.set_stroke_assist(false);
                    if let Some(before) = self.touches().tool_before.take() {
                        self.put_tool(before);
                    }
                }
                _ => {}
            }
            return out;
        }
        if !t.down.is_empty() {
            // the touches on the menu lift doing nothing; the QuickMenu's own lifting first, they
            // do nothing more until they lift
            if t.mode == Mode::QuickMenu {
                if id == t.stroke_pointer {
                    t.mode = Mode::Idle;
                    t.tap_done = true;
                    t.pan_last = None;
                    out.push(quick_menu_let_go);
                }
                return out;
            }
            // one pointer taken back: a stroke of its goes, and what is left is no tap
            if cancelled {
                t.tap_moved = f32::INFINITY;
                if t.mode == Mode::Finger && id == t.stroke_pointer {
                    t.mode = Mode::Idle;
                    t.hold_due = None;
                    t.quickshape_due = None;
                    self.end_stroke_tools(&mut t);
                    drop(t);
                    self.stroke_cancel();
                    out.push(TouchCommand::CursorGone);
                    return out;
                }
            }
            if t.mode == Mode::Gesture {
                let first = t.tap_lifted.is_none();
                t.tap_lifted.get_or_insert(now);
                let at = last_of(&samples).map_or(gone.at, |s| (s.x, s.y));
                Self::swiped_down(&mut t, at, cancelled, &mut out);
                let parted = t.gesture_pair.is_some_and(|(a, b)| a == id || b == id);
                let pinched = parted && self.end_box_pinch(&mut t, cancelled, &mut out);
                Self::follow_fingers(&mut t);
                // two fingers parting as they close fast fit a canvas pinched smaller than it
                // fits, settling into place (a tap's fingers aren't a pinch), unless a plugin keeps
                // the fit
                let tap = Self::fingers_tapped(&t, now);
                let fits = !t.fit_locked && !t.cropping && t.tap_pointers == 2 && t.gesture_pair.is_none();
                if parted && !pinched && !cancelled && !tap && fits {
                    let flicked = Self::pinch_speed(&t, now) < QUICK_PINCH_SPEED;
                    if flicked && self.pinched_smaller_than_fit() {
                        out.push(TouchCommand::Fit);
                    }
                }
                // let go turned within 5° of a right angle, the canvas turns onto it (a fit
                // straightens it anyway)
                if parted
                    && !pinched
                    && !cancelled
                    && !tap
                    && t.view_moving
                    && !t.turn_locked
                    && !t.cropping
                    && t.gesture_pair.is_none()
                    && !out.contains(&TouchCommand::Fit)
                    && self.settle_turn()
                {
                    out.push(TouchCommand::ViewSettles);
                }
                // the first lift decides a tap, and it does what it does there: the fingers left
                // down, wherever they go, do nothing more
                if first && tap && !cancelled {
                    self.fingers_did_tap(&mut t, &mut out);
                }
            }
            // the pen (or finger) holding a snapped shape lifted while fingers still snap it: the
            // shape is let go as it shows now, and the fingers left do nothing more until they lift
            // (ended by their lift instead, the shape went where the last of them lifted)
            if id == t.stroke_pointer
                && matches!(t.mode, Mode::Pen | Mode::Finger | Mode::ShapePin)
                && self.shared.lock().shape.is_some()
            {
                let mode = std::mem::replace(&mut t.mode, Mode::Idle);
                t.hold_due = None;
                t.quickshape_due = None;
                out.push(TouchCommand::CursorGone);
                if mode == Mode::ShapePin {
                    drop(t);
                    self.quickshape_unpin();
                    out.push(TouchCommand::ShapeChanged);
                    return out;
                }
                let before = t.tool_before.take();
                self.end_stroke_tools(&mut t);
                drop(t);
                if cancelled {
                    self.stroke_cancel();
                } else {
                    self.lift_stroke(samples, now, &mut out);
                }
                if let Some(before) = before {
                    self.put_tool(before);
                }
                return out;
            }
            // the last finger other than the stroke's lifted from a held snapped shape (what it
            // switched stays so)
            let stroke = t.stroke_pointer;
            if matches!(t.mode, Mode::Pen | Mode::Finger | Mode::ShapePin)
                && id != stroke
                && t.down.iter().all(|d| d.id == stroke)
                && self.shared.lock().shape.is_some()
            {
                drop(t);
                self.quickshape_finger(false);
                out.push(TouchCommand::ShapeChanged);
            }
            return out;
        }
        let mode = t.mode;
        t.mode = Mode::None;
        t.hold_due = None;
        t.quickshape_due = None;
        t.rapid_due = None;
        out.push(TouchCommand::CursorGone);
        match mode {
            Mode::Pen | Mode::Finger => {
                // a stroke erasing or smudging in place of the tool (a touch or the pen set to
                // erase or smudge) ends as one, the tool put back only after: it puts no colour
                // into the history
                let before = t.tool_before.take();
                self.end_stroke_tools(&mut t);
                drop(t);
                if cancelled {
                    self.stroke_cancel();
                } else {
                    // (told as it ends: a snapped shape the pen moved has its handles where it
                    // now is)
                    self.lift_stroke(samples, now, &mut out);
                }
                if let Some(before) = before {
                    self.put_tool(before);
                }
            }
            Mode::Pick => {
                t.pick_next = false;
                out.push(if cancelled { TouchCommand::PickCancel } else { TouchCommand::PickDone });
            }
            Mode::Adjust => {
                self.adjust_drag_ended();
                let at = last_of(&samples).map_or(t.down_at, |s| (s.x, s.y));
                let liquifying = self.shared.lock().adjust.open().is_some_and(|o| o.0 == Adjustment::Liquify);
                if liquifying {
                    // still moving when it lifts, liquify carries on; called off, its stroke is
                    // taken back
                    drop(t);
                    if cancelled && self.take_back_liquify() {
                        out.push(TouchCommand::AdjustChanged);
                    }
                    let going = !cancelled && self.adjustment_liquify_lift();
                    self.touches().liquify_due = going.then_some(now + LIQUIFY_HELD_STEP_MS);
                } else if !cancelled && !t.adjust_moved && now - t.tap_start <= TAP_MS {
                    drop(t);
                    // a filter layer's point goes where it is tapped, or its seed is drawn afresh
                    if self.filter_layer_touched() {
                        if self.filter_layer_tap(at) {
                            out.push(TouchCommand::AdjustChanged);
                        }
                    } else {
                        out.push(TouchCommand::AdjustMenu { x: at.0, y: at.1 });
                    }
                }
            }
            Mode::Select => {
                let (how, start) = (t.selecting, t.down_at);
                drop(t);
                if !cancelled {
                    let at = last_of(&samples).map(|s| ((s.x, s.y), s.time_ms));
                    if let Some((at, ms)) = at {
                        self.select_step(at, ms, true, &mut out);
                    }
                } else if let Some(how) = how.filter(|how| how.kind == SelectKind::Automatic)
                    && self.take_back_colour_drag()
                {
                    // a colour selection being slid goes with its touch, its threshold left as it
                    // began; the app's showing of it ends
                    let (x, y) = start;
                    out.push(TouchCommand::SelectionThreshold { x, y, threshold: how.threshold, done: true });
                    out.push(TouchCommand::SelectionChanged);
                }
            }
            Mode::Transform => {
                let (handle, grabbed, tapped) = (t.transform_handle, t.transform_grabbed, now - t.tap_start <= TAP_MS);
                let at = last_of(&samples).map_or(t.down_at, |s| (s.x, s.y));
                let how = t.transforming;
                t.transform_grabbed = false;
                drop(t);
                if cancelled {
                    if grabbed {
                        out.push(TouchCommand::TransformMoved { transform: self.transform_cancel_drag() });
                    }
                } else if grabbed {
                    out.push(TouchCommand::TransformMoved { transform: self.transform_release() });
                    out.push(TouchCommand::TransformLetGo { handle, x: at.0, y: at.1 });
                } else if tapped && handle == crate::TransformHandle::Move {
                    // a tap off the nodes nudges the content a pixel towards it
                    out.push(TouchCommand::TransformMoved { transform: self.transform_nudge(at.0, at.1) });
                } else if tapped && how.is_some() {
                    // a tap on a node types its numbers beside it: the rotate node its angle, the
                    // others the size
                    if let Some(command) = self.numeric_at(handle) {
                        out.push(command);
                    }
                }
            }
            Mode::Opacity => self.opacity_lifted(&mut t),
            Mode::QuickMenu if id == t.stroke_pointer => out.push(quick_menu_let_go),
            Mode::Held => {
                t.held = None;
                if !cancelled {
                    out.push(TouchCommand::PanelTapped);
                }
            }
            // a tap starts the reticle again where it lands
            Mode::Recolor if !t.recolor_dragged && !cancelled => {
                let at = last_of(&samples).map_or(t.down_at, |s| (s.x, s.y));
                out.push(TouchCommand::RecolorTapped { x: at.0, y: at.1 });
            }
            Mode::Pour => {
                let slid = last_of(&samples).and_then(|s| Self::pour_slide(&mut t, (s.x, s.y), s.time_ms));
                // a tap fills as it ends; called off before it filled, nothing was made
                let asked = if cancelled { t.pour_waiting.take().is_none() } else { true };
                if !cancelled {
                    self.pour_now(&mut t, &mut out);
                }
                drop(t);
                if asked {
                    if let Some(threshold) = slid.filter(|_| !cancelled) {
                        out.push(TouchCommand::FillThreshold { threshold });
                    }
                    out.push(TouchCommand::PourEnd { keep: !cancelled });
                    out.push(TouchCommand::Filled);
                }
            }
            // a tap in the guide editor: on a handle, its menu (the turn handle has none); elsewhere a
            // perspective guide's new point, where it came down
            Mode::Guide if !cancelled && !t.guide_moved && now - t.tap_start <= TAP_MS => {
                let (grab, at) = (t.guide_grab.take(), t.down_at);
                drop(t);
                match grab {
                    Some(crate::guide::GuideGrab::Turn) => {}
                    Some(grab) => {
                        if let Some((x, y)) = self.guide_handle_at(grab) {
                            let point = match grab {
                                crate::guide::GuideGrab::Point(i) => Some(i),
                                _ => None,
                            };
                            out.push(TouchCommand::GuideNodeTapped { point, x, y });
                        }
                    }
                    None => {
                        if self.guide_tap(at.0, at.1) {
                            out.push(TouchCommand::GuideChanged);
                        }
                    }
                }
            }
            Mode::Guide => t.guide_grab = None,
            // Crop and Resize's touch lifted: the frame stays where it was dragged (called off, it
            // goes back to where the touch found it)
            Mode::Crop => {
                drop(t);
                if cancelled {
                    self.crop_cancel_drag();
                } else {
                    self.crop_release();
                }
                out.push(TouchCommand::CropChanged);
            }
            // a tap on a handle rather than a drag of it: a curve's anchor steps to its next state
            Mode::Shape(i) => {
                let tapped = !t.shape_dragged && now - t.tap_start <= TAP_MS && !cancelled;
                let dragged = t.shape_dragged;
                drop(t);
                if tapped && self.quickshape_cycle_anchor(i).is_some() {
                    out.push(TouchCommand::ShapeChanged);
                }
                if dragged {
                    self.quickshape_drag_end();
                }
            }
            // a tap, on its outline or elsewhere, ends the editing; a drag only turned or moved it
            Mode::ShapePin | Mode::ShapeMove => {
                let tapped = !cancelled && !t.shape_dragged && now - t.tap_start <= TAP_MS;
                let dragged = t.shape_dragged;
                drop(t);
                if mode == Mode::ShapePin {
                    self.quickshape_unpin();
                    out.push(TouchCommand::ShapeChanged);
                }
                if dragged {
                    self.quickshape_drag_end();
                }
                if tapped {
                    self.end_shape(&mut out);
                }
            }
            _ => {}
        }
        out
    }

    /// Lets a snapped shape go as it is (a touch elsewhere).
    fn end_shape(&self, out: &mut Vec<TouchCommand>) {
        let mut t = self.touches();
        self.end_shape_with(&mut t, out);
    }

    fn end_shape_with(&self, t: &mut Touches, out: &mut Vec<TouchCommand>) {
        if self.shared.lock().shape.is_some() {
            self.quickshape_done();
            t.shape_editing = false;
            out.push(TouchCommand::ShapeEnded);
        }
    }

    /// The touch made while the modify button is held begins.
    fn modify_begins(
        &self,
        purpose: GestureAction,
        kind: PointerKind,
        samples: &[PenSample],
        out: &mut Vec<TouchCommand>,
    ) {
        let Some(first) = samples.last() else { return };
        let at = (first.x, first.y);
        match purpose {
            GestureAction::Eyedropper => {
                self.touches().pick_pen = is_pen(kind);
                out.push(TouchCommand::Pick { x: at.0, y: at.1 });
            }
            GestureAction::Smudge | GestureAction::Erase | GestureAction::Assisted => {
                match purpose {
                    GestureAction::Erase => self.touches().tool_before = Some(self.swap_tool(ToolKind::Erase)),
                    GestureAction::Smudge => self.touches().tool_before = Some(self.swap_tool(ToolKind::Smudge)),
                    _ => self.set_stroke_assist(true),
                }
                if self.current_is_text() {
                    out.push(TouchCommand::TextLayer);
                }
                self.stroke_begin(kind, samples.to_vec());
            }
            a => Self::act(a, at, out),
        }
    }

    /// The tool and drawing assist as they were before a stroke that used others.
    fn end_stroke_tools(&self, t: &mut Touches) {
        if let Some(before) = t.tool_before.take() {
            self.put_tool(before);
        }
        if std::mem::take(&mut t.assisted) {
            self.set_stroke_assist(false);
        }
    }

    /// Paints with `tool` for a stroke; returns the tool chosen before, to put back after (as for
    /// the stroke only, neither counts as the tool chosen last).
    fn swap_tool(&self, tool: ToolKind) -> ToolKind {
        let before = self.shared.lock().tool;
        self.put_tool(tool);
        before
    }

    /// A step of the selection tool's touch at `at` (`done` as it lifts): a rectangle or ellipse
    /// dragged out; a freehand path drawn (or tapped point by point, closed by a tap on its first
    /// point; held still, it stays as drawn); a colour picked where it went down, its threshold
    /// slid left and right, faster the faster it goes.
    fn select_step(&self, at: (f32, f32), ms: f64, done: bool, out: &mut Vec<TouchCommand>) {
        let mut t = self.touches();
        let Some(how) = t.selecting else { return };
        let start = t.down_at;
        if dist(at, start) > TRANSFORM_SLOP * t.scale {
            t.select_moved = true;
        }
        let moved = t.select_moved;
        // on a plugin's layer a tap takes the item under it, or on nothing lets the selection go
        // (but for a freehand path, tapped out point by point: on nothing that goes on)
        let freehand = how.kind == SelectKind::Freehand;
        if done && !moved && !(freehand && !t.freehand.is_empty()) {
            let reach = TAP_REACH * t.scale;
            drop(t);
            let tapped = {
                let mut st = self.shared.lock();
                let current = st.doc.current();
                let zoom = st.view.map_or(1.0, |v| v.zoom()).max(1e-6);
                st.window_to_canvas(at.0, at.1)
                    .is_some_and(|p| st.tap_items(current, p, reach / zoom, how.join, !freehand))
            };
            if tapped {
                out.push(TouchCommand::SelectionChanged);
                return;
            }
            t = self.touches();
        }
        match how.kind {
            SelectKind::Rectangle | SelectKind::Ellipse => {
                drop(t);
                if done {
                    if dist(at, start) >= 1.0 {
                        let ellipse = how.kind == SelectKind::Ellipse;
                        self.select_shape(ellipse, start.0, start.1, at.0, at.1, how.join);
                    }
                    out.push(TouchCommand::SelectionChanged);
                } else if moved {
                    out.push(TouchCommand::SelectionDrag { x0: start.0, y0: start.1, x1: at.0, y1: at.1 });
                }
            }
            SelectKind::Freehand => {
                // (a path held still stays as drawn: QuickShape is the painting tools' alone)
                let scale = t.scale;
                let last = t.freehand.last().copied();
                drop(t);
                let (to_canvas, to_window) = {
                    let st = self.shared.lock();
                    let view = st.view;
                    (
                        st.window_to_canvas(at.0, at.1).map(|p| (p.x, p.y)),
                        last.and_then(|(x, y)| {
                            view.map(|v| v.to_screen().apply(procraft_engine::geom::Vec2::new(x, y)))
                        }),
                    )
                };
                let first_canvas = self.shared.lock().window_to_canvas(start.0, start.1).map(|p| (p.x, p.y));
                if done && !moved {
                    // a tap: a point of the path, or, by its first point, the path closed
                    let mut t = self.touches();
                    let first = t.freehand.first().copied();
                    let near_first = first.zip(self.shared.lock().view).is_some_and(|((x, y), v)| {
                        let p = v.to_screen().apply(procraft_engine::geom::Vec2::new(x, y));
                        dist((p.x, p.y), at) <= FREEHAND_CLOSE * scale
                    });
                    if t.freehand.len() > 2 && near_first {
                        drop(t);
                        self.close_freehand();
                        out.push(TouchCommand::SelectionChanged);
                    } else if let Some(p) = to_canvas {
                        t.freehand_step(true);
                        t.freehand.push(p);
                    }
                    out.push(TouchCommand::FreehandChanged);
                } else if moved && to_window.is_none_or(|w| dist((w.x, w.y), at) >= FREEHAND_STEP * scale) {
                    let mut t = self.touches();
                    if t.freehand.is_empty()
                        && let Some(first) = first_canvas
                    {
                        t.freehand_step(false);
                        t.freehand.push(first);
                    }
                    if let Some(p) = to_canvas {
                        t.freehand_step(false);
                        t.freehand.push(p);
                    }
                    out.push(TouchCommand::FreehandChanged);
                }
            }
            SelectKind::Automatic => {
                // across the screen the threshold follows the drag, faster the faster it goes
                let (last_x, last_ms) = t.pour_last;
                t.pour_last = (at.0, ms);
                let dx = (at.0 - last_x) / t.scale;
                t.select_threshold = (t.select_threshold + drag_step(dx, ms - last_ms)).clamp(0.0, 1.0);
                let threshold = t.select_threshold;
                drop(t);
                if done {
                    self.select_colour_at(start, threshold, how.join, false);
                    out.push(TouchCommand::SelectionThreshold { x: start.0, y: start.1, threshold, done });
                    out.push(TouchCommand::SelectionChanged);
                } else if moved {
                    // shown by the host once a frame: a selection by colour takes too long on a big
                    // canvas to redo at every move
                    out.push(TouchCommand::SelectionThreshold { x: start.0, y: start.1, threshold, done });
                }
            }
        }
    }

    /// Selects by colour at `at` with `threshold`: `live` while it is being slid (shown filled),
    /// else as it stays (tinted).
    fn select_colour_at(&self, at: (f32, f32), threshold: f32, join: crate::SelectionJoin, live: bool) {
        let display = if live { crate::SelectionDisplay::Fill } else { crate::SelectionDisplay::Tint };
        self.set_selection_display(display);
        self.select_by_colour(at.0, at.1, threshold, join, live);
    }

    /// What a transform's touch at `at` takes: a warp's shown control point, or the box's nearest
    /// node, else the content.
    fn transform_handle_at(&self, at: (f32, f32), how: TransformTouch) -> crate::TransformHandle {
        let (shown, view, density, warping) = {
            let st = self.shared.lock();
            let warping = st.transform_mode == procraft_engine::transform::TransformMode::Warp;
            (st.transform_box(), st.view.map(|v| v.to_screen()), st.interface_scale(), warping)
        };
        let (Some(b), Some(m)) = (shown, view) else { return crate::TransformHandle::Move };
        let view = vec![m.a, m.b, m.c, m.d, m.e, m.f];
        // a warp's mesh stays with the content after it, but only a warp shows its points: the
        // other kinds take the box's nodes
        if warping && !b.mesh.is_empty() {
            return crate::mesh_handle_at(b.mesh, view, at.0, at.1, density, how.advanced_mesh);
        }
        crate::screen_box(b.corners, view, density)
            .map_or(crate::TransformHandle::Move, |s| crate::handle_at(s, at.0, at.1, density))
    }

    /// Typing a tapped node's numbers beside it: where the node is, and which side of the box.
    fn numeric_at(&self, handle: crate::TransformHandle) -> Option<TouchCommand> {
        let (b, m, density) = {
            let st = self.shared.lock();
            (st.transform_box()?, st.view?.to_screen(), st.interface_scale())
        };
        let s = crate::screen_box(b.corners, vec![m.a, m.b, m.c, m.d, m.e, m.f], density)?;
        let point = |v: &[f32], i: usize| Some((*v.get(2 * i)?, *v.get(2 * i + 1)?));
        let node = match handle {
            crate::TransformHandle::Rotate => point(&s.rotate, 0)?,
            crate::TransformHandle::Corner { index } => point(&s.corners, usize::from(index))?,
            crate::TransformHandle::Edge { index } => point(&s.edges, usize::from(index))?,
            _ => return None,
        };
        let middle = s.corners.as_chunks::<2>().0.iter().map(|[x, _]| x).sum::<f32>() / 4.0;
        Some(TouchCommand::TransformNumeric {
            angle: handle == crate::TransformHandle::Rotate,
            x: node.0,
            y: node.1,
            right: node.0 > middle + 1.0,
        })
    }

    /// What Continue filling's touch at window point `at` lands on (see [`PourTarget`]). Never
    /// waiting on a pour that holds the canvas (the last touch's, still being made): it goes by
    /// what the artwork was last seen to be then.
    fn pour_target_at(&self, at: (f32, f32)) -> PourTarget {
        if let Some(st) = self.shared.try_lock() {
            self.shared.lands_on.note(&st);
            return pour_target(&st, at.0, at.1);
        }
        // (a plugin's layer says whether it takes the fill as it is poured, here)
        match self.shared.lands_on.target(at.0, at.1).filter(|t| *t != PourTarget::Plugin) {
            Some(target) => target,
            None => pour_target(&self.shared.lock(), at.0, at.1),
        }
    }

    /// Whether the current layer is a text layer (it takes no paint until rasterized).
    fn current_is_text(&self) -> bool {
        let st = self.shared.lock();
        st.doc.layer(st.doc.current()).is_some_and(|l| l.text.is_some())
    }

    /// Touch `id` opens the QuickMenu at `at` (or closes it, if open), and goes on aiming at its
    /// buttons until it lifts.
    fn quick_menu_touch(t: &mut Touches, id: u64, at: (f32, f32), out: &mut Vec<TouchCommand>) {
        t.stroke_pointer = id;
        t.mode = Mode::QuickMenu;
        Self::act(GestureAction::QuickMenu, at, out);
    }

    /// What a gesture set to `action` does at `at`, for the app.
    fn act(action: GestureAction, at: (f32, f32), out: &mut Vec<TouchCommand>) {
        out.push(match action {
            GestureAction::Eyedropper => TouchCommand::Pick { x: at.0, y: at.1 },
            GestureAction::QuickShape => TouchCommand::QuickShapeLast,
            GestureAction::QuickMenu => TouchCommand::QuickMenu { x: at.0, y: at.1 },
            GestureAction::FullScreen => TouchCommand::ToggleBars,
            GestureAction::ClearLayer => TouchCommand::ClearLayer,
            GestureAction::CopyPaste => TouchCommand::CopyPaste,
            GestureAction::LayerSelect => TouchCommand::LayerSelect { x: at.0, y: at.1 },
            // strokes of another kind aren't things to do
            GestureAction::Smudge | GestureAction::Erase | GestureAction::Assisted => return,
        });
    }

    /// Keeps how far any finger down has gone from where it landed, each by itself: fingers
    /// pinched or turned a little are still a tap, and a finger's wobble, which a touch screen
    /// reports move by move, takes it nowhere.
    fn note_fingers_moved(t: &mut Touches) {
        t.tap_moved = t.down.iter().map(|d| dist(d.at, d.from)).fold(t.tap_moved, f32::max);
    }

    /// Whether fingers lifting at `now` (the first of them) were a tap: down together for no
    /// longer than a tap takes, none gone away, and not held until they repeated. It goes by the
    /// first lift: a finger left down after it counts for nothing, as measured.
    fn fingers_tapped(t: &Touches, now: f64) -> bool {
        let lifted = t.tap_lifted.unwrap_or(now);
        lifted - t.tap_start <= TAP_MS && t.tap_moved < FINGERS_TAP_SLOP * t.scale && !t.tap_done
    }

    /// The fingers were a tap: two undo, three redo, four do what Four-finger tap is set to (none
    /// of them in the guide editor). Those left down do nothing more until all are up.
    fn fingers_did_tap(&self, t: &mut Touches, out: &mut Vec<TouchCommand>) {
        let undo_taps = self.undo_taps_allowed(t);
        match t.tap_pointers {
            _ if t.guide_editing || t.cropping => {}
            2 if undo_taps => out.push(TouchCommand::Undo),
            3 if undo_taps => out.push(TouchCommand::Redo),
            4 => {
                if let Some(a) = t.settings.four_tap {
                    // in the middle of the screen, not under the fingers
                    t.pick_pen &= a != GestureAction::Eyedropper;
                    Self::act(a, t.down_at, out);
                }
            }
            _ => {}
        }
        // two on a transform's box let go of what it holds
        self.end_box_pinch(t, false, out);
        t.tap_done = true;
        t.mode = Mode::Idle;
        t.rapid_due = None;
    }

    /// Whether two and three fingers undo and redo: unless turned off, and even then while a
    /// transform, the selection tool or liquify is open.
    fn undo_taps_allowed(&self, t: &Touches) -> bool {
        t.settings.undo_taps
            || t.transforming.is_some()
            || t.selecting.is_some()
            || self.shared.lock().adjust.open().is_some_and(|(open, _)| open == Adjustment::Liquify)
    }

    fn follow_fingers(t: &mut Touches) {
        match t.down.as_slice() {
            [a, b, ..] => {
                t.gesture_pair = Some((a.id, b.id));
                t.last = pair(a.at, b.at);
            }
            _ => t.gesture_pair = None,
        }
    }

    /// How fast two fingers' spread changed (a part of where it started, a second) over the
    /// [`QUICK_PINCH_WINDOW_MS`] before `now`: nothing heard meanwhile counts as still.
    fn pinch_speed(t: &Touches, now: f64) -> f32 {
        let Some(&(_, scale)) = t.pinch.last() else { return 0.0 };
        let from = now - QUICK_PINCH_WINDOW_MS;
        let before = t.pinch.iter().rev().find(|(ms, _)| *ms <= from).or(t.pinch.first());
        match before {
            Some(&(ms, was)) if now - ms > 0.5 => (scale - was) / ((now - ms) / 1000.0) as f32,
            _ => 0.0,
        }
    }

    /// The canvas as pinched is smaller on the screen than it is fitted.
    fn pinched_smaller_than_fit(&self) -> bool {
        let st = self.shared.lock();
        st.view.is_some_and(|v| v.zoom() < st.fitted_view().zoom())
    }

    /// One step of two fingers at `ms`: the view follows them. True if there were two to follow.
    fn move_gesture(&self, t: &mut Touches, ms: f64) -> bool {
        let Some((a, b)) = t.gesture_pair else { return false };
        let at = |id: u64| t.down.iter().find(|d| d.id == id).map(|d| d.at);
        let (Some(a), Some(b)) = (at(a), at(b)) else { return false };
        let (x, y, d, angle) = pair(a, b);
        let (lx, ly, ld, la) = t.last;
        let scale = if ld > 1.0 && d > 1.0 { d / ld } else { 1.0 };
        let mut turn = angle - la;
        if turn > std::f32::consts::PI {
            turn -= std::f32::consts::TAU;
        }
        if turn < -std::f32::consts::PI {
            turn += std::f32::consts::TAU;
        }
        if !t.settings.rotate || t.turn_locked {
            turn = 0.0;
        }
        t.gesture_scale *= scale;
        // the spread's recent values, one a moment, and the last from before the speed's window
        let spread = t.gesture_scale;
        match t.pinch.last_mut() {
            Some(last) if last.0 >= ms => last.1 = spread,
            _ => t.pinch.push((ms, spread)),
        }
        let from = ms - QUICK_PINCH_WINDOW_MS;
        let old = t.pinch.iter().skip(1).take_while(|(at, _)| *at <= from).count();
        t.pinch.drain(..old);
        t.last = (x, y, d, angle);
        let gone: f32 = t.down.iter().map(|d| dist(d.at, d.from)).sum();
        if !t.view_moving && gone >= VIEW_SLOP * t.scale {
            t.view_moving = true;
            // once the canvas moves, turns or zooms, the fingers are no tap and no hold that
            // repeats an undo or redo, however little each has gone: never both
            t.tap_moved = f32::INFINITY;
        }
        // from where they are when it starts, so it doesn't jump
        if t.view_moving {
            self.view_gesture(lx, ly, x - lx, y - ly, scale, turn);
        }
        true
    }

    /// Three fingers rubbed back and forth (three legs, whichever way across the screen) clear the
    /// current layer, once a gesture, as the third leg is made; swiped down, they do what
    /// Three-finger swipe is set to as they lift (see [`Self::swiped_down`]).
    fn scrub(t: &mut Touches, out: &mut Vec<TouchCommand>) {
        let c = Self::centre(t);
        if t.scrub_legs < 0 {
            return;
        }
        // a leg counts once the fingers are far enough from where the last one counted, going
        // the first way they go, or back more than a right angle from the last leg's way
        let (dx, dy) = (c.0 - t.scrub_from.0, c.1 - t.scrub_from.1);
        if dx.hypot(dy) <= SCRUB_LEG * t.scale {
            return;
        }
        let angle = dy.atan2(dx);
        let turn =
            (angle - t.scrub_angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        if t.scrub_legs == 0 || turn.abs() > std::f32::consts::FRAC_PI_2 {
            t.scrub_legs += 1;
            t.scrub_from = c;
            t.scrub_angle = angle;
        }
        if t.scrub_legs >= SCRUB_LEGS {
            t.scrub_legs = -1;
            t.swiped = true;
            out.push(TouchCommand::ClearLayer);
        }
    }

    /// Three fingers' first lift (`gone` lifting at `at`, the other two still down): swiped down
    /// far enough and no more across than half that, and not scrubbed, they do what Three-finger
    /// swipe is set to. Only then: fingers swiped down and back up, or scrubbed up and down, do
    /// nothing more.
    fn swiped_down(t: &mut Touches, at: (f32, f32), cancelled: bool, out: &mut Vec<TouchCommand>) {
        if t.swiped || t.down.len() != 2 {
            return;
        }
        t.swiped = true;
        let (x, y) = t.down.iter().fold(at, |(x, y), d| (x + d.at.0, y + d.at.1));
        let c = (x / 3.0, y / 3.0);
        let (dx, dy) = (c.0 - t.swipe_start.0, c.1 - t.swipe_start.1);
        if cancelled || dy < SWIPE_DOWN * t.scale || dx.abs() > dy / 2.0 {
            return;
        }
        if let Some(a) = t.settings.three_swipe {
            t.pick_pen &= a != GestureAction::Eyedropper;
            Self::act(a, c, out);
        }
    }

    /// Continue filling's touch's fill asked for now, if it is still waiting (see `pour_waiting`):
    /// the app pours it (`PourAt`), or, on a plugin's layer, the touch pours it itself.
    fn pour_now(&self, t: &mut Touches, out: &mut Vec<TouchCommand>) {
        let Some((at, fill, target)) = t.pour_waiting.take() else { return };
        if target == PourTarget::Plugin {
            self.pour_begin(at.0, at.1, fill.r, fill.g, fill.b, fill.threshold);
        } else {
            out.push(TouchCommand::PourAt { x: at.0, y: at.1, fill });
        }
    }

    /// Continue filling's touch at `at`: slid past the slop, it moves the fill's threshold as a
    /// selection's follows a drag, only more gently. The threshold, when it moved.
    fn pour_slide(t: &mut Touches, at: (f32, f32), ms: f64) -> Option<f32> {
        if dist(at, t.down_at) > POUR_SLOP * t.scale {
            t.pour_moved = true;
        }
        let (last_x, last_ms) = t.pour_last;
        t.pour_last = (at.0, ms);
        let dx = (at.0 - last_x) / t.scale;
        let moved = t.pour_moved;
        let fill = t.filling.as_mut().filter(|_| moved && dx != 0.0)?;
        fill.threshold = (fill.threshold + drag_step(dx, ms - last_ms) / POUR_SLIDE_GENTLER).clamp(0.0, 1.0);
        Some(fill.threshold)
    }

    fn centre(t: &Touches) -> (f32, f32) {
        let n = t.down.len().max(1) as f32;
        let (x, y) = t.down.iter().fold((0.0, 0.0), |(x, y), d| (x + d.at.0, y + d.at.1));
        (x / n, y / n)
    }
}

/// The touches' state, kept with the session's.
pub(crate) type TouchState = Mutex<Touches>;

#[cfg(test)]
mod tests {
    use super::*;
    use procraft_engine::geom::Vec2;

    fn at(x: f32, y: f32, ms: f64) -> Vec<PenSample> {
        vec![PenSample { x, y, pressure: 1.0, tilt: 0.0, orientation: 0.0, time_ms: ms, roll: 0.0 }]
    }

    fn session() -> std::sync::Arc<CanvasSession> {
        CanvasSession::new(64, 64)
    }

    #[test]
    fn the_barrel_turns_the_short_way_round() {
        use std::f32::consts::TAU;
        let mut last = None;
        // its first reading turns nothing: it may start anywhere
        assert_eq!(barrel_turn(&mut last, 1.0), 0.0);
        assert!((barrel_turn(&mut last, 1.5) - 0.5).abs() < 1e-5);
        assert!((barrel_turn(&mut last, 1.2) + 0.3).abs() < 1e-5);
        // past a full turn it is a small step on, not nearly all the way back
        let step = 0.1 + TAU - 6.2;
        last = Some(6.2);
        assert!((barrel_turn(&mut last, 0.1) - step).abs() < 1e-5);
        assert!((barrel_turn(&mut last, 6.2) + step).abs() < 1e-5);
    }

    #[test]
    fn a_pen_with_no_barrel_to_read_turns_nothing() {
        let mut last = None;
        for _ in 0..4 {
            assert_eq!(barrel_turn(&mut last, 0.0), 0.0);
        }
    }

    #[test]
    fn only_a_twirl_turns_with_the_barrel() {
        use crate::adjust::{LiquifyBrush, LiquifyKind};
        let s = session();
        let brush = |kind| LiquifyBrush { kind, size: 0.5, pressure: 0.5, distortion: 0.0 };
        assert!(s.liquify_rolled(10.0, 10.0, 0.3, brush(LiquifyKind::TwirlLeft)));
        assert!(s.liquify_rolled(10.0, 10.0, -0.3, brush(LiquifyKind::TwirlRight)));
        assert!(!s.liquify_rolled(10.0, 10.0, 0.3, brush(LiquifyKind::Push)));
    }

    /// What the touches cost a pen stroke's events, the router and the stroke's own work (no GPU):
    /// run on a device with `--ignored --nocapture`.
    #[test]
    #[ignore]
    fn touch_cost() {
        let s = CanvasSession::new(2048, 2048);
        let sample = |i: usize, ms: f64| {
            let u = i as f32 * 0.5;
            PenSample {
                x: 100.0 + u % 1800.0,
                y: 600.0 + (u * 0.02).sin() * 400.0,
                pressure: 0.3 + 0.6 * (u * 0.01).sin().abs(),
                tilt: 0.4,
                orientation: 1.0,
                time_ms: ms,
                roll: 0.0,
            }
        };
        s.touch_down(1, PointerKind::Stylus, vec![sample(0, 0.0)]);
        // a 240 Hz pen read at 120 frames a second: two samples an event
        let mut took: Vec<f64> = (1..=4000)
            .map(|k| {
                let samples = vec![sample(2 * k - 1, k as f64 * 8.33 - 4.0), sample(2 * k, k as f64 * 8.33)];
                let start = std::time::Instant::now();
                s.touch_move(1, samples);
                start.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        let start = std::time::Instant::now();
        s.touch_up(1, vec![sample(8001, 4000.0 * 8.33 + 4.0)]);
        let up = start.elapsed().as_secs_f64() * 1000.0;
        let (first, last) = (took[..400].iter().sum::<f64>() / 400.0, took[3600..].iter().sum::<f64>() / 400.0);
        took.sort_by(f64::total_cmp);
        let at = |q: f64| took[((took.len() - 1) as f64 * q) as usize];
        println!(
            "pen event ms: median {:.4}, 90th {:.4}, 99th {:.4}, most {:.4}; first 400 {first:.4}, last 400 {last:.4}; up {up:.4}",
            at(0.5),
            at(0.9),
            at(0.99),
            at(1.0)
        );
    }

    #[test]
    fn two_fingers_tapped_undo_and_three_redo() {
        let s = session();
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        s.touch_down(2, PointerKind::Finger, at(300.0, 100.0, 10.0));
        // as the first lifts
        let out = s.touch_up(2, at(300.0, 100.0, 100.0));
        assert!(out.contains(&TouchCommand::Undo), "{out:?}");
        assert!(!s.touch_up(1, at(100.0, 100.0, 110.0)).contains(&TouchCommand::Undo));

        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 1000.0));
        s.touch_down(2, PointerKind::Finger, at(300.0, 100.0, 1005.0));
        s.touch_down(3, PointerKind::Finger, at(500.0, 100.0, 1010.0));
        let mut out = s.touch_up(3, at(500.0, 100.0, 1100.0));
        assert!(out.contains(&TouchCommand::Redo), "{out:?}");
        out.extend(s.touch_up(2, at(300.0, 100.0, 1100.0)));
        out.extend(s.touch_up(1, at(100.0, 100.0, 1110.0)));
        assert!(redid_once(&out), "{out:?}");
    }

    #[test]
    fn four_fingers_tapped_do_what_four_finger_tap_is_set_to() {
        let s = session();
        let mut out = Vec::new();
        for i in 0..4u8 {
            out.extend(s.touch_down(
                u64::from(i),
                PointerKind::Finger,
                at(100.0 + 80.0 * f32::from(i), 300.0, 10.0 * f64::from(i)),
            ));
        }
        for i in 0..4u8 {
            out.extend(s.touch_up(u64::from(i), at(100.0 + 80.0 * f32::from(i), 300.0, 120.0 + 10.0 * f64::from(i))));
        }
        assert_eq!(out.iter().filter(|c| **c == TouchCommand::ToggleBars).count(), 1, "{out:?}");
        assert!(!out.iter().any(|c| matches!(c, TouchCommand::Undo | TouchCommand::Redo)), "{out:?}");
    }

    #[test]
    fn the_first_lift_decides_and_the_fingers_left_do_nothing_more() {
        let s = shown(1.0);
        // the first lifts in time: the redo is done there, though the others then wander off,
        // and a fourth landing meanwhile changes nothing
        s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 0.0));
        s.touch_down(2, PointerKind::Finger, at(200.0, 300.0, 20.0));
        s.touch_down(3, PointerKind::Finger, at(300.0, 300.0, 40.0));
        let view = s.view_matrix();
        let mut out = s.touch_up(1, at(100.0, 300.0, 140.0));
        assert!(redid_once(&out), "{out:?}");
        for k in 1..=10 {
            let d = 12.0 * k as f32;
            out.extend(s.touch_moves(vec![
                TouchMove { id: 2, samples: at(200.0 - d, 300.0, 140.0 + 8.0 * f64::from(k)) },
                TouchMove { id: 3, samples: at(300.0 + d, 300.0 + d, 140.0 + 8.0 * f64::from(k)) },
            ]));
        }
        out.extend(s.touch_down(4, PointerKind::Finger, at(500.0, 300.0, 240.0)));
        for id in [2, 4, 3] {
            out.extend(s.touch_up(id, at(500.0, 300.0, 300.0)));
        }
        assert!(redid_once(&out), "{out:?}");
        assert!(!out.contains(&TouchCommand::ViewMoved), "{out:?}");
        assert_eq!(s.view_matrix(), view);
        // the next touch is a touch again
        s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 1000.0));
        s.touch_down(2, PointerKind::Finger, at(200.0, 300.0, 1010.0));
        assert!(s.touch_up(1, at(100.0, 300.0, 1100.0)).contains(&TouchCommand::Undo));
    }

    #[test]
    fn fingers_held_until_they_repeat_are_no_tap_as_they_lift() {
        let s = session();
        // repeating from 100 ms on, then lifted well within a tap's time: the repeat's undo only
        s.set_touch_settings(TouchSettings { rapid_undo_ms: 100.0, ..TouchSettings::default() });
        let mut out = s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 0.0));
        out.extend(s.touch_down(2, PointerKind::Finger, at(200.0, 300.0, 10.0)));
        out.extend(s.touch_tick(110.0));
        out.extend(s.touch_up(1, at(100.0, 300.0, 150.0)));
        out.extend(s.touch_up(2, at(200.0, 300.0, 160.0)));
        assert_eq!(out.iter().filter(|c| **c == TouchCommand::Undo).count(), 1, "{out:?}");
    }

    #[test]
    fn with_undo_taps_off_they_still_undo_in_a_transform_or_the_selection_tool() {
        let s = session();
        s.set_touch_settings(TouchSettings { undo_taps: false, ..TouchSettings::default() });
        let tap = |s: &CanvasSession, ms: f64| {
            let mut out = s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, ms));
            out.extend(s.touch_down(2, PointerKind::Finger, at(200.0, 300.0, ms + 10.0)));
            out.extend(s.touch_up(1, at(100.0, 300.0, ms + 100.0)));
            out.extend(s.touch_up(2, at(200.0, 300.0, ms + 110.0)));
            out.contains(&TouchCommand::Undo)
        };
        assert!(!tap(&s, 0.0));
        let how = SelectTouch { kind: SelectKind::Freehand, join: crate::SelectionJoin::Add, threshold: 0.5 };
        s.set_touch_selecting(Some(how));
        assert!(tap(&s, 1000.0));
        s.set_touch_selecting(None);
        s.set_touch_transforming(Some(TransformTouch { advanced_mesh: false }));
        assert!(tap(&s, 2000.0));
        s.set_touch_transforming(None);
        assert!(!tap(&s, 3000.0));
    }

    /// Two fingers tapped on a screen that reports their wobble: each comes down, wanders `wobble`
    /// pixels either way about where it landed at `every_ms`, and lifts. Times: the second lands
    /// at `landed`, the first lifts at `lifted` and the second at `gone`.
    fn wobbling_tap(s: &CanvasSession, wobble: f32, every_ms: f64, landed: f64, lifted: f64, gone: f64) -> bool {
        let (a, b) = ((200.0, 300.0), (260.0, 310.0));
        let shaken = |p: (f32, f32), k: usize| {
            let (u, v) = ((k as f32 * 2.4).sin(), (k as f32 * 3.7).cos());
            (p.0 + wobble * u, p.1 + wobble * v)
        };
        let mut out = s.touch_down(1, PointerKind::Finger, at(a.0, a.1, 0.0));
        let mut ms = every_ms;
        let mut k = 0;
        while ms < gone {
            k += 1;
            if ms >= landed && !s.touches().down.iter().any(|d| d.id == 2) {
                out.extend(s.touch_down(2, PointerKind::Finger, at(b.0, b.1, ms)));
            }
            if ms >= lifted && s.touches().down.iter().any(|d| d.id == 1) {
                out.extend(s.touch_up(1, at(a.0, a.1, ms)));
            }
            let p = shaken(a, k);
            out.extend(s.touch_move(1, at(p.0, p.1, ms)));
            let p = shaken(b, k + 1);
            out.extend(s.touch_move(2, at(p.0, p.1, ms + every_ms / 2.0)));
            ms += every_ms;
        }
        out.extend(s.touch_up(2, at(b.0, b.1, gone)));
        out.contains(&TouchCommand::Undo)
    }

    #[test]
    fn two_fingers_tapped_on_a_screen_that_wobbles_undo() {
        let s = session();
        // a laptop's touch screen: a point a pixel, every wobble of the fingers reported 120 times
        // a second; none has gone more than a pixel or two from where it landed
        s.set_display_scale(1.0);
        for wobble in [0.5, 1.0, 2.0] {
            assert!(wobbling_tap(&s, wobble, 8.0, 30.0, 150.0, 190.0), "{wobble} px");
        }
    }

    #[test]
    fn two_fingers_tapped_loosely_undo_as_long_as_they_were_together_a_tap_s_time() {
        let s = session();
        // down over 80 ms and up over 110: 340 ms in all, 150 of them together
        assert!(wobbling_tap(&s, 0.0, 8.0, 80.0, 230.0, 340.0));
        // together longer than a tap is a hold, not a tap
        assert!(!wobbling_tap(&s, 0.0, 8.0, 30.0, 380.0, 400.0));
        // the first lift decides: one finger left down long after the other is a tap still
        assert!(wobbling_tap(&s, 0.0, 8.0, 30.0, 150.0, 1000.0));
        // nor does it matter how long one was down before the other, as measured
        assert!(wobbling_tap(&s, 0.0, 8.0, 5000.0, 5100.0, 5110.0));
    }

    #[test]
    fn fingers_that_went_somewhere_are_no_tap() {
        let s = session();
        s.set_display_scale(1.0);
        // two fingers slid together past the tap's reach, quickly: the canvas moved, no undo
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        s.touch_down(2, PointerKind::Finger, at(200.0, 100.0, 10.0));
        for k in 1..=5 {
            let d = k as f32 * 5.0;
            s.touch_move(1, at(100.0 + d, 100.0, 10.0 + k as f64 * 8.0));
            s.touch_move(2, at(200.0 + d, 100.0, 14.0 + k as f64 * 8.0));
        }
        let mut out = s.touch_up(1, at(125.0, 100.0, 60.0));
        out.extend(s.touch_up(2, at(225.0, 100.0, 70.0)));
        assert!(!out.contains(&TouchCommand::Undo), "{out:?}");
        // nor fingers gone exactly the tap's reach, where they begin to move the canvas, together
        // or pinched
        for dx in [15.0, -15.0] {
            s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 700.0));
            s.touch_down(2, PointerKind::Finger, at(200.0, 100.0, 710.0));
            s.touch_move(1, at(100.0 + dx, 100.0, 730.0));
            s.touch_move(2, at(200.0 + dx.abs(), 100.0, 734.0));
            let mut out = s.touch_up(1, at(100.0 + dx, 100.0, 760.0));
            out.extend(s.touch_up(2, at(200.0 + dx.abs(), 100.0, 770.0)));
            assert!(!out.contains(&TouchCommand::Undo), "{dx}: {out:?}");
        }
        // nor one that had moved before the other landed: a stroke, taken back by a second finger
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 1000.0));
        s.touch_move(1, at(140.0, 100.0, 1050.0));
        s.touch_down(2, PointerKind::Finger, at(200.0, 100.0, 1060.0));
        let mut out = s.touch_up(2, at(200.0, 100.0, 1100.0));
        out.extend(s.touch_up(1, at(140.0, 100.0, 1110.0)));
        assert!(!out.contains(&TouchCommand::Undo), "{out:?}");
    }

    #[test]
    fn fingers_pinched_or_turned_a_little_are_still_a_tap() {
        let s = session();
        s.set_display_scale(1.0);
        // each short of the tap's reach by itself, and both short of moving the canvas: a tap,
        // though they part
        for (dx, dy) in [(-4.0, 0.0), (0.0, 4.0), (3.0, 3.0)] {
            s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 500.0));
            s.touch_down(2, PointerKind::Finger, at(200.0, 100.0, 510.0));
            s.touch_move(1, at(100.0 + dx, 100.0 + dy, 530.0));
            s.touch_move(2, at(200.0 - dx, 100.0 - dy, 534.0));
            let mut out = s.touch_up(1, at(100.0 + dx, 100.0 + dy, 560.0));
            out.extend(s.touch_up(2, at(200.0 - dx, 100.0 - dy, 570.0)));
            assert!(out.contains(&TouchCommand::Undo), "{dx} {dy}: {out:?}");
        }
        // three, spreading a little each its own way
        let fingers: Vec<Finger> = (0..3)
            .map(|i| Finger { lands: 20.0 * f64::from(i), lifts: 200.0, drift: 9.0, towards: 2.1 * i as f32 })
            .collect();
        assert!(redid_once(&real_tap(&s, &fingers, 1.5, 8.0, true)));
    }

    /// Two fingers `spread` points apart about the window's middle: they land 10 ms apart, rest
    /// `rest` ms, turn `degrees` over `ms`, moving every 8 ms (in one event, as Android gives
    /// them, or each its own, as the desktop does), rest `hold` ms more and lift 10 ms apart, the
    /// touches' waits running as they come due. What the touches asked for, and how far (degrees)
    /// the canvas had turned (either way) as the first lifted.
    fn turn_fingers(
        s: &CanvasSession,
        spread: f32,
        degrees: f32,
        timing: (f64, f64, f64),
        batched: bool,
    ) -> (Vec<TouchCommand>, f32) {
        let (rest, ms, hold) = timing;
        let scale = s.shared.lock().display_scale;
        let rotation = || s.shared.lock().view.map_or(0.0, |v| v.rotation());
        let finger = |id: u64, angle: f32, at_ms: f64| {
            let (half, way) = (spread * scale / 2.0, if id == 1 { std::f32::consts::PI } else { 0.0 });
            at(400.0 + half * (angle + way).cos(), 300.0 + half * (angle + way).sin(), at_ms)
        };
        let start = rotation();
        let mut out = Vec::new();
        let tick = |out: &mut Vec<TouchCommand>, now: f64| {
            while let Some(due) = s.touch_deadline().filter(|due| *due <= now) {
                out.extend(s.touch_tick(due));
            }
        };
        out.extend(s.touch_down(1, PointerKind::Finger, finger(1, 0.3, 0.0)));
        out.extend(s.touch_down(2, PointerKind::Finger, finger(2, 0.3, 10.0)));
        let (from, end) = (10.0 + rest, 10.0 + rest + ms + hold);
        // the last move where they lift
        let mut times: Vec<f64> = (1..).map(|k| 10.0 + 8.0 * f64::from(k)).take_while(|now| *now < end).collect();
        times.push(end);
        for now in times {
            tick(&mut out, now);
            let part = ((now - from) / ms.max(1.0)).clamp(0.0, 1.0) as f32;
            let angle = 0.3 + degrees.to_radians() * part;
            let moves = vec![
                TouchMove { id: 1, samples: finger(1, angle, now) },
                TouchMove { id: 2, samples: finger(2, angle, now) },
            ];
            if batched {
                out.extend(s.touch_moves(moves));
            } else {
                for m in moves {
                    out.extend(s.touch_move(m.id, m.samples));
                }
            }
        }
        let turned = (rotation() - start).to_degrees().abs();
        let angle = 0.3 + degrees.to_radians();
        out.extend(s.touch_up(1, finger(1, angle, end)));
        tick(&mut out, end + 10.0);
        out.extend(s.touch_up(2, finger(2, angle, end + 10.0)));
        (out, turned)
    }

    #[test]
    fn two_fingers_that_turn_the_canvas_don_t_undo() {
        // fingers 120 pt apart turned 10 degrees in 200 ms: each goes 10.5 pt, short of a tap's
        // 15 by itself, but the canvas turns (about 5 of the 10 degrees, from where it began to)
        for batched in [true, false] {
            let s = shown(1.0);
            let (out, turned) = turn_fingers(&s, 120.0, 10.0, (0.0, 200.0, 0.0), batched);
            assert!(!out.contains(&TouchCommand::Undo), "{out:?}");
            assert!(turned > 4.0 && turned < 10.0, "{turned}");
            // turned slowly after a short rest, then held: no undo as it turns, nor any repeated
            // from the hold (the hold's 650 ms came once the canvas had begun to turn, at about
            // 460 ms)
            let s = shown(1.0);
            let (out, turned) = turn_fingers(&s, 120.0, 12.0, (300.0, 400.0, 1000.0), batched);
            assert!(!out.contains(&TouchCommand::Undo), "{out:?}");
            assert!(turned > 6.0, "{turned}");
            // a real two-finger tap still undoes, once, and leaves the canvas as it was
            let s = shown(1.0);
            let (out, turned) = turn_fingers(&s, 120.0, 0.0, (0.0, 80.0, 0.0), batched);
            assert_eq!(out.iter().filter(|c| **c == TouchCommand::Undo).count(), 1, "{out:?}");
            assert_eq!(turned, 0.0);
            // and held still, it repeats
            let s = shown(1.0);
            let (out, _) = turn_fingers(&s, 120.0, 0.0, (0.0, 80.0, 1000.0), batched);
            assert!(out.iter().filter(|c| **c == TouchCommand::Undo).count() > 1, "{out:?}");
        }
    }

    #[test]
    fn fingers_never_both_turn_the_canvas_and_undo() {
        // a sweep: screens of a point a pixel and two; how far apart; how far turned (degrees);
        // how quickly (ms, all within a tap's time)
        let mut cases = 0;
        for scale in [1.0, 2.0] {
            for batched in [true, false] {
                for spread in [60.0f32, 100.0, 150.0, 250.0] {
                    for degrees in [1.0f32, 2.0, 3.0, 4.0, 6.0, 8.0, 10.0, 12.0, 15.0, 20.0, 30.0] {
                        for ms in [60.0, 120.0, 200.0, 280.0] {
                            let s = shown(1.0);
                            s.set_display_scale(scale);
                            let (out, turned) = turn_fingers(&s, spread, degrees, (0.0, ms, 0.0), batched);
                            let undid = out.contains(&TouchCommand::Undo);
                            let case =
                                format!("{spread} pt apart, {degrees} deg in {ms} ms at {scale}, batched {batched}");
                            assert!(!(undid && turned != 0.0), "{case}: undid, turned {turned}");
                            // each finger goes the chord of its arc; both together past the
                            // canvas's slop turn it, short of it they tap
                            let each = spread * (degrees.to_radians() / 2.0).sin();
                            if 2.0 * each >= VIEW_SLOP + 0.5 {
                                assert!(!undid && turned != 0.0, "{case}: each {each} pt, turned {turned}");
                            } else if 2.0 * each < VIEW_SLOP - 0.5 {
                                assert!(undid && turned == 0.0, "{case}: each {each} pt, turned {turned}");
                            }
                            cases += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(cases, 704);
    }

    #[test]
    fn two_fingers_held_on_a_screen_that_wobbles_keep_undoing() {
        let s = session();
        s.set_display_scale(1.0);
        s.touch_down(1, PointerKind::Finger, at(200.0, 300.0, 0.0));
        s.touch_down(2, PointerKind::Finger, at(260.0, 310.0, 20.0));
        for k in 0..80 {
            let (u, v) = ((k as f32 * 2.4).sin(), (k as f32 * 3.7).cos());
            s.touch_move(1, at(200.0 + u, 300.0 + v, 20.0 + k as f64 * 8.0));
            s.touch_move(2, at(260.0 + v, 310.0 + u, 24.0 + k as f64 * 8.0));
        }
        let due = s.touch_deadline().unwrap_or(f64::MAX);
        assert!(s.touch_tick(due).contains(&TouchCommand::Undo));
    }

    /// The pen as if it had left long enough ago that fingers are fingers again.
    fn pen_long_gone(s: &CanvasSession) {
        let mut t = s.touches();
        t.pen_left = None;
        t.pen_lifted_ms = None;
    }

    #[test]
    fn a_hand_by_the_pen_does_nothing_and_fingers_together_still_undo() {
        let s = session();
        s.set_touch_pen_hovering(true);
        // a hand landing alone while the pen hovers: nothing, moved or lifted
        assert!(s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 0.0)).is_empty());
        assert!(s.touch_move(1, at(160.0, 320.0, 30.0)).is_empty());
        assert!(!painting(&s));
        // more of the hand landing later: nothing either
        assert!(s.touch_down(3, PointerKind::Finger, at(200.0, 300.0, 300.0)).is_empty());
        assert!(s.touch_up(3, at(200.0, 300.0, 350.0)).is_empty());
        assert!(s.touch_up(1, at(160.0, 320.0, 400.0)).is_empty());
        // two fingers tapped together: undo, as ever
        assert!(s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 1000.0)).is_empty());
        s.touch_down(2, PointerKind::Finger, at(200.0, 100.0, 1040.0));
        let mut out = s.touch_up(2, at(200.0, 100.0, 1100.0));
        out.extend(s.touch_up(1, at(100.0, 100.0, 1110.0)));
        assert!(out.contains(&TouchCommand::Undo), "{out:?}");
        // the pen drawing: a finger landing does nothing, the stroke goes on
        s.touch_down(5, PointerKind::Stylus, at(300.0, 100.0, 2000.0));
        assert!(s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 2010.0)).is_empty());
        s.touch_move(5, at(340.0, 120.0, 2030.0));
        assert!(s.touch_up(5, at(360.0, 130.0, 2050.0)).contains(&TouchCommand::StrokeEnded));
        assert!(s.touch_up(1, at(100.0, 300.0, 2060.0)).is_empty());
        // just lifted (and no hover told): a finger alone is still the hand's
        s.set_touch_pen_hovering(false);
        assert!(s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 2100.0)).is_empty());
        assert!(s.touch_up(1, at(100.0, 300.0, 2150.0)).is_empty());
        // gone a while: a finger paints
        pen_long_gone(&s);
        s.touch_down(1, PointerKind::Finger, at(10.0, 10.0, 3000.0));
        s.touch_move(1, at(60.0, 10.0, 3020.0));
        assert!(s.touch_up(1, at(60.0, 10.0, 3040.0)).contains(&TouchCommand::StrokeEnded));
    }

    /// A stroke erasing or smudging in place of the brush (a touch set to erase or smudge) ends as
    /// that stroke, the brush put back only after: it puts no colour into the colour history, as
    /// the eraser and smudge tools don't (the brush came back first, so it added the brush's
    /// colour), while the pen's paint strokes add theirs.
    #[test]
    fn a_stroke_erasing_in_place_of_the_brush_puts_no_colour_in_the_history() {
        let s = session();
        let history = crate::ColourHistory::new();
        s.use_colour_history(history.clone());
        s.set_tool(ToolKind::Paint);
        s.set_color(1.0, 0.0, 0.0);
        for does in [GestureAction::Erase, GestureAction::Smudge] {
            s.set_touch_settings(TouchSettings { touch: Some(does), ..TouchSettings::default() });
            s.touch_down(1, PointerKind::Finger, at(10.0, 10.0, 0.0));
            s.touch_move(1, at(60.0, 10.0, 20.0));
            assert!(s.touch_up(1, at(60.0, 10.0, 40.0)).contains(&TouchCommand::StrokeEnded), "{does:?}");
            assert_eq!(history.colours(), Vec::<u32>::new(), "{does:?}");
            assert_eq!(s.info().tool, ToolKind::Paint, "{does:?}: the brush back after");
        }
        // the pen painting with the brush: its colour goes in
        s.touch_down(2, PointerKind::Stylus, at(10.0, 30.0, 100.0));
        s.touch_move(2, at(60.0, 30.0, 120.0));
        assert!(s.touch_up(2, at(60.0, 30.0, 140.0)).contains(&TouchCommand::StrokeEnded));
        assert_eq!(history.colours(), vec![0xFF0000]);
    }

    #[test]
    fn two_fingers_tapped_as_the_pen_s_time_runs_out_still_undo() {
        let s = session();
        s.touch_down(5, PointerKind::Stylus, at(300.0, 100.0, 0.0));
        s.touch_move(5, at(340.0, 120.0, 20.0));
        s.touch_up(5, at(360.0, 130.0, 50.0));
        // the first finger lands while the pen counts as near, the second together with it just
        // after that has run out
        let gone = 50.0 + f64::from(PEN_GONE_S) * 1000.0;
        let mut out = s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, gone - 40.0));
        out.extend(s.touch_down(2, PointerKind::Finger, at(200.0, 100.0, gone + 40.0)));
        out.extend(s.touch_up(2, at(200.0, 100.0, gone + 100.0)));
        out.extend(s.touch_up(1, at(100.0, 100.0, gone + 110.0)));
        assert!(out.contains(&TouchCommand::Undo), "{out:?}");
        // one landing well after a finger left waiting: that one was the hand's, this one paints
        let s = session();
        s.touch_down(5, PointerKind::Stylus, at(300.0, 100.0, 0.0));
        s.touch_up(5, at(360.0, 130.0, 50.0));
        assert!(s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, gone - 40.0)).is_empty());
        s.touch_down(2, PointerKind::Finger, at(10.0, 10.0, gone + 300.0));
        s.touch_move(2, at(60.0, 10.0, gone + 320.0));
        assert!(s.touch_up(2, at(60.0, 10.0, gone + 340.0)).contains(&TouchCommand::StrokeEnded));
        assert!(s.touch_up(1, at(100.0, 300.0, gone + 360.0)).is_empty());
    }

    /// Runs the touches' waits as they come due, up to `until` (ms), as the apps run them: what
    /// they asked for.
    fn wait_until(s: &CanvasSession, until: f64) -> Vec<TouchCommand> {
        let mut out = Vec::new();
        while let Some(due) = s.touch_deadline().filter(|due| *due <= until) {
            out.extend(s.touch_tick(due));
        }
        out
    }

    fn undos(out: &[TouchCommand]) -> usize {
        out.iter().filter(|c| **c == TouchCommand::Undo).count()
    }

    /// Two fingers tapped just after the pen lifts, or with it held over the canvas, landing as
    /// far apart as hands land them: each tap undoes once (fingers landing up to 100 ms apart
    /// did, and a tap 120 ms or more apart was taken for a hand: nothing).
    #[test]
    fn two_fingers_tapped_by_the_pen_undo_however_far_apart_hands_land_them() {
        for gap in [0.0, 40.0, 90.0, 120.0, 160.0, 200.0, 240.0] {
            for hovering in [false, true] {
                let s = session();
                s.touch_down(5, PointerKind::Stylus, at(300.0, 100.0, 0.0));
                s.touch_move(5, at(340.0, 120.0, 20.0));
                s.touch_up(5, at(360.0, 130.0, 50.0));
                if hovering {
                    s.set_touch_pen_hovering(true);
                }
                // a tenth of a second after the pen lifts
                let from = 150.0;
                let mut out = s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, from));
                out.extend(s.touch_down(2, PointerKind::Finger, at(220.0, 300.0, from + gap)));
                out.extend(wait_until(&s, from + gap + 90.0));
                out.extend(s.touch_up(2, at(220.0, 300.0, from + gap + 90.0)));
                out.extend(s.touch_up(1, at(100.0, 300.0, from + gap + 100.0)));
                assert_eq!(undos(&out), 1, "{gap} ms apart, hovering {hovering}: {out:?}");
                assert!(!out.contains(&TouchCommand::StrokeEnded), "{gap} ms apart: {out:?}");
            }
        }
        // three fingers, the last landing 240 ms after the first: redo
        let s = session();
        s.set_touch_pen_hovering(true);
        let mut out = s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 0.0));
        out.extend(s.touch_down(2, PointerKind::Finger, at(220.0, 300.0, 200.0)));
        out.extend(s.touch_down(3, PointerKind::Finger, at(340.0, 300.0, 240.0)));
        for (id, x) in [(3, 340.0), (2, 220.0), (1, 100.0)] {
            out.extend(s.touch_up(id, at(x, 300.0, 330.0)));
        }
        assert!(redid_once(&out), "{out:?}");
        // fingers landing further apart than a gesture takes them are still the hand's
        let s = session();
        s.set_touch_pen_hovering(true);
        let mut out = s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 0.0));
        out.extend(s.touch_down(2, PointerKind::Finger, at(220.0, 300.0, 300.0)));
        out.extend(s.touch_up(2, at(220.0, 300.0, 380.0)));
        out.extend(s.touch_up(1, at(100.0, 300.0, 390.0)));
        assert!(out.is_empty(), "{out:?}");
    }

    /// A hand resting by the pen whose lifts never came (a platform dropped them), then two fingers
    /// down on the same pointers' numbers, held still and lifted: they undo while held and not once
    /// after (the hand's touches took their lifts, and they undid on and on, untouched).
    #[test]
    fn two_fingers_held_and_lifted_stop_undoing_though_a_hand_s_lifts_were_lost() {
        let s = session();
        s.set_touch_pen_hovering(true);
        assert!(s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 0.0)).is_empty());
        assert!(s.touch_down(2, PointerKind::Finger, at(200.0, 300.0, 400.0)).is_empty());
        s.set_touch_pen_hovering(false);
        pen_long_gone(&s);
        let mut out = s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 2000.0));
        out.extend(s.touch_down(2, PointerKind::Finger, at(220.0, 100.0, 2010.0)));
        out.extend(wait_until(&s, 3000.0));
        // held: from 650 ms on, every 120
        assert_eq!(undos(&out), 3, "{out:?}");
        let mut after = s.touch_up(2, at(220.0, 100.0, 3000.0));
        after.extend(s.touch_up(1, at(100.0, 100.0, 3010.0)));
        after.extend(wait_until(&s, 10_000.0));
        assert_eq!(undos(&after), 0, "{after:?}");
        let t = s.touches();
        assert!(t.down.is_empty() && t.palms.is_empty() && t.palm_wait.is_none(), "touches left held");
        drop(t);
        assert_eq!(s.touch_deadline(), None);
    }

    /// A lone finger by the pen (a hand) whose lift never came, then a stroke on its number and a
    /// finger tapped: the stroke ends and the tap does nothing (the hand's touch took the stroke's
    /// lift, so the next finger made a two-finger gesture with a stroke long gone, and a one-finger
    /// tap undid).
    #[test]
    fn a_hand_s_lost_lift_leaves_the_next_touches_their_own() {
        let s = session();
        s.set_touch_pen_hovering(true);
        assert!(s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 0.0)).is_empty());
        s.set_touch_pen_hovering(false);
        pen_long_gone(&s);
        s.touch_down(1, PointerKind::Finger, at(10.0, 10.0, 2000.0));
        s.touch_move(1, at(60.0, 10.0, 2020.0));
        assert!(s.touch_up(1, at(60.0, 10.0, 2040.0)).contains(&TouchCommand::StrokeEnded));
        let mut out = s.touch_down(0, PointerKind::Finger, at(300.0, 300.0, 3000.0));
        out.extend(s.touch_up(0, at(300.0, 300.0, 3050.0)));
        out.extend(wait_until(&s, 5000.0));
        assert_eq!(undos(&out), 0, "{out:?}");
        assert!(s.touches().down.is_empty());
    }

    /// Two fingers tapped, one's lift lost on the way, then a finger landing alone (the platform
    /// saying so as it lands) and held still: it picks a colour and undoes nothing (the lost finger
    /// still counted, so the lone one undid on and on as two held). Then two fingers tapped undo.
    #[test]
    fn a_finger_whose_lift_was_lost_is_let_go_as_the_next_touch_lands() {
        let s = session();
        let mut out = s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        out.extend(s.touch_down(2, PointerKind::Finger, at(220.0, 100.0, 10.0)));
        out.extend(s.touch_up(1, at(100.0, 100.0, 100.0)));
        assert_eq!(undos(&out), 1, "{out:?}");
        // pointer 2's lift never comes; the platform's next touch has only pointer 1 down
        let mut out = s.touch_pointers(vec![1]);
        out.extend(s.touch_down(1, PointerKind::Finger, at(300.0, 300.0, 1000.0)));
        out.extend(wait_until(&s, 3000.0));
        assert_eq!(undos(&out), 0, "{out:?}");
        assert!(out.iter().any(|c| matches!(c, TouchCommand::Pick { .. })), "held still, it picks: {out:?}");
        out.extend(s.touch_up(1, at(300.0, 300.0, 3000.0)));
        assert!(s.touches().down.is_empty());
        let mut out = s.touch_pointers(vec![0]);
        out.extend(s.touch_down(0, PointerKind::Finger, at(100.0, 100.0, 4000.0)));
        out.extend(s.touch_pointers(vec![0, 1]));
        out.extend(s.touch_down(1, PointerKind::Finger, at(220.0, 100.0, 4020.0)));
        out.extend(s.touch_up(1, at(220.0, 100.0, 4100.0)));
        out.extend(s.touch_up(0, at(100.0, 100.0, 4110.0)));
        assert_eq!(undos(&out), 1, "{out:?}");
        // the platform listing what the touches hold already changes nothing
        let s = session();
        s.set_touch_pen_hovering(true);
        assert!(s.touch_pointers(vec![1]).is_empty());
        assert!(s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 0.0)).is_empty());
        assert!(s.touch_pointers(vec![1, 2]).is_empty());
        s.touch_down(2, PointerKind::Finger, at(220.0, 300.0, 30.0));
        assert!(s.touch_pointers(vec![1, 2]).is_empty());
        let mut out = s.touch_up(2, at(220.0, 300.0, 100.0));
        out.extend(s.touch_up(1, at(100.0, 300.0, 110.0)));
        assert_eq!(undos(&out), 1, "{out:?}");
    }

    /// The pen's lift lost on the way, then two fingers tapped a second later, the first on the
    /// pen's number (as Android numbers them) or not: they undo once, the pen's stroke taken back
    /// (the pen counted as down for good, so every finger after it was a hand's, and no tap undid).
    #[test]
    fn fingers_after_a_pen_whose_lift_was_lost_undo() {
        for pen in [0, 5] {
            let s = session();
            s.touch_down(pen, PointerKind::Stylus, at(300.0, 100.0, 0.0));
            s.touch_move(pen, at(340.0, 120.0, 20.0));
            let mut out = s.touch_pointers(vec![0]);
            out.extend(s.touch_down(0, PointerKind::Finger, at(100.0, 300.0, 1000.0)));
            out.extend(s.touch_pointers(vec![0, 1]));
            out.extend(s.touch_down(1, PointerKind::Finger, at(220.0, 300.0, 1010.0)));
            out.extend(s.touch_up(1, at(220.0, 300.0, 1100.0)));
            out.extend(s.touch_up(0, at(100.0, 300.0, 1110.0)));
            assert_eq!(undos(&out), 1, "pen {pen}: {out:?}");
            assert!(!out.contains(&TouchCommand::StrokeEnded), "pen {pen}: {out:?}");
            assert!(s.touches().pen_pointer.is_none() && s.touches().down.is_empty(), "pen {pen}");
        }
    }

    /// Two fingers held still, undoing, then called off by the platform (all at once, as the
    /// system taking the touch, or the app leaving the screen, does; or one by one): no undo comes
    /// after, nothing is left held and nothing waits.
    #[test]
    fn two_fingers_held_and_called_off_stop_undoing() {
        for one_by_one in [false, true] {
            let s = session();
            s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
            s.touch_down(2, PointerKind::Finger, at(220.0, 100.0, 10.0));
            assert_eq!(undos(&wait_until(&s, 1000.0)), 3, "one by one {one_by_one}");
            let mut after = if one_by_one {
                let mut out = s.touch_cancel_one(2);
                out.extend(s.touch_cancel_one(1));
                out
            } else {
                s.touch_cancel()
            };
            after.extend(wait_until(&s, 10_000.0));
            assert_eq!(undos(&after), 0, "one by one {one_by_one}: {after:?}");
            assert!(s.touches().down.is_empty(), "one by one {one_by_one}");
            assert_eq!(s.touch_deadline(), None, "one by one {one_by_one}");
            // the next two fingers tapped undo once
            let mut out = s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 11_000.0));
            out.extend(s.touch_down(2, PointerKind::Finger, at(220.0, 100.0, 11_010.0)));
            out.extend(s.touch_up(2, at(220.0, 100.0, 11_100.0)));
            out.extend(s.touch_up(1, at(100.0, 100.0, 11_110.0)));
            assert_eq!(undos(&out), 1, "one by one {one_by_one}: {out:?}");
        }
    }

    #[test]
    fn a_hand_down_when_the_pen_comes_near_is_set_aside() {
        let s = session();
        // a palm painting before the pen is seen
        s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 0.0));
        s.touch_move(1, at(140.0, 320.0, 20.0));
        assert!(painting(&s));
        // the pen held over the canvas: the palm's stroke is taken back and it does nothing more
        let out = s.set_touch_pen_hovering(true);
        assert!(out.contains(&TouchCommand::CursorGone), "{out:?}");
        assert!(!painting(&s));
        assert!(s.touch_move(1, at(180.0, 340.0, 40.0)).is_empty());
        assert!(s.touch_up(1, at(180.0, 340.0, 60.0)).is_empty());
        // told again as it moves: nothing more to take back
        assert!(s.set_touch_pen_hovering(true).is_empty());
    }

    #[test]
    fn the_pen_landing_on_a_resting_hand_draws_and_the_hand_does_nothing() {
        let s = session();
        // the hand touches first: a finger stroke begins (fingers paint as the pen does)
        s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 0.0));
        s.touch_move(1, at(104.0, 302.0, 20.0));
        // the pen lands: it draws, the hand's stroke taken back
        let out = s.touch_down(2, PointerKind::Stylus, at(300.0, 100.0, 40.0));
        assert!(out.contains(&TouchCommand::Cursor { x: 300.0, y: 100.0 }), "{out:?}");
        assert!(s.touch_move(1, at(140.0, 320.0, 60.0)).is_empty());
        s.touch_move(2, at(340.0, 120.0, 80.0));
        let out = s.touch_up(2, at(360.0, 130.0, 100.0));
        assert!(out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        assert!(s.touch_up(1, at(140.0, 320.0, 120.0)).is_empty());
        // two fingers resting, then the pen tapped: a dot, no undo for the fingers lifted quickly
        s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 1000.0));
        s.touch_down(3, PointerKind::Finger, at(160.0, 300.0, 1005.0));
        s.touch_down(2, PointerKind::Stylus, at(300.0, 100.0, 1010.0));
        let out = s.touch_up(2, at(300.0, 100.0, 1040.0));
        assert!(out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        let mut out = s.touch_up(3, at(160.0, 300.0, 1050.0));
        out.extend(s.touch_up(1, at(100.0, 300.0, 1060.0)));
        assert!(!out.contains(&TouchCommand::Undo), "{out:?}");
    }

    /// Whether a touch is painting (no GPU here, so no stroke to look at).
    fn painting(s: &CanvasSession) -> bool {
        matches!(s.touches().mode, Mode::Pen | Mode::Finger)
    }

    fn pressed(x: f32, y: f32, pressure: f32, ms: f64) -> PenSample {
        PenSample { x, y, pressure, tilt: 0.0, orientation: 0.0, time_ms: ms, roll: 0.0 }
    }

    #[test]
    fn a_pen_known_to_give_a_pressure_hovers_at_none_until_it_presses() {
        let s = session();
        s.touches().pen_pressure = false;
        // a stroke with a pressure: pens are known to give one from now on
        s.touch_down(1, PointerKind::Stylus, vec![pressed(10.0, 10.0, 0.4, 0.0)]);
        s.touch_up(1, vec![pressed(30.0, 10.0, 0.2, 20.0)]);
        assert!(s.touches().pen_pressure);
        // held near the glass, touching at none: it hovers, its cursor following, and nothing paints
        let out = s.touch_down(2, PointerKind::Stylus, vec![pressed(100.0, 100.0, 0.0, 1000.0)]);
        assert_eq!(out, vec![TouchCommand::PenHovers { x: 100.0, y: 100.0 }]);
        assert!(!painting(&s));
        let out = s.touch_move(2, vec![pressed(120.0, 100.0, 0.0, 1010.0)]);
        assert_eq!(out, vec![TouchCommand::PenHovers { x: 120.0, y: 100.0 }]);
        assert!(!painting(&s));
        assert!(s.touches().pen_hovering.is_some());
        // it presses partway through an event: its stroke begins where it pressed and goes on
        let out = s.touch_move(
            2,
            vec![
                pressed(130.0, 100.0, 0.0, 1020.0),
                pressed(140.0, 100.0, 0.3, 1030.0),
                pressed(150.0, 100.0, 0.5, 1040.0),
            ],
        );
        assert!(painting(&s));
        assert_eq!(s.touches().down_at, (140.0, 100.0));
        assert!(out.contains(&TouchCommand::Cursor { x: 140.0, y: 100.0 }), "{out:?}");
        assert!(out.contains(&TouchCommand::Cursor { x: 150.0, y: 100.0 }), "{out:?}");
        assert!(!out.iter().any(|c| matches!(c, TouchCommand::PenHovers { .. })), "{out:?}");
        // back to none as it rises: the stroke goes on, to end (and taper) as it lifts
        s.touch_move(2, vec![pressed(160.0, 100.0, 0.0, 1050.0)]);
        assert!(painting(&s));
        assert!(s.touch_up(2, vec![pressed(165.0, 100.0, 0.0, 1060.0)]).contains(&TouchCommand::StrokeEnded));
        // touching at none and lifting away unpressed: its cursor goes, and no stroke ends
        s.touch_down(3, PointerKind::Stylus, vec![pressed(200.0, 100.0, 0.0, 2000.0)]);
        assert_eq!(s.touch_up(3, vec![pressed(210.0, 100.0, 0.0, 2010.0)]), vec![TouchCommand::CursorGone]);
        let t = s.touches();
        assert!(t.pen_hovering.is_none() && t.pen_unpressed.is_none());
        drop(t);
        // the eraser end tapped, its pressure coming only as it lifts: a dot
        s.touch_down(4, PointerKind::StylusEraser, vec![pressed(250.0, 100.0, 0.0, 3000.0)]);
        assert!(s.touch_up(4, vec![pressed(250.0, 100.0, 0.6, 3010.0)]).contains(&TouchCommand::StrokeEnded));
        // called off while it hovers: its cursor goes
        s.touch_down(5, PointerKind::Stylus, vec![pressed(300.0, 100.0, 0.0, 4000.0)]);
        assert_eq!(s.touch_cancel(), vec![TouchCommand::CursorGone]);
        assert!(s.touches().pen_unpressed.is_none());
    }

    /// The pressures the stroke being drawn was handed (canvas samples, in order).
    fn stroke_pressures(s: &CanvasSession) -> Vec<f32> {
        s.shared.lock().drawn_samples.iter().map(|p| p.pressure).collect()
    }

    /// A session showing its canvas, with no pen known to give a pressure yet.
    fn no_pen_yet() -> std::sync::Arc<CanvasSession> {
        let s = shown(1.0);
        let mut t = s.touches();
        t.pen_pressure = false;
        t.pen_no_pressure = false;
        drop(t);
        s
    }

    #[test]
    fn a_pen_never_known_to_give_a_pressure_waits_a_moment_then_paints_at_full_pressure() {
        let s = no_pen_yet();
        // touching at none: it waits for a pressure, its cursor showing, nothing painted yet
        let out = s.touch_down(1, PointerKind::Stylus, vec![pressed(100.0, 100.0, 0.0, 0.0)]);
        assert_eq!(out, vec![TouchCommand::PenHovers { x: 100.0, y: 100.0 }]);
        assert!(!painting(&s));
        assert_eq!(s.touch_deadline(), Some(PEN_PRESSURE_WAIT_MS));
        let out = s.touch_move(1, vec![pressed(110.0, 100.0, 0.0, 50.0), pressed(120.0, 100.0, 0.0, 100.0)]);
        assert_eq!(out, vec![TouchCommand::PenHovers { x: 120.0, y: 100.0 }]);
        assert!(!painting(&s));
        // none by the wait's end: a pen that gives none; its stroke begins where it touched and
        // takes in all it did meanwhile, at full pressure
        let out = s.touch_move(1, vec![pressed(140.0, 100.0, 0.0, 160.0)]);
        assert!(painting(&s), "{out:?}");
        assert_eq!(s.touches().down_at, (100.0, 100.0));
        assert!(out.contains(&TouchCommand::Cursor { x: 140.0, y: 100.0 }), "{out:?}");
        assert!(s.touches().pen_no_pressure && s.touches().pen_wait_due.is_none());
        let pressures = stroke_pressures(&s);
        assert_eq!(pressures.len(), 4, "{pressures:?}");
        assert!(pressures.iter().all(|p| *p == 1.0), "{pressures:?}");
        // what runs ahead of it too
        assert_eq!(s.pen_predicted(vec![pressed(150.0, 100.0, 0.0, 170.0)])[0].pressure, 1.0);
        assert!(s.touch_up(1, vec![pressed(160.0, 100.0, 0.0, 200.0)]).contains(&TouchCommand::StrokeEnded));
        // its next touch paints as it lands, at full pressure, the eraser end's alike
        s.touch_down(2, PointerKind::StylusEraser, vec![pressed(100.0, 200.0, 0.0, 1000.0)]);
        assert!(painting(&s));
        assert_eq!(stroke_pressures(&s), vec![1.0]);
        s.touch_up(2, vec![pressed(120.0, 200.0, 0.0, 1020.0)]);
        // a pressure at last: pens give one, painted as it comes, and a touch at none hovers again
        s.touch_down(3, PointerKind::Stylus, vec![pressed(100.0, 100.0, 0.5, 2000.0)]);
        assert_eq!(stroke_pressures(&s), vec![0.5]);
        s.touch_up(3, vec![pressed(120.0, 100.0, 0.3, 2020.0)]);
        assert!(s.touches().pen_pressure && !s.touches().pen_no_pressure);
        assert_eq!(s.pen_predicted(vec![pressed(0.0, 0.0, 0.0, 0.0)])[0].pressure, 0.0);
        let out = s.touch_down(4, PointerKind::Stylus, vec![pressed(100.0, 100.0, 0.0, 3000.0)]);
        assert_eq!(out, vec![TouchCommand::PenHovers { x: 100.0, y: 100.0 }]);
        assert!(!painting(&s));
        assert_eq!(s.touch_deadline(), None);
    }

    #[test]
    fn a_pen_that_gives_no_pressure_held_still_paints_once_its_wait_runs_out() {
        let s = no_pen_yet();
        s.touch_down(1, PointerKind::Stylus, vec![pressed(100.0, 100.0, 0.0, 1000.0)]);
        // the wait not yet out: nothing
        assert!(s.touch_tick(1100.0).is_empty());
        assert!(!painting(&s));
        // out, the pen not having moved: its stroke begins there
        let out = s.touch_tick(1000.0 + PEN_PRESSURE_WAIT_MS);
        assert!(out.contains(&TouchCommand::Cursor { x: 100.0, y: 100.0 }), "{out:?}");
        assert!(painting(&s));
        assert_eq!(stroke_pressures(&s), vec![1.0]);
        s.touch_move(1, vec![pressed(130.0, 100.0, 0.0, 1200.0)]);
        assert_eq!(stroke_pressures(&s), vec![1.0, 1.0]);
        assert!(s.touch_up(1, vec![pressed(140.0, 100.0, 0.0, 1220.0)]).contains(&TouchCommand::StrokeEnded));
    }

    #[test]
    fn a_tap_of_a_pen_that_gives_no_pressure_is_a_dot() {
        let s = no_pen_yet();
        s.touch_down(1, PointerKind::Stylus, vec![pressed(100.0, 100.0, 0.0, 0.0)]);
        // lifted before the wait is out, never pressing: a dot where it touched
        let out = s.touch_up(1, vec![pressed(101.0, 100.0, 0.0, 40.0)]);
        assert!(out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        assert!(s.touches().pen_no_pressure && s.touches().pen_unpressed.is_none());
        // called off while it waits: nothing, and not taken for one that gives none
        let s = no_pen_yet();
        s.touch_down(1, PointerKind::Stylus, vec![pressed(100.0, 100.0, 0.0, 0.0)]);
        assert_eq!(s.touch_cancel(), vec![TouchCommand::CursorGone]);
        let t = s.touches();
        assert!(!t.pen_no_pressure && t.pen_waiting.is_empty() && t.pen_wait_due.is_none());
    }

    #[test]
    fn a_pen_never_known_to_give_a_pressure_pressing_within_the_wait_begins_where_it_pressed() {
        // its first touch began above the glass, at none: it hovers until it presses, as a pen
        // known to give a pressure does
        let s = no_pen_yet();
        s.touch_down(1, PointerKind::Stylus, vec![pressed(100.0, 100.0, 0.0, 0.0)]);
        s.touch_move(1, vec![pressed(110.0, 100.0, 0.0, 40.0), pressed(120.0, 100.0, 0.4, 60.0)]);
        assert!(painting(&s));
        assert_eq!(s.touches().down_at, (120.0, 100.0));
        assert_eq!(stroke_pressures(&s), vec![0.4]);
        let t = s.touches();
        assert!(t.pen_pressure && !t.pen_no_pressure && t.pen_wait_due.is_none() && t.pen_waiting.is_empty());
        drop(t);
        // pressing as it lands: painted as it comes from the first
        let s = no_pen_yet();
        s.touch_down(1, PointerKind::Stylus, vec![pressed(100.0, 100.0, 0.0, 0.0), pressed(105.0, 100.0, 0.2, 5.0)]);
        assert_eq!(s.touches().down_at, (105.0, 100.0));
        assert_eq!(stroke_pressures(&s), vec![0.2]);
    }

    #[test]
    fn a_pen_s_pressure_that_is_no_number_is_none() {
        let s = shown(1.0);
        s.touches().pen_pressure = true;
        // a driver's pressure that is no number: no press, so it hovers, as at none
        let out = s.touch_down(1, PointerKind::Stylus, vec![pressed(100.0, 100.0, f32::NAN, 0.0)]);
        assert_eq!(out, vec![TouchCommand::PenHovers { x: 100.0, y: 100.0 }]);
        // an endless one is full, and what is painted is a number
        s.touch_move(1, vec![pressed(110.0, 100.0, f32::INFINITY, 10.0), pressed(120.0, 100.0, f32::NAN, 20.0)]);
        assert!(painting(&s));
        assert_eq!(stroke_pressures(&s), vec![1.0, 0.0]);
        // from a pen never known to give one, it waits as at none, then paints at full pressure
        let s = no_pen_yet();
        s.touch_down(1, PointerKind::Stylus, vec![pressed(100.0, 100.0, f32::NAN, 0.0)]);
        assert!(!painting(&s));
        s.touch_move(1, vec![pressed(110.0, 100.0, f32::NAN, PEN_PRESSURE_WAIT_MS)]);
        assert_eq!(stroke_pressures(&s), vec![1.0, 1.0]);
    }

    #[test]
    fn a_pen_pressing_as_it_touches_paints_as_ever() {
        // the same stroke from a pen known to give a pressure and from one not yet: the same touches
        let stroke = |known: bool| {
            let s = session();
            s.touches().pen_pressure = known;
            let mut out = s.touch_down(1, PointerKind::Stylus, vec![pressed(100.0, 100.0, 0.2, 0.0)]);
            let began = painting(&s);
            out.extend(s.touch_move(1, vec![pressed(120.0, 100.0, 0.6, 10.0), pressed(130.0, 100.0, 0.0, 15.0)]));
            out.extend(s.touch_move(1, vec![pressed(140.0, 100.0, 0.8, 20.0)]));
            let went_on = painting(&s);
            out.extend(s.touch_up(1, vec![pressed(150.0, 100.0, 0.0, 30.0)]));
            (began && went_on, out)
        };
        let (painted, out) = stroke(true);
        assert!(painted);
        assert!(out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        assert_eq!((painted, out), stroke(false));
        // a finger or the mouse (which give no pressure of their own) paint at none, as ever
        for kind in [PointerKind::Finger, PointerKind::Mouse] {
            let s = session();
            s.touches().pen_pressure = true;
            s.touch_down(1, kind, vec![pressed(100.0, 100.0, 0.0, 0.0)]);
            assert!(painting(&s), "{kind:?}");
        }
    }

    #[test]
    fn a_tap_with_a_panel_open_only_closes_it() {
        let s = session();
        s.set_touch_panel_open(true);
        for kind in [PointerKind::Finger, PointerKind::Stylus, PointerKind::Mouse] {
            assert!(s.touch_down(1, kind, at(100.0, 100.0, 0.0)).is_empty());
            assert!(!painting(&s));
            // moving a little is still a tap
            assert!(s.touch_move(1, at(105.0, 100.0, 20.0)).is_empty());
            let out = s.touch_up(1, at(105.0, 100.0, 40.0));
            assert!(out.contains(&TouchCommand::PanelTapped), "{out:?}");
            assert!(!out.contains(&TouchCommand::StrokeEnded), "{out:?}");
            assert!(!painting(&s));
        }
        // the platform calling it off closes nothing
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 100.0));
        assert!(!s.touch_cancel().contains(&TouchCommand::PanelTapped));
    }

    #[test]
    fn a_drag_with_a_panel_open_fades_it_and_paints_from_where_it_came_down() {
        let s = session();
        s.set_touch_panel_open(true);
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        s.touch_move(1, at(115.0, 100.0, 10.0));
        assert!(!painting(&s));
        let out = s.touch_move(1, at(125.0, 100.0, 20.0));
        assert_eq!(out.first(), Some(&TouchCommand::PanelFades), "{out:?}");
        assert!(out.contains(&TouchCommand::Cursor { x: 125.0, y: 100.0 }), "{out:?}");
        assert!(painting(&s));
        // the panel goes only once
        assert!(!s.touch_move(1, at(130.0, 100.0, 30.0)).contains(&TouchCommand::PanelFades));
        let out = s.touch_up(1, at(140.0, 100.0, 40.0));
        assert!(out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        assert!(!out.contains(&TouchCommand::PanelTapped), "{out:?}");
    }

    /// Painting with a finger on, each pinch begins with one finger down a moment before the other
    /// (here 20 to 120 ms, moving as it lands): the brush's outline (Brush cursor shown while
    /// painting) flashed under that first finger each time the tester zoomed. The outline shows
    /// only once a finger has painted alone for 150 ms, as a lone finger's stroke still shows it;
    /// the stroke itself still says where it paints at once (the desktop paints by it).
    #[test]
    fn a_pinch_s_first_finger_never_flashes_the_brush_outline() {
        for second_ms in [20.0, 60.0, 120.0] {
            let s = session();
            let mut shown = false;
            let mut seen = |s: &CanvasSession, out: Vec<TouchCommand>| {
                shown |= out.iter().any(|c| matches!(c, TouchCommand::Cursor { .. })) && s.painting_outline_shows();
            };
            let out = s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
            assert!(out.iter().any(|c| matches!(c, TouchCommand::Cursor { .. })), "it paints at once: {out:?}");
            seen(&s, out);
            let mut ms = 8.0;
            while ms < second_ms {
                let out = s.touch_move(1, at(100.0 - ms as f32 * 0.2, 100.0, ms));
                seen(&s, out);
                ms += 8.0;
            }
            let out = s.touch_down(2, PointerKind::Finger, at(200.0, 100.0, second_ms));
            seen(&s, out);
            for k in 1..=20 {
                let t = second_ms + 8.0 * f64::from(k);
                let out = s.touch_move(1, at(90.0 - 3.0 * k as f32, 100.0, t));
                seen(&s, out);
                let out = s.touch_move(2, at(200.0 + 3.0 * k as f32, 100.0, t));
                seen(&s, out);
            }
            s.touch_up(1, at(30.0, 100.0, 400.0));
            s.touch_up(2, at(260.0, 100.0, 400.0));
            assert!(!shown, "second finger at {second_ms} ms");
        }
        // a lone finger's stroke shows it once it has painted alone that long
        let s = session();
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        assert!(!s.painting_outline_shows());
        let first = (1..=30).map(|k| 8.0 * f64::from(k)).find(|&t| {
            s.touch_move(1, at(100.0 + t as f32 * 0.5, 100.0, t));
            s.painting_outline_shows()
        });
        assert_eq!(first, Some(152.0));
        // a pen's and a mouse's show at once
        for kind in [PointerKind::Stylus, PointerKind::Mouse] {
            let s = session();
            let out = s.touch_down(1, kind, at(100.0, 100.0, 0.0));
            assert!(out.contains(&TouchCommand::Cursor { x: 100.0, y: 100.0 }), "{kind:?}: {out:?}");
            assert!(s.painting_outline_shows(), "{kind:?}");
        }
    }

    /// Automatic Full Screen follows the strokes laid: a pen's from its start, a finger's once it
    /// has painted alone for 150 ms (none while it may yet be a pinch's first), none once lifted.
    #[test]
    fn a_stroke_is_laid_from_a_pens_start_and_a_lone_fingers_150_ms() {
        let s = session();
        assert!(!s.laying_stroke());
        s.touch_down(1, PointerKind::Stylus, at(100.0, 100.0, 0.0));
        assert!(s.laying_stroke());
        s.touch_move(1, at(140.0, 100.0, 16.0));
        assert!(s.laying_stroke());
        s.touch_up(1, at(150.0, 100.0, 32.0));
        assert!(!s.laying_stroke());
        let s = session();
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 1000.0));
        assert!(!s.laying_stroke());
        let first = (1..=30).map(|k| 8.0 * f64::from(k)).find(|&t| {
            s.touch_move(1, at(100.0 + t as f32 * 0.5, 100.0, 1000.0 + t));
            s.laying_stroke()
        });
        assert_eq!(first, Some(152.0));
        s.touch_up(1, at(250.0, 100.0, 1300.0));
        assert!(!s.laying_stroke());
    }

    #[test]
    fn a_finger_held_still_with_a_panel_open_picks_and_leaves_the_panel() {
        let s = session();
        s.set_touch_panel_open(true);
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        assert_eq!(s.touch_deadline(), Some(400.0));
        let out = s.touch_tick(400.0);
        assert!(out.contains(&TouchCommand::Pick { x: 100.0, y: 100.0 }), "{out:?}");
        assert!(!out.contains(&TouchCommand::PanelFades), "{out:?}");
        assert!(!painting(&s));
        let out = s.touch_up(1, at(100.0, 100.0, 500.0));
        assert!(out.contains(&TouchCommand::PickDone), "{out:?}");
        assert!(!out.contains(&TouchCommand::PanelTapped), "{out:?}");
    }

    #[test]
    fn fingers_with_a_panel_open_move_the_canvas_and_leave_the_panel() {
        let s = session();
        s.set_touch_panel_open(true);
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        s.touch_down(2, PointerKind::Finger, at(300.0, 100.0, 10.0));
        let mut out = s.touch_move(2, at(340.0, 100.0, 30.0));
        assert!(out.contains(&TouchCommand::ViewMoved), "{out:?}");
        out.extend(s.touch_up(2, at(340.0, 100.0, 60.0)));
        out.extend(s.touch_up(1, at(100.0, 100.0, 70.0)));
        assert!(!out.contains(&TouchCommand::PanelFades) && !out.contains(&TouchCommand::PanelTapped), "{out:?}");
        assert!(!painting(&s));
    }

    #[test]
    fn a_pen_waiting_for_a_panel_draws_on_past_a_finger_landing() {
        let s = session();
        s.set_touch_panel_open(true);
        s.touch_down(1, PointerKind::Stylus, at(100.0, 100.0, 0.0));
        s.touch_down(2, PointerKind::Finger, at(300.0, 100.0, 10.0));
        let out = s.touch_move(1, at(130.0, 100.0, 20.0));
        assert_eq!(out.first(), Some(&TouchCommand::PanelFades), "{out:?}");
        assert!(painting(&s));
        s.touch_cancel();
        // and a pen landing on a finger waiting takes over from it, waiting in its turn
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 100.0));
        s.touch_down(2, PointerKind::Stylus, at(300.0, 100.0, 110.0));
        let out = s.touch_up(2, at(300.0, 100.0, 130.0));
        assert!(out.contains(&TouchCommand::PanelTapped), "{out:?}");
    }

    #[test]
    fn with_finger_painting_off_fingers_only_move_the_canvas() {
        let s = session();
        let settings = TouchSettings { finger_paint: false, one_finger_pan: true, ..TouchSettings::default() };
        s.set_touch_settings(TouchSettings { undo_taps: false, ..settings });
        // one finger
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        assert!(!painting(&s));
        assert!(s.touch_move(1, at(200.0, 100.0, 20.0)).contains(&TouchCommand::ViewMoved));
        assert!(!painting(&s));
        assert!(!s.touch_up(1, at(200.0, 100.0, 40.0)).contains(&TouchCommand::StrokeEnded));
        // two, one after the other and both at once
        for (gap, ms) in [(30.0, 1000.0), (0.0, 2000.0)] {
            s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, ms));
            s.touch_down(2, PointerKind::Finger, at(300.0, 100.0, ms + gap));
            assert!(!painting(&s));
            let moved = s.touch_move(2, at(340.0, 100.0, ms + 60.0));
            assert!(moved.contains(&TouchCommand::ViewMoved), "{moved:?}");
            assert!(!painting(&s));
            let mut out = s.touch_up(2, at(340.0, 100.0, ms + 80.0));
            out.extend(s.touch_up(1, at(100.0, 100.0, ms + 90.0)));
            assert!(!out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        }
    }

    #[test]
    fn a_mouse_following_touch_does_what_a_finger_does_and_is_never_a_resting_hand() {
        let s = session();
        let off = TouchSettings { finger_paint: false, one_finger_pan: true, ..TouchSettings::default() };
        // a tablet's: with painting with a finger off, the mouse moves the canvas as a finger does
        s.set_touch_settings(TouchSettings { pointer_follows_touch: true, ..off.clone() });
        s.touch_down(1, PointerKind::Mouse, at(100.0, 100.0, 0.0));
        assert!(!painting(&s));
        assert!(s.touch_move(1, at(200.0, 100.0, 20.0)).contains(&TouchCommand::ViewMoved));
        assert!(!s.touch_up(1, at(200.0, 100.0, 40.0)).contains(&TouchCommand::StrokeEnded));
        // painting with a finger on, it paints, at full pressure, the pen just gone
        s.set_touch_settings(TouchSettings { pointer_follows_touch: true, ..TouchSettings::default() });
        s.touch_down(2, PointerKind::Stylus, vec![pressed(10.0, 10.0, 0.5, 100.0)]);
        s.touch_up(2, vec![pressed(10.0, 10.0, 0.5, 120.0)]);
        s.touch_down(1, PointerKind::Mouse, at(100.0, 100.0, 150.0));
        assert!(painting(&s), "a mouse is no hand resting by the pen");
        s.touch_move(1, at(160.0, 100.0, 170.0));
        assert!(s.touch_up(1, at(160.0, 100.0, 190.0)).contains(&TouchCommand::StrokeEnded));
        // a desktop's: it paints as the pen does, whatever a finger does
        s.set_touch_settings(off);
        s.touch_down(1, PointerKind::Mouse, at(100.0, 100.0, 1000.0));
        assert!(painting(&s));
        s.touch_move(1, at(160.0, 100.0, 1020.0));
        assert!(s.touch_up(1, at(160.0, 100.0, 1040.0)).contains(&TouchCommand::StrokeEnded));
    }

    #[test]
    fn a_pointer_the_platform_takes_back_makes_no_tap_and_no_stroke() {
        let s = session();
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        s.touch_down(2, PointerKind::Finger, at(300.0, 100.0, 10.0));
        s.touch_cancel_one(2);
        let out = s.touch_up(1, at(100.0, 100.0, 110.0));
        assert!(!out.contains(&TouchCommand::Undo), "{out:?}");
        // a finger stroke taken back ends without being kept
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 1000.0));
        s.touch_move(1, at(140.0, 100.0, 1020.0));
        let out = s.touch_cancel_one(1);
        assert!(!out.contains(&TouchCommand::StrokeEnded), "{out:?}");
    }

    #[test]
    fn the_pen_button_switches_to_the_eraser_and_back_unless_set_otherwise() {
        let s = session();
        s.set_tool(ToolKind::Smudge);
        assert_eq!(s.touch_pen_button(false, 10.0, 10.0), vec![TouchCommand::ToolChanged]);
        assert_eq!(s.info().tool, ToolKind::Erase);
        // letting go leaves it: the next press goes back
        assert!(!s.touch_pen_button_up(false));
        assert_eq!(s.info().tool, ToolKind::Erase);
        s.touch_pen_button(false, 10.0, 10.0);
        assert!(!s.touch_pen_button_up(false));
        assert_eq!(s.info().tool, ToolKind::Smudge);
        // the second button, set to nothing, does nothing
        assert!(s.touch_pen_button(true, 10.0, 10.0).is_empty());
        assert_eq!(s.info().tool, ToolKind::Smudge);
        // set to the quick menu, the first opens it where the pen is, the tool left alone
        s.set_touch_settings(TouchSettings { pen_button: Some(GestureAction::QuickMenu), ..TouchSettings::default() });
        assert_eq!(s.touch_pen_button(false, 30.0, 40.0), vec![TouchCommand::QuickMenu { x: 30.0, y: 40.0 }]);
        assert_eq!(s.info().tool, ToolKind::Smudge);
        // set to the eyedropper, the next touch picks
        s.set_touch_settings(TouchSettings {
            pen_second_button: Some(GestureAction::Eyedropper),
            ..TouchSettings::default()
        });
        s.touch_pen_button(true, 0.0, 0.0);
        assert!(s.pick_next());
    }

    #[test]
    fn a_pen_button_set_to_undo_in_pen_buttons_undoes_and_the_other_still_swaps_the_eraser() {
        // one button swapping brush and eraser, the other undoing, as a pen with two buttons is
        // often set up: press, let go, press, hovering and touching
        let s = session();
        s.set_tool(ToolKind::Paint);
        s.set_touch_settings(TouchSettings {
            pen_second_button_does: Some(crate::QuickAction::Undo),
            ..TouchSettings::default()
        });
        for _ in 0..3 {
            assert_eq!(s.touch_pen_button(true, 10.0, 10.0), vec![TouchCommand::Undo]);
            assert!(!s.touch_pen_button_up(true));
        }
        assert_eq!(s.info().tool, ToolKind::Paint);
        assert_eq!(s.touch_pen_button(false, 10.0, 10.0), vec![TouchCommand::ToolChanged]);
        assert_eq!(s.info().tool, ToolKind::Erase);
        assert_eq!(s.touch_pen_button(true, 10.0, 10.0), vec![TouchCommand::Undo]);
        assert_eq!(s.info().tool, ToolKind::Erase);
        // set in Pen buttons, the button does that whatever else Gesture controls say: redo, no
        // action, or another of the QuickMenu's actions for the app, where the pen is; held to
        // erase there too, it erases while held and does its action when pressed (#432)
        s.set_touch_settings(TouchSettings {
            pen_button: Some(GestureAction::Erase),
            pen_button_does: Some(crate::QuickAction::Redo),
            pen_second_button: Some(GestureAction::QuickMenu),
            pen_second_button_does: Some(crate::QuickAction::None),
            ..TouchSettings::default()
        });
        assert!(s.touch_pen_button(false, 10.0, 10.0).is_empty());
        assert!(s.touch_pen_button_up(false));
        assert_eq!(s.touch_tick(0.0), vec![TouchCommand::Redo]);
        assert_eq!(s.info().tool, ToolKind::Erase);
        assert!(s.touch_pen_button(true, 10.0, 10.0).is_empty());
        s.set_touch_settings(TouchSettings {
            pen_button_does: Some(crate::QuickAction::NewLayer),
            ..TouchSettings::default()
        });
        assert_eq!(
            s.touch_pen_button(false, 30.0, 40.0),
            vec![TouchCommand::Run { action: crate::QuickAction::NewLayer, x: 30.0, y: 40.0 }]
        );
        // a pen that double-taps in place of a button: as the first
        s.set_touch_settings(TouchSettings {
            pen_button_does: Some(crate::QuickAction::Undo),
            ..TouchSettings::default()
        });
        assert_eq!(s.touch_pen_double_tap(PenPreferred::SwitchEraser, 5.0, 5.0), vec![TouchCommand::Undo]);
        assert_eq!(s.info().tool, ToolKind::Erase);
    }

    #[test]
    fn a_pen_button_set_to_a_plugin_s_action_runs_it_where_the_pen_is_before_anything_else() {
        let s = session();
        s.set_tool(ToolKind::Paint);
        let key = "org.example.palette.open".to_owned();
        s.set_touch_settings(TouchSettings {
            pen_button: Some(GestureAction::Erase),
            pen_button_does: Some(crate::QuickAction::Undo),
            pen_second_button_runs: Some(key.clone()),
            ..TouchSettings::default()
        });
        assert_eq!(
            s.touch_pen_button(true, 30.0, 40.0),
            vec![TouchCommand::RunPlugin { key: key.clone(), x: 30.0, y: 40.0 }]
        );
        assert!(!s.touch_pen_button_up(true), "not held to erase");
        assert_eq!(s.info().tool, ToolKind::Paint);
        // the other button as Pen buttons set it (held to erase too: a press does it as it is let go)
        assert!(s.touch_pen_button(false, 30.0, 40.0).is_empty());
        assert!(s.touch_pen_button_up(false));
        assert_eq!(s.touch_tick(0.0), vec![TouchCommand::Undo]);
        // the first set to it, a pen's double-tap runs it too
        s.set_touch_settings(TouchSettings {
            pen_button_does: Some(crate::QuickAction::Undo),
            pen_button_runs: Some(key.clone()),
            ..TouchSettings::default()
        });
        assert_eq!(
            s.touch_pen_button(false, 5.0, 6.0),
            vec![TouchCommand::RunPlugin { key: key.clone(), x: 5.0, y: 6.0 }]
        );
        assert_eq!(
            s.touch_pen_double_tap(PenPreferred::SwitchEraser, 7.0, 8.0),
            vec![TouchCommand::RunPlugin { key, x: 7.0, y: 8.0 }]
        );
        assert_eq!(s.info().tool, ToolKind::Paint);
    }

    #[test]
    fn two_fingers_held_still_keep_undoing() {
        let s = session();
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        s.touch_down(2, PointerKind::Finger, at(300.0, 100.0, 10.0));
        assert_eq!(s.touch_deadline(), Some(660.0));
        assert_eq!(s.touch_tick(660.0), vec![TouchCommand::Undo]);
        assert_eq!(s.touch_tick(780.0), vec![TouchCommand::Undo]);
    }

    /// A 400 x 300 canvas in an 800 x 600 window, shown `zoom` times as big as it fits.
    fn shown(zoom: f32) -> std::sync::Arc<CanvasSession> {
        let s = CanvasSession::new(400, 300);
        {
            let mut st = s.shared.lock();
            st.window_size = (800, 600);
            let mut view = st.fitted_view();
            view.gesture(Vec2::new(400.0, 300.0), Vec2::new(0.0, 0.0), zoom, 0.0);
            st.view = Some(view);
        }
        s
    }

    /// Two fingers 600 apart pinched at `speed` (their spread, a part of where it began, a
    /// second) for `ms` at 200 Hz, then held still for `still` before they lift: what the lifts
    /// gave.
    fn pinch(s: &CanvasSession, speed: f32, ms: f64, still: f64) -> Vec<TouchCommand> {
        s.touch_down(1, PointerKind::Finger, at(100.0, 300.0, 0.0));
        s.touch_down(2, PointerKind::Finger, at(700.0, 300.0, 0.0));
        let (mut t, mut half) = (0.0, 300.0);
        while t + 5.0 <= ms {
            t += 5.0;
            half = 300.0 * (1.0 + speed * t as f32 / 1000.0);
            s.touch_move(1, at(400.0 - half, 300.0, t));
            s.touch_move(2, at(400.0 + half, 300.0, t));
        }
        let mut out = s.touch_up(2, at(400.0 + half, 300.0, t + still));
        out.extend(s.touch_up(1, at(400.0 - half, 300.0, t + still + 8.0)));
        out
    }

    fn zoom(s: &CanvasSession) -> f32 {
        s.shared.lock().view.map_or(0.0, |v| v.zoom())
    }

    #[test]
    fn fingers_moving_in_one_event_never_show_a_spread_they_didn_t_have() {
        let s = shown(1.0);
        let before = zoom(&s);
        let (a, b) = ((200.0, 300.0), (400.0, 300.0));
        s.touch_down(1, PointerKind::Finger, at(a.0, a.1, 0.0));
        s.touch_down(2, PointerKind::Finger, at(b.0, b.1, 5.0));
        // panned: both go the same way, so the zoom never moves
        for i in 1..=20 {
            let (x, ms) = (i as f32 * 6.0, f64::from(i) * 8.0 + 400.0);
            let step = |id: u64, p: (f32, f32)| TouchMove { id, samples: at(p.0 + x, p.1, ms) };
            s.touch_moves(vec![step(1, a), step(2, b)]);
            assert!((zoom(&s) / before - 1.0).abs() < 1e-5, "{} at {i}", zoom(&s));
        }
        assert!(!s.touches().more_to_come);
        // an event's last pointer may be one no longer followed: the view still goes by the others
        let zoomed = zoom(&s);
        let step = |id: u64, x: f32, ms: f64| TouchMove { id, samples: at(x, 300.0, ms) };
        s.touch_moves(vec![step(1, 200.0, 700.0), step(2, 520.0, 700.0), step(9, 0.0, 700.0)]);
        assert!(zoom(&s) > zoomed * 1.1, "{} from {zoomed}", zoom(&s));
    }

    #[test]
    fn fingers_leave_the_view_as_it_is_until_they_have_gone_a_little_way() {
        let s = shown(1.0);
        let before = zoom(&s);
        let (a, b) = ((200.0, 300.0), (400.0, 300.0));
        s.touch_down(1, PointerKind::Finger, at(a.0, a.1, 0.0));
        s.touch_down(2, PointerKind::Finger, at(b.0, b.1, 5.0));
        // as measured: each 4 out leaves it, each 6 moves it
        s.touch_move(1, at(a.0 - 4.0, a.1, 400.0));
        s.touch_move(2, at(b.0 + 4.0, b.1, 405.0));
        assert_eq!(zoom(&s), before);
        s.touch_move(1, at(a.0 - 6.0, a.1, 450.0));
        s.touch_move(2, at(b.0 + 6.0, b.1, 455.0));
        // on from there, so with no jump: only what came after the first step past it
        let started = zoom(&s);
        assert!(started >= before && started < before * 1.02, "{started} from {before}");
        s.touch_move(1, at(a.0 - 56.0, a.1, 500.0));
        s.touch_move(2, at(b.0 + 56.0, b.1, 505.0));
        assert!(zoom(&s) > started * 1.3, "{}", zoom(&s));
    }

    #[test]
    fn a_quick_pinch_in_fits_the_canvas() {
        let s = shown(1.0);
        let fitted = zoom(&s);
        let out = pinch(&s, -5.0, 120.0, 0.0);
        assert!(zoom(&s) < fitted * 0.5);
        assert!(out.contains(&TouchCommand::Fit), "{out:?}");
        // from fitted, a small flick in fits it again
        let s = shown(1.0);
        let out = pinch(&s, -6.9, 32.0, 0.0);
        assert!(out.contains(&TouchCommand::Fit), "{out:?}");
        // closing a little faster than 2.5 a second fits, a little slower doesn't
        assert!(pinch(&shown(1.0), -2.8, 150.0, 0.0).contains(&TouchCommand::Fit));
        assert!(!pinch(&shown(1.0), -2.2, 150.0, 0.0).contains(&TouchCommand::Fit));
    }

    /// A list with a plugin on the gesture lock's hook that locks part `part` of the view.
    fn locking(part: i32) -> std::sync::Arc<crate::hooks::Hooks> {
        let code = format!(
            r#"(module (func (export "procraft_gesture_lock") (param i32) (result i32)
                (i32.eq (local.get 0) (i32.const {part}))))"#
        );
        let running = crate::plugin_run::Running::start(&wat::parse_str(code).unwrap(), &[]).unwrap();
        let hooks = std::sync::Arc::new(crate::hooks::Hooks::default());
        hooks.put_on("org.example.lock".to_owned(), running, &[crate::plugin_run::Hook::GestureLock]);
        hooks
    }

    #[test]
    fn a_quick_pinch_in_zooms_as_any_pinch_while_a_plugin_keeps_the_fit() {
        let s = shown(1.0);
        s.shared.lock().hooks = Some(locking(crate::hooks::GESTURE_FIT));
        let fitted = zoom(&s);
        let out = pinch(&s, -5.0, 120.0, 0.0);
        assert!(!out.contains(&TouchCommand::Fit), "{out:?}");
        assert!(zoom(&s) < fitted * 0.5, "zoomed out as the fingers went: {} from {fitted}", zoom(&s));
        // from fitted, the small flick in that fits it leaves it as the fingers left it
        let s = shown(1.0);
        s.shared.lock().hooks = Some(locking(crate::hooks::GESTURE_FIT));
        assert!(!pinch(&s, -6.9, 32.0, 0.0).contains(&TouchCommand::Fit));
        // a plugin keeping the turn alone leaves the fit as it is, and one on no part neither
        for part in [crate::hooks::GESTURE_TURN, 7] {
            let s = shown(1.0);
            s.shared.lock().hooks = Some(locking(part));
            assert!(pinch(&s, -5.0, 120.0, 0.0).contains(&TouchCommand::Fit), "{part}");
        }
        // asked as the fingers land, so a gesture under way goes on as it started
        let hooks = locking(crate::hooks::GESTURE_FIT);
        let t = std::time::Instant::now();
        for _ in 0..1000 {
            assert!(hooks.gesture_lock(crate::hooks::GESTURE_FIT));
        }
        let asked = t.elapsed() / 1000;
        println!("the fit's lock asked in {asked:?} as a finger lands");
        assert!(asked < std::time::Duration::from_micros(200), "{asked:?}");
    }

    #[test]
    fn a_pinch_that_stops_before_lifting_doesn_t_fit() {
        // however quick and far it went, fingers still as they lift aren't a flick
        for (speed, ms, still) in [(-5.0, 100.0, 60.0), (-3.3, 150.0, 45.0)] {
            let out = pinch(&shown(1.0), speed, ms, still);
            assert!(!out.contains(&TouchCommand::Fit), "{speed}: {out:?}");
        }
        // and a slow zoom out to well under the fit never is
        for (speed, ms) in [(-1.5, 300.0), (-1.0, 450.0), (-0.6, 800.0)] {
            let out = pinch(&shown(1.0), speed, ms, 0.0);
            assert!(!out.contains(&TouchCommand::Fit), "{speed}: {out:?}");
        }
    }

    /// The view turned by `deg` about the window's middle.
    fn turned(s: &CanvasSession, deg: f32) {
        let mut st = s.shared.lock();
        if let Some(v) = st.view.as_mut() {
            v.gesture(Vec2::new(400.0, 300.0), Vec2::ZERO, 1.0, deg.to_radians());
        }
    }

    /// Two fingers 400 apart, about (400, 300), turned by `deg` over 200 ms and moved by `shift`,
    /// held still a moment and lifted (or taken back, if `cancel`): what came of it.
    fn two_fingers(s: &CanvasSession, deg: f32, shift: f32, cancel: bool) -> Vec<TouchCommand> {
        let end = |a: f32, side: f32, x: f32| (400.0 + x + side * 200.0 * a.cos(), 300.0 + side * 200.0 * a.sin());
        let mut out = s.touch_down(1, PointerKind::Finger, at(200.0, 300.0, 0.0));
        out.extend(s.touch_down(2, PointerKind::Finger, at(600.0, 300.0, 0.0)));
        let (mut a, mut b) = ((200.0, 300.0), (600.0, 300.0));
        for i in 1..=20 {
            let (k, ms) = (i as f32 / 20.0, f64::from(i) * 10.0);
            let angle = (deg * k).to_radians();
            (a, b) = (end(angle, -1.0, shift * k), end(angle, 1.0, shift * k));
            out.extend(s.touch_move(1, at(a.0, a.1, ms)));
            out.extend(s.touch_move(2, at(b.0, b.1, ms)));
        }
        if cancel {
            out.extend(s.touch_cancel());
            return out;
        }
        out.extend(s.touch_up(2, at(b.0, b.1, 400.0)));
        out.extend(s.touch_up(1, at(a.0, a.1, 410.0)));
        out
    }

    /// The view's turn once it has settled, degrees.
    fn settled(s: &CanvasSession) -> f32 {
        let mut st = s.shared.lock();
        st.view = st.view_motion.take().map(|m| m.to).or(st.view);
        st.view.map_or(f32::NAN, |v| v.rotation().to_degrees())
    }

    #[test]
    fn a_canvas_let_go_near_a_right_angle_turns_onto_it() {
        // turned a little by the fingers themselves: straight again
        let s = shown(1.0);
        let out = two_fingers(&s, 4.5, 0.0, false);
        assert!(out.contains(&TouchCommand::ViewSettles), "{out:?}");
        assert!(settled(&s).abs() < 1e-3, "{}", settled(&s));
        // left near a right angle, and only moved this time: onto it, either side
        for (from, onto) in [(3.0, 0.0), (-4.0, 0.0), (87.0, 90.0), (-93.0, -90.0), (182.0, 180.0)] {
            let s = shown(2.0);
            turned(&s, from);
            let middle = s.shared.lock().view.and_then(|v| v.screen_to_canvas(Vec2::new(400.0, 300.0))).unwrap();
            let out = two_fingers(&s, 0.0, 60.0, false);
            assert!(out.contains(&TouchCommand::ViewSettles), "{from}: {out:?}");
            // about the middle of the window, slowing to a stop along a quarter sine, quickly
            let m = s.shared.lock().view_motion.unwrap();
            let crate::ViewCurve::Turn { seconds, about } = m.curve else { panic!("{from}") };
            assert!((0.134..0.2).contains(&seconds), "{from}: {seconds}");
            let kept = m.from.to_screen().apply(about);
            for along in [0.3, 0.7] {
                let mid = procraft_engine::view::View::between(&m.from, &m.to, about, along);
                assert!(mid.to_screen().apply(about).distance(kept) < 1e-2, "{from}");
            }
            assert!(about.distance(middle) > 1.0, "{from}: the fingers moved it");
            let off = (settled(&s) - onto + 180.0).rem_euclid(360.0) - 180.0;
            assert!(off.abs() < 1e-3, "{from}: {}", settled(&s));
        }
        // farther from one, it stays as it is
        let s = shown(1.0);
        turned(&s, 20.0);
        let out = two_fingers(&s, 0.0, 60.0, false);
        assert!(!out.contains(&TouchCommand::ViewSettles), "{out:?}");
        assert!((settled(&s) - 20.0).abs() < 1e-3, "{}", settled(&s));
    }

    #[test]
    fn a_canvas_taken_back_tapped_or_fitted_doesn_t_turn_onto_a_right_angle() {
        // the platform took the fingers back
        let s = shown(1.0);
        turned(&s, 3.0);
        let out = two_fingers(&s, 0.0, 60.0, true);
        assert!(!out.contains(&TouchCommand::ViewSettles), "{out:?}");
        assert!((settled(&s) - 3.0).abs() < 1e-3);
        // two fingers tapped: undo, the canvas left alone
        s.touch_down(1, PointerKind::Finger, at(200.0, 300.0, 1000.0));
        s.touch_down(2, PointerKind::Finger, at(600.0, 300.0, 1000.0));
        let mut out = s.touch_up(2, at(600.0, 300.0, 1080.0));
        out.extend(s.touch_up(1, at(200.0, 300.0, 1090.0)));
        assert!(out.contains(&TouchCommand::Undo) && !out.contains(&TouchCommand::ViewSettles), "{out:?}");
        assert!((settled(&s) - 3.0).abs() < 1e-3);
        // a quick pinch in fits it, straight, with no turn of its own
        let s = shown(1.0);
        turned(&s, 3.0);
        let out = pinch(&s, -5.0, 120.0, 0.0);
        assert!(out.contains(&TouchCommand::Fit) && !out.contains(&TouchCommand::ViewSettles), "{out:?}");
        // with less motion asked for, it is there at once
        let s = shown(1.0);
        s.set_reduce_motion(true);
        turned(&s, 3.0);
        two_fingers(&s, 0.0, 60.0, false);
        let m = s.shared.lock().view_motion.unwrap();
        assert!(matches!(m.curve, crate::ViewCurve::Turn { seconds, .. } if seconds == 0.01));
    }

    #[test]
    fn a_flick_that_leaves_the_canvas_bigger_than_it_fits_doesn_t_fit() {
        let s = shown(3.0);
        let fitted = zoom(&shown(1.0));
        let out = pinch(&s, -6.9, 70.0, 0.0);
        assert!(zoom(&s) > fitted * 1.3, "{} {fitted}", zoom(&s));
        assert!(!out.contains(&TouchCommand::Fit), "{out:?}");
    }

    #[test]
    fn in_the_guide_editor_a_touch_drags_a_handle_and_fingers_only_move_the_view() {
        let s = shown(1.0);
        let fitted = zoom(&s);
        // fitting keeps clear of the interface on the canvas; the editor's fills the window
        s.set_fit_insets(0.0, 100.0, 0.0, 100.0);
        s.set_guide_on(true);
        s.guide_edit_begin();
        {
            // where it is moving to: the canvas fitted in the middle 0.6 of the window
            let mut st = s.shared.lock();
            st.view = st.view_motion.take().map(|m| m.to).or(st.view);
        }
        assert!((zoom(&s) / fitted - 0.6).abs() < 1e-4, "{} {fitted}", zoom(&s));
        s.set_touch_guide_editing(true);
        // the centre (the canvas's middle, the window's) dragged
        let out = s.touch_down(1, PointerKind::Finger, at(400.0, 300.0, 0.0));
        assert!(out.contains(&TouchCommand::GuideTouched), "{out:?}");
        let out = s.touch_move(1, at(450.0, 290.0, 16.0));
        assert!(out.contains(&TouchCommand::GuideChanged), "{out:?}");
        s.touch_up(1, at(450.0, 290.0, 32.0));
        let centre = s.guide().centre;
        assert!((centre[0] - 450.0).abs() < 1e-3 && (centre[1] - 290.0).abs() < 1e-3, "{centre:?}");
        // a touch away from the handles takes nothing, and paints nothing
        s.touch_down(1, PointerKind::Finger, at(200.0, 200.0, 100.0));
        let out = s.touch_move(1, at(260.0, 230.0, 116.0));
        assert!(!out.contains(&TouchCommand::GuideChanged), "{out:?}");
        s.touch_up(1, at(260.0, 230.0, 132.0));
        assert!(s.shared.lock().stroke.is_none());
        assert_eq!(s.guide().centre, centre);
        // two fingers held still don't undo again and again, nor tapped once
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 1000.0));
        s.touch_down(2, PointerKind::Finger, at(300.0, 100.0, 1010.0));
        assert_eq!(s.touch_deadline(), None);
        let mut out = s.touch_up(2, at(300.0, 100.0, 1080.0));
        out.extend(s.touch_up(1, at(100.0, 100.0, 1090.0)));
        assert!(!out.contains(&TouchCommand::Undo), "{out:?}");
        // a slow pinch zooms the canvas out, and it stays so
        let before = zoom(&s);
        let out = pinch(&s, -1.0, 450.0, 0.0);
        assert!(zoom(&s) < before * 0.7, "{} from {before}", zoom(&s));
        assert!(!out.contains(&TouchCommand::Fit), "{out:?}");
        // a quick one fits it, to the whole window
        let out = pinch(&s, -5.0, 120.0, 0.0);
        assert!(out.contains(&TouchCommand::Fit), "{out:?}");
        s.fit_view();
        assert!((zoom(&s) - fitted).abs() < 1e-4, "{} {fitted}", zoom(&s));
        // closed, the canvas fits clear of the interface again
        s.set_touch_guide_editing(false);
        s.guide_edit_end(true);
        s.fit_view();
        assert!(zoom(&s) < fitted * 0.9, "{} {fitted}", zoom(&s));
    }

    #[test]
    fn in_crop_a_touch_drags_the_frame_and_two_fingers_move_the_canvas_with_the_frame_on_it() {
        let s = shown(1.0);
        s.crop_begin();
        {
            let mut st = s.shared.lock();
            st.view = st.view_motion.take().map(|m| m.to).or(st.view);
        }
        s.set_touch_cropping(true);
        let frame = |s: &CanvasSession| {
            let c = s.crop_shown().unwrap();
            (c.x, c.y, c.width, c.height)
        };
        assert_eq!(frame(&s), (0.0, 0.0, 400.0, 300.0));
        // the frame's right side's middle, in the window
        let c = s.crop_shown().unwrap().corners;
        let (rx, ry) = ((c[2] + c[4]) / 2.0, (c[3] + c[5]) / 2.0);
        // dragged in: narrower, kept as it lifts, nothing painted
        let out = s.touch_down(1, PointerKind::Finger, at(rx, ry, 0.0));
        assert!(out.contains(&TouchCommand::CropChanged), "{out:?}");
        let out = s.touch_move(1, at(rx - 60.0, ry, 16.0));
        assert!(out.contains(&TouchCommand::CropChanged), "{out:?}");
        let narrower = frame(&s);
        assert!(narrower.2 < 360.0, "{narrower:?}");
        let out = s.touch_up(1, at(rx - 60.0, ry, 32.0));
        assert!(out.contains(&TouchCommand::CropChanged), "{out:?}");
        assert_eq!(frame(&s), narrower);
        assert!(s.shared.lock().stroke.is_none());
        // a second finger puts the frame back where the first found it, and the two move the
        // canvas with the frame on it
        let before = s.crop_shown().unwrap().corners;
        s.touch_down(1, PointerKind::Finger, at(rx - 60.0, ry, 100.0));
        s.touch_move(1, at(rx - 120.0, ry, 116.0));
        assert!(frame(&s).2 < narrower.2);
        let out = s.touch_down(2, PointerKind::Finger, at(200.0, 300.0, 120.0));
        assert!(out.contains(&TouchCommand::CropChanged), "{out:?}");
        assert_eq!(frame(&s), narrower, "taken back");
        for i in 1..=10 {
            let (x, ms) = (i as f32 * 5.0, 120.0 + f64::from(i) * 8.0);
            s.touch_move(1, at(rx - 120.0 + x, ry, ms));
            s.touch_move(2, at(200.0 + x, 300.0, ms));
        }
        s.touch_up(2, at(250.0, 300.0, 300.0));
        s.touch_up(1, at(rx - 70.0, ry, 308.0));
        assert_eq!(frame(&s), narrower, "the frame stays on the canvas");
        let after = s.crop_shown().unwrap().corners;
        assert!(after[0] - before[0] > 30.0 && (after[1] - before[1]).abs() < 5.0, "{before:?} {after:?}");
        // two fingers tapped undo nothing; a quick pinch in doesn't fit the canvas
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 1000.0));
        s.touch_down(2, PointerKind::Finger, at(300.0, 100.0, 1010.0));
        let mut out = s.touch_up(2, at(300.0, 100.0, 1080.0));
        out.extend(s.touch_up(1, at(100.0, 100.0, 1090.0)));
        assert!(!out.contains(&TouchCommand::Undo), "{out:?}");
        let out = pinch(&s, -5.0, 120.0, 0.0);
        assert!(!out.contains(&TouchCommand::Fit), "{out:?}");
        assert_eq!(frame(&s), narrower);
        // closed: a touch paints again
        s.set_touch_cropping(false);
        s.crop_end(false);
        let out = s.touch_down(1, PointerKind::Finger, at(400.0, 300.0, 5000.0));
        assert!(!out.contains(&TouchCommand::CropChanged), "{out:?}");
        s.touch_up(1, at(400.0, 300.0, 5016.0));
    }

    #[test]
    fn in_the_guide_editor_a_tap_adds_a_point_and_a_handle_tapped_shows_its_menu() {
        let s = shown(1.0);
        s.set_guide_on(true);
        s.set_guide_kind(crate::GuideType::Perspective);
        s.guide_edit_begin();
        {
            let mut st = s.shared.lock();
            st.view = st.view_motion.take().map(|m| m.to).or(st.view);
        }
        s.set_touch_guide_editing(true);
        let points = |s: &CanvasSession| s.guide().vanishing.len() / 2;
        // a pinch adds no point, not even where its first finger lands
        pinch(&s, -1.0, 200.0, 0.0);
        assert_eq!(points(&s), 0);
        // each touch a second after the last
        let clock = std::cell::Cell::new(1000.0);
        let next = || {
            clock.set(clock.get() + 1000.0);
            clock.get()
        };
        let tap = |x: f32, y: f32, held: f64| {
            let ms = next();
            let mut out = s.touch_down(1, PointerKind::Finger, at(x, y, ms));
            out.extend(s.touch_up(1, at(x, y, ms + held)));
            out
        };
        // a touch held longer than a tap, or dragged, adds none either
        tap(200.0, 300.0, 600.0);
        assert_eq!(points(&s), 0);
        let ms = next();
        s.touch_down(1, PointerKind::Finger, at(200.0, 300.0, ms));
        assert_eq!(points(&s), 0);
        s.touch_move(1, at(260.0, 300.0, ms + 16.0));
        s.touch_up(1, at(260.0, 300.0, ms + 32.0));
        assert_eq!(points(&s), 0);
        // a tap adds one where it lands, up to three
        let out = tap(200.0, 300.0, 50.0);
        assert!(out.contains(&TouchCommand::GuideChanged), "{out:?}");
        assert_eq!(points(&s), 1);
        let v = s.guide().vanishing;
        assert!((v[0] - 200.0).abs() < 1e-2 && (v[1] - 300.0).abs() < 1e-2, "{v:?}");
        tap(600.0, 300.0, 50.0);
        tap(400.0, 100.0, 50.0);
        assert_eq!(points(&s), 3);
        let out = tap(400.0, 500.0, 50.0);
        assert_eq!(points(&s), 3);
        assert!(!out.contains(&TouchCommand::GuideChanged), "{out:?}");
        // a tap on a point shows its menu, there, and adds nothing
        let out = tap(604.0, 303.0, 50.0);
        assert_eq!(points(&s), 3);
        let menu = out.iter().find_map(|c| match c {
            TouchCommand::GuideNodeTapped { point, x, y } => Some((*point, *x, *y)),
            _ => None,
        });
        assert!(
            matches!(menu, Some((Some(1), x, y)) if (x - 600.0).abs() < 1e-2 && (y - 300.0).abs() < 1e-2),
            "{out:?}"
        );
        // a touch on it wobbling a little leaves it; dragged, it follows
        let ms = next();
        s.touch_down(1, PointerKind::Finger, at(600.0, 300.0, ms));
        s.touch_move(1, at(605.0, 302.0, ms + 16.0));
        let still = s.guide().vanishing;
        assert!((still[2] - 600.0).abs() < 1e-2 && (still[3] - 300.0).abs() < 1e-2, "{still:?}");
        let out = s.touch_move(1, at(700.0, 320.0, ms + 32.0));
        assert!(out.contains(&TouchCommand::GuideChanged), "{out:?}");
        let out = s.touch_up(1, at(700.0, 320.0, ms + 48.0));
        assert!(!out.iter().any(|c| matches!(c, TouchCommand::GuideNodeTapped { .. })), "{out:?}");
        let v = s.guide().vanishing;
        assert!((v[2] - 700.0).abs() < 1e-2 && (v[3] - 320.0).abs() < 1e-2, "{v:?}");
        // far off the canvas too
        let ms = next();
        s.touch_down(1, PointerKind::Finger, at(700.0, 320.0, ms));
        s.touch_move(1, at(790.0, 590.0, ms + 16.0));
        s.touch_up(1, at(790.0, 590.0, ms + 32.0));
        let far = s.guide().vanishing;
        assert!((far[2] - 790.0).abs() < 1e-2 && (far[3] - 590.0).abs() < 1e-2, "{far:?}");
        // Delete takes it away, and the others stay
        assert_eq!(s.remove_vanishing_point(1).vanishing, [v[0], v[1], v[4], v[5]]);
        // the other kinds: the centre tapped offers Reset, the turn handle nothing
        s.set_guide_kind(crate::GuideType::Grid);
        s.move_guide_centre(300.0, 250.0);
        s.turn_guide(400.0, 100.0);
        let g = s.guide();
        let out = tap(g.centre[0] + 3.0, g.centre[1], 50.0);
        assert!(out.iter().any(|c| matches!(c, TouchCommand::GuideNodeTapped { point: None, .. })), "{out:?}");
        let out = tap(g.handle[0], g.handle[1], 50.0);
        assert!(!out.iter().any(|c| matches!(c, TouchCommand::GuideNodeTapped { .. })), "{out:?}");
        assert_eq!(s.guide().centre, g.centre);
        // Reset: back in the middle of the canvas (where the pinch left it), upright
        let back = s.reset_guide_place();
        assert!((back.centre[0] - 400.0).abs() < 1.0 && (back.centre[1] - 300.0).abs() < 1.0, "{back:?}");
        assert!((back.handle[0] - back.centre[0]).abs() < 1e-2 && back.handle[1] < back.centre[1], "{back:?}");
        // and a tap elsewhere adds nothing to them
        tap(100.0, 100.0, 50.0);
        assert_eq!(s.guide().centre, back.centre);
        s.set_touch_guide_editing(false);
        s.guide_edit_end(true);
    }

    #[test]
    fn a_finger_held_still_picks_a_colour() {
        let s = session();
        s.touch_down(1, PointerKind::Finger, at(200.0, 200.0, 0.0));
        let out = s.touch_tick(399.0);
        assert!(!out.iter().any(|c| matches!(c, TouchCommand::Pick { .. })));
        let out = s.touch_tick(400.0);
        assert!(out.contains(&TouchCommand::Pick { x: 200.0, y: 200.0 }), "{out:?}");
        let out = s.touch_move(1, at(210.0, 200.0, 450.0));
        assert!(out.contains(&TouchCommand::Pick { x: 210.0, y: 200.0 }));
        let out = s.touch_up(1, at(210.0, 200.0, 500.0));
        assert!(out.contains(&TouchCommand::PickDone));
    }

    /// A point `r` window pixels from (200, 200) round a circle, `turns` of the way round, at `ms`.
    fn round(r: f32, turns: f32, ms: f64) -> Vec<PenSample> {
        let a = turns * std::f32::consts::TAU;
        at(200.0 + r * a.cos(), 200.0 + r * a.sin(), ms)
    }

    /// The window pixels a point takes in `s` (as its touches take them).
    fn per_point(s: &CanvasSession) -> f32 {
        s.shared.lock().display_scale
    }

    /// A finger drawing small circles (2 points across, a turn every 200 ms, a sample every 8 ms)
    /// never stays within a still touch's 3 points long enough to hold, however near it stays to
    /// where it came down, and once it has gone 15 points all told it holds no more, kept still
    /// after for a second. Before, a finger anywhere within 24 points of where it came down picked
    /// a colour 400 ms after it came down, moving or not.
    #[test]
    fn a_finger_drawing_small_circles_picks_no_colour() {
        let s = session();
        let r = per_point(&s);
        s.touch_down(1, PointerKind::Finger, round(r, 0.0, 0.0));
        let mut out = Vec::new();
        let mut ms = 0.0;
        while ms < 1200.0 {
            ms += 8.0;
            out.extend(s.touch_move(1, round(r, (ms / 200.0) as f32, ms)));
            out.extend(s.touch_tick(ms));
        }
        // held still for a second after
        for k in 1..=10 {
            out.extend(s.touch_tick(ms + f64::from(k) * 100.0));
        }
        let picked = out.iter().find(|c| matches!(c, TouchCommand::Pick { .. }));
        assert!(picked.is_none(), "{picked:?}");
        assert!(s.touches().hold_due.is_none());
    }

    /// A finger held all but still holds: one creeping under 3 points in the 400 ms picks a colour
    /// then; one that went 3 points (and no more than 15 all told) waits 400 ms again from there.
    #[test]
    fn a_finger_s_hold_waits_again_each_time_it_goes_three_points() {
        let s = session();
        let pt = per_point(&s);
        s.touch_down(1, PointerKind::Finger, at(200.0, 200.0, 0.0));
        for k in 1..=4 {
            s.touch_move(1, at(200.0 + 0.6 * pt * k as f32, 200.0, f64::from(k) * 90.0));
        }
        assert!(!s.touch_tick(399.0).iter().any(|c| matches!(c, TouchCommand::Pick { .. })));
        assert!(s.touch_tick(400.0).iter().any(|c| matches!(c, TouchCommand::Pick { .. })));
        s.touch_up(1, at(200.0 + 2.4 * pt, 200.0, 450.0));

        s.touch_down(1, PointerKind::Finger, at(200.0, 200.0, 1000.0));
        // 4 points across at 1300 ms, then still
        s.touch_move(1, at(200.0 + 2.0 * pt, 200.0, 1200.0));
        s.touch_move(1, at(200.0 + 4.0 * pt, 200.0, 1300.0));
        assert!(!s.touch_tick(1400.0).iter().any(|c| matches!(c, TouchCommand::Pick { .. })));
        assert!(!s.touch_tick(1699.0).iter().any(|c| matches!(c, TouchCommand::Pick { .. })));
        assert!(s.touch_tick(1700.0).iter().any(|c| matches!(c, TouchCommand::Pick { .. })));
    }

    /// Draw and hold: a pen drawing small circles (2 points across) never keeps still for the
    /// 650 ms, so its stroke never snaps to a shape; a dab under 15 points long held still doesn't
    /// either; a line held still at its end does, 650 ms after it last went 3 points. Before, a
    /// stroke kept within 6 points of where its wait began snapped 650 ms on, moving or not.
    #[test]
    fn draw_and_hold_waits_for_a_stroke_gone_far_and_kept_still() {
        let s = session();
        let due = |s: &CanvasSession| s.touches().quickshape_due;
        let pt = per_point(&s);
        s.touch_down(1, PointerKind::Stylus, round(pt, 0.0, 0.0));
        let mut ms = 0.0;
        while ms < 2000.0 {
            ms += 8.0;
            s.touch_move(1, round(pt, (ms / 200.0) as f32, ms));
            // the wait always ahead: it starts again before it runs out
            assert!(due(&s).is_none_or(|d| d > ms), "{ms} {:?}", due(&s));
            assert!(!s.touch_tick(ms).contains(&TouchCommand::ShapeSnapped));
        }
        s.touch_up(1, round(pt, 10.0, ms + 8.0));

        // a dab 10 points long, held: no wait
        s.touch_down(1, PointerKind::Stylus, at(100.0, 100.0, 3000.0));
        for k in 1..=10 {
            s.touch_move(1, at(100.0 + pt * k as f32, 100.0, 3000.0 + f64::from(k) * 8.0));
        }
        assert_eq!(due(&s), None);
        s.touch_up(1, at(100.0 + 10.0 * pt, 100.0, 4000.0));

        // a line 100 points long in 400 ms, then still: the wait began again within its last 3
        // points, so it ends 650 ms after the line did, give or take that
        s.touch_down(1, PointerKind::Stylus, at(100.0, 100.0, 5000.0));
        for k in 1..=50 {
            s.touch_move(1, at(100.0 + 2.0 * pt * k as f32, 100.0, 5000.0 + f64::from(k) * 8.0));
        }
        let d = due(&s).unwrap_or_default();
        assert!((5400.0 - 16.0..=5400.0).contains(&(d - 650.0)), "{d}");
    }

    /// A pen's samples as a tablet delivers them: `per` to a frame at `rate` a second, from
    /// `from_ms` for `ms`, each where `path` has it at its time (points from (100, 100)) with
    /// `wobble` window pixels of noise either way, its pressure wavering; at `scale` window pixels
    /// a point. The frames, each its samples.
    #[allow(clippy::too_many_arguments)]
    fn wobbly(
        rate: f64,
        per: usize,
        from_ms: f64,
        ms: f64,
        scale: f32,
        wobble: f32,
        seed: u64,
        path: impl Fn(f64) -> (f32, f32),
    ) -> Vec<Vec<PenSample>> {
        let mut r = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut noise = move || {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            (r >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0
        };
        let count = (ms * rate / 1000.0) as usize;
        let samples: Vec<PenSample> = (1..=count)
            .map(|k| {
                let t = from_ms + k as f64 * 1000.0 / rate;
                let (x, y) = path(t - from_ms);
                PenSample {
                    x: (100.0 + x) * scale + wobble * noise(),
                    y: (100.0 + y) * scale + wobble * noise(),
                    pressure: 0.5 + 0.1 * noise(),
                    tilt: 0.0,
                    orientation: 0.0,
                    time_ms: t,
                    roll: 0.0,
                }
            })
            .collect();
        samples.chunks(per).map(<[PenSample]>::to_vec).collect()
    }

    /// Discord (QuickShape snapping only at the shortest delay, and then as a stroke is drawn): a
    /// line drawn and then held as a hand holds a pen, its samples a pixel or two off either way
    /// and drifting half a point a second, its pressure wavering, on a tablet of two pixels a point
    /// (a pen's four samples a frame at 240 a second, two at 120 frames a second, and a finger's
    /// one a frame at 120), snaps at the default delay (with two pixels of noise, at the latest
    /// once the wait has started again); strokes drawn on with that noise, at 8 points a second or
    /// in circles 2 points across, never do. Summing every sample's step, a pen held so never
    /// snapped (half a pixel of noise was enough, at any delay but the shortest).
    #[test]
    fn a_stroke_held_by_a_hand_snaps_at_the_default_delay_and_one_drawn_on_never() {
        let due = |s: &CanvasSession| s.touches().quickshape_due;
        // when the wait runs out (none: it never does) while `frames` go on
        let snapped = |s: &CanvasSession, frames: &[Vec<PenSample>]| -> Option<f64> {
            for f in frames {
                let now = f.first().map_or(0.0, |p| p.time_ms);
                if let Some(d) = due(s).filter(|d| *d <= now) {
                    return Some(d);
                }
                s.touch_move(1, f.clone());
            }
            None
        };
        let scale = 2.0f32;
        let line = |t: f64| ((t / 400.0 * 100.0).min(100.0) as f32, 0.0);
        for (rate, per) in [(240.0, 4), (240.0, 2), (120.0, 1)] {
            for wobble in [0.0f32, 1.0, 2.0] {
                for seed in 1..=4u64 {
                    let what = format!("{rate}/s, {per} a frame, {wobble} px of noise, seed {seed}");
                    // 100 points in 400 ms, then held 1.5 s
                    let s = session();
                    s.set_display_scale(scale);
                    s.touch_down(1, PointerKind::Stylus, at(100.0 * scale, 100.0 * scale, 0.0));
                    let held = |t: f64| {
                        let (x, y) = line(t);
                        let still = ((t - 400.0).max(0.0) / 1000.0) as f32;
                        (x + 0.5 * still, y + 0.15 * still)
                    };
                    let at_ms = snapped(&s, &wobbly(rate, per, 0.0, 1900.0, scale, wobble, seed, held));
                    let after = at_ms.map(|d| d - 400.0);
                    // (two pixels of noise can start the wait once more, a little after)
                    let most = if wobble > 1.0 { 1300.0 } else { 800.0 };
                    assert!(after.is_some_and(|a| (630.0..=most).contains(&a)), "{what}: snapped {after:?} ms after");

                    // drawn on at 8 points a second after the line, and in circles 2 points across
                    let slow = |t: f64| {
                        let (x, y) = line(t);
                        (x + ((t - 400.0).max(0.0) / 1000.0 * 8.0) as f32, y)
                    };
                    let circles = |t: f64| {
                        let (x, y) = line(t);
                        let a = ((t - 400.0).max(0.0) / 200.0 * std::f64::consts::TAU) as f32;
                        (x + a.cos() - 1.0, y + a.sin())
                    };
                    let drawn_on = |way: &str, path: &dyn Fn(f64) -> (f32, f32)| {
                        let s = session();
                        s.set_display_scale(scale);
                        s.touch_down(1, PointerKind::Stylus, at(100.0 * scale, 100.0 * scale, 0.0));
                        let at_ms = snapped(&s, &wobbly(rate, per, 0.0, 2400.0, scale, wobble, seed, path));
                        assert_eq!(at_ms, None, "{what}: drawn on {way}, snapped");
                    };
                    drawn_on("slowly", &slow);
                    drawn_on("in circles", &circles);
                }
            }
        }
    }

    #[test]
    fn three_fingers_scrubbed_clear_and_swiped_down_open_copy_and_paste() {
        let s = session();
        for (id, x) in [(1, 100.0), (2, 200.0), (3, 300.0)] {
            s.touch_down(id, PointerKind::Finger, at(x, 300.0, 0.0));
        }
        let mut cleared = false;
        for (leg, dx) in [100.0f32, -100.0, 100.0, -100.0, 100.0].into_iter().enumerate() {
            for step in 1..=5 {
                let shift = if leg % 2 == 0 { 0.0 } else { 100.0 } + dx * step as f32 / 5.0;
                for (id, x) in [(1, 100.0), (2, 200.0), (3, 300.0)] {
                    let out = s.touch_move(id, at(x + shift, 300.0, 10.0 * (leg * 5 + step) as f64));
                    cleared |= out.contains(&TouchCommand::ClearLayer);
                }
            }
        }
        assert!(cleared);
        for id in 1..=3 {
            s.touch_up(id, at(0.0, 0.0, 1000.0));
        }

        for (id, x) in [(1, 100.0), (2, 200.0), (3, 300.0)] {
            s.touch_down(id, PointerKind::Finger, at(x, 100.0, 2000.0));
        }
        let mut copy_paste = false;
        for step in 1..=10 {
            for (id, x) in [(1, 100.0), (2, 200.0), (3, 300.0)] {
                let out = s.touch_move(id, at(x, 100.0 + 20.0 * step as f32, 2000.0 + 10.0 * f64::from(step)));
                copy_paste |= out.contains(&TouchCommand::CopyPaste);
            }
        }
        assert!(!copy_paste, "opened before a finger lifted");
        assert!(s.touch_up(1, at(100.0, 300.0, 2200.0)).contains(&TouchCommand::CopyPaste));
    }

    /// As a hand does them on a tablet at twice the pixels a point: the fingers landing and moving
    /// one after another, a swipe down wobbling sideways, a scrub drifting up and down.
    #[test]
    fn a_hand_s_swipe_down_never_clears_and_its_scrub_does() {
        let fingers = [(1, 400.0f32), (2, 600.0), (3, 800.0)];
        let s = session();
        s.set_display_scale(2.0);
        for (k, (id, x)) in fingers.into_iter().enumerate() {
            s.touch_down(id, PointerKind::Finger, at(x, 300.0, 5.0 * k as f64));
        }
        let (mut cleared, mut copy_paste) = (false, false);
        for step in 1..=25 {
            for (k, (id, x)) in fingers.into_iter().enumerate() {
                // 12 down a step, each finger swaying 15 to the sides out of step with the others
                let sway = 15.0 * (step as f32 * 0.9 + k as f32 * 2.1).sin();
                let out = s.touch_move(id, at(x + sway, 300.0 + 12.0 * step as f32, 10.0 + 8.0 * f64::from(step)));
                cleared |= out.contains(&TouchCommand::ClearLayer);
                copy_paste |= out.contains(&TouchCommand::CopyPaste);
            }
        }
        for (id, x) in fingers {
            copy_paste |= s.touch_up(id, at(x, 600.0, 300.0)).contains(&TouchCommand::CopyPaste);
        }
        assert!(copy_paste && !cleared, "swipe: copy and paste {copy_paste}, cleared {cleared}");

        let s = session();
        s.set_display_scale(2.0);
        for (k, (id, x)) in fingers.into_iter().enumerate() {
            s.touch_down(id, PointerKind::Finger, at(x, 300.0, 5.0 * k as f64));
        }
        let (mut cleared, mut copy_paste) = (false, false);
        // four legs 90 across (45 points), 6 moves each, drifting 20 up and down
        for step in 1..=24 {
            let leg = (step - 1) / 6;
            let along = ((step - 1) % 6 + 1) as f32 * 15.0;
            let dx = if leg % 2 == 0 { along } else { 90.0 - along };
            let drift = 20.0 * (step as f32 * 0.5).sin();
            for (id, x) in fingers {
                let out = s.touch_move(id, at(x + dx, 300.0 + drift, 10.0 + 12.0 * f64::from(step)));
                cleared |= out.contains(&TouchCommand::ClearLayer);
                copy_paste |= out.contains(&TouchCommand::CopyPaste);
            }
        }
        assert!(cleared && !copy_paste, "scrub: cleared {cleared}, copy and paste {copy_paste}");
    }

    /// Three fingers swiped down fast, as the tester's video shows: they land a few milliseconds
    /// apart and lift one at a time at the bottom, still going. The canvas neither turns nor zooms
    /// at any point, the two fingers left moving after the first lifts included; Copy & Paste opens
    /// as the first lifts.
    #[test]
    fn three_fingers_swiped_never_move_the_canvas() {
        let s = shown(1.0);
        s.set_display_scale(2.0);
        let before = (zoom(&s), s.view_turn());
        let fingers = [(1, 300.0f32), (2, 420.0), (3, 540.0)];
        let mut moved = false;
        let mut copy_paste_while_down = false;
        let mut copy_paste_lifting = false;
        for (k, (id, x)) in fingers.into_iter().enumerate() {
            moved |=
                s.touch_down(id, PointerKind::Finger, at(x, 200.0, 6.0 * k as f64)).contains(&TouchCommand::ViewMoved);
        }
        // down 15 pixels a step, the hand turning a little as it goes (the outer fingers apart)
        let place = |x: f32, step: f32| {
            let spread = (x - 420.0) * (1.0 + 0.01 * step);
            let turn = 0.004 * step * (x - 420.0);
            (420.0 + spread, 200.0 + 15.0 * step + turn)
        };
        for step in 1..=12 {
            for (id, x) in fingers {
                let (px, py) = place(x, step as f32);
                let out = s.touch_move(id, at(px, py, 20.0 + 8.0 * f64::from(step)));
                moved |= out.contains(&TouchCommand::ViewMoved);
                copy_paste_while_down |= out.contains(&TouchCommand::CopyPaste);
            }
        }
        // the first lifts; the two left go on down, spreading and turning, then lift
        let (px, py) = place(300.0, 12.0);
        let out = s.touch_up(1, at(px, py, 130.0));
        moved |= out.contains(&TouchCommand::ViewMoved);
        copy_paste_lifting |= out.contains(&TouchCommand::CopyPaste);
        for step in 13..=20 {
            for (id, x) in [(2, 420.0f32), (3, 540.0)] {
                let (px, py) = place(x + 3.0 * (step - 12) as f32, step as f32);
                moved |= s.touch_move(id, at(px, py, 20.0 + 8.0 * f64::from(step))).contains(&TouchCommand::ViewMoved);
            }
        }
        for id in [2, 3] {
            s.touch_up(id, at(500.0, 700.0, 300.0));
        }
        assert!(!copy_paste_while_down && copy_paste_lifting);
        assert!(!moved, "the view moved");
        assert_eq!(before, (zoom(&s), s.view_turn()));
        // two fingers alone still move it
        s.touch_down(1, PointerKind::Finger, at(300.0, 300.0, 1000.0));
        s.touch_down(2, PointerKind::Finger, at(500.0, 300.0, 1002.0));
        let mut two_moved = false;
        for step in 1..=10 {
            two_moved |= s
                .touch_move(1, at(300.0 - 10.0 * step as f32, 300.0, 1010.0 + f64::from(step)))
                .contains(&TouchCommand::ViewMoved);
            two_moved |= s
                .touch_move(2, at(500.0 + 10.0 * step as f32, 300.0, 1010.0 + f64::from(step)))
                .contains(&TouchCommand::ViewMoved);
        }
        assert!(two_moved);
    }

    /// Three fingers scrubbed as a hand does on the iPad: three legs about 60 points long, the
    /// way the hand rubs (diagonally, or up and down), clear the layer; the third leg does it, not
    /// a fourth. Before, only side-to-side turns counted, four legs at that.
    #[test]
    fn three_legs_scrubbed_any_way_across_clear_the_layer() {
        let fingers = [(1, 400.0f32, 300.0f32), (2, 520.0, 340.0), (3, 640.0, 380.0)];
        // (way across, legs): each leg 120 pixels (60 points at twice the pixels a point)
        let ways = [((0.707f32, -0.707f32), 3), ((0.0, 1.0), 3), ((1.0, 0.0), 3)];
        for ((wx, wy), legs) in ways {
            let s = session();
            s.set_display_scale(2.0);
            for (k, (id, x, y)) in fingers.into_iter().enumerate() {
                s.touch_down(id, PointerKind::Finger, at(x, y, 4.0 * k as f64));
            }
            // the leg the layer cleared on, counted from 1
            let mut cleared_on = None;
            let mut ms = 20.0;
            for leg in 0..legs {
                for step in 1..=8 {
                    let along = 120.0 * step as f32 / 8.0;
                    let off = if leg % 2 == 0 { along } else { 120.0 - along };
                    ms += 12.0;
                    for (id, x, y) in fingers {
                        let out = s.touch_move(id, at(x + wx * off, y + wy * off, ms));
                        if out.contains(&TouchCommand::ClearLayer) {
                            assert!(cleared_on.is_none(), "cleared twice");
                            cleared_on = Some(leg + 1);
                        }
                    }
                }
            }
            assert_eq!(cleared_on, Some(3), "way ({wx}, {wy})");
        }
        // two legs, or legs shorter than 40 points, don't
        for (legs, length) in [(2, 120.0f32), (6, 70.0)] {
            let s = session();
            s.set_display_scale(2.0);
            for (id, x, y) in fingers {
                s.touch_down(id, PointerKind::Finger, at(x, y, 0.0));
            }
            let mut cleared = false;
            let mut ms = 20.0;
            for leg in 0..legs {
                for step in 1..=8 {
                    let along = length * step as f32 / 8.0;
                    let off = if leg % 2 == 0 { along } else { length - along };
                    ms += 12.0;
                    for (id, x, y) in fingers {
                        cleared |= s.touch_move(id, at(x + off, y, ms)).contains(&TouchCommand::ClearLayer);
                    }
                }
            }
            assert!(!cleared, "{legs} legs of {length} pixels");
        }
    }

    /// Three fingers at twice the pixels a point, as measured on the iPad: swiped down 80 points
    /// and held still 1.5 s, they open Copy & Paste as the first finger lifts (two lifting at once,
    /// the third held on, too), not before and not again; 60 points down, or 100 down and back up,
    /// do nothing. Scrubbed up and down in three legs of 100 points, they clear the layer on the
    /// third leg, still down, and open nothing as they lift. Legs of 46 points clear, 38 don't.
    #[test]
    fn three_fingers_swiped_down_act_as_they_lift_and_scrubbed_clear_as_they_go() {
        let fingers = [(1, 560.0f32), (2, 640.0), (3, 720.0)];
        // three fingers down at y 900, through the offsets given (pixels down), then held and
        // lifted: the first two together, the third later; what came while down and at each lift
        let run = |offsets: &[f32], sideways: bool| {
            let s = session();
            s.set_display_scale(2.0);
            for (k, (id, x)) in fingers.into_iter().enumerate() {
                s.touch_down(id, PointerKind::Finger, at(x, 900.0, k as f64));
            }
            let (mut down, mut ms, mut last) = (Vec::new(), 10.0, 0.0f32);
            for &off in offsets {
                for (id, x) in fingers {
                    let (px, py) = if sideways { (x + off, 900.0) } else { (x, 900.0 + off) };
                    down.extend(s.touch_move(id, at(px, py, ms)));
                }
                ms += 16.0;
                last = off;
            }
            let place = |x: f32| if sideways { (x + last, 900.0) } else { (x, 900.0 + last) };
            let mut lifts = Vec::new();
            for (id, x) in fingers {
                let (px, py) = place(x);
                let when = if id == 3 { ms + 4000.0 } else { ms + 1500.0 };
                lifts.push(s.touch_up(id, at(px, py, when)));
            }
            (down, lifts)
        };
        let legs = |n: usize, length: f32| {
            let mut offs = Vec::new();
            for leg in 0..n {
                for step in 1..=25 {
                    let along = length * step as f32 / 25.0;
                    offs.push(if leg % 2 == 0 { along } else { length - along });
                }
            }
            offs
        };
        let copy = |out: &Vec<TouchCommand>| out.contains(&TouchCommand::CopyPaste);
        let clear = |out: &Vec<TouchCommand>| out.contains(&TouchCommand::ClearLayer);

        let (down, lifts) = run(&legs(1, 160.0), false);
        assert!(!copy(&down) && !clear(&down));
        assert!(copy(&lifts[0]), "80 points down opened nothing as the first lifted");
        assert!(!copy(&lifts[1]) && !copy(&lifts[2]), "opened again");

        let (down, lifts) = run(&legs(1, 120.0), false);
        assert!(!copy(&down) && lifts.iter().all(|l| !copy(l)), "60 points down opened it");

        let (down, lifts) = run(&legs(2, 200.0), false);
        assert!(!copy(&down) && !clear(&down) && lifts.iter().all(|l| !copy(l)), "down and back up");

        let (down, lifts) = run(&legs(3, 200.0), false);
        assert!(clear(&down), "three legs of 100 points up and down left the layer");
        assert!(lifts.iter().all(|l| !copy(l) && !clear(l)), "a scrub opened Copy & Paste");

        let (down, _) = run(&legs(3, 92.0), true);
        assert!(clear(&down), "legs of 46 points");
        let (down, _) = run(&legs(3, 76.0), true);
        assert!(!clear(&down), "legs of 38 points");
    }

    #[test]
    fn the_modify_button_picks_with_the_next_touch_or_while_held() {
        let s = session();
        s.set_pick_next(true);
        let out = s.touch_down(1, PointerKind::Stylus, at(50.0, 60.0, 0.0));
        assert!(out.contains(&TouchCommand::Pick { x: 50.0, y: 60.0 }));
        let out = s.touch_up(1, at(50.0, 60.0, 50.0));
        assert!(out.contains(&TouchCommand::PickDone));
        assert!(!s.pick_next());

        s.set_modify_held(true);
        let out = s.touch_down(1, PointerKind::Finger, at(70.0, 80.0, 100.0));
        assert!(out.contains(&TouchCommand::Pick { x: 70.0, y: 80.0 }));
        let out = s.touch_up(1, at(70.0, 80.0, 150.0));
        assert!(out.contains(&TouchCommand::PickDone));
        // a touch used it: its tap does nothing
        assert!(s.set_modify_held(false));
        assert!(!s.set_modify_held(false));
    }

    #[test]
    fn the_loupe_sits_on_a_pens_tip_and_clear_above_a_finger() {
        let s = session();
        // the modify button tapped, the next touch picks: a finger's loupe above it, a pen's on its tip
        s.set_pick_next(true);
        assert!(
            s.touch_down(1, PointerKind::Finger, at(50.0, 60.0, 0.0))
                .contains(&TouchCommand::Pick { x: 50.0, y: 60.0 })
        );
        assert_eq!(s.pick_loupe_lift(), 40.0);
        s.touch_up(1, at(50.0, 60.0, 50.0));
        s.set_pick_next(true);
        assert!(
            s.touch_down(1, PointerKind::Stylus, at(50.0, 60.0, 100.0))
                .contains(&TouchCommand::Pick { x: 50.0, y: 60.0 })
        );
        assert_eq!(s.pick_loupe_lift(), 0.0);
        s.touch_up(1, at(50.0, 60.0, 150.0));
        // the modify button held, the pen picking
        s.set_modify_held(true);
        assert!(
            s.touch_down(1, PointerKind::Stylus, at(70.0, 80.0, 200.0))
                .contains(&TouchCommand::Pick { x: 70.0, y: 80.0 })
        );
        assert_eq!(s.pick_loupe_lift(), 0.0);
        s.touch_up(1, at(70.0, 80.0, 250.0));
        s.set_modify_held(false);
        // the pen long gone, a finger held still: above it
        s.touches().pen_left = None;
        s.touch_down(1, PointerKind::Finger, at(200.0, 200.0, 1000.0));
        assert!(s.touch_tick(1400.0).contains(&TouchCommand::Pick { x: 200.0, y: 200.0 }));
        assert_eq!(s.pick_loupe_lift(), 40.0);
        s.touch_up(1, at(200.0, 200.0, 1500.0));
    }

    #[test]
    fn an_adjustments_amount_is_swiped_and_a_tap_asks_for_its_menu() {
        let s = session();
        s.shared.lock().adjust = crate::adjusting::Adjusting::opened(Adjustment::GaussianBlur);
        let out = s.touch_down(1, PointerKind::Finger, at(10.0, 30.0, 0.0));
        assert!(!out.iter().any(|c| matches!(c, TouchCommand::Cursor { .. })), "{out:?}");
        let out = s.touch_move(1, at(60.0, 30.0, 30.0));
        assert!(out.contains(&TouchCommand::AdjustChanged), "{out:?}");
        let swiped = s.adjustment_shown().amount;
        assert!(swiped > 0.0, "{swiped}");
        let out = s.touch_up(1, at(60.0, 30.0, 40.0));
        assert!(!out.iter().any(|c| matches!(c, TouchCommand::AdjustMenu { .. })), "{out:?}");
        // back the other way, the amount goes down
        s.touch_down(1, PointerKind::Finger, at(60.0, 30.0, 100.0));
        s.touch_move(1, at(20.0, 30.0, 130.0));
        s.touch_up(1, at(20.0, 30.0, 140.0));
        assert!(s.adjustment_shown().amount < swiped);
        // a tap asks for the menu where it was
        s.touch_down(1, PointerKind::Finger, at(30.0, 30.0, 300.0));
        let out = s.touch_up(1, at(31.0, 30.0, 350.0));
        assert!(out.contains(&TouchCommand::AdjustMenu { x: 31.0, y: 30.0 }), "{out:?}");
    }

    /// A session with perspective blur open on a 1000 × 800 canvas seen one to one, its puck in
    /// the middle (two window pixels a point).
    fn perspective_session(kind: PerspectiveKind) -> std::sync::Arc<CanvasSession> {
        let s = CanvasSession::new(1000, 800);
        {
            let mut st = s.shared.lock();
            st.view = Some(procraft_engine::view::View::from_affine(procraft_engine::geom::Affine::IDENTITY));
            st.adjust = crate::adjusting::Adjusting::opened(Adjustment::PerspectiveBlur);
        }
        s.adjustment_perspective_kind(kind);
        s
    }

    /// Perspective blur's puck and the point along its arrow, in the window.
    fn puck(s: &CanvasSession) -> Vec<f32> {
        s.adjustment_shown().perspective_puck.unwrap_or_default().iter().map(|v| (v * 100.0).round() / 100.0).collect()
    }

    #[test]
    fn perspective_blurs_puck_is_dragged_about_and_undo_steps_it_back() {
        let s = perspective_session(PerspectiveKind::Positional);
        assert_eq!(puck(&s), [500.0, 400.0, 500.0, 300.0]);
        // a touch on the puck: it waits for the slop, then the puck follows where it was held
        s.touch_down(1, PointerKind::Finger, at(520.0, 400.0, 0.0));
        let out = s.touch_move(1, at(525.0, 402.0, 10.0));
        assert!(!out.contains(&TouchCommand::AdjustChanged), "{out:?}");
        let out = s.touch_move(1, at(620.0, 450.0, 40.0));
        assert!(out.contains(&TouchCommand::AdjustChanged), "{out:?}");
        let out = s.touch_up(1, at(620.0, 450.0, 60.0));
        assert!(!out.iter().any(|c| matches!(c, TouchCommand::AdjustMenu { .. })), "{out:?}");
        assert_eq!(puck(&s), [600.0, 450.0, 600.0, 350.0]);
        assert_eq!(s.adjustment_shown().amount, 0.0);
        // away from it the amount is swiped, the puck staying
        s.touch_down(1, PointerKind::Finger, at(900.0, 400.0, 100.0));
        s.touch_move(1, at(980.0, 400.0, 130.0));
        s.touch_up(1, at(980.0, 400.0, 140.0));
        let amount = s.adjustment_shown().amount;
        assert!(amount > 0.0);
        assert_eq!(puck(&s), [600.0, 450.0, 600.0, 350.0]);
        // undo puts the puck back, the amount staying; redo moves it again
        assert_eq!(s.undo().as_deref(), Some("Perspective Blur"));
        assert_eq!(puck(&s), [500.0, 400.0, 500.0, 300.0]);
        assert_eq!(s.adjustment_shown().amount, amount);
        s.redo();
        assert_eq!(puck(&s), [600.0, 450.0, 600.0, 350.0]);
    }

    #[test]
    fn directional_perspective_blurs_arrow_turns_from_its_side_and_the_puck_moves_from_the_other() {
        let s = perspective_session(PerspectiveKind::Directional);
        assert_eq!(s.adjustment_shown().perspective_kind, PerspectiveKind::Directional);
        // a tap on it asks for the menu
        s.touch_down(1, PointerKind::Finger, at(505.0, 400.0, 0.0));
        let out = s.touch_up(1, at(505.0, 400.0, 50.0));
        assert!(out.contains(&TouchCommand::AdjustMenu { x: 505.0, y: 400.0 }), "{out:?}");
        // from the arrow's side (60 points up) a drag turns the arrow to point at it
        s.touch_down(1, PointerKind::Finger, at(500.0, 280.0, 100.0));
        s.touch_move(1, at(650.0, 400.0, 130.0));
        s.touch_up(1, at(650.0, 400.0, 140.0));
        assert_eq!(puck(&s), [500.0, 400.0, 600.0, 400.0]);
        // from behind it a drag moves the puck, the arrow keeping its way
        s.touch_down(1, PointerKind::Finger, at(380.0, 400.0, 200.0));
        s.touch_move(1, at(410.0, 440.0, 230.0));
        s.touch_up(1, at(410.0, 440.0, 240.0));
        assert_eq!(puck(&s), [530.0, 440.0, 630.0, 440.0]);
        // beyond its reach (150 points) the amount is swiped
        s.touch_down(1, PointerKind::Finger, at(530.0, 140.0, 300.0));
        s.touch_move(1, at(600.0, 140.0, 330.0));
        s.touch_up(1, at(600.0, 140.0, 340.0));
        assert!(s.adjustment_shown().amount > 0.0);
        assert_eq!(puck(&s), [530.0, 440.0, 630.0, 440.0]);
        // undo steps back the move, then the turn
        s.undo();
        assert_eq!(puck(&s), [500.0, 400.0, 600.0, 400.0]);
        s.undo();
        assert_eq!(puck(&s), [500.0, 400.0, 500.0, 300.0]);
    }

    #[test]
    fn the_selection_tool_drags_out_shapes_and_slides_a_colour_selections_threshold() {
        let s = session();
        let tool = |kind| Some(SelectTouch { kind, join: crate::SelectionJoin::Add, threshold: 0.5 });
        s.set_touch_selecting(tool(SelectKind::Rectangle));
        s.touch_down(1, PointerKind::Stylus, at(10.0, 10.0, 0.0));
        let out = s.touch_move(1, at(120.0, 90.0, 20.0));
        assert!(out.contains(&TouchCommand::SelectionDrag { x0: 10.0, y0: 10.0, x1: 120.0, y1: 90.0 }), "{out:?}");
        let out = s.touch_up(1, at(120.0, 90.0, 40.0));
        assert!(out.contains(&TouchCommand::SelectionChanged), "{out:?}");
        assert!(!out.contains(&TouchCommand::StrokeEnded));

        s.set_touch_selecting(tool(SelectKind::Automatic));
        s.touch_down(1, PointerKind::Finger, at(50.0, 50.0, 1000.0));
        let out = s.touch_move(1, at(120.0, 50.0, 1020.0));
        let slid = out.iter().find_map(|c| match c {
            TouchCommand::SelectionThreshold { threshold, done: false, .. } => Some(*threshold),
            _ => None,
        });
        assert!(slid.is_some_and(|t| t > 0.5), "{out:?}");
        let out = s.touch_up(1, at(120.0, 50.0, 1040.0));
        assert!(out.iter().any(|c| matches!(c, TouchCommand::SelectionThreshold { done: true, .. })), "{out:?}");
        s.set_touch_selecting(None);
    }

    #[test]
    fn a_transform_takes_the_touches_and_paints_nothing() {
        let s = session();
        s.set_touch_transforming(Some(TransformTouch { advanced_mesh: false }));
        let out = s.touch_down(1, PointerKind::Stylus, at(20.0, 20.0, 0.0));
        assert!(out.contains(&TouchCommand::TransformTouched), "{out:?}");
        // a tap off the nodes nudges (no box here: it says so)
        let out = s.touch_up(1, at(20.0, 20.0, 50.0));
        assert!(out.contains(&TouchCommand::TransformMoved { transform: None }), "{out:?}");
        assert!(!out.contains(&TouchCommand::StrokeEnded));
        s.set_touch_transforming(None);
        let out = s.touch_down(1, PointerKind::Stylus, at(20.0, 20.0, 100.0));
        assert!(!out.contains(&TouchCommand::TransformTouched));
    }

    #[test]
    fn after_a_warp_the_other_kinds_drag_the_box_s_nodes() {
        use procraft_engine::transform::{Transform, TransformMode};
        let s = session();
        {
            let mut st = s.shared.lock();
            st.view = Some(procraft_engine::view::View::from_affine(procraft_engine::geom::Affine::IDENTITY));
            let mut t = Transform::new(100.0, 100.0, 200.0, 100.0, Vec::new());
            t.start_warp();
            st.transform = Some(t);
            st.transform_mode = TransformMode::Distort;
        }
        s.set_touch_transforming(Some(TransformTouch { advanced_mesh: false }));
        let corner = |s: &CanvasSession| {
            let b = s.shared.lock().transform_box().map(|b| b.corners).unwrap_or_default();
            (b.first().copied(), b.get(1).copied())
        };
        // the top left corner dragged up and left goes with the touch from where the drag began
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        s.touch_move(1, at(70.0, 80.0, 16.0));
        s.touch_move(1, at(50.0, 60.0, 32.0));
        s.touch_up(1, at(50.0, 60.0, 48.0));
        assert_eq!(corner(&s), (Some(80.0), Some(80.0)));
        s.set_touch_transforming(None);
    }

    #[test]
    fn layer_opacity_follows_a_drag_across_and_paints_nothing() {
        let s = session();
        let layer = s.layers().into_iter().find(|l| l.current).unwrap();
        s.set_touch_layer_opacity(Some(layer.id));
        assert_eq!(s.touch_layer_opacity(), Some(layer.opacity));
        let opacity = |s: &CanvasSession| s.layers().into_iter().find(|l| l.id == layer.id).unwrap().opacity;
        // a tap changes nothing
        s.touch_down(1, PointerKind::Finger, at(400.0, 100.0, 0.0));
        let out = s.touch_up(1, at(400.0, 100.0, 50.0));
        assert!(!out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        assert_eq!(opacity(&s), layer.opacity);
        // a drag to the left lowers it, as it goes
        s.touch_down(1, PointerKind::Finger, at(400.0, 100.0, 100.0));
        for k in 1..=10 {
            s.touch_move(1, at(400.0 - 20.0 * k as f32, 100.0, 100.0 + 16.0 * f64::from(k)));
        }
        let out = s.touch_up(1, at(200.0, 100.0, 300.0));
        assert!(!out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        let dragged = s.touch_layer_opacity().unwrap();
        assert!(dragged < layer.opacity, "{dragged}");
        assert_eq!(opacity(&s), dragged);
        s.set_touch_layer_opacity(None);
        assert_eq!(s.touch_layer_opacity(), None);
    }

    /// A Galaxy Tab S10 Ultra's S Pen (Discord): Hover's touch did nothing there. The system may
    /// end the pen's hover as a finger lands, just before the finger comes, and Galaxy tablets let
    /// no finger through while the S Pen is held over the glass, only as it leaves it: a finger
    /// landing within [`HOVER_TOUCH_GRACE_S`] of the hover's end is still Hover's, dragging the
    /// opacity and pinching the size to its lift. Later, or with the pen on the glass, it is not:
    /// it paints, or is the hand's.
    #[test]
    fn a_finger_landing_as_the_system_ends_the_pen_s_hover_is_still_hover_s() {
        let s = session();
        s.shared.lock().window_size = (1000, 800);
        s.set_brush_size(0.5);
        s.set_brush_opacity(0.5);
        s.set_touch_settings(TouchSettings { hover_touch: true, ..TouchSettings::default() });
        // the hover ended as the finger came: a fifth of the window across adds a fifth
        s.set_touch_pen_hovering(true);
        s.set_touch_pen_hovering(false);
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        assert_eq!(s.touch_move(1, at(300.0, 100.0, 16.0)), vec![TouchCommand::BrushChanged]);
        assert!((s.info().opacity - 0.7).abs() < 1e-4, "{}", s.info().opacity);
        // a second finger, the pen still away: twice as far apart, twice the size
        s.touch_down(2, PointerKind::Finger, at(400.0, 100.0, 20.0));
        s.touch_move(2, at(500.0, 100.0, 30.0));
        assert!((s.info().size - 1.0).abs() < 1e-4, "{}", s.info().size);
        s.touch_up(2, at(500.0, 100.0, 40.0));
        let out = s.touch_up(1, at(300.0, 100.0, 50.0));
        assert!(!out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        // just within the grace: still Hover's
        let within = std::time::Duration::from_secs_f32(HOVER_TOUCH_GRACE_S * 0.75);
        s.set_touch_pen_hovering(true);
        s.set_touch_pen_hovering(false);
        s.touches().hover_ended = std::time::Instant::now().checked_sub(within);
        s.touch_down(1, PointerKind::Finger, at(300.0, 100.0, 100.0));
        assert_eq!(s.touch_move(1, at(200.0, 100.0, 116.0)), vec![TouchCommand::BrushChanged]);
        assert!((s.info().opacity - 0.6).abs() < 1e-4, "{}", s.info().opacity);
        s.touch_up(1, at(200.0, 100.0, 130.0));
        // past it: the finger paints
        let past = std::time::Duration::from_secs_f32(HOVER_TOUCH_GRACE_S + 0.05);
        s.set_touch_pen_hovering(true);
        s.set_touch_pen_hovering(false);
        s.touches().hover_ended = std::time::Instant::now().checked_sub(past);
        s.touches().pen_left = None;
        s.touch_down(1, PointerKind::Finger, at(10.0, 10.0, 200.0));
        s.touch_move(1, at(60.0, 10.0, 220.0));
        assert!(s.touch_up(1, at(60.0, 10.0, 240.0)).contains(&TouchCommand::StrokeEnded));
        assert!((s.info().opacity - 0.6).abs() < 1e-4, "the opacity left as it was");
        // the hover ended as the pen came down to draw: a finger landing is the hand's, not Hover's
        s.set_touch_pen_hovering(true);
        s.set_touch_pen_hovering(false);
        s.touch_down(5, PointerKind::Stylus, at(300.0, 300.0, 300.0));
        assert!(s.touch_down(1, PointerKind::Finger, at(100.0, 500.0, 310.0)).is_empty());
        s.touch_move(1, at(300.0, 500.0, 320.0));
        s.touch_move(5, at(340.0, 320.0, 330.0));
        assert!(s.touch_up(5, at(360.0, 330.0, 340.0)).contains(&TouchCommand::StrokeEnded));
        s.touch_up(1, at(300.0, 500.0, 350.0));
        assert!((s.info().opacity - 0.6).abs() < 1e-4, "the opacity left as it was");
    }

    #[test]
    fn hover_s_finger_drags_the_opacity_and_two_pinch_the_size() {
        let s = session();
        s.shared.lock().window_size = (1000, 800);
        s.set_brush_size(0.5);
        s.set_brush_opacity(0.5);
        s.set_touch_settings(TouchSettings { hover_touch: true, ..TouchSettings::default() });
        // the pen held over the canvas: a finger dragged a fifth of the window across adds a fifth
        s.set_touch_pen_hovering(true);
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        let out = s.touch_move(1, at(300.0, 100.0, 16.0));
        assert_eq!(out, vec![TouchCommand::BrushChanged]);
        assert!((s.info().opacity - 0.7).abs() < 1e-4, "{}", s.info().opacity);
        // a second finger: twice as far apart, twice the size
        s.touch_down(2, PointerKind::Finger, at(400.0, 100.0, 20.0));
        s.touch_move(2, at(500.0, 100.0, 30.0));
        assert!((s.info().size - 1.0).abs() < 1e-4, "{}", s.info().size);
        // the first finger moved in the pinch drags on from where it went
        s.touch_move(1, at(200.0, 100.0, 32.0));
        s.touch_up(2, at(500.0, 100.0, 40.0));
        s.touch_move(1, at(250.0, 100.0, 45.0));
        assert!((s.info().opacity - 0.75).abs() < 1e-4, "{}", s.info().opacity);
        let out = s.touch_up(1, at(250.0, 100.0, 50.0));
        assert!(!out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        // the pen gone (a while ago), a finger paints again
        s.set_touch_pen_hovering(false);
        s.touches().hover_ended = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(1));
        s.touch_down(1, PointerKind::Finger, at(10.0, 10.0, 100.0));
        s.touch_move(1, at(60.0, 10.0, 120.0));
        assert!(s.touch_up(1, at(60.0, 10.0, 140.0)).contains(&TouchCommand::StrokeEnded));
        // and when it went without a word (not heard from for a while)
        s.set_touch_pen_hovering(true);
        s.touches().pen_hovering = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(1));
        s.touch_down(1, PointerKind::Finger, at(10.0, 30.0, 200.0));
        s.touch_move(1, at(60.0, 30.0, 220.0));
        assert!(s.touch_up(1, at(60.0, 30.0, 240.0)).contains(&TouchCommand::StrokeEnded));
    }

    #[test]
    fn recolor_s_touch_drags_its_reticle_or_taps_it_elsewhere_and_paints_nothing() {
        let s = session();
        s.shared.lock().view = Some(procraft_engine::view::View::from_affine(procraft_engine::geom::Affine::IDENTITY));
        s.recolor_start(32.0, 32.0, 0.0, 0.0, 1.0, 0.0);
        // the app moves the reticle where the touches say
        let obey = |out: Vec<TouchCommand>| {
            for c in &out {
                match *c {
                    TouchCommand::RecolorMoved { x, y } => s.recolor_move_to(x, y),
                    TouchCommand::RecolorTapped { x, y } => s.recolor_tap(x, y),
                    _ => {}
                }
            }
            out
        };
        // a drag past the slop moves it as far as the touch went from where it came down
        obey(s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0)));
        obey(s.touch_move(1, at(200.0, 100.0, 16.0)));
        let out = obey(s.touch_move(1, at(210.0, 110.0, 32.0)));
        assert_eq!(out, vec![TouchCommand::RecolorMoved { x: 142.0, y: 42.0 }]);
        let out = obey(s.touch_up(1, at(210.0, 110.0, 48.0)));
        assert!(!out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        assert_eq!(s.recolor_point(), Some(vec![142.0, 42.0]));
        // a tap puts it where it lands
        obey(s.touch_down(1, PointerKind::Finger, at(10.0, 12.0, 100.0)));
        obey(s.touch_up(1, at(11.0, 12.0, 150.0)));
        assert_eq!(s.recolor_point(), Some(vec![11.0, 12.0]));
        s.recolor_end();
    }

    #[test]
    fn the_companion_s_move_takes_a_lone_press_and_moves_the_view_without_painting() {
        let s = session();
        s.shared.lock().view = Some(procraft_engine::view::View::from_affine(procraft_engine::geom::Affine::IDENTITY));
        s.set_touch_companion(Some(CompanionMode::Move));
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        let out = s.touch_move(1, at(130.0, 120.0, 16.0));
        assert!(out.contains(&TouchCommand::ViewMoved), "{out:?}");
        // a second finger meanwhile does nothing
        assert!(s.touch_down(2, PointerKind::Finger, at(300.0, 300.0, 20.0)).is_empty());
        s.touch_up(2, at(300.0, 300.0, 30.0));
        let out = s.touch_up(1, at(130.0, 120.0, 40.0));
        assert!(!out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        let m = s.view_matrix();
        assert_eq!((m.get(4).copied(), m.get(5).copied()), (Some(30.0), Some(20.0)));
        // off, a press paints again
        s.set_touch_companion(None);
        s.touch_down(1, PointerKind::Finger, at(10.0, 10.0, 100.0));
        s.touch_move(1, at(60.0, 10.0, 120.0));
        let out = s.touch_up(1, at(60.0, 10.0, 140.0));
        assert!(out.contains(&TouchCommand::StrokeEnded), "{out:?}");
    }

    #[test]
    fn one_finger_set_to_move_the_canvas_moves_it_and_the_pen_still_paints() {
        let s = session();
        s.shared.lock().view = Some(procraft_engine::view::View::from_affine(procraft_engine::geom::Affine::IDENTITY));
        let g = crate::gestures::GestureSettings::new(crate::gestures::KeptGestures::default());
        let changed = g.set(crate::gestures::GesturePurpose::General, "ONE_FINGER_PAN".into(), true);
        // painting with a finger goes off with it, and back on turns it off again
        assert_eq!(changed.get("GENERAL.FINGER_PAINT"), Some(&false));
        let settings = g.touch_settings(0.0);
        assert!(settings.one_finger_pan && !settings.finger_paint && settings.touch.is_none());
        s.set_touch_settings(settings);
        // a drag moves the canvas with the finger, painting nothing
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 0.0));
        let out = s.touch_move(1, at(120.0, 110.0, 8.0));
        assert!(!out.contains(&TouchCommand::ViewMoved), "within a tap's slop: {out:?}");
        let out = s.touch_move(1, at(160.0, 140.0, 16.0));
        assert!(out.contains(&TouchCommand::ViewMoved), "{out:?}");
        s.touch_move(1, at(170.0, 145.0, 24.0));
        let out = s.touch_up(1, at(170.0, 145.0, 40.0));
        assert!(!out.contains(&TouchCommand::StrokeEnded), "{out:?}");
        assert!(!s.info().can_undo);
        let m = s.view_matrix();
        assert_eq!((m.get(4).copied(), m.get(5).copied()), (Some(70.0), Some(45.0)));
        // held still, it still picks a colour
        s.touch_down(1, PointerKind::Finger, at(200.0, 200.0, 1000.0));
        assert!(s.touch_tick(1450.0).contains(&TouchCommand::Pick { x: 200.0, y: 200.0 }));
        s.touch_up(1, at(200.0, 200.0, 1500.0));
        // two fingers tapped still undo
        s.touch_down(1, PointerKind::Finger, at(100.0, 100.0, 2000.0));
        s.touch_down(2, PointerKind::Finger, at(200.0, 100.0, 2010.0));
        assert!(s.touch_up(1, at(100.0, 100.0, 2050.0)).contains(&TouchCommand::Undo));
        s.touch_up(2, at(200.0, 100.0, 2060.0));
        // the pen paints, and so does a mouse (a desktop's drawing tool)
        for kind in [PointerKind::Stylus, PointerKind::Mouse] {
            s.touch_down(3, kind, at(10.0, 10.0, 3000.0));
            s.touch_move(3, at(60.0, 10.0, 3020.0));
            assert!(s.touch_up(3, at(60.0, 10.0, 3040.0)).contains(&TouchCommand::StrokeEnded), "{kind:?}");
        }
        // painting with a finger back on: the finger paints again
        assert_eq!(
            g.set(crate::gestures::GesturePurpose::General, "FINGER_PAINT".into(), true).get("GENERAL.ONE_FINGER_PAN"),
            Some(&false)
        );
        s.set_touch_settings(g.touch_settings(0.0));
        s.touch_down(1, PointerKind::Finger, at(10.0, 30.0, 4000.0));
        s.touch_move(1, at(60.0, 30.0, 4020.0));
        assert!(s.touch_up(1, at(60.0, 30.0, 4040.0)).contains(&TouchCommand::StrokeEnded));
    }

    #[test]
    fn continue_filling_fills_each_touch_and_a_slide_moves_its_threshold() {
        let s = session();
        s.set_touch_filling(Some(Fill { r: 1.0, g: 0.0, b: 0.0, threshold: 0.5 }));
        // off the canvas (no view yet) nothing fills, and the touch does nothing else
        let out = s.touch_down(1, PointerKind::Finger, at(10.0, 10.0, 0.0));
        assert!(!out.iter().any(|c| matches!(c, TouchCommand::Pick { .. })), "{out:?}");
        let out = s.touch_up(1, at(10.0, 10.0, 50.0));
        assert!(!out.contains(&TouchCommand::Filled), "{out:?}");

        // a slide's threshold, as the touch's own
        let mut t = s.touches();
        t.mode = Mode::Pour;
        t.down_at = (100.0, 100.0);
        t.pour_last = (100.0, 0.0);
        t.pour_moved = false;
        assert_eq!(CanvasSession::pour_slide(&mut t, (110.0, 100.0), 16.0), None, "within the slop");
        let up = CanvasSession::pour_slide(&mut t, (160.0, 100.0), 32.0).unwrap();
        assert!(up > 0.5 && up < 1.0, "{up}");
        let down = CanvasSession::pour_slide(&mut t, (100.0, 100.0), 48.0).unwrap();
        assert!(down < up, "{down} < {up}");
        t.mode = Mode::None;
        drop(t);
        s.set_touch_filling(None);
        let out = s.touch_down(1, PointerKind::Finger, at(10.0, 10.0, 100.0));
        s.touch_up(1, at(10.0, 10.0, 150.0));
        assert!(!out.contains(&TouchCommand::Filled));
    }

    /// Continue filling's commands among `out`: P a fill asked for, T its threshold slid, K kept,
    /// X taken back, F let go of.
    fn fills(out: &[TouchCommand]) -> String {
        out.iter()
            .filter_map(|c| match c {
                TouchCommand::PourAt { .. } => Some('P'),
                TouchCommand::FillThreshold { .. } => Some('T'),
                TouchCommand::PourEnd { keep: true } => Some('K'),
                TouchCommand::PourEnd { keep: false } => Some('X'),
                TouchCommand::Filled => Some('F'),
                _ => None,
            })
            .collect()
    }

    /// #411: with Continue filling on, every pinch's first finger filled the whole layer at once (on
    /// a large canvas a read of the layer and a flood of it, holding the canvas a good part of a
    /// second) and the second finger took it back, so each zoom began late. As the reference's
    /// one-finger tap, a touch fills once it is one finger's: let go, or slid past the slop; a
    /// second finger landing first leaves it unmade, and the pinch asks for no fill at all.
    #[test]
    fn continue_filling_fills_a_touch_once_it_is_one_finger_s_and_a_pinch_never() {
        let s = session();
        {
            let mut st = s.shared.lock();
            st.window_size = (64, 64);
            st.view = Some(procraft_engine::view::View::fit((64, 64), (64, 64)));
        }
        s.set_touch_filling(Some(Fill { r: 1.0, g: 0.0, b: 0.0, threshold: 0.5 }));
        // a tap: nothing as it lands, filled as it lifts and kept
        assert_eq!(fills(&s.touch_down(1, PointerKind::Finger, at(30.0, 30.0, 0.0))), "");
        assert_eq!(fills(&s.touch_up(1, at(31.0, 30.0, 80.0))), "PKF");
        // held still a long while, then let go: filled as it lifts
        assert_eq!(fills(&s.touch_down(1, PointerKind::Finger, at(30.0, 30.0, 1000.0))), "");
        assert_eq!(fills(&s.touch_move(1, at(32.0, 30.0, 1500.0))), "", "within the slop");
        assert_eq!(fills(&s.touch_up(1, at(32.0, 30.0, 2000.0))), "PKF");
        // slid past the slop (15 points, 30 pixels here): filled there, the slide moving its
        // threshold, kept as it lifts
        assert_eq!(fills(&s.touch_down(1, PointerKind::Finger, at(20.0, 30.0, 3000.0))), "");
        assert_eq!(fills(&s.touch_move(1, at(48.0, 30.0, 3016.0))), "");
        assert_eq!(fills(&s.touch_move(1, at(60.0, 30.0, 3032.0))), "PT");
        assert_eq!(fills(&s.touch_move(1, at(63.0, 30.0, 3048.0))), "T");
        assert_eq!(fills(&s.touch_up(1, at(63.0, 30.0, 3064.0))), "KF");
        // a pinch: the second finger lands before the first is one finger's, and nothing fills
        // however the fingers go and lift
        let mut pinch = String::new();
        pinch += &fills(&s.touch_down(1, PointerKind::Finger, at(20.0, 30.0, 4000.0)));
        pinch += &fills(&s.touch_down(2, PointerKind::Finger, at(44.0, 30.0, 4030.0)));
        for k in 1..=8 {
            let d = 3.0 * k as f32;
            let ms = 4030.0 + 16.0 * f64::from(k);
            pinch += &fills(&s.touch_move(1, at(20.0 - d, 30.0, ms)));
            pinch += &fills(&s.touch_move(2, at(44.0 + d, 30.0, ms)));
        }
        pinch += &fills(&s.touch_up(2, at(68.0, 30.0, 4200.0)));
        pinch += &fills(&s.touch_up(1, at(-4.0, 30.0, 4210.0)));
        assert_eq!(pinch, "", "a pinch asks for no fill");
        // the second finger after a slide filled: that fill taken back, as before
        let mut late = fills(&s.touch_down(1, PointerKind::Finger, at(20.0, 30.0, 5000.0)));
        late += &fills(&s.touch_move(1, at(60.0, 30.0, 5016.0)));
        late += &fills(&s.touch_down(2, PointerKind::Finger, at(10.0, 10.0, 5100.0)));
        late += &fills(&s.touch_up(2, at(10.0, 10.0, 5150.0)));
        late += &fills(&s.touch_up(1, at(60.0, 30.0, 5160.0)));
        assert_eq!(late, "PTX");
        // called off before it filled: nothing made, nothing to end
        assert_eq!(fills(&s.touch_down(1, PointerKind::Finger, at(30.0, 30.0, 6000.0))), "");
        assert_eq!(fills(&s.touch_cancel()), "");
        // off the artwork nothing ever fills
        s.shared.lock().view = None;
        let mut off = fills(&s.touch_down(1, PointerKind::Finger, at(30.0, 30.0, 7000.0)));
        off += &fills(&s.touch_up(1, at(30.0, 30.0, 7050.0)));
        assert_eq!(off, "");
    }

    /// One finger of a tap on a real screen: when it lands and lifts (ms), and how far (points)
    /// it drifts from where it landed by the time it lifts, which way (radians).
    #[derive(Clone, Copy, Debug)]
    struct Finger {
        lands: f64,
        lifts: f64,
        drift: f32,
        towards: f32,
    }

    /// Fingers tapped as a real screen reports them: each wobbles `wobble` points about its
    /// drifting path, all the fingers' moves reported every `every` ms, in one event (as Android
    /// gives them) or each its own (as the desktop does). The touches' waits run as they come due,
    /// as the apps run them. What the touches asked for.
    fn real_tap(s: &CanvasSession, fingers: &[Finger], wobble: f32, every: f64, batched: bool) -> Vec<TouchCommand> {
        let scale = s.shared.lock().display_scale;
        let at_time = |i: usize, ms: f64, k: usize| {
            let f = fingers[i];
            let gone = ((ms - f.lands) / (f.lifts - f.lands).max(1.0)).clamp(0.0, 1.0) as f32;
            let base = (200.0 + 140.0 * i as f32, 300.0 + 15.0 * (i * i) as f32);
            let shake = if ms <= f.lands {
                (0.0, 0.0)
            } else {
                ((k as f32 * 2.4 + i as f32).sin(), (k as f32 * 3.7 + i as f32).cos())
            };
            let x = base.0 + scale * (f.drift * gone * f.towards.cos() + wobble * shake.0);
            let y = base.1 + scale * (f.drift * gone * f.towards.sin() + wobble * shake.1);
            at(x, y, ms)
        };
        // downs, then moves, then lifts, at a time
        let mut events: Vec<(f64, u8, usize)> = Vec::new();
        for (i, f) in fingers.iter().enumerate() {
            events.push((f.lands, 0, i));
            events.push((f.lifts, 2, i));
        }
        let start = fingers.iter().map(|f| f.lands).fold(f64::MAX, f64::min);
        let end = fingers.iter().map(|f| f.lifts).fold(0.0, f64::max);
        let mut ms = start + every;
        while ms < end {
            events.push((ms, 1, 0));
            ms += every;
        }
        events.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut out = Vec::new();
        let mut down = vec![false; fingers.len()];
        for (k, (ms, what, i)) in events.into_iter().enumerate() {
            while let Some(due) = s.touch_deadline().filter(|due| *due <= ms) {
                out.extend(s.touch_tick(due));
            }
            match what {
                0 => {
                    down[i] = true;
                    out.extend(s.touch_down(i as u64 + 1, PointerKind::Finger, at_time(i, ms, k)));
                }
                1 => {
                    let moves: Vec<TouchMove> = (0..fingers.len())
                        .filter(|j| down[*j])
                        .map(|j| TouchMove { id: j as u64 + 1, samples: at_time(j, ms, k) })
                        .collect();
                    if batched {
                        out.extend(s.touch_moves(moves));
                    } else {
                        for m in moves {
                            out.extend(s.touch_move(m.id, m.samples));
                        }
                    }
                }
                _ => {
                    down[i] = false;
                    out.extend(s.touch_up(i as u64 + 1, at_time(i, ms, k)));
                }
            }
        }
        out
    }

    /// Three fingers tapped as hands tap them (ms): landing up to 100 apart and lifting up to 100
    /// apart, in any order, each drifting a few points from where it landed as it presses and
    /// lifts (the first, painting until the second lands, too).
    fn hands_three_finger_taps() -> Vec<Vec<Finger>> {
        let finger = |lands, lifts, drift, towards| Finger { lands, lifts, drift, towards };
        vec![
            // nearly together
            vec![finger(0.0, 100.0, 0.0, 0.0), finger(8.0, 100.0, 1.0, 2.0), finger(16.0, 108.0, 1.0, 4.0)],
            // one after another, lifting in the order they landed
            vec![finger(0.0, 150.0, 3.0, 0.0), finger(30.0, 170.0, 3.0, 2.1), finger(60.0, 200.0, 3.0, 4.2)],
            // 100 apart down and up, the first lifting last
            vec![finger(0.0, 290.0, 5.0, 1.0), finger(50.0, 190.0, 4.0, 3.0), finger(100.0, 230.0, 5.0, 5.0)],
            // the last landing just before the first lifts
            vec![finger(0.0, 180.0, 2.0, 0.5), finger(90.0, 260.0, 4.0, 2.5), finger(100.0, 280.0, 2.0, 4.5)],
            // slow: all three down most of a tap's time
            vec![finger(0.0, 380.0, 6.0, 0.0), finger(60.0, 420.0, 6.0, 2.1), finger(100.0, 400.0, 6.0, 4.2)],
        ]
    }

    /// Whether what the touches asked for is one redo and nothing else a tap could do.
    fn redid_once(out: &[TouchCommand]) -> bool {
        let redone = out.iter().filter(|c| **c == TouchCommand::Redo).count();
        redone == 1
            && !out
                .iter()
                .any(|c| matches!(c, TouchCommand::Undo | TouchCommand::StrokeEnded | TouchCommand::ToggleBars))
    }

    #[test]
    fn three_fingers_tapped_as_hands_tap_them_redo_once() {
        // a desktop's screen at a point a pixel, a tablet's at two
        for scale in [1.0, 2.0] {
            for finger_paint in [true, false] {
                // Android hands every finger's move in one event; the desktop each its own
                for batched in [true, false] {
                    for (k, fingers) in hands_three_finger_taps().iter().enumerate() {
                        let s = session();
                        s.set_display_scale(scale);
                        s.set_touch_settings(TouchSettings { finger_paint, ..TouchSettings::default() });
                        let out = real_tap(&s, fingers, 1.0, 8.0, batched);
                        assert!(
                            redid_once(&out),
                            "tap {k} at {scale}, painting {finger_paint}, batched {batched}: {out:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn three_fingers_tapped_with_the_pen_near_or_a_panel_open_redo_once() {
        for (k, fingers) in hands_three_finger_taps().iter().enumerate() {
            // the pen held over the screen
            let s = session();
            s.set_touch_pen_hovering(true);
            assert!(redid_once(&real_tap(&s, fingers, 1.0, 8.0, true)), "tap {k}, the pen near");
            // a panel open: the first finger waits to be a tap or a drag, then the others land
            let s = session();
            s.set_touch_panel_open(true);
            let out = real_tap(&s, fingers, 1.0, 8.0, true);
            assert!(redid_once(&out) && !out.contains(&TouchCommand::PanelTapped), "tap {k}, a panel open: {out:?}");
        }
    }

    #[test]
    fn three_fingers_that_went_somewhere_or_stayed_are_no_redo() {
        let finger = |lands, lifts, drift, towards| Finger { lands, lifts, drift, towards };
        // each gone past a tap's reach
        let s = session();
        let slid: Vec<Finger> = (0..3).map(|i| finger(30.0 * f64::from(i), 200.0, 20.0, 0.0)).collect();
        assert!(!real_tap(&s, &slid, 0.0, 8.0, true).contains(&TouchCommand::Redo));
        // all three down longer than a tap
        let s = session();
        let held: Vec<Finger> =
            (0..3).map(|i| finger(30.0 * f64::from(i), 400.0 + 10.0 * f64::from(i), 0.0, 0.0)).collect();
        assert!(!real_tap(&s, &held, 0.0, 8.0, true).contains(&TouchCommand::Redo));
        // turned off
        let s = session();
        s.set_touch_settings(TouchSettings { undo_taps: false, ..TouchSettings::default() });
        assert!(!real_tap(&s, &hands_three_finger_taps()[1], 1.0, 8.0, true).contains(&TouchCommand::Redo));
    }

    /// Three fingers tapped on an iPad, as its touches come: two pixels a point, every finger that
    /// moved in one event 120 times a second, each with the two samples the system coalesced since
    /// the last; the Pencil held over the glass (its hover as the iPad reports it) or not. Then
    /// the same when the system takes the touches back as they land (as its own three-finger
    /// editing gestures do where they aren't turned off): nothing is redone, nothing is left
    /// down, and the next tap redoes.
    #[test]
    fn three_fingers_tapped_on_an_ipad_redo_once_and_a_tap_the_system_took_back_does_nothing() {
        // (lands, lifts) ms, each finger 140 points from the last
        let fingers = [(0.0, 120.0), (20.0, 130.0), (45.0, 140.0)];
        let place = |i: usize, ms: f64| {
            let wobble = (ms * 0.3 + i as f64).sin() as f32;
            (2.0 * (300.0 + 140.0 * i as f32 + wobble), 2.0 * (400.0 + 20.0 * i as f32))
        };
        let samples = |i: usize, ms: f64, coalesced: bool| -> Vec<PenSample> {
            let times = if coalesced { vec![ms - 1000.0 / 240.0, ms] } else { vec![ms] };
            times
                .into_iter()
                .map(|t| {
                    let (x, y) = place(i, t);
                    PenSample { x, y, pressure: 1.0, tilt: 0.0, orientation: 0.0, time_ms: t, roll: 0.0 }
                })
                .collect()
        };
        let tap = |s: &CanvasSession, from: f64, taken_back: bool| {
            let mut out = Vec::new();
            let mut down = [false; 3];
            let mut ms = from;
            let end = from + 150.0;
            while ms <= end {
                while let Some(due) = s.touch_deadline().filter(|due| *due <= ms) {
                    out.extend(s.touch_tick(due));
                }
                for (i, &(lands, lifts)) in fingers.iter().enumerate() {
                    if !down[i] && ms >= from + lands && ms < from + lifts {
                        down[i] = true;
                        out.extend(s.touch_down(i as u64 + 1, PointerKind::Finger, samples(i, ms, false)));
                    }
                }
                if taken_back && down.iter().all(|d| *d) {
                    // the system's gesture took them: each called off
                    for i in 0..3 {
                        out.extend(s.touch_cancel_one(i as u64 + 1));
                    }
                    return out;
                }
                let moves: Vec<TouchMove> = (0..3)
                    .filter(|&i| down[i] && ms < from + fingers[i].1)
                    .map(|i| TouchMove { id: i as u64 + 1, samples: samples(i, ms, true) })
                    .collect();
                if !moves.is_empty() {
                    out.extend(s.touch_moves(moves));
                }
                for (i, &(_, lifts)) in fingers.iter().enumerate() {
                    if down[i] && ms + 1000.0 / 120.0 > from + lifts {
                        down[i] = false;
                        out.extend(s.touch_up(i as u64 + 1, samples(i, from + lifts, false)));
                    }
                }
                ms += 1000.0 / 120.0;
            }
            out
        };
        for hovering in [false, true] {
            let s = session();
            s.set_display_scale(2.0);
            if hovering {
                s.touch_pen_hover(Some(PenHover { x: 900.0, y: 300.0, height: 0.4, time_ms: 0.0 }));
            }
            let out = tap(&s, 1000.0, false);
            assert!(redid_once(&out), "hovering {hovering}: {out:?}");
            // taken back as they land: no redo, no undo, nothing painted, nothing left down
            let out = tap(&s, 2000.0, true);
            assert!(
                !out.iter().any(|c| matches!(c, TouchCommand::Redo | TouchCommand::Undo | TouchCommand::StrokeEnded)),
                "hovering {hovering}, taken back: {out:?}"
            );
            assert!(s.touches().down.is_empty(), "hovering {hovering}: touches left down");
            // and the next tap redoes
            let out = tap(&s, 3000.0, false);
            assert!(redid_once(&out), "hovering {hovering}, after: {out:?}");
        }
    }

    /// What the touches asked of the app about the QuickMenu, and whether they did anything else
    /// a second finger would (undo, redo, move the view, paint).
    fn quick_menu_said(out: &[TouchCommand]) -> (Vec<TouchCommand>, bool) {
        let said = out
            .iter()
            .filter(|c| {
                matches!(
                    c,
                    TouchCommand::QuickMenu { .. }
                        | TouchCommand::QuickMenuAim { .. }
                        | TouchCommand::QuickMenuLetGo { .. }
                )
            })
            .cloned()
            .collect();
        let other = out.iter().any(|c| {
            matches!(
                c,
                TouchCommand::Undo
                    | TouchCommand::Redo
                    | TouchCommand::ViewMoved
                    | TouchCommand::Fit
                    | TouchCommand::StrokeEnded
                    | TouchCommand::Cursor { .. }
            )
        });
        (said, other)
    }

    fn touch_opens_the_quick_menu() -> std::sync::Arc<CanvasSession> {
        let s = session();
        s.set_display_scale(2.0);
        s.set_touch_settings(TouchSettings { touch: Some(GestureAction::QuickMenu), ..TouchSettings::default() });
        s
    }

    /// The finger that opened the QuickMenu (Touch) goes on to aim at its buttons and, lifted,
    /// has the app tap the one it aims at (a tap and a flick): it paints nothing on the way.
    #[test]
    fn the_touch_that_opens_the_quick_menu_aims_at_its_buttons_until_it_lifts() {
        let s = touch_opens_the_quick_menu();
        let (said, other) = quick_menu_said(&s.touch_down(1, PointerKind::Finger, at(600.0, 600.0, 0.0)));
        assert_eq!((said, other), (vec![TouchCommand::QuickMenu { x: 600.0, y: 600.0 }], false));
        let mut all = Vec::new();
        for k in 1..=10 {
            all.extend(s.touch_move(1, at(600.0 + 40.0 * k as f32, 600.0 - 8.0 * k as f32, 8.0 * k as f64)));
        }
        let (said, other) = quick_menu_said(&all);
        assert_eq!(said.len(), 10, "{all:?}");
        assert_eq!(said.last(), Some(&TouchCommand::QuickMenuAim { x: 1000.0, y: 520.0 }));
        assert!(!other, "{all:?}");
        let out = s.touch_up(1, at(1000.0, 520.0, 90.0));
        let (said, other) = quick_menu_said(&out);
        assert_eq!(said, vec![TouchCommand::QuickMenuLetGo { x: 1000.0, y: 520.0, run: true }]);
        assert!(!other, "{out:?}");
        assert!(s.touches().down.is_empty());
        // a tap: let go where it landed (the app finds it aims at nothing, and the menu stays)
        s.touch_down(1, PointerKind::Finger, at(600.0, 600.0, 1000.0));
        let (said, _) = quick_menu_said(&s.touch_up(1, at(600.0, 600.0, 1060.0)));
        assert_eq!(said, vec![TouchCommand::QuickMenuLetGo { x: 600.0, y: 600.0, run: true }]);
    }

    /// Before, the finger that opened the QuickMenu was left doing nothing on the canvas, and a
    /// second touch on the menu (a button or the middle held) made the two a gesture: the canvas
    /// turned and zoomed, and two held still undid again and again. The menu's touches are its own.
    #[test]
    fn touches_on_the_quick_menu_while_its_touch_is_held_do_nothing_to_the_canvas() {
        let s = touch_opens_the_quick_menu();
        s.touch_down(1, PointerKind::Finger, at(600.0, 600.0, 0.0));
        // a second finger held on a button for a second and a half, a little wobble on it
        let mut out = s.touch_down(2, PointerKind::Finger, at(980.0, 520.0, 300.0));
        for k in 0..150 {
            let (u, v) = ((k as f32 * 2.4).sin(), (k as f32 * 3.7).cos());
            let ms = 300.0 + 10.0 * k as f64;
            out.extend(s.touch_move(2, at(980.0 + u, 520.0 + v, ms)));
            if let Some(due) = s.touch_deadline().filter(|due| *due <= ms) {
                out.extend(s.touch_tick(due));
            }
        }
        out.extend(s.touch_tick(1900.0));
        out.extend(s.touch_up(2, at(980.0, 520.0, 1800.0)));
        let (said, other) = quick_menu_said(&out);
        assert!(said.is_empty() && !other, "{out:?}");
        // a quick tap of a second finger: no undo either
        let mut out = s.touch_down(2, PointerKind::Finger, at(600.0, 440.0, 2000.0));
        out.extend(s.touch_up(2, at(600.0, 440.0, 2060.0)));
        assert_eq!(quick_menu_said(&out), (Vec::new(), false), "{out:?}");
        // pinched apart: the view stays
        let view = s.shared.lock().view.map(|v| v.zoom());
        let mut out = s.touch_down(2, PointerKind::Finger, at(700.0, 600.0, 2200.0));
        for k in 1..=20 {
            out.extend(s.touch_moves(vec![
                TouchMove { id: 1, samples: at(600.0 - 10.0 * k as f32, 600.0, 2200.0 + 10.0 * k as f64) },
                TouchMove { id: 2, samples: at(700.0 + 10.0 * k as f32, 600.0, 2200.0 + 10.0 * k as f64) },
            ]));
        }
        let (said, other) = quick_menu_said(&out);
        assert!(!other, "{out:?}");
        assert!(said.iter().all(|c| matches!(c, TouchCommand::QuickMenuAim { .. })), "{said:?}");
        assert_eq!(s.shared.lock().view.map(|v| v.zoom()), view);
        // the menu's touch still aims, and lifts to tap; the other then does nothing until it lifts
        let (said, _) = quick_menu_said(&s.touch_up(1, at(400.0, 600.0, 2500.0)));
        assert_eq!(said, vec![TouchCommand::QuickMenuLetGo { x: 400.0, y: 600.0, run: true }]);
        let mut out = s.touch_move(2, at(950.0, 600.0, 2550.0));
        out.extend(s.touch_down(3, PointerKind::Finger, at(300.0, 300.0, 2560.0)));
        out.extend(s.touch_up(3, at(300.0, 300.0, 2600.0)));
        out.extend(s.touch_up(2, at(950.0, 600.0, 2610.0)));
        assert_eq!(quick_menu_said(&out), (Vec::new(), false), "{out:?}");
        assert!(s.touches().down.is_empty());
        // and the next touch opens the menu again
        let (said, _) = quick_menu_said(&s.touch_down(1, PointerKind::Finger, at(500.0, 500.0, 3000.0)));
        assert_eq!(said, vec![TouchCommand::QuickMenu { x: 500.0, y: 500.0 }]);
    }

    /// Opened by a finger held still (Touch and hold), or by a touch with the modify button held
    /// (□ + Touch, □ + Pen), the menu is aimed at by that touch alike; called off, it taps nothing.
    #[test]
    fn every_touch_that_opens_the_quick_menu_aims_at_it() {
        // held still
        let s = session();
        s.set_touch_settings(TouchSettings { hold: Some(GestureAction::QuickMenu), ..TouchSettings::default() });
        s.touch_down(7, PointerKind::Finger, at(200.0, 200.0, 0.0));
        let (said, _) = quick_menu_said(&s.touch_tick(400.0));
        assert_eq!(said, vec![TouchCommand::QuickMenu { x: 200.0, y: 200.0 }]);
        let (said, _) = quick_menu_said(&s.touch_move(7, at(260.0, 120.0, 450.0)));
        assert_eq!(said, vec![TouchCommand::QuickMenuAim { x: 260.0, y: 120.0 }]);
        assert_eq!(
            quick_menu_said(&s.touch_down(8, PointerKind::Finger, at(300.0, 200.0, 460.0))),
            (Vec::new(), false)
        );
        assert_eq!(quick_menu_said(&s.touch_up(8, at(300.0, 200.0, 500.0))), (Vec::new(), false));
        let (said, _) = quick_menu_said(&s.touch_up(7, at(260.0, 120.0, 520.0)));
        assert_eq!(said, vec![TouchCommand::QuickMenuLetGo { x: 260.0, y: 120.0, run: true }]);
        // the modify button held: a finger, and the pen
        for kind in [PointerKind::Finger, PointerKind::Stylus] {
            let s = session();
            s.set_touch_settings(TouchSettings {
                modify_touch: Some(GestureAction::QuickMenu),
                modify_pen: Some(GestureAction::QuickMenu),
                ..TouchSettings::default()
            });
            s.set_modify_held(true);
            let (said, other) = quick_menu_said(&s.touch_down(1, kind, at(50.0, 60.0, 0.0)));
            assert_eq!((said, other), (vec![TouchCommand::QuickMenu { x: 50.0, y: 60.0 }], false), "{kind:?}");
            let (said, other) = quick_menu_said(&s.touch_move(1, at(150.0, 60.0, 40.0)));
            assert_eq!((said, other), (vec![TouchCommand::QuickMenuAim { x: 150.0, y: 60.0 }], false), "{kind:?}");
            let (said, _) = quick_menu_said(&s.touch_up(1, at(150.0, 60.0, 60.0)));
            assert_eq!(said, vec![TouchCommand::QuickMenuLetGo { x: 150.0, y: 60.0, run: true }], "{kind:?}");
            // a touch used the button: its tap does nothing
            assert!(s.set_modify_held(false), "{kind:?}");
        }
        // called off by the system: it taps nothing
        let s = touch_opens_the_quick_menu();
        s.touch_down(1, PointerKind::Finger, at(600.0, 600.0, 0.0));
        s.touch_move(1, at(700.0, 600.0, 30.0));
        let (said, _) = quick_menu_said(&s.touch_cancel());
        assert_eq!(said, vec![TouchCommand::QuickMenuLetGo { x: 700.0, y: 600.0, run: false }]);
        assert!(s.touches().down.is_empty());
    }
}
