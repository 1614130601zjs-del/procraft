//! What the host reaches an app through: traits each app implements over its own document, commands
//! and platform. The host holds nothing of any app's; a capability added later (a panel a plugin
//! draws, a job in the background, a GPU filter) comes as one more trait here.
//!
//! - [`ArtworkAccess`]: the document open, its API methods, pixels and the selection's mask, and
//!   the undo step a message's changes make.
//! - [`AppCommands`]: the app's commands by name, only ever added to.
//! - [`AppValue`]: the values of the app's own features a plugin may hold while it runs.
//! - [`PluginPlatform`]: waking the app, the network, the file picker, notices.
//! - [`Storage`]: how files are written (whole, so nothing is ever found half written).
//!
//! Coordinates are the canvas's pixels; an app whose layers are offset maps them in its
//! [`ArtworkAccess`].

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

/// The plugin asking: its id and name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginRef<'a> {
    pub id: &'a str,
    pub name: &'a str,
}

/// One message's changes to the document: from its first change, one undo step, ended with the
/// message ([`ArtworkAccess::end_step`]).
#[derive(Debug, Default)]
pub struct Step {
    /// The step is open: the message's changes so far are in it.
    pub begun: bool,
    /// How long the message waited for a stroke being drawn to end: not counted against its time.
    pub waited: Duration,
}

/// An area of pixels: its top left corner and its size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

/// Why a method didn't do what it was asked: a code a plugin can branch on, and words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiError {
    pub code: &'static str,
    pub message: String,
}

impl ApiError {
    pub fn new(code: &'static str, message: impl Into<String>) -> ApiError {
        ApiError { code, message: message.into() }
    }

    pub fn bad(message: impl Into<String>) -> ApiError {
        ApiError::new("bad_arguments", message)
    }

    pub fn no_document() -> ApiError {
        ApiError::new("no_document", "no document is open")
    }

    pub fn not_found(what: impl Into<String>) -> ApiError {
        ApiError::new("not_found", what)
    }

    pub fn refused(what: impl Into<String>) -> ApiError {
        ApiError::new("refused", what)
    }

    /// A method or door this app doesn't have (another app may).
    pub fn unsupported(what: impl Into<String>) -> ApiError {
        ApiError::new("unsupported", what)
    }

    pub fn unknown_method(method: &str) -> ApiError {
        ApiError::new("unknown_method", format!("this app has no method `{method}`"))
    }

    pub fn to_json(&self) -> Value {
        json!({ "error": self.code, "message": self.message })
    }
}

/// What a method answers.
pub type Answer = Result<Value, ApiError>;

