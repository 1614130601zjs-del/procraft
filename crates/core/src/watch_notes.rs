//! What the log says of the device and the app around the painting, each only as it changes, so a
//! long session's log stays short: the platforms tell the core a state by its kind (the thermal
//! state, battery saver, an input device, the display, the window, the settings changed from their
//! defaults) and the line goes in only when it differs from the last told of that kind, at most
//! once each [`STATE_EVERY`] a kind (changes meanwhile counted, the latest told with the next line
//! or as the log is shared); and the app's own thread kept from answering a while (see
//! [`log_main_thread_wait`]), with what was last done; and a plugin slow to start or to answer a
//! hook.
//!
//! See `docs/logging.md` for every kind of line the log holds.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError, TryLockError};
use std::time::{Duration, Instant};

/// The least time between two lines of one kind of state.
pub(crate) const STATE_EVERY: Duration = Duration::from_secs(2);

/// The most kinds of state kept (an input device each is one): past it, the oldest go.
const KINDS_MOST: usize = 64;

/// The states told, by kind: the last told and when, and the latest held back since.
#[derive(Default)]
pub(crate) struct States {
    kinds: HashMap<String, State>,
}

struct State {
    told: String,
    at: Instant,
    held: Option<String>,
    changes: u32,
}

impl States {
    /// The line telling state `kind` as `value` at `now`, if it differs from the last told and
    /// none of its kind was told in the last [`STATE_EVERY`]; else it waits (see [`States::due`]).
    pub(crate) fn tell(&mut self, kind: &str, value: &str, now: Instant) -> Option<String> {
        let Some(state) = self.kinds.get_mut(kind) else {
            if self.kinds.len() >= KINDS_MOST
                && let Some(oldest) = self.kinds.iter().min_by_key(|(_, s)| s.at).map(|(k, _)| k.clone())
            {
                self.kinds.remove(&oldest);
            }
            self.kinds.insert(kind.to_owned(), State { told: value.to_owned(), at: now, held: None, changes: 0 });
            return Some(format!("{kind}: {value}"));
        };
        if state.told == value && state.held.is_none() {
            return None;
        }
        if now.saturating_duration_since(state.at) < STATE_EVERY {
            state.held = Some(value.to_owned());
            state.changes += 1;
            return None;
        }
        Some(state.say(kind, value, now))
    }

    /// The lines of the states held back (see [`States::tell`]) that differ from what was told.
    pub(crate) fn due(&mut self, now: Instant) -> Vec<String> {
        let mut lines = Vec::new();
        for (kind, state) in &mut self.kinds {
            if let Some(value) = state.held.take() {
                if value != state.told || state.changes > 1 {
                    lines.push(state.say(kind, &value, now));
                }
                state.changes = 0;
            }
        }
        lines
    }
}

impl State {
    fn say(&mut self, kind: &str, value: &str, now: Instant) -> String {
        let changes = std::mem::take(&mut self.changes);
        self.told = value.to_owned();
        self.at = now;
        self.held = None;
        if changes > 1 {
            format!("{kind}: {value} (changed {changes} times in between)")
        } else {
            format!("{kind}: {value}")
        }
    }
}

static STATES: Mutex<Option<States>> = Mutex::new(None);

/// The device's heat as the platforms last told it (see [`log_state`]): its thermal state and
/// since when, and whether the battery saver is on; said beside a slow frame (a hot tablet slows
/// its GPU and processor).
#[derive(Clone, Default)]
pub(crate) struct Heat {
    thermal: Option<(String, Instant)>,
    saver: bool,
}

impl Heat {
    /// The state `kind` told as `value` at `now`.
    fn told(&mut self, kind: &str, value: &str, now: Instant) {
        match kind {
            "thermal" if self.thermal.as_ref().is_none_or(|(was, _)| was != value) => {
                self.thermal = Some((value.to_owned(), now));
            }
            "battery saver" => self.saver = value == "on",
            _ => {}
        }
    }

    /// `; device: thermal moderate (2) for 95 s, the battery saver on` at `now`; nothing where no
    /// platform told it (the desktop).
    pub(crate) fn said(&self, now: Instant) -> String {
        let thermal = self
            .thermal
            .as_ref()
            .map(|(state, since)| format!("thermal {state} for {} s", now.saturating_duration_since(*since).as_secs()));
        let parts: Vec<String> =
            thermal.into_iter().chain(self.saver.then(|| "the battery saver on".to_owned())).collect();
        if parts.is_empty() { String::new() } else { format!("; device: {}", parts.join(", ")) }
    }
}

#[cfg(not(test))]
static HEAT: Mutex<Heat> = Mutex::new(Heat { thermal: None, saver: false });

