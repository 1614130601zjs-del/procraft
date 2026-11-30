//! Rows dragged in the layers panel, followed as they move: where they land if let go, and how far
//! the other rows stand aside to open a gap there. A drop is placed by the rows where they show,
//! the gap open: let go in the gap, they land where it is; over a row's upper or lower half, just
//! above or below that row (by halves, as [`crate::layers`] places a drop), the gap moving there.
//! Kept still over a row a moment ([`ROW_HOLD_SECONDS`]), they go onto it (into a group, or with a
//! layer into a new group), the rows staying as they stand. In the gap nothing is held over, so
//! waiting there never groups them.
//!
//! The panels' own row positions say nothing of the gap (the dragged rows keep their place in the
//! list while they are drawn under the pointer): placed by those, any pause anywhere was over some
//! row, so every pause grouped, and the gap the rows had opened under the pointer closed as the
//! hold came due, the rows jumping back under it and away again as it moved on.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::layers::{DropRow, ROW_HOLD_SECONDS, RowDrop, ShownRow, place_drop};

/// A hold over a row begins again once the dragged rows' middle has moved this part of that row's
/// height from where it began: held is kept still, not dragged slowly across the row (a mouse
/// drags slowly; a finger held still stays well within it).
pub const ROW_HOLD_STILL: f32 = 0.125;

/// How far one of the panel's rows stands aside, down the screen (in the unit its rows are given
/// in), to open the gap where dragged rows land.
#[derive(Clone, Copy, Debug, PartialEq, uniffi::Record)]
pub struct RowAside {
    pub id: u64,
    pub by: f32,
}

/// Where dragged rows land if let go now, how far each other row stands aside to show it (a row
/// not listed stays), and how long (seconds) until the row under them has been held over long
/// enough to take them, while one is being held over.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct RowDragNow {
    pub place: RowDrop,
    pub aside: Vec<RowAside>,
    pub hold_in: Option<f32>,
}

/// The row under the dragged rows' middle: which, since when (seconds), where the middle was then,
/// and how far it may move from there and still be holding.
#[derive(Clone, Copy, Debug)]
struct Over {
    id: u64,
    since: f64,
    at: f32,
    still: f32,
}

struct Dragging {
    /// The rows dragged, and the panel's others shown, top down.
    unit: HashSet<u64>,
    order: Vec<DropRow>,
    /// Where they land unless held onto a row: where the gap shows.
    slot: RowDrop,
    over: Option<Over>,
    held: Option<u64>,
}

/// Rows being dragged in the layers panel ([`crate::CanvasSession::drag_rows`]): told where they
/// are each frame, it says where they land and how the other rows stand.
#[derive(uniffi::Object)]
pub struct RowDragging {
    state: Mutex<Dragging>,
}

impl RowDragging {
    pub(crate) fn new(unit: HashSet<u64>, order: Vec<DropRow>) -> Arc<RowDragging> {
        let state = Dragging { unit, order, slot: RowDrop::Stays, over: None, held: None };
        Arc::new(RowDragging { state: Mutex::new(state) })
    }

    fn lock(&self) -> MutexGuard<'_, Dragging> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[uniffi::export]
impl RowDragging {
    /// The dragged rows' middle is at `y` at `now` (seconds, on any clock that goes on), the
    /// panel's rows laid out as `rows` (the dragged ones in their own places; any unit down the
    /// screen; those scrolled away may be left out), `gap` apart: where they land now, and how the
    /// other rows stand.
    pub fn moved(&self, rows: Vec<ShownRow>, gap: f32, y: f32, now: f64) -> RowDragNow {
        self.lock().follow(&rows, gap, y, now)
    }

    /// Where they land if let go now.
    pub fn place(&self) -> RowDrop {
        self.lock().place()
    }
}

impl Dragging {
    fn place(&self) -> RowDrop {
        self.held.map_or(self.slot, |target| RowDrop::Onto { target })
    }

