//! A tablet's tools as Wayland's tablet protocol gives them: each says what changed (its place,
//! pressure, tilt, tip, buttons), then a frame, and what the group came to is handed on then. Kept
//! apart from the protocol (`wayland`), so that what frames come to is tested everywhere with
//! events made up for it.

// what reads the protocol is Linux's; what its frames come to is tested everywhere
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::collections::HashMap;
use std::hash::Hash;

use super::{FLAG_BARREL, FLAG_ERASER, FLAG_SECOND_BARREL, PenEvent};

/// The pens' ids, apart from the platform's touches and the mouse's.
const FIRST_ID: u64 = 0x5045_4E00_0000;
/// The barrel's buttons (linux/input-event-codes.h: BTN_STYLUS, BTN_STYLUS2, BTN_STYLUS3).
const BARREL_BUTTONS: [u32; 3] = [0x14b, 0x14c, 0x149];
/// The first barrel button (BTN_STYLUS); the others are its second (a third, where a pen has one,
/// does as the second).
const FIRST_BARREL: u32 = 0x14b;

/// One event of a tablet tool's, as the protocol gives them: each group of them ends with a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ToolEvent {
    /// What the tool is: a pen's eraser end (true) or another tool.
    Kind {
        eraser: bool,
    },
    /// It says it gives a pressure (one that doesn't, a tablet's mouse or puck, presses fully, as a
    /// mouse does).
    GivesPressure,
    /// It says how it leans.
    GivesTilt,
    /// Came into the tablet's range over a surface: the window's (true) or another.
    ProximityIn {
        on_window: bool,
    },
    ProximityOut,
    /// The tip touched the tablet, or left it.
    Down,
    Up,
    /// Where it is on the surface, logical pixels.
    Motion {
        x: f64,
        y: f64,
    },
    /// 0..65535.
    Pressure(u32),
    /// Degrees towards the right and towards the user (each −90..90).
    Tilt {
        x: f64,
        y: f64,
    },
    /// Its barrel's turn, degrees clockwise from the pen's own neutral turn.
    Rotation(f64),
    Button {
        button: u32,
        pressed: bool,
    },
    /// The end of a group.
    Frame,
    /// The tool is gone (its tablet unplugged, say): no frame follows.
    Removed,
}

/// What a tool's group came to: its pose and buttons as they now are, and what it did.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ToolFrame {
    pub id: u64,
    /// Its lean (none: it doesn't say how it leans) and its barrel roll, radians clockwise.
    pub lean: Option<(f32, f32)>,
    pub roll: Option<f32>,
    /// Its pen flags: the barrel's buttons held, its eraser end.
    pub flags: u32,
    /// The barrel buttons' flags pressed and let go within the group: held a moment before
    /// `flags`, for each press to count.
    pub clicked: u32,
    pub events: Vec<PenEvent>,
}

/// A tool as its events build up between frames.
#[derive(Default)]
struct Tool {
    id: u64,
    eraser: bool,
    /// Over the window (in range over its surface), and leaving it in this group.
    over: bool,
    leaving: bool,
    at: (f64, f64),
    gives_pressure: bool,
    pressure: f32,
    /// Whether it says how it leans (the tilt capability, or a tilt heard), and its last tilts.
    tilts: bool,
    tilt: Option<(f64, f64)>,
    roll: Option<f32>,
    /// The tip on the tablet, and as the app was last told.
    tip: bool,
    told_tip: bool,
    /// The tip came down in this group: the most it pressed since (a tap down and up in one group
    /// still draws, as hard as it pressed).
    landed: Option<f32>,
    /// The barrel's buttons held, and those pressed in this group.
    held: Vec<u32>,
    pressed: Vec<u32>,
}

/// The tablet's tools by the protocol's key for each (an object id; a number in tests).
pub(crate) struct Tools<K> {
    tools: HashMap<K, Tool>,
    next_id: u64,
}