/// The document open, as plugins reach it: the methods it answers, pixels and the selection's mask
/// for the interface's functions, the undo step a message's changes make. With no document open, a
/// method answers `no_document` and pixels read as none.
pub trait ArtworkAccess: Send + Sync {
    /// The API methods it answers (`document.info`, `layers.list`, …).
    fn methods(&self) -> &'static [&'static str];

    /// Method `method` called by plugin `by` with `args`; what it changes goes into `step`.
    fn call(&self, by: PluginRef<'_>, step: &mut Step, method: &str, args: &Value) -> Answer;

    /// The pixels of `area` of layer `layer`, RGBA, 4 bytes each; none if there is no such layer.
    fn read_pixels(&self, layer: u64, area: Area) -> Option<Vec<u8>>;

    /// Whether layer `layer` takes pixels (asked before a write waits for the pen).
    fn can_write(&self, layer: u64) -> bool;

    /// `rgba` written into `area` of layer `layer` by plugin `by`, in `step`; whether it was.
    fn write_pixels(&self, by: PluginRef<'_>, step: &mut Step, layer: u64, area: Area, rgba: &[u8]) -> bool;

    /// How selected each pixel of `area` is, a byte each; none with no document open.
    fn read_mask(&self, area: Area) -> Option<Vec<u8>>;

    /// `mask` made the selection over `area` by plugin `by`, in `step`; whether it was.
    fn write_mask(&self, by: PluginRef<'_>, step: &mut Step, area: Area, mask: &[u8]) -> bool;

    /// What is selected, told to a command a plugin's menu item runs; null with no document open.
    fn context(&self) -> Value;

    /// A short notice over the canvas, as the app's own.
    fn notice(&self, words: &str);

    /// The message's changes, if it made any, one undo step named for plugin `by`.
    fn end_step(&self, by: PluginRef<'_>, step: &mut Step);
}

/// One of the app's commands: its name, its words, the group it shows in, and the arguments it
/// takes, by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandInfo {
    pub name: String,
    pub label: String,
    pub group: String,
    pub args: Vec<String>,
}

/// The app's commands by name: only ever added to.
pub trait AppCommands: Send + Sync {
    /// Every command, with what it takes.
    fn list(&self) -> Vec<CommandInfo>;

    /// Whether `name` is one of its commands.
    fn has(&self, name: &str) -> bool {
        self.list().iter().any(|c| c.name == name)
    }

    /// Command `name` run with `args`: by a plugin (`by`, its changes in its message's step) or by
    /// the app itself (none). One only the interface can do is queued for it (`{"queued": true}`);
    /// one done at once answers `{"done": …}`.
    fn run(&self, by: Option<(PluginRef<'_>, &mut Step)>, name: &str, args: &Value) -> Answer;
}

/// What kind of value one of the app's features takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    /// On (1) or off (0).
    Switch,
    /// A whole number from the first to the second.
    Whole(i64, i64),
}

/// A value of one of the app's own features a plugin may hold while it runs (`app.hold`): its key,
/// its kind, the app's usual value, and what it is, in words. Each app registers its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppValue {
    pub key: &'static str,
    pub kind: ValueKind,
    pub usual: i64,
    pub words: &'static str,
}

impl AppValue {
    /// `value` as this value takes it: a switch's 0 or 1, a whole number in its range; none if it
    /// isn't one.
    pub fn take(&self, value: &Value) -> Option<i64> {
        match self.kind {
            ValueKind::Switch => {
                value.as_bool().map(i64::from).or_else(|| value.as_i64().filter(|v| *v == 0 || *v == 1))
            }
            ValueKind::Whole(least, most) => value.as_i64().filter(|v| (least..=most).contains(v)),
        }
    }
}

/// A request a plugin makes of the network.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// What the network answered: its status (0 if none came), headers and body, or why it failed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub error: Option<String>,
}

/// What only the app's platform can do for plugins.
pub trait PluginPlatform: Send + Sync {
    /// The interface is to look again (a plugin changed what it shows).
    fn wake(&self);

    /// `request` made of the network (on a plugin's thread: it may take long).
    fn fetch(&self, request: Request) -> Response;

    /// The file picker shown for plugin `plugin`'s request `request`, taking files of `accept`
    /// (extensions or kinds); whether it could be.
    fn pick_file(&self, plugin: &str, request: u64, accept: &[String]) -> bool;

    /// The folder picker shown for plugin `plugin`'s request `request` (`files.pick_folder`);
    /// whether it could be. The folder picked comes back as a location the app's
    /// [`crate::folders::FolderAccess`] reaches, granted to the plugin ([`crate::folders::Grants`]).
    fn pick_folder(&self, plugin: &str, request: u64) -> bool {
        let _ = (plugin, request);
        false
    }

    /// A short notice, as the app's own.
    fn say(&self, words: &str);
}

/// How the host writes files.
pub trait Storage: Send + Sync {
    /// `bytes` written to `path` (made or cut to nothing first).
    fn write(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        std::fs::write(path, bytes)
    }

    /// `bytes` written to `path` whole: beside it first, then moved over it, so a reader finds the
    /// old file or the new one, never half of one.
    fn write_whole(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let folder = path.parent().ok_or_else(|| std::io::Error::other("no folder"))?;
        std::fs::create_dir_all(folder)?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let beside = folder.join(format!(".{name}.{}-{n}.tmp", std::process::id()));
        let written = self.write(&beside, bytes).and_then(|()| std::fs::rename(&beside, path));
        if written.is_err() {
            let _ = std::fs::remove_file(&beside);
        }
        written
    }
}

/// Files written as the standard library writes them.
#[derive(Clone, Copy, Debug, Default)]
pub struct FileStorage;

impl Storage for FileStorage {}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// An app of nothing but a counter: what the host reaches, it reaches through these traits.
    #[derive(Default)]
    pub(crate) struct Counter {
        count: Mutex<u64>,
        steps: Mutex<u64>,
        notices: Mutex<Vec<String>>,
    }

    impl ArtworkAccess for Counter {
        fn methods(&self) -> &'static [&'static str] {
            &["count.add"]
        }

        fn call(&self, _: PluginRef<'_>, step: &mut Step, method: &str, _: &Value) -> Answer {
            if method != "count.add" {
                return Err(ApiError::unknown_method(method));
            }
            step.begun = true;
            let mut count = self.count.lock().unwrap();
            *count += 1;
            Ok(json!({ "count": *count }))
        }

        fn read_pixels(&self, layer: u64, area: Area) -> Option<Vec<u8>> {
            (layer == 1).then(|| vec![0; area.w as usize * area.h as usize * 4])
        }

        fn can_write(&self, layer: u64) -> bool {
            layer == 1
        }

        fn write_pixels(&self, _: PluginRef<'_>, step: &mut Step, layer: u64, _: Area, _: &[u8]) -> bool {
            step.begun |= layer == 1;
            layer == 1
        }

        fn read_mask(&self, _: Area) -> Option<Vec<u8>> {
            None
        }

        fn write_mask(&self, _: PluginRef<'_>, _: &mut Step, _: Area, _: &[u8]) -> bool {
            false
        }

        fn context(&self) -> Value {
            Value::Null
        }

        fn notice(&self, words: &str) {
            self.notices.lock().unwrap().push(words.to_owned());
        }

        fn end_step(&self, _: PluginRef<'_>, step: &mut Step) {
            if std::mem::take(&mut step.begun) {
                *self.steps.lock().unwrap() += 1;
            }
        }
    }

    impl AppCommands for Counter {
        fn list(&self) -> Vec<CommandInfo> {
            vec![CommandInfo { name: "undo".into(), label: "Undo".into(), group: "Edit".into(), args: Vec::new() }]
        }

        fn run(&self, by: Option<(PluginRef<'_>, &mut Step)>, name: &str, _: &Value) -> Answer {
            if !self.has(name) {
                return Err(ApiError::not_found(name.to_owned()));
            }
            Ok(json!({ "queued": by.is_some() }))
        }
    }

    #[test]
    fn a_fake_app_is_reached_only_through_its_traits() {
        let app = Counter::default();
        let artwork: &dyn ArtworkAccess = &app;
        let commands: &dyn AppCommands = &app;
        let by = PluginRef { id: "jane.counter", name: "Counter" };
        let mut step = Step::default();
        assert_eq!(artwork.call(by, &mut step, "count.add", &Value::Null).unwrap()["count"], 1);
        assert_eq!(artwork.call(by, &mut step, "count.add", &Value::Null).unwrap()["count"], 2);
        assert_eq!(artwork.call(by, &mut step, "nope", &Value::Null).unwrap_err().code, "unknown_method");
        let area = Area { x: 0, y: 0, w: 2, h: 3 };
        assert!(artwork.write_pixels(by, &mut step, 1, area, &[0; 24]));
        assert_eq!(artwork.read_pixels(1, area).map(|p| p.len()), Some(24));
        artwork.end_step(by, &mut step);
        artwork.end_step(by, &mut step);
        assert_eq!(*app.steps.lock().unwrap(), 1, "a message's changes are one step");
        artwork.notice("hello");
        assert_eq!(app.notices.lock().unwrap().as_slice(), ["hello"]);
        assert_eq!(commands.run(Some((by, &mut step)), "undo", &Value::Null).unwrap()["queued"], true);
        assert_eq!(commands.run(None, "fly", &Value::Null).unwrap_err().code, "not_found");
        assert_eq!(ApiError::unsupported("frames").to_json()["error"], "unsupported");
    }

    #[test]
    fn a_held_value_takes_only_what_its_kind_allows() {
        let segments = AppValue { key: "guide.radial_segments", kind: ValueKind::Whole(2, 64), usual: 8, words: "" };
        assert_eq!(segments.take(&json!(12)), Some(12));
        assert_eq!(segments.take(&json!(1)), None);
        assert_eq!(segments.take(&json!("12")), None);
        let switch = AppValue { key: "view.smooth", kind: ValueKind::Switch, usual: 0, words: "" };
        assert_eq!(
            (switch.take(&json!(true)), switch.take(&json!(1)), switch.take(&json!(2))),
            (Some(1), Some(1), None)
        );
    }

    #[test]
    fn a_file_written_whole_leaves_nothing_beside_it() {
        let dir = std::env::temp_dir().join(format!("craft-host-storage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("deep/file.json");
        FileStorage.write_whole(&path, b"one").unwrap();
        FileStorage.write_whole(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(dir.join("deep")).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