// (in the tests, each thread's own: one test's heat never reaches another's lines)
#[cfg(test)]
thread_local! {
    #[allow(clippy::missing_const_for_thread_local)]
    static HEAT: std::cell::RefCell<Heat> = const { std::cell::RefCell::new(Heat { thermal: None, saver: false }) };
}

pub(crate) fn with_heat<T>(f: impl FnOnce(&mut Heat) -> T) -> T {
    #[cfg(not(test))]
    {
        f(&mut HEAT.lock().unwrap_or_else(PoisonError::into_inner))
    }
    #[cfg(test)]
    {
        HEAT.with(|heat| f(&mut heat.borrow_mut()))
    }
}

/// What a slow frame's line says of the device's heat now (see [`Heat::said`]).
pub(crate) fn heat_said() -> String {
    with_heat(|heat| heat.said(Instant::now()))
}

/// Tells the log a state of the device or the app (`kind`: what, `value`: as it is now), if it
/// changed since last told; at most once each [`STATE_EVERY`] a kind. The platforms call it as the
/// app starts and as each changes: the thermal state, battery saver, each input device, the
/// display, the window, the settings changed from their defaults.
#[uniffi::export]
pub fn log_state(kind: String, value: String) {
    with_heat(|heat| heat.told(&kind, &value, Instant::now()));
    let line = {
        let mut states = STATES.lock().unwrap_or_else(PoisonError::into_inner);
        states.get_or_insert_with(States::default).tell(&kind, &value, Instant::now())
    };
    if let Some(line) = line {
        log::info!(target: "state", "{line}");
    }
}

/// The states held back, told now (as the log is shared, or the app goes away).
pub(crate) fn tell_states_now() {
    let lines = match STATES.try_lock() {
        Ok(mut states) => states.as_mut().map(|s| s.due(Instant::now())).unwrap_or_default(),
        Err(TryLockError::Poisoned(p)) => p.into_inner().as_mut().map(|s| s.due(Instant::now())).unwrap_or_default(),
        Err(TryLockError::WouldBlock) => Vec::new(),
    };
    for line in lines {
        log::info!(target: "state", "{line}");
    }
}

/// The app's own thread kept from answering this long (ms) is told.
pub(crate) const WAIT_TOLD_MS: u64 = 250;

/// The least time between two lines telling such waits.
pub(crate) const WAITS_EVERY: Duration = Duration::from_secs(60);

/// The waits of the app's own thread since the last line: how many, the longest, and what was last
/// done before it.
#[derive(Default)]
pub(crate) struct Waits {
    count: u32,
    longest: u64,
    doing: String,
    told: Option<Instant>,
}

impl Waits {
    /// The app's thread kept from answering `ms`, doing `doing` (what the platform could tell: its
    /// stack, the event it was handling; else what was last done), at `now`: the line to log, the
    /// first at once and then at most once each [`WAITS_EVERY`] for all since.
    pub(crate) fn waited(&mut self, ms: u64, doing: &str, now: Instant) -> Option<String> {
        if ms < WAIT_TOLD_MS {
            return None;
        }
        self.count += 1;
        if ms >= self.longest {
            self.longest = ms;
            doing.clone_into(&mut self.doing);
        }
        self.due(now, false)
    }

    /// The line for the waits counted, if one is due (`now_anyway`: whatever the time since the
    /// last).
    pub(crate) fn due(&mut self, now: Instant, now_anyway: bool) -> Option<String> {
        if self.count == 0 {
            return None;
        }
        let since = self.told.map(|t| now.saturating_duration_since(t));
        if !now_anyway && since.is_some_and(|s| s < WAITS_EVERY) {
            return None;
        }
        let over = since.map_or_else(|| "so far".to_owned(), |s| format!("in the last {} s", s.as_secs()));
        let doing = if self.doing.is_empty() { String::new() } else { format!("; the longest while {}", self.doing) };
        let line = format!(
            "the app's thread kept the input waiting {WAIT_TOLD_MS} ms or more {} times {over}, the longest {} ms{doing}",
            self.count, self.longest
        );
        *self = Waits { told: Some(now), ..Waits::default() };
        Some(line)
    }
}

static WAITS: Mutex<Option<Waits>> = Mutex::new(None);

/// The app's own thread (Android's main looper, the iPad's main thread, the desktop's event loop)
/// kept from answering for `ms`, doing `doing` (its stack or the event it handled, where the
/// platform can tell cheaply; empty for none, and the last action noted is said instead): told
/// from [`WAIT_TOLD_MS`] up, the first at once, then at most once a minute for all since. Called
/// from the platform's watch, off the app's thread.
#[uniffi::export]
pub fn log_main_thread_wait(ms: u64, doing: String) {
    if ms < WAIT_TOLD_MS {
        return;
    }
    let doing = if doing.trim().is_empty() {
        crate::trail::last_said().map_or_else(String::new, |last| format!("the last action noted: {last}"))
    } else {
        doing
    };
    // among the run's worst moments, if it is one (see `worst.rs`)
    crate::worst::offer(Duration::from_millis(ms), "the app's thread kept from input", || {
        if doing.is_empty() { String::new() } else { format!("; {doing}") }
    });
    let line = {
        let mut waits = WAITS.lock().unwrap_or_else(PoisonError::into_inner);
        waits.get_or_insert_with(Waits::default).waited(ms, &doing, Instant::now())
    };
    if let Some(line) = line {
        log::warn!(target: "freeze", "{line}");
    }
}

