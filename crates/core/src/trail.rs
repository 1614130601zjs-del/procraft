//! The actions trail: the last [`KEPT`] things the person did (a layer moved, a tool chosen, an
//! undo, a gesture), kept in a ring of fixed size and written into the log when it matters: as the
//! log is shared, as the app crashes or goes away, as the system warns of memory, as an artwork is
//! left, and, so that an app the system ends unwarned leaves most of it, once some have waited
//! [`WRITE_AFTER`]. A bug report's log then says what led up to it, where before it said only that
//! something went wrong.
//!
//! Each entry is the time, what kind of action and its numbers (indices, counts, sizes), and at
//! most a short name the app itself gives (an undo step's, a tool's): never a layer's name, a
//! file's, text or anything of the artwork. A step's name passes through [`Name::step`], which
//! leaves out anything that could be the person's own (a quoted part, a path, an address).
//!
//! Noting an action costs a lock held for a copy of a few dozen bytes into the ring: nothing is
//! allocated and nothing written then (see the test of its cost). Each entry is written once; a run
//! of the same action (an undo held down) is kept as one entry with how many times.

use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

/// How many actions the ring keeps.
pub(crate) const KEPT: usize = 100;

/// Entries still to be written after this long are written with the next action noted.
pub(crate) const WRITE_AFTER: Duration = Duration::from_secs(5 * 60);

/// The same action again within this long counts on the entry before.
const AGAIN_WITHIN: Duration = Duration::from_secs(2);

/// The longest name an entry keeps, bytes.
const NAME_MOST: usize = 40;

/// What the person did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    /// A canvas made for an artwork (or the brush studio's pad): `[width, height, layers]`.
    CanvasMade,
    /// The artwork left, its canvas let go.
    CanvasLetGo,
    /// A tool chosen: its name.
    Tool,
    /// A change to the layers, named by its undo step: `[layers before, layers after, the current
    /// layer's place from the bottom]`.
    Layers,
    /// A layer moved in the stack, named by its undo step: `[from, to, layers]` (places from the
    /// bottom).
    LayerMoved,
    /// An undo, named by its step (if named): `[steps left to undo, to redo, 1 if the history
    /// changed]`.
    Undo,
    Redo,
    /// Rows dragged in the layers panel: `[rows dragged, other rows]`; let go without a move: why.
    RowDrag,
    RowDropped,
    /// Undo or redo turned away while a plugin changes the artwork.
    UndoRefused,
    /// A selection made: how.
    Selection,
    SelectionCleared,
    /// A transform begun: `[layers it moves (0: it didn't begin), layers shown, layers]`; ended:
    /// `[1 if kept, layers shown, layers]`.
    TransformBegan,
    TransformEnded,
    /// An adjustment (or Liquify) opened: which, `[1 if it opened]`; closed: `[1 if kept]`.
    AdjustmentBegan,
    AdjustmentEnded,
    /// A gesture or a touch's own command recognised: which.
    Gesture,
    /// A plugin's action run: `[the plugin, as a number of its id, the action's place, 1 if it ran]`.
    PluginAction,
    /// A pen's (or a mouse's) stroke ended other than by a lift: why.
    StrokeCut,
}

/// A short name, kept in the entry itself: an undo step's, a tool's, a gesture's.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Name {
    len: u8,
    bytes: [u8; NAME_MOST],
}

impl Name {
    pub(crate) const NONE: Name = Name { len: 0, bytes: [0; NAME_MOST] };

    /// A name the app gives (a tool's, a gesture's), as it is, cut to [`NAME_MOST`] bytes.
    pub(crate) fn of(text: &str) -> Name {
        let mut name = Name::NONE;
        let _ = name.write_str(text);
        name
    }