    fn follow(&mut self, rows: &[ShownRow], gap: f32, y: f32, now: f64) -> RowDragNow {
        let laid: HashMap<u64, (f32, f32)> = rows.iter().map(|r| (r.id, (r.top, r.bottom))).collect();
        // the dragged rows' own place, and the room they take
        let own =
            self.unit.iter().filter_map(|id| laid.get(id).copied()).reduce(|(t, b), (t2, b2)| (t.min(t2), b.max(b2)));
        let room = own.map_or(0.0, |(t, b)| b - t + gap);
        let shown = self.shown(&laid, own, room);
        let under = shown.iter().find(|r| r.span.is_some_and(|(t, b)| y >= t && y < b)).copied();
        // the row under the middle, kept still
        self.over = match (under, self.over) {
            (Some(r), Some(o)) if o.id == r.id && (y - o.at).abs() <= o.still => Some(o),
            (Some(r), _) => {
                let still = r.span.map_or(0.0, |(t, b)| (b - t) * ROW_HOLD_STILL);
                Some(Over { id: r.id, since: now, at: y, still })
            }
            (None, _) => None,
        };
        let holdable = under.is_some_and(|r| r.holdable);
        let hold = f64::from(ROW_HOLD_SECONDS);
        self.held = self.over.filter(|o| holdable && now - o.since >= hold).map(|o| o.id);
        // held onto a row, the rows stay as they stand; in the gap, it stays where it is
        if self.held.is_none() {
            let in_gap =
                under.is_none() && self.gap_band(&shown, own, room).is_some_and(|(t, b)| y >= t - gap && y < b + gap);
            if !in_gap {
                self.slot = place_drop(&shown, y, false, None);
            }
        }
        let line = slot_line(&laid, self.slot);
        let aside = self
            .order
            .iter()
            .filter_map(|r| {
                let by = aside(*laid.get(&r.id)?, own, room, line);
                (by != 0.0).then_some(RowAside { id: r.id, by })
            })
            .collect();
        let hold_in =
            self.over.filter(|_| holdable && self.held.is_none()).map(|o| (hold - (now - o.since)).max(0.0) as f32);
        RowDragNow { place: self.place(), aside, hold_in }
    }

    /// The other rows where they show, the gap open where the dragged ones land.
    fn shown(&self, laid: &HashMap<u64, (f32, f32)>, own: Option<(f32, f32)>, room: f32) -> Vec<DropRow> {
        let line = slot_line(laid, self.slot);
        self.order
            .iter()
            .map(|r| {
                let span = laid.get(&r.id).map(|&(t, b)| {
                    let by = aside((t, b), own, room, line);
                    (t + by, b + by)
                });
                DropRow { span, ..*r }
            })
            .collect()
    }