/// The waits not yet told, told now.
pub(crate) fn tell_waits_now() {
    let line = match WAITS.try_lock() {
        Ok(mut waits) => waits.as_mut().and_then(|w| w.due(Instant::now(), true)),
        Err(TryLockError::Poisoned(p)) => p.into_inner().as_mut().and_then(|w| w.due(Instant::now(), true)),
        Err(TryLockError::WouldBlock) => None,
    };
    if let Some(line) = line {
        log::warn!(target: "freeze", "{line}");
    }
}

/// A plugin's hook this slow (or its code this slow to start) is told, at most once each
/// [`PLUGIN_SLOW_EVERY`], with those held back since.
pub(crate) const PLUGIN_SLOW: Duration = Duration::from_millis(100);
const PLUGIN_SLOW_EVERY: Duration = Duration::from_secs(60);

/// Slow plugins since the last line told.
#[derive(Default)]
pub(crate) struct SlowPlugins {
    told: Option<Instant>,
    held: u32,
}

impl SlowPlugins {
    /// Plugin `id`'s `what` took `took` at `now`: the line to log, if it is slow and one is due.
    pub(crate) fn slow(&mut self, id: &str, what: &str, took: Duration, now: Instant) -> Option<String> {
        if took < PLUGIN_SLOW {
            return None;
        }
        if self.told.is_some_and(|t| now.saturating_duration_since(t) < PLUGIN_SLOW_EVERY) {
            self.held += 1;
            return None;
        }
        let held = std::mem::take(&mut self.held);
        self.told = Some(now);
        let more = if held > 0 { format!(" ({held} more slow ones since the last line)") } else { String::new() };
        Some(format!("plugin {id} was slow: {what} took {} ms{more}", took.as_millis()))
    }
}

static SLOW_PLUGINS: Mutex<SlowPlugins> = Mutex::new(SlowPlugins { told: None, held: 0 });