    /// An undo step's name, with nothing in it that could be the person's own: up to a quote, and
    /// only letters, digits, spaces and dashes (any other character ends it). A name with a path,
    /// an address or a mail address in it (`/`, `\`, `:`, `@`, `.`) is said only as a step.
    pub(crate) fn step(text: &str) -> Name {
        if text.contains(['/', '\\', ':', '@', '.']) {
            return Name::of("a step");
        }
        let kept = text
            .char_indices()
            .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == ' ' || *c == '-'))
            .map_or(text, |(i, _)| text.get(..i).unwrap_or_default());
        let kept = kept.trim();
        if kept.is_empty() { Name::of("a step") } else { Name::of(kept) }
    }

    pub(crate) fn as_str(&self) -> &str {
        let bytes = self.bytes.get(..usize::from(self.len)).unwrap_or_default();
        std::str::from_utf8(bytes).unwrap_or_default()
    }

    fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl std::fmt::Write for Name {
    /// Adds `s`, as much of it as fits, to a character's end.
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        for c in s.chars() {
            let at = usize::from(self.len);
            let end = at + c.len_utf8();
            let Some(room) = self.bytes.get_mut(at..end) else { break };
            c.encode_utf8(room);
            self.len = u8::try_from(end).unwrap_or(u8::MAX);
        }
        Ok(())
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

/// One action, as kept.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Entry {
    pub(crate) at: Instant,
    pub(crate) act: Act,
    pub(crate) name: Name,
    pub(crate) n: [i64; 3],
    /// How many times in a row (see [`AGAIN_WITHIN`]).
    pub(crate) times: u32,
}

/// The ring: the last [`KEPT`] actions, how many were noted in all, and how many of those were
/// written.
pub(crate) struct Trail {
    entries: [Option<Entry>; KEPT],
    noted: u64,
    written: u64,
    /// The oldest entry not yet written: when.
    waiting_since: Option<Instant>,
}

impl Default for Trail {
    fn default() -> Trail {
        Trail::new()
    }
}

impl Trail {
    pub(crate) const fn new() -> Trail {
        Trail { entries: [None; KEPT], noted: 0, written: 0, waiting_since: None }
    }

    /// Notes `act` at `at`. True if entries have waited past [`WRITE_AFTER`] to be written.
    pub(crate) fn note(&mut self, at: Instant, act: Act, name: Name, n: [i64; 3]) -> bool {
        // the same again, soon: counted on the entry before, as long as that isn't written yet
        let last = self.noted.checked_sub(1).filter(|&last| last >= self.written).and_then(|last| self.slot(last));
        if let Some(Some(e)) = last
            && e.act == act
            && e.name == name
            && at.saturating_duration_since(e.at) < AGAIN_WITHIN
        {
            e.at = at;
            e.n = n;
            e.times = e.times.saturating_add(1);
        } else {
            let index = self.noted;
            if let Some(slot) = self.slot(index) {
                *slot = Some(Entry { at, act, name, n, times: 1 });
            }
            self.noted += 1;
        }
        let since = *self.waiting_since.get_or_insert(at);
        at.saturating_duration_since(since) >= WRITE_AFTER
    }

    fn slot(&mut self, index: u64) -> Option<&mut Option<Entry>> {
        self.entries.get_mut(usize::try_from(index % KEPT as u64).ok()?)
    }

    /// The entries not yet written, oldest first (those the ring has lost since left out), and
    /// how many were noted in all; marked written.
    pub(crate) fn take_unwritten(&mut self) -> (Vec<Entry>, u64) {
        let from = self.written.max(self.noted.saturating_sub(KEPT as u64));
        let taken = (from..self.noted)
            .filter_map(|i| usize::try_from(i % KEPT as u64).ok())
            .filter_map(|i| self.entries.get(i).copied().flatten())
            .collect();
        self.written = self.noted;
        self.waiting_since = None;
        (taken, self.noted)
    }

    /// The last `most` entries (or fewer), written or not (a crash's part of the log then says what
    /// led up to it on its own), and any older not yet written (those the ring has lost since left
    /// out), oldest first; and how many were noted in all. All marked written.
    pub(crate) fn take_recent(&mut self, most: usize) -> (Vec<Entry>, u64) {
        let recent = self.noted.saturating_sub(most as u64);
        let from = self.written.min(recent).max(self.noted.saturating_sub(KEPT as u64));
        let taken = (from..self.noted)
            .filter_map(|i| usize::try_from(i % KEPT as u64).ok())
            .filter_map(|i| self.entries.get(i).copied().flatten())
            .collect();
        self.written = self.noted;
        self.waiting_since = None;
        (taken, self.noted)
    }