    /// Where the gap shows, among the rows as `shown`: their own place while they land there.
    fn gap_band(&self, shown: &[DropRow], own: Option<(f32, f32)>, room: f32) -> Option<(f32, f32)> {
        let span = |id: u64| shown.iter().find(|r| r.id == id).and_then(|r| r.span);
        match self.slot {
            RowDrop::Above { target } => span(target).map(|(t, _)| (t - room, t)),
            RowDrop::Below { target } => span(target).map(|(_, b)| (b, b + room)),
            RowDrop::Bottom => match shown.last() {
                Some(last) => last.span.map(|(_, b)| (b, b + room)),
                None => own,
            },
            RowDrop::Stays | RowDrop::Onto { .. } => own,
        }
    }
}

/// The line, among the rows as laid out, that dragged rows landing at `slot` go to: a row's top or
/// bottom, past the last row for the bottom; none where they are.
fn slot_line(laid: &HashMap<u64, (f32, f32)>, slot: RowDrop) -> Option<f32> {
    match slot {
        RowDrop::Above { target } => laid.get(&target).map(|s| s.0),
        RowDrop::Below { target } => laid.get(&target).map(|s| s.1),
        RowDrop::Bottom => Some(f32::INFINITY),
        RowDrop::Stays | RowDrop::Onto { .. } => None,
    }
}

/// How far a row laid out at `span` stands aside for rows dragged from `own` (taking `room`) to
/// `line`: the rows between take the room they left, so the gap shows where they land.
fn aside(span: (f32, f32), own: Option<(f32, f32)>, room: f32, line: Option<f32>) -> f32 {
    let (Some((top, bottom)), Some(line)) = (own, line) else { return 0.0 };
    if span.1 <= top && span.0 >= line {
        room
    } else if span.0 >= bottom && span.1 <= line {
        -room
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CanvasSession;
    use crate::layers::RowDrop::{Above, Below, Bottom, Onto, Stays};

    /// Rows `ids` laid out top down from 0, each `height` (a group's 44, a layer's 69), 1 apart.
    fn laid_out(ids: &[(u64, f32)]) -> Vec<ShownRow> {
        let mut y = 0.0;
        ids.iter()
            .map(|&(id, h)| {
                let r = ShownRow { id, top: y, bottom: y + h };
                y += h + 1.0;
                r
            })
            .collect()
    }

    /// Four plain rows 1 to 4, 69 high, row 2 dragged.
    fn four() -> (Arc<RowDragging>, Vec<ShownRow>) {
        let row = |id| DropRow { id, span: None, last_in_group: false, holdable: true };
        let drag = RowDragging::new([2].into(), vec![row(1), row(3), row(4)]);
        (drag, laid_out(&[(1, 69.0), (2, 69.0), (3, 69.0), (4, 69.0)]))
    }

    fn by(now: &RowDragNow, id: u64) -> f32 {
        now.aside.iter().find(|a| a.id == id).map_or(0.0, |a| a.by)
    }

    #[test]
    fn a_dragged_row_lands_by_the_halves_of_the_rows_as_they_show_and_stays_put_in_the_gap() {
        // 1 0..69, 2 70..139 (dragged), 3 140..209, 4 210..279
        let (drag, rows) = four();
        let at = |y: f32, t: f64| drag.moved(rows.clone(), 1.0, y, t);
        assert_eq!(at(104.5, 0.0).place, Stays, "over its own place: the gap");
        // row 3's upper half: just above it, where it is
        let now = at(150.0, 0.1);
        assert_eq!((now.place, by(&now, 3)), (Above { target: 3 }, 0.0));
        // its lower half: under it, row 3 taking the place it left, the gap under the pointer
        let now = at(180.0, 0.2);
        assert_eq!((now.place, by(&now, 3)), (Above { target: 4 }, -70.0));
        // still there, in the gap now: it stays, however long it waits there
        for k in 0..120 {
            let now = at(180.0, 0.2 + f64::from(k) / 60.0);
            assert_eq!((now.place, by(&now, 3), now.hold_in), (Above { target: 4 }, -70.0, None), "{k}");
        }
        // row 3 where it shows now (70..139): its lower half keeps it under, its upper half puts
        // it back above, and the gap with it
        assert_eq!(at(120.0, 3.0).place, Above { target: 4 });
        let now = at(90.0, 3.1);
        assert_eq!((now.place, by(&now, 3)), (Above { target: 3 }, 0.0));
        // past the last row's middle: the bottom, both under its place going up
        assert_eq!(at(215.0, 3.2).place, Above { target: 4 });
        let now = at(250.0, 3.3);
        assert_eq!((now.place, by(&now, 3), by(&now, 4), by(&now, 1)), (Bottom, -70.0, -70.0, 0.0));
        assert_eq!(at(260.0, 5.0).place, Bottom, "in the gap at the bottom");
        // up over row 1's upper half: above it, row 1 going down into the place it left
        let now = at(20.0, 5.1);
        assert_eq!((now.place, by(&now, 1), by(&now, 3)), (Above { target: 1 }, 70.0, 0.0));
        assert_eq!(drag.place(), Above { target: 1 });
    }

    #[test]
    fn a_row_kept_still_over_another_for_half_a_second_goes_onto_it_and_the_rows_stay_as_they_stand() {
        let (drag, rows) = four();
        let at = |y: f32, t: f64| drag.moved(rows.clone(), 1.0, y, t);
        // down into row 3's upper half, then kept there
        assert_eq!(at(104.5, 0.0).place, Stays);
        let now = at(150.0, 1.0);
        assert_eq!((now.place, now.hold_in), (Above { target: 3 }, Some(ROW_HOLD_SECONDS)));
        let now = at(152.0, 1.49);
        assert_eq!(now.place, Above { target: 3 }, "not yet");
        assert!(now.hold_in.is_some_and(|s| (s - 0.01).abs() < 1e-4), "{:?}", now.hold_in);
        let now = at(153.0, 1.5);
        assert_eq!((now.place, now.aside.clone(), now.hold_in), (Onto { target: 3 }, Vec::new(), None));
        // a little more still holds it; more than an eighth of the row starts the hold again
        assert_eq!(at(158.0, 1.6).place, Onto { target: 3 });
        assert_eq!(at(150.0 + 69.0 * ROW_HOLD_STILL + 0.5, 1.7).place, Above { target: 3 });
        assert_eq!(at(150.0 + 69.0 * ROW_HOLD_STILL + 0.5, 2.19).place, Above { target: 3 });
        assert_eq!(at(150.0 + 69.0 * ROW_HOLD_STILL + 0.5, 2.2).place, Onto { target: 3 });
        // moved off it: by halves again
        let now = at(185.0, 2.3);
        assert_eq!((now.place, by(&now, 3)), (Above { target: 4 }, -70.0));
    }

    #[test]
    fn a_row_dragged_slowly_down_the_list_and_left_in_gaps_never_goes_onto_another() {
        // a mouse dragged at 20 points a second, its middle from its own row to under the last,
        // resting a second and a half each time the gap moves
        let (drag, rows) = four();
        let (mut y, mut t, mut rests) = (104.5_f32, 0.0_f64, 0);
        let mut gap = drag.moved(rows.clone(), 1.0, y, t).aside;
        while y < 290.0 {
            y += 20.0 / 60.0;
            t += 1.0 / 60.0;
            let now = drag.moved(rows.clone(), 1.0, y, t);
            assert!(!matches!(now.place, Onto { .. }), "at {y} after {t} s: {now:?}");
            if now.aside != gap {
                for _ in 0..90 {
                    t += 1.0 / 60.0;
                    let now = drag.moved(rows.clone(), 1.0, y, t);
                    assert!(!matches!(now.place, Onto { .. }) && now.hold_in.is_none(), "resting at {y}: {now:?}");
                }
                rests += 1;
                gap = now.aside;
            }
        }
        assert_eq!((drag.place(), rests), (Bottom, 2), "under 3, then the bottom");
    }

    #[test]
    fn rows_scrolled_away_leave_the_ones_shown_standing_aside_by_where_the_dragged_row_belongs() {
        // 30 rows 69 high, 1 apart; row 0 dragged, the list scrolled 12 rows (12 to 21 laid out,
        // row 0 given where it belongs, far above them)
        let row = |id| DropRow { id, span: None, last_in_group: false, holdable: true };
        let drag = RowDragging::new([0].into(), (1..30).map(row).collect());
        let pitch = 70.0;
        let s = 12.0 * pitch;
        let mut rows = vec![ShownRow { id: 0, top: -s, bottom: -s + 69.0 }];
        rows.extend((12..22).map(|i| ShownRow {
            id: i,
            top: i as f32 * pitch - s,
            bottom: i as f32 * pitch - s + 69.0,
        }));
        // its middle over row 17's lower half: above 18, the rows shown from 12 to 17 going up
        let y = 17.0 * pitch - s + 50.0;
        let now = drag.moved(rows, 1.0, y, 0.0);
        assert_eq!(now.place, Above { target: 18 });
        let shown: Vec<f32> = (12..22).map(|i| by(&now, i)).collect();
        assert_eq!(shown, [vec![-pitch; 6], vec![0.0; 4]].concat());
    }

    #[test]
    fn a_row_put_back_where_it_was_stays_in_its_group() {
        // the group's last layer c2 dragged: held over its own place it stays in the group (its
        // place below c1 and above b are the same line)
        let s = CanvasSession::new(64, 64);
        let b = s.layers().first().map(|l| l.id).unwrap_or_default();
        let c2 = s.add_layer();
        let c1 = s.add_layer();
        s.pick_layer(c2);
        let g = s.group_picked();
        s.select_layer(c1);
        let rows = laid_out(&[(g, 44.0), (c1, 69.0), (c2, 69.0), (b, 69.0)]);
        // the group 0..44, c1 45..114, c2 115..184, b 185..254
        let drag = s.drag_rows(Some(c2));
        assert_eq!(drag.moved(rows.clone(), 1.0, 150.0, 0.0).place, Stays);
        assert_eq!(drag.moved(rows.clone(), 1.0, 183.0, 0.1).place, Stays);
        assert!(!s.drop_row(c2, drag.place()), "nothing moves");
        // into b's upper half: out of the group, above b, the same line
        let now = drag.moved(rows.clone(), 1.0, 195.0, 0.2);
        assert_eq!((now.place, now.aside), (Above { target: b }, Vec::new()));
        assert!(s.drop_row(c2, drag.place()));
        let parent = |id| s.layers().into_iter().find(|l| l.id == id).and_then(|l| l.parent);
        assert_eq!((parent(c2), parent(c1)), (None, Some(g)));
    }

    #[test]
    fn a_dragged_group_s_room_is_all_its_rows_and_the_last_row_of_another_group_keeps_it_in() {
        // top down: x, the group (c1, c2), b; x dragged down past the group
        let s = CanvasSession::new(64, 64);
        let b = s.layers().first().map(|l| l.id).unwrap_or_default();
        let c2 = s.add_layer();
        let c1 = s.add_layer();
        s.pick_layer(c2);
        let g = s.group_picked();
        s.select_layer(g);
        let x = s.add_layer();
        let rows = laid_out(&[(x, 69.0), (g, 44.0), (c1, 69.0), (c2, 69.0), (b, 69.0)]);
        // x 0..69, the group 70..114, c1 115..184, c2 185..254, b 255..324
        let drag = s.drag_rows(Some(x));
        assert_eq!(drag.moved(rows.clone(), 1.0, 34.5, 0.0).place, Stays);
        // c2's lower half: under it, in the group; the rows over it go up by x's room
        let now = drag.moved(rows.clone(), 1.0, 240.0, 0.1);
        assert_eq!(now.place, Below { target: c2 });
        assert_eq!([by(&now, g), by(&now, c1), by(&now, c2), by(&now, b)], [-70.0, -70.0, -70.0, 0.0]);
        // left there, in the gap: still in the group
        assert_eq!(drag.moved(rows.clone(), 1.0, 240.0, 2.0).place, Below { target: c2 });
        assert!(s.drop_row(x, drag.place()));
        assert_eq!(s.layers().into_iter().find(|l| l.id == x).and_then(|l| l.parent), Some(g));
        // the group dragged: its room is its rows, and it never lands in itself
        let rows = laid_out(&[(g, 44.0), (c1, 69.0), (c2, 69.0), (x, 69.0), (b, 69.0)]);
        let drag = s.drag_rows(Some(g));
        let now = drag.moved(rows.clone(), 1.0, 360.0, 0.0);
        assert_eq!(now.place, Bottom);
        assert_eq!(by(&now, b), -(44.0 + 69.0 * 3.0 + 4.0));
    }
}