/// Plugin `id`'s `what` (starting its code, a hook) took `took`: told if slow (see
/// [`PLUGIN_SLOW`]).
pub(crate) fn plugin_took(id: &str, what: &str, took: Duration) {
    // (kept for a slow frame's line, if it took a while at all)
    crate::frame_costs::plugin_called(id, what, took);
    if took < PLUGIN_SLOW {
        return;
    }
    let line = SLOW_PLUGINS.lock().unwrap_or_else(PoisonError::into_inner).slow(id, what, took, Instant::now());
    if let Some(line) = line {
        log::warn!(target: "plugins", "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A state is told as it starts and as it changes, never again unchanged; changes in a burst
    /// wait for the latest, told with how many there were, or as the log is shared.
    #[test]
    fn a_state_is_told_only_as_it_changes_and_a_burst_once() {
        let mut states = States::default();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        assert_eq!(states.tell("thermal", "none (0)", at(0)).as_deref(), Some("thermal: none (0)"));
        assert_eq!(states.tell("thermal", "none (0)", at(5000)), None, "unchanged");
        assert_eq!(states.tell("battery saver", "off", at(5000)).as_deref(), Some("battery saver: off"));
        assert_eq!(states.tell("thermal", "moderate (2)", at(6000)).as_deref(), Some("thermal: moderate (2)"));
        // a burst within the while: held, the latest told once it is out
        assert_eq!(states.tell("thermal", "severe (3)", at(6500)), None);
        assert_eq!(states.tell("thermal", "moderate (2)", at(7000)), None);
        assert_eq!(states.tell("thermal", "severe (3)", at(7500)), None);
        assert_eq!(
            states.tell("thermal", "severe (3)", at(9000)).as_deref(),
            Some("thermal: severe (3) (changed 3 times in between)")
        );
        assert_eq!(states.tell("thermal", "severe (3)", at(20_000)), None);
        // held, then the log shared: told now
        assert_eq!(states.tell("battery saver", "on", at(8000)).as_deref(), Some("battery saver: on"));
        assert_eq!(states.tell("battery saver", "off", at(8100)), None);
        assert_eq!(states.due(at(8200)), ["battery saver: off"]);
        assert!(states.due(at(8300)).is_empty());
        // flipped back within the while: nothing to tell
        assert_eq!(states.tell("battery saver", "on", at(11_000)).as_deref(), Some("battery saver: on"));
        assert_eq!(states.tell("battery saver", "off", at(11_100)), None);
        assert_eq!(states.tell("battery saver", "on", at(11_200)), None);
        assert_eq!(states.due(at(11_300)), ["battery saver: on (changed 2 times in between)"]);
    }

    /// The heat told last is said beside a slow frame: the thermal state and how long it has been
    /// so, and the battery saver while it is on; nothing before any is told. Saying it costs next
    /// to nothing (a slow frame's line).
    #[test]
    fn a_slow_frame_says_the_device_s_heat() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut heat = Heat::default();
        assert_eq!(heat.said(t0), "");
        heat.told("thermal", "none (0)", t0);
        heat.told("display", "60 Hz", t0);
        assert_eq!(heat.said(at(5000)), "; device: thermal none (0) for 5 s");
        heat.told("thermal", "moderate (2)", at(6000));
        heat.told("thermal", "moderate (2)", at(9000));
        heat.told("battery saver", "on", at(9000));
        assert_eq!(heat.said(at(101_000)), "; device: thermal moderate (2) for 95 s, the battery saver on");
        heat.told("battery saver", "off", at(102_000));
        assert_eq!(heat.said(at(102_000)), "; device: thermal moderate (2) for 96 s");
        // told through the log's states, said on a frame's line (this thread's)
        with_heat(|h| *h = Heat::default());
        log_state("thermal".into(), "severe (3)".into());
        log_state("battery saver".into(), "on".into());
        assert_eq!(heat_said(), "; device: thermal severe (3) for 0 s, the battery saver on");
        let began = Instant::now();
        for _ in 0..10_000 {
            std::hint::black_box(heat_said());
        }
        let each = began.elapsed().as_secs_f64() * 1e6 / 10_000.0;
        println!("the heat said: {each:.3} µs");
        assert!(each < 10.0, "{each:.3} µs");
        with_heat(|h| *h = Heat::default());
    }

    /// However many kinds come (an input device each), the states kept stay bounded.
    #[test]
    fn the_states_kept_stay_bounded() {
        let mut states = States::default();
        let t0 = Instant::now();
        for i in 0..1000u64 {
            let _ = states.tell(&format!("input device {i}"), "a pen", t0 + Duration::from_millis(i));
        }
        assert!(states.kinds.len() <= KINDS_MOST);
    }

    /// The app's thread kept waiting a quarter second or more is told at once the first time, then
    /// at most once a minute for all since, with the longest and what it was doing then; shorter
    /// waits aren't counted.
    #[test]
    fn waits_of_the_app_s_thread_are_told_at_most_once_a_minute() {
        let mut waits = Waits::default();
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(waits.waited(249, "x", at(0)), None);
        assert_eq!(
            waits.waited(400, "the last action noted: touch: undo", at(1)).as_deref(),
            Some(
                "the app's thread kept the input waiting 250 ms or more 1 times so far, the longest 400 ms; the longest while the last action noted: touch: undo"
            )
        );
        for i in 0..30 {
            assert_eq!(waits.waited(300 + i * 10, if i == 20 { "at Layers.drop" } else { "" }, at(2 + i)), None);
        }
        assert_eq!(
            waits.waited(260, "", at(62)).as_deref(),
            Some(
                "the app's thread kept the input waiting 250 ms or more 31 times in the last 61 s, the longest 590 ms"
            )
        );
        let _ = waits.waited(1200, "at Layers.drop", at(70));
        assert!(
            waits
                .due(at(71), true)
                .is_some_and(|l| l.contains("the longest 1200 ms; the longest while at Layers.drop"))
        );
        assert_eq!(waits.due(at(200), true), None, "nothing since");
    }

    /// A plugin slow to start or to answer a hook is told; one quick isn't; a run of slow ones
    /// makes one line a minute, saying how many were held back.
    #[test]
    fn a_slow_plugin_is_told_at_most_once_a_minute() {
        let mut slow = SlowPlugins::default();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        assert_eq!(slow.slow("io.example.shapes", "the position hook", ms(99), t0), None);
        assert_eq!(
            slow.slow("io.example.shapes", "starting its code", ms(340), t0).as_deref(),
            Some("plugin io.example.shapes was slow: starting its code took 340 ms")
        );
        for i in 0..5 {
            assert_eq!(slow.slow("io.example.shapes", "the position hook", ms(150), t0 + ms(i * 100)), None);
        }
        let line = slow.slow("io.example.fills", "the fill hook", ms(800), t0 + Duration::from_secs(61)).unwrap();
        assert_eq!(
            line,
            "plugin io.example.fills was slow: the fill hook took 800 ms (5 more slow ones since the last line)"
        );
    }
}