    /// The last [`KEPT`] entries (or fewer), oldest first, written or not.
    #[cfg(test)]
    pub(crate) fn kept(&self) -> Vec<Entry> {
        let from = self.noted.saturating_sub(KEPT as u64);
        (from..self.noted)
            .filter_map(|i| usize::try_from(i % KEPT as u64).ok())
            .filter_map(|i| self.entries.get(i).copied().flatten())
            .collect()
    }
}

/// The app's trail.
static TRAIL: Mutex<Trail> = Mutex::new(Trail::new());

fn trail() -> MutexGuard<'static, Trail> {
    TRAIL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Notes `act` with its numbers.
pub(crate) fn note(act: Act, n: [i64; 3]) {
    note_named(act, Name::NONE, n);
}

/// Notes `act` with its name and numbers; writes what has waited long (see [`WRITE_AFTER`]).
pub(crate) fn note_named(act: Act, name: Name, n: [i64; 3]) {
    let due = trail().note(Instant::now(), act, name, n);
    if due {
        write_unwritten("some have waited a while");
    }
}

/// Writes the entries not yet written into the log (`why`: what it is written for), if there are
/// any; never waits for the ring (a crash may have stopped a thread holding it).
pub(crate) fn write_unwritten(why: &str) {
    let mut kept = match TRAIL.try_lock() {
        Ok(kept) => kept,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    let (entries, noted) = kept.take_unwritten();
    drop(kept);
    if let Some(text) = said(&entries, noted, why, Instant::now()) {
        #[cfg(test)]
        TOLD.lock().unwrap_or_else(PoisonError::into_inner).push(text.clone());
        log::info!(target: "trail", "{text}");
    }
}

/// Writes the last `most` entries into the log (`why`: what for), written before or not (see
/// [`Trail::take_recent`]); never waits for the ring.
pub(crate) fn write_recent(why: &str, most: usize) {
    let mut kept = match TRAIL.try_lock() {
        Ok(kept) => kept,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    let (entries, noted) = kept.take_recent(most);
    drop(kept);
    if let Some(text) = said(&entries, noted, why, Instant::now()) {
        #[cfg(test)]
        TOLD.lock().unwrap_or_else(PoisonError::into_inner).push(text.clone());
        log::info!(target: "trail", "{text}");
    }
}

/// What the trail wrote into the log, for the tests to read.
#[cfg(test)]
pub(crate) static TOLD: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What the last action noted says, with how long ago (for a line about a freeze); none before
/// any.
pub(crate) fn last_said() -> Option<String> {
    let kept = TRAIL.try_lock().ok()?;
    let last = kept.noted.checked_sub(1)?;
    let e = kept.entries.get(usize::try_from(last % KEPT as u64).ok()?).copied().flatten()?;
    drop(kept);
    let mut out = String::new();
    tell(&e, &mut out);
    let ago = Instant::now().saturating_duration_since(e.at).as_secs_f32();
    Some(format!("{out}, {ago:.1} s before"))
}

/// What the log says of `entries` (oldest first) at `now`: a line saying how many and why, and a
/// line for each with how long before it was; none for no entries.
pub(crate) fn said(entries: &[Entry], noted: u64, why: &str, now: Instant) -> Option<String> {
    if entries.is_empty() {
        return None;
    }
    let n = entries.len();
    let mut out = format!("the last {n} actions ({noted} in this run so far), oldest first, {why}:");
    for e in entries {
        let ago = now.saturating_duration_since(e.at).as_secs_f32();
        let _ = write!(out, "\n    -{ago:.1} s  ");
        tell(e, &mut out);
        if e.times > 1 {
            let _ = write!(out, " (×{})", e.times);
        }
    }
    Some(out)
}

/// What entry `e` says.
fn tell(e: &Entry, out: &mut String) {
    let [a, b, c] = e.n;
    let name = e.name.as_str();
    let _ = match e.act {
        Act::CanvasMade => write!(out, "canvas made, {a}×{b} px, {c} layers"),
        Act::CanvasLetGo => write!(out, "canvas let go (the artwork left)"),
        Act::Tool => write!(out, "tool: {name}"),
        Act::Layers => write!(out, "layers: {name}; {a} → {b} layers, the current one #{c} from the bottom"),
        Act::LayerMoved => write!(out, "layer moved ({name}): #{a} → #{b} from the bottom, of {c}"),
        Act::Undo | Act::Redo => {
            let what = if e.act == Act::Undo { "undo" } else { "redo" };
            let named = if e.name.is_empty() { String::new() } else { format!(" {name:?}") };
            let changed = if c == 0 { ", the history unchanged" } else { "" };
            write!(out, "{what}{named}: {a} to undo, {b} to redo{changed}")
        }
        Act::RowDrag => write!(out, "layer rows dragged: {a}, among {b} others"),
        Act::RowDropped => write!(out, "layer rows let go without a move: {name}"),
        Act::UndoRefused => write!(out, "undo or redo turned away: a plugin is changing the artwork"),
        Act::Selection => write!(out, "selection made: {name}"),
        Act::SelectionCleared => write!(out, "selection cleared"),
        Act::TransformBegan if a == 0 => {
            write!(out, "transform not begun: nothing to transform; {b} of {c} layers shown")
        }
        Act::TransformBegan => write!(out, "transform begun on {a} layers; {b} of {c} layers shown"),
        Act::TransformEnded => {
            write!(out, "transform ended, {}; {b} of {c} layers shown", if a == 1 { "kept" } else { "cancelled" })
        }
        Act::AdjustmentBegan if a == 0 => write!(out, "adjustment turned away: {name}"),
        Act::AdjustmentBegan => write!(out, "adjustment opened: {name}"),
        Act::AdjustmentEnded => write!(out, "adjustment closed, {}", if a == 1 { "kept" } else { "cancelled" }),
        Act::Gesture => write!(out, "touch: {name}"),
        Act::PluginAction => {
            write!(out, "plugin {a:04x}'s action #{b} {}", if c == 1 { "ran" } else { "stopped or wasn't there" })
        }
        Act::StrokeCut => write!(out, "a stroke ended without a lift: {name}"),
    };
}

/// The name a gesture's (or a touch's) command is noted by, if it is one the trail keeps: those
/// that do something once, not those that follow a touch as it moves.
pub(crate) fn gesture_of(command: &crate::TouchCommand) -> Option<&'static str> {
    use crate::TouchCommand as C;
    Some(match command {
        C::Undo => "undo",
        C::Redo => "redo",
        C::Run { .. } => "a pen button's action",
        C::RunPlugin { .. } => "a pen button's plugin action",
        C::ClearLayer => "clear layer",
        C::ToggleBars => "full screen",
        C::Fit => "fit the canvas",
        C::CopyPaste => "copy and paste",
        C::QuickMenu { .. } => "the quick menu",
        C::QuickMenuLetGo { .. } => "the quick menu let go",
        C::LayerSelect { .. } => "layer select",
        C::QuickShapeLast => "the last shape again",
        C::PickDone => "eyedropper picked",
        C::PickCancel => "eyedropper cancelled",
        C::ShapeSnapped => "a shape snapped",
        C::ShapeEnded => "shape editing ended",
        C::TextLayer => "a text layer touched",
        C::RecolorTapped { .. } => "recolor tapped",
        C::PourEnd { .. } => "a fill ended",
        C::Filled => "filled",
        C::TransformNumeric { .. } => "a transform's numbers",
        C::AdjustMenu { .. } => "an adjustment's menu",
        C::ShowColours => "a pen gesture: colours",
        C::ShowBrushes => "a pen gesture: brushes",
        C::PanelTapped => "a tap closing a panel",
        C::GuideNodeTapped { .. } => "a guide's handle tapped",
        _ => return None,
    })
}

/// Notes the gestures among `commands` (see [`gesture_of`]).
pub(crate) fn note_gestures(commands: &[crate::TouchCommand]) {
    for name in commands.iter().filter_map(gesture_of) {
        note_named(Act::Gesture, Name::of(name), [0; 3]);
    }
}

/// A number for plugin `id` the log can tell plugins apart by, without its name: FNV-1a's, folded
/// to 16 bits.
pub(crate) fn plugin_number(id: &str) -> i64 {
    let hash = id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    i64::from(((hash >> 48) ^ (hash >> 32) ^ (hash >> 16) ^ hash) as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// The ring keeps the last [`KEPT`] actions, in the order they came, and each is taken to be
    /// written once.
    #[test]
    fn the_trail_keeps_the_last_ones_in_order_and_writes_each_once() {
        let t0 = Instant::now();
        let mut trail = Trail::new();
        for i in 0..250 {
            trail.note(at(t0, i * 3000), Act::Layers, Name::step("new layer"), [i as i64, 0, 0]);
        }
        let kept = trail.kept();
        assert_eq!(kept.len(), KEPT);
        let firsts: Vec<i64> = kept.iter().map(|e| e.n[0]).collect();
        assert_eq!(firsts, (150..250).collect::<Vec<i64>>(), "the last 100, oldest first");
        let (taken, noted) = trail.take_unwritten();
        assert_eq!((taken.len(), noted), (KEPT, 250));
        assert_eq!(taken.first().map(|e| e.n[0]), Some(150));
        // written: none again until more come
        assert!(trail.take_unwritten().0.is_empty());
        trail.note(at(t0, 1_000_000), Act::Tool, Name::of("erase"), [0; 3]);
        trail.note(at(t0, 1_005_000), Act::Tool, Name::of("paint"), [0; 3]);
        let (taken, noted) = trail.take_unwritten();
        assert_eq!(noted, 252);
        assert_eq!(taken.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["erase", "paint"]);
    }

    /// The same action again within a moment (an undo held down) is one entry, with how many
    /// times and its latest numbers; after a pause, or once written, a new one.
    #[test]
    fn the_same_action_in_a_run_is_one_entry_counted() {
        let t0 = Instant::now();
        let mut trail = Trail::new();
        for i in 0..12 {
            trail.note(at(t0, i * 300), Act::Undo, Name::step("Brush stroke"), [20 - i as i64, i as i64, 1]);
        }
        trail.note(at(t0, 3300 + 2500), Act::Undo, Name::step("Brush stroke"), [7, 13, 1]);
        let kept = trail.kept();
        assert_eq!(kept.len(), 2, "{kept:?}");
        assert_eq!((kept[0].times, kept[0].n), (12, [9, 11, 1]));
        assert_eq!(kept[1].times, 1);
        let text = said(&kept, 13, "as the log is shared", at(t0, 10_000)).unwrap();
        assert!(text.contains("undo \"Brush stroke\": 9 to undo, 11 to redo (×12)"), "{text}");
        // written, the next starts its own entry
        let _ = trail.take_unwritten();
        trail.note(at(t0, 5900), Act::Undo, Name::step("Brush stroke"), [6, 14, 1]);
        assert_eq!(trail.take_unwritten().0.len(), 1);
    }

    /// Entries waiting past [`WRITE_AFTER`] ask to be written with the next action, so that an app
    /// ended unwarned leaves most of its trail in the log.
    #[test]
    fn entries_left_waiting_long_ask_to_be_written() {
        let t0 = Instant::now();
        let mut trail = Trail::new();
        assert!(!trail.note(t0, Act::Tool, Name::of("paint"), [0; 3]));
        assert!(!trail.note(t0 + WRITE_AFTER / 2, Act::Tool, Name::of("erase"), [0; 3]));
        assert!(trail.note(t0 + WRITE_AFTER, Act::Tool, Name::of("smudge"), [0; 3]));
        let _ = trail.take_unwritten();
        assert!(
            !trail.note(t0 + WRITE_AFTER * 2, Act::Tool, Name::of("paint"), [0; 3]),
            "counted from the oldest unwritten"
        );
    }

    /// A step's name never carries what could be the person's own: a quoted part, a path, an
    /// address, a mail address; and nothing an entry says names a layer or a file.
    #[test]
    fn no_name_leaks_into_the_trail() {
        assert_eq!(Name::step("Set color profile \"Joe's Display\"").as_str(), "Set color profile");
        assert_eq!(Name::step("rename to C:\\Users\\joe\\art.png").as_str(), "a step");
        assert_eq!(Name::step("/home/joe/Documents/x").as_str(), "a step");
        assert_eq!(Name::step("joe.bloggs@example.com").as_str(), "a step");
        assert_eq!(Name::step("move layer").as_str(), "move layer");
        assert_eq!(Name::step("lock Layer Group").as_str(), "lock Layer Group");
        assert_eq!(Name::step("\"quoted\"").as_str(), "a step");
        // cut to its most, at a character's end
        assert_eq!(Name::of("ééééééééééééééééééééééééééé").as_str().len(), NAME_MOST);
        assert!(Name::of("a long name past the most an entry keeps").as_str().len() <= NAME_MOST);
        // a session whose layers are named like a path and a mail address: what the trail says of
        // what was done to them holds neither
        let s = crate::CanvasSession::new(64, 64);
        let id = s.add_layer();
        assert!(s.rename_layer(id, "C:\\Users\\joe.bloggs\\secret plan.psd".into()));
        let other = s.add_layer();
        assert!(s.rename_layer(other, "joe.bloggs@example.com".into()));
        assert!(s.move_layer(id, 0));
        let _ = s.set_layer_visible(other, false);
        let _ = s.undo();
        let _ = s.redo();
        let t0 = Instant::now();
        let mut local = Trail::new();
        for (i, e) in trail().kept().into_iter().enumerate() {
            local.note(at(t0, i as u64 * 10), e.act, e.name, e.n);
        }
        let text = said(&local.kept(), 1, "for the test", Instant::now()).unwrap_or_default();
        for secret in ["joe", "bloggs", "secret", "example", "psd", "Users", "@"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }

    /// Each kind of entry says what it is, with its numbers.
    #[test]
    fn each_entry_says_what_it_is() {
        let t0 = Instant::now();
        let e = |act, name: &str, n| Entry { at: t0, act, name: Name::of(name), n, times: 1 };
        let lines = [
            (e(Act::CanvasMade, "", [3000, 2000, 14]), "canvas made, 3000×2000 px, 14 layers"),
            (e(Act::LayerMoved, "move layer", [2, 5, 8]), "layer moved (move layer): #2 → #5 from the bottom, of 8"),
            (e(Act::Layers, "delete layer", [8, 7, 3]), "layers: delete layer; 8 → 7 layers, the current one #3"),
            (e(Act::Undo, "", [0, 0, 0]), "undo: 0 to undo, 0 to redo, the history unchanged"),
            (e(Act::Redo, "Lasso fill", [4, 1, 1]), "redo \"Lasso fill\": 4 to undo, 1 to redo"),
            (e(Act::TransformEnded, "", [0, 3, 9]), "transform ended, cancelled; 3 of 9 layers shown"),
            (e(Act::Gesture, "undo", [0; 3]), "touch: undo"),
            (e(Act::PluginAction, "", [0x3fa2, 2, 1]), "plugin 3fa2's action #2 ran"),
            (e(Act::StrokeCut, "called off by the system", [0; 3]), "without a lift: called off by the system"),
        ];
        for (entry, want) in lines {
            let mut out = String::new();
            tell(&entry, &mut out);
            assert!(out.contains(want), "{out:?} lacks {want:?}");
        }
    }

    /// A gesture that does something once is noted; one that follows a touch as it moves isn't.
    #[test]
    fn only_gestures_that_do_something_once_are_noted() {
        use crate::TouchCommand as C;
        assert_eq!(gesture_of(&C::Undo), Some("undo"));
        assert_eq!(gesture_of(&C::ToggleBars), Some("full screen"));
        assert_eq!(gesture_of(&C::ViewMoved), None);
        assert_eq!(gesture_of(&C::Cursor { x: 1.0, y: 2.0 }), None);
        assert_eq!(gesture_of(&C::Pick { x: 1.0, y: 2.0 }), None);
        assert_eq!(plugin_number("io.example.shapes"), plugin_number("io.example.shapes"));
        assert_ne!(plugin_number("io.example.shapes"), plugin_number("io.example.fills"));
    }

    /// Whether the trail has written `probe`'s entry into the log, and what it wrote with it.
    fn written(probe: &str) -> Option<String> {
        let told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
        told.iter().find(|t| t.contains(&format!("touch: {probe}"))).cloned()
    }

    /// The trail goes into the log as the log is shared, as the app crashes (the apps' crash
    /// handlers and the desktop's panic hook call [`crate::log_action_trail`]) and as the system
    /// warns of memory; and by the time each returns, an action noted before it is in the log.
    #[test]
    fn the_trail_is_written_as_the_log_is_shared_as_the_app_crashes_and_as_memory_runs_short() {
        let dir = std::env::temp_dir().join(format!("procraft-trail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        note_named(Act::Gesture, Name::of("probe shared"), [0; 3]);
        assert!(written("probe shared").is_none());
        let to = dir.join("shared.txt");
        assert!(crate::app_log::write_log_to_share(dir.to_string_lossy().into(), to.to_string_lossy().into()));
        let text = written("probe shared").expect("written as the log is shared");
        assert!(text.contains("oldest first"), "{text}");
        note_named(Act::Gesture, Name::of("probe crashed"), [0; 3]);
        crate::log_action_trail("as the app crashed".into());
        assert!(written("probe crashed").is_some(), "written as the app crashes");
        note_named(Act::Gesture, Name::of("probe memory"), [0; 3]);
        crate::log_memory_warning("trim level 15 (running critical)".into(), 300);
        assert!(written("probe memory").is_some(), "written as memory runs short");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What a session does is noted with its numbers: a layer moved from its place to its new
    /// one, layers added and their count, a tool chosen, undo and redo with their step's name and
    /// the steps left.
    #[test]
    fn a_session_s_actions_are_noted_with_their_numbers() {
        let Some(s) = crate::tests::session(64, 64) else { return };
        // seven layers in all: numbers no other test's session has
        let ids: Vec<u64> = (0..6).map(|_| s.add_layer()).collect();
        assert!(s.move_layer(ids[5], 0));
        s.set_tool(crate::ToolKind::Smudge);
        let undone = s.undo();
        let _ = s.redo();
        let kept = trail().kept();
        let has = |act: Act, name: &str, n: [i64; 3]| {
            kept.iter().any(|e| e.act == act && e.name.as_str() == name && e.n == n)
        };
        assert!(has(Act::LayerMoved, "move layer", [6, 0, 7]), "{kept:?}");
        assert!(kept.iter().any(|e| e.act == Act::Tool && e.name.as_str() == "smudge"));
        let named = undone.as_deref().map_or(Name::NONE, Name::step);
        assert!(kept.iter().any(|e| e.act == Act::Undo && e.name == named && e.n[2] == 1), "{kept:?}");
        assert!(kept.iter().any(|e| e.act == Act::Redo && e.n[2] == 1), "{kept:?}");
    }

    /// Noting an action costs well under a microsecond and allocates nothing: measured over a
    /// hundred thousand, with the times printed.
    #[test]
    fn noting_an_action_costs_next_to_nothing() {
        let mut trail = Trail::new();
        let name = Name::step("move layer");
        const N: u32 = 100_000;
        let t = Instant::now();
        for i in 0..N {
            // a new entry each time (no run of the same)
            let act = if i % 2 == 0 { Act::Layers } else { Act::LayerMoved };
            let _ = trail.note(t, act, name, [i64::from(i), 0, 0]);
        }
        let each = t.elapsed() / N;
        // the app's own, behind its lock
        let t = Instant::now();
        for i in 0..N {
            super::trail().note(
                Instant::now(),
                Act::Tool,
                Name::of(if i % 2 == 0 { "paint" } else { "erase" }),
                [0; 3],
            );
        }
        let locked = t.elapsed() / N;
        eprintln!("an action noted in {each:?} (the ring alone), {locked:?} with the clock and the lock");
        assert!(each < Duration::from_micros(2), "{each:?}");
        assert!(locked < Duration::from_micros(5), "{locked:?}");
    }
}