impl<K> Default for Tools<K> {
    fn default() -> Self {
        Tools { tools: HashMap::new(), next_id: FIRST_ID }
    }
}

impl<K: Eq + Hash + Clone> Tools<K> {
    /// Tool `key` said `event`: what its group came to, at the group's end (a frame, or the tool
    /// removed), while it is over the window.
    pub fn event(&mut self, key: &K, event: ToolEvent) -> Option<ToolFrame> {
        if !self.tools.contains_key(key) {
            let id = self.next_id;
            self.next_id += 1;
            self.tools.insert(key.clone(), Tool { id, ..Tool::default() });
        }
        let t = self.tools.get_mut(key)?;
        match event {
            ToolEvent::Kind { eraser } => t.eraser = eraser,
            ToolEvent::GivesPressure => t.gives_pressure = true,
            ToolEvent::GivesTilt => t.tilts = true,
            ToolEvent::ProximityIn { on_window } => {
                t.over = on_window;
                t.leaving = false;
            }
            ToolEvent::ProximityOut => t.leaving = t.over,
            ToolEvent::Down => {
                t.tip = true;
                t.landed = Some(t.pressure);
            }
            ToolEvent::Up => t.tip = false,
            ToolEvent::Motion { x, y } => t.at = (x, y),
            ToolEvent::Pressure(raw) => {
                t.gives_pressure = true;
                t.pressure = pressure_of(raw);
                if t.tip
                    && let Some(most) = &mut t.landed
                {
                    *most = most.max(t.pressure);
                }
            }
            ToolEvent::Tilt { x, y } => t.tilt = Some((x, y)),
            ToolEvent::Rotation(degrees) => t.roll = Some((degrees as f32).to_radians()),
            ToolEvent::Button { button, pressed } if BARREL_BUTTONS.contains(&button) => {
                t.held.retain(|b| *b != button);
                if pressed {
                    t.held.push(button);
                    t.pressed.push(button);
                }
            }
            ToolEvent::Button { .. } => {}
            ToolEvent::Frame => return frame(t),
            ToolEvent::Removed => {
                // gone over the window: its stroke ends, and it leaves
                t.leaving = t.over;
                let out = frame(t);
                self.tools.remove(key);
                return out;
            }
        }
        None
    }
}

/// What tool `t` did in the group just ended, if it is over the window or just left it.
fn frame(t: &mut Tool) -> Option<ToolFrame> {
    let landed = t.landed.take();
    let pressed = std::mem::take(&mut t.pressed);
    if !t.over && !t.leaving {
        return None;
    }
    let lean =
        (t.tilts || t.tilt.is_some()).then(|| t.tilt.map_or((0.0, 0.0), |(x, y)| super::lean_of(x as f32, y as f32)));
    let held = barrel_flags(&t.held);
    let clicked = barrel_flags(&pressed) & !held;
    let flags = held | if t.eraser { FLAG_ERASER } else { 0 };
    let pressure = |p: f32| if t.gives_pressure { p } else { 1.0 };
    let (id, (x, y)) = (t.id, t.at);
    let down = t.tip && !t.leaving;
    let mut events = Vec::new();
    match (down, t.told_tip) {
        (true, false) => events.push(PenEvent::Down { id, x, y, pressure: pressure(t.pressure) }),
        (true, true) => events.push(PenEvent::Move { id, x, y, pressure: pressure(t.pressure) }),
        (false, true) => events.push(PenEvent::Up { id, x, y, pressure: pressure(t.pressure) }),
        (false, false) => match landed {
            // down and up within the group: a tap
            Some(most) => {
                events.push(PenEvent::Down { id, x, y, pressure: pressure(most) });
                events.push(PenEvent::Up { id, x, y, pressure: pressure(most) });
            }
            None if !t.leaving => events.push(PenEvent::Hover { id, x, y }),
            None => {}
        },
    }
    t.told_tip = down;
    if t.leaving {
        events.push(PenEvent::Gone);
        t.over = false;
        t.leaving = false;
        t.tip = false;
    }
    Some(ToolFrame { id, lean, roll: t.roll, flags, clicked, events })
}

/// The pen flags of barrel `buttons` held.
fn barrel_flags(buttons: &[u32]) -> u32 {
    let first = if buttons.contains(&FIRST_BARREL) { FLAG_BARREL } else { 0 };
    let second = if buttons.iter().any(|b| *b != FIRST_BARREL) { FLAG_SECOND_BARREL } else { 0 };
    first | second
}

/// A pressure as the protocol gives it (0..65535) as 0..1.
fn pressure_of(raw: u32) -> f32 {
    raw.min(65535) as f32 / 65535.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use ToolEvent as E;

    /// Feeds `events` of tool 7, then gives what its frames came to.
    fn run(tools: &mut Tools<u32>, events: &[ToolEvent]) -> Vec<ToolFrame> {
        run_as(tools, 7, events)
    }

    fn run_as(tools: &mut Tools<u32>, key: u32, events: &[ToolEvent]) -> Vec<ToolFrame> {
        events.iter().filter_map(|e| tools.event(&key, *e)).collect()
    }

    /// The pen events of `frames`, each as its kind and its pressure (none: hovering or gone).
    fn told(frames: &[ToolFrame]) -> Vec<(&'static str, Option<f32>)> {
        frames
            .iter()
            .flat_map(|f| &f.events)
            .map(|e| match *e {
                PenEvent::Hover { .. } => ("hover", None),
                PenEvent::Down { pressure, .. } => ("down", Some(pressure)),
                PenEvent::Move { pressure, .. } => ("move", Some(pressure)),
                PenEvent::Up { pressure, .. } => ("up", Some(pressure)),
                PenEvent::Gone => ("gone", None),
            })
            .collect()
    }

    fn kinds(frames: &[ToolFrame]) -> Vec<&'static str> {
        told(frames).into_iter().map(|(kind, _)| kind).collect()
    }

    /// The tool in range over the window and hovering, saying it gives a pressure.
    fn hovering(tools: &mut Tools<u32>) {
        let near = [E::GivesPressure, E::ProximityIn { on_window: true }, E::Motion { x: 10.0, y: 20.0 }, E::Frame];
        assert_eq!(kinds(&run(tools, &near)), ["hover"]);
    }

    #[test]
    fn a_tools_events_come_out_once_a_frame_whatever_the_frame_changed() {
        let mut tools = Tools::default();
        // it describes itself and comes in over the window: nothing until its frame
        let near = [E::GivesPressure, E::ProximityIn { on_window: true }, E::Motion { x: 10.0, y: 20.0 }];
        assert!(run(&mut tools, &near).is_empty());
        let hover = run(&mut tools, &[E::Frame]);
        assert_eq!(hover.len(), 1);
        assert_eq!(hover[0].events, [PenEvent::Hover { id: FIRST_ID, x: 10.0, y: 20.0 }]);
        // down, moves and up: one event a frame, however many of its axes the frame changed
        let down = run(&mut tools, &[E::Down, E::Pressure(0), E::Motion { x: 11.0, y: 20.0 }, E::Frame]);
        let moved = run(&mut tools, &[E::Pressure(65535), E::Tilt { x: 30.0, y: 0.0 }, E::Motion { x: 12.0, y: 21.0 }]);
        assert!(moved.is_empty(), "nothing before its frame");
        let moved = run(&mut tools, &[E::Frame]);
        let pressed = run(&mut tools, &[E::Pressure(32768), E::Frame]);
        let up = run(&mut tools, &[E::Up, E::Pressure(0), E::Frame]);
        assert_eq!(kinds(&down), ["down"]);
        assert_eq!(kinds(&moved), ["move"]);
        assert_eq!(kinds(&pressed), ["move"]);
        assert_eq!(kinds(&up), ["up"]);
        // the place held from frame to frame, where a frame doesn't move it
        let id = FIRST_ID;
        assert_eq!(pressed[0].events, [PenEvent::Move { id, x: 12.0, y: 21.0, pressure: 32768.0 / 65535.0 }]);
        // hovering again; a frame with nothing in it says where it still is
        assert_eq!(kinds(&run(&mut tools, &[E::Motion { x: 5.0, y: 5.0 }, E::Frame])), ["hover"]);
        assert_eq!(run(&mut tools, &[E::Frame])[0].events, [PenEvent::Hover { id, x: 5.0, y: 5.0 }]);
    }

    #[test]
    fn a_tap_down_and_up_within_one_frame_draws_as_hard_as_it_pressed() {
        let mut tools = Tools::default();
        hovering(&mut tools);
        // pressed and lifted before the frame, the pressure falling to nothing as it lifts
        let tap = run(&mut tools, &[E::Down, E::Pressure(30000), E::Pressure(20000), E::Up, E::Pressure(0), E::Frame]);
        assert_eq!(told(&tap), [("down", Some(30000.0 / 65535.0)), ("up", Some(30000.0 / 65535.0))]);
        // then hovering, not drawing on
        assert_eq!(kinds(&run(&mut tools, &[E::Frame])), ["hover"]);
        // its pressure given before its tip
        let tap = run(&mut tools, &[E::Pressure(50000), E::Down, E::Up, E::Frame]);
        assert_eq!(told(&tap), [("down", Some(50000.0 / 65535.0)), ("up", Some(50000.0 / 65535.0))]);
        // a tap as it leaves the tablet's range: drawn, then gone
        let tap = run(&mut tools, &[E::Down, E::Up, E::ProximityOut, E::Frame]);
        assert_eq!(kinds(&tap), ["down", "up", "gone"]);
        // a tap over another surface draws nothing here
        let away = [E::ProximityIn { on_window: false }, E::Down, E::Up, E::Frame];
        assert!(run(&mut tools, &away).is_empty());
    }

    #[test]
    fn a_tool_removed_mid_stroke_ends_its_stroke_and_goes() {
        let mut tools = Tools::default();
        hovering(&mut tools);
        assert_eq!(kinds(&run(&mut tools, &[E::Down, E::Pressure(40000), E::Frame])), ["down"]);
        // unplugged: no frame comes after it
        let removed = run(&mut tools, &[E::Removed]);
        assert_eq!(told(&removed), [("up", Some(40000.0 / 65535.0)), ("gone", None)]);
        assert_eq!(removed[0].id, FIRST_ID);
        // removed while hovering: gone, nothing lifted
        hovering(&mut tools);
        assert_eq!(kinds(&run(&mut tools, &[E::Removed])), ["gone"]);
        // removed after leaving the tablet's range (as the protocol has it), or away from the
        // window: nothing more
        hovering(&mut tools);
        assert_eq!(kinds(&run(&mut tools, &[E::ProximityOut, E::Frame])), ["gone"]);
        assert!(run(&mut tools, &[E::Removed]).is_empty());
        assert!(run(&mut tools, &[E::ProximityIn { on_window: false }, E::Down, E::Frame, E::Removed]).is_empty());
        // a tool after it, even under the same key, is a pointer of its own
        let ids: Vec<u64> = (0..2)
            .map(|_| {
                let out = run(&mut tools, &[E::ProximityIn { on_window: true }, E::Frame]);
                run(&mut tools, &[E::Removed]);
                out[0].id
            })
            .collect();
        assert_ne!(ids[0], ids[1]);
        assert!(ids.iter().all(|id| *id > FIRST_ID));
    }

    #[test]
    fn a_tool_without_pressure_draws_at_full_pressure_as_a_mouse_does() {
        // a tablet's mouse or puck: no pressure said, none given
        let mut tools = Tools::default();
        let down = run(&mut tools, &[E::Kind { eraser: false }, E::ProximityIn { on_window: true }, E::Down, E::Frame]);
        assert_eq!(told(&down), [("down", Some(1.0))]);
        assert_eq!(told(&run(&mut tools, &[E::Motion { x: 3.0, y: 4.0 }, E::Frame])), [("move", Some(1.0))]);
        assert_eq!(told(&run(&mut tools, &[E::Up, E::Frame])), [("up", Some(1.0))]);
        assert_eq!(told(&run(&mut tools, &[E::Down, E::Up, E::Frame])), [("down", Some(1.0)), ("up", Some(1.0))]);
        // a pen saying it gives a pressure presses as hard as it says, nothing until it says
        let pen = [E::GivesPressure, E::ProximityIn { on_window: true }, E::Down, E::Frame];
        assert_eq!(told(&run_as(&mut tools, 8, &pen)), [("down", Some(0.0))]);
        // a pressure heard is a pressure given, said or not
        let unsaid = [E::ProximityIn { on_window: true }, E::Down, E::Pressure(65535), E::Frame];
        assert_eq!(told(&run_as(&mut tools, 9, &unsaid)), [("down", Some(1.0))]);
        assert_eq!(told(&run_as(&mut tools, 9, &[E::Pressure(0), E::Frame])), [("move", Some(0.0))]);
    }

    #[test]
    fn pressure_and_tilt_become_the_pens_pressure_lean_and_roll() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        assert_eq!((pressure_of(0), pressure_of(65535), pressure_of(70000)), (0.0, 1.0, 1.0));
        assert!(near(pressure_of(32768), 0.5));
        let mut tools = Tools::default();
        // a pen that says nothing of its lean has none
        let plain = run(&mut tools, &[E::ProximityIn { on_window: true }, E::Frame]);
        assert_eq!((plain[0].lean, plain[0].roll), (None, None));
        // one that says it leans stands upright until a tilt comes
        let tilting = run_as(&mut tools, 8, &[E::GivesTilt, E::ProximityIn { on_window: true }, E::Frame]);
        assert_eq!(tilting[0].lean, Some((0.0, 0.0)));
        // tilted 30° to the right: 30° from upright, leaning a quarter turn clockwise from up; its
        // barrel turned 90° clockwise
        let leaning = run_as(&mut tools, 8, &[E::Tilt { x: 30.0, y: 0.0 }, E::Rotation(90.0), E::Frame]);
        let (tilt, towards) = leaning[0].lean.unwrap();
        assert!(near(tilt, 30f32.to_radians()) && near(towards, std::f32::consts::FRAC_PI_2), "{tilt} {towards}");
        assert!(near(leaning[0].roll.unwrap(), std::f32::consts::FRAC_PI_2));
        // towards the user, the top leans down the screen; held from frame to frame
        run_as(&mut tools, 8, &[E::Tilt { x: 0.0, y: 45.0 }, E::Frame]);
        let held = run_as(&mut tools, 8, &[E::Motion { x: 1.0, y: 1.0 }, E::Frame]);
        let (tilt, towards) = held[0].lean.unwrap();
        assert!(near(tilt, 45f32.to_radians()) && near(towards, std::f32::consts::PI), "{tilt} {towards}");
        // a tilt heard says it leans, said or not
        let unsaid =
            run_as(&mut tools, 9, &[E::ProximityIn { on_window: true }, E::Tilt { x: -20.0, y: 0.0 }, E::Frame]);
        assert!(near(unsaid[0].lean.unwrap().1, 3.0 * std::f32::consts::FRAC_PI_2));
    }

    #[test]
    fn leaving_the_tablets_range_ends_a_stroke_and_the_pen_goes() {
        let mut tools = Tools::default();
        hovering(&mut tools);
        // out of range while hovering: gone, nothing lifted
        assert_eq!(kinds(&run(&mut tools, &[E::ProximityOut, E::Frame])), ["gone"]);
        // nothing more from it until it comes back
        assert!(run(&mut tools, &[E::Motion { x: 6.0, y: 6.0 }, E::Frame]).is_empty());
        // out of range while drawing: the stroke ends, then gone
        hovering(&mut tools);
        run(&mut tools, &[E::Down, E::Pressure(40000), E::Frame]);
        assert_eq!(kinds(&run(&mut tools, &[E::ProximityOut, E::Frame])), ["up", "gone"]);
        // back with its tip up: hovering, not drawing on
        assert_eq!(kinds(&run(&mut tools, &[E::ProximityIn { on_window: true }, E::Frame])), ["hover"]);
        // over another surface it says nothing, and leaving from there says nothing either
        let away = [E::ProximityOut, E::Frame, E::ProximityIn { on_window: false }, E::Motion { x: 1.0, y: 1.0 }];
        assert_eq!(kinds(&run(&mut tools, &away)), ["gone"]);
        assert!(run(&mut tools, &[E::Down, E::Frame, E::Up, E::ProximityOut, E::Frame]).is_empty());
        // each tool its own pointer
        let pen = run(&mut tools, &[E::ProximityIn { on_window: true }, E::Frame]);
        let eraser = run_as(&mut tools, 8, &[E::ProximityIn { on_window: true }, E::Frame]);
        assert_ne!(pen[0].id, eraser[0].id);
    }

    #[test]
    fn barrel_buttons_and_the_eraser_end_set_the_pens_flags() {
        let mut tools = Tools::default();
        let flags = |frames: &[ToolFrame]| (frames[0].flags, frames[0].clicked);
        let first = |pressed| E::Button { button: 0x14b, pressed };
        let second = |pressed| E::Button { button: 0x14c, pressed };
        let third = |pressed| E::Button { button: 0x149, pressed };
        hovering(&mut tools);
        assert_eq!(flags(&run(&mut tools, &[E::Frame])), (0, 0));
        // the first held through frames, then let go
        assert_eq!(flags(&run(&mut tools, &[first(true), E::Frame])), (FLAG_BARREL, 0));
        assert_eq!(flags(&run(&mut tools, &[first(true), E::Frame])), (FLAG_BARREL, 0));
        assert_eq!(flags(&run(&mut tools, &[first(false), E::Frame])), (0, 0));
        // the second, and a third as the second; held with the first
        assert_eq!(flags(&run(&mut tools, &[second(true), E::Frame])), (FLAG_SECOND_BARREL, 0));
        let both = run(&mut tools, &[first(true), second(false), third(true), E::Frame]);
        assert_eq!(flags(&both), (FLAG_BARREL | FLAG_SECOND_BARREL, 0));
        assert_eq!(flags(&run(&mut tools, &[first(false), third(false), E::Frame])), (0, 0));
        // a button not on the barrel (BTN_LEFT, a puck's) leaves the flags alone
        let left = E::Button { button: 0x110, pressed: true };
        assert_eq!(flags(&run(&mut tools, &[left, E::Frame])), (0, 0));
        // pressed and let go within one frame: a click, held a moment for its press to count
        assert_eq!(flags(&run(&mut tools, &[first(true), first(false), E::Frame])), (0, FLAG_BARREL));
        assert_eq!(flags(&run(&mut tools, &[E::Frame])), (0, 0), "counted once");
        let clicked = run(&mut tools, &[second(true), second(false), first(true), E::Frame]);
        assert_eq!(flags(&clicked), (FLAG_BARREL, FLAG_SECOND_BARREL));
        // the buttons count while it draws too, and its stroke goes on
        let drawing = run(&mut tools, &[first(false), E::Down, second(true), E::Frame]);
        assert_eq!((flags(&drawing), kinds(&drawing)), ((FLAG_SECOND_BARREL, 0), vec!["down"]));
        // an eraser end says so in its flags
        let eraser = [E::Kind { eraser: true }, E::ProximityIn { on_window: true }, E::Frame];
        assert_eq!(flags(&run_as(&mut tools, 8, &eraser)), (FLAG_ERASER, 0));
        let erasing = run_as(&mut tools, 8, &[first(true), E::Frame]);
        assert_eq!(flags(&erasing), (FLAG_ERASER | FLAG_BARREL, 0));
    }
}
