//! A GPU driver that crashes the app once drawing, told from how the last runs ended, and left for
//! the other graphics backend (Android: Vulkan and OpenGL ES).
//!
//! The record's try (see the parent module) catches a crash while a backend is at risk, until a
//! canvas first shows. A driver that crashes later (one whose Vulkan driver crashed in the queue's
//! submit half a minute into every start) crashed every start. So the platform hands over how the
//! last runs ended, with the system's trace of each crash in native code, before the device is
//! made: when the newest run, or two of the last three, crashed in the driver of the backend the
//! record has the app on, this start is on the other.
//!
//! Each driver's crashes are counted on the record's third line, for the system they happened
//! under. Once the other driver has crashed too, whichever crashed less is kept for good, never
//! back and forth. A system update (perhaps a new driver) gives both another chance.
//!
//! Which driver a crash was in is told by the functions its thread was in: the outermost that is
//! one of the graphics APIs' own (`vk…` or `vulkan::…`; `gl…`, `egl…`), the API the app called
//! into; where none is named, by the backend the record had the app on. Never by a library's
//! file: a Mali's Vulkan driver is a file of its OpenGL ES library (libGLES_mali.so), and the app
//! calls its device's functions straight, with no Vulkan loader's frame above them, so a Pixel 8
//! whose Vulkan compiler crashed making a pipeline was counted as crashing in OpenGL ES.

use std::path::Path;

use procraft_gpu::{Gpu, wgpu};

use super::{RECORD, Stage, after_build, built_by, making, read, record, write_record, writing};

/// How many of the last runs are looked at.
const LOOKED_AT: usize = 3;

/// How one of the app's last runs ended, as the platform keeps it.
#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct EndedRun {
    /// When it ended, milliseconds since 1970.
    pub ended: i64,
    /// Whether it crashed in native code.
    pub crashed_natively: bool,
    /// The system's trace of that crash (Android 12 on: its record in binary form), or at least
    /// its start, where the threads are; none if it kept none.
    pub trace: Option<Vec<u8>>,
    /// Why it ended, as Android numbers it (`ApplicationExitInfo`'s reasons: 3, the system short of
    /// memory): what the layers' memory ceiling learns from (see `memory_ceiling`).
    pub reason: i32,
    /// How much the app mattered to the system then (`ApplicationExitInfo`'s importance: 100, in
    /// front).
    pub importance: i32,
    /// The memory it held then, bytes (resident).
    pub resident: u64,
}

/// Hands the core how the app's last runs ended (`runs`, newest first: Android keeps them from
/// Android 11 on) under the system `system` (Android's build fingerprint). Call it after
/// [`super::set_gpu_record_folder`] and before the GPU's device is made: a GPU driver that crashed
/// the last runs sends this start to the other graphics backend (see the module's note).
#[uniffi::export]
pub fn gpu_last_runs(runs: Vec<EndedRun>, system: String) {
    super::start_log();
    let Some((dir, build)) = record() else {
        return log::warn!("how the last runs ended came before the GPU record's folder: not looked at");
    };
    update_in(&dir, &build, &crate::app_log::build_commit(), &ended(&runs), system.trim(), Gpu::backends);
    // and what the layers' textures may take, by the runs that ended for their memory
    crate::memory_ceiling::update_in(&dir, &runs);
}

/// How one of the last runs ended, as far as the record goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ended {
    /// When, milliseconds since 1970.
    at: i64,
    /// What its crash's frames say of a GPU driver; none if it didn't crash in one.
    crash: Option<Crash>,
    /// The driver it was counted in by builds that told a crash's driver by its libraries' files
    /// (see [`by_library`]), to count it again where a record of theirs holds it.
    by_library: Option<Driver>,
}

/// How each run ended, newest first.
fn ended(runs: &[EndedRun]) -> Vec<Ended> {
    let mut ended: Vec<Ended> = runs
        .iter()
        .map(|run| {
            let frames = run.trace.as_deref().filter(|_| run.crashed_natively).map(crate::app_log::crashed_frames);
            let frames = frames.unwrap_or_default();
            let files: Vec<String> = frames.iter().map(|f| f.file.clone()).collect();
            Ended { at: run.ended, crash: crash_of(&frames), by_library: by_library(&files) }
        })
        .collect();
    ended.sort_by_key(|run| std::cmp::Reverse(run.at));
    ended
}

/// A graphics API whose driver a crash was in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Driver {
    Vulkan,
    Gl,
}

impl Driver {
    /// The driver a backend draws with, if it is one of the two.
    fn of(backends: wgpu::Backends) -> Option<Driver> {
        if backends == wgpu::Backends::VULKAN {
            Some(Driver::Vulkan)
        } else if backends == wgpu::Backends::GL {
            Some(Driver::Gl)
        } else {
            None
        }
    }

    fn other(self) -> Driver {
        match self {
            Driver::Vulkan => Driver::Gl,
            Driver::Gl => Driver::Vulkan,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Driver::Vulkan => "Vulkan",
            Driver::Gl => "OpenGL ES",
        }
    }

    fn word(self) -> &'static str {
        match self {
            Driver::Vulkan => "vulkan",
            Driver::Gl => "gl",
        }
    }

    fn from_word(word: &str) -> Option<Driver> {
        [Driver::Vulkan, Driver::Gl].into_iter().find(|d| d.word() == word)
    }
}

/// What a crash says of the GPU's drivers, by its thread's frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Crash {
    /// In a GPU driver, called through this API (a frame's function names it).
    In(Driver),
    /// In a GPU driver, no frame naming the API: the backend the run was on.
    InDriver,
}

/// What the crashed thread's frames (innermost first) say: the API whose function the outermost
/// frame naming one was in, the API the app (or the driver's own thread) called into, so OpenGL ES
/// drawn by ANGLE over the Vulkan driver counts as OpenGL ES's (its `gl…` frames sit above the
/// Vulkan driver's) and a Mali's Vulkan driver as Vulkan's (`vkCreateGraphicsPipelines` above its
/// compiler's frames, all in libGLES_mali.so); else in a GPU driver if a frame is in a graphics
/// library, its API unnamed. None: a crash elsewhere.
fn crash_of(frames: &[crate::app_log::CrashedFrame]) -> Option<Crash> {
    if let Some(api) = frames.iter().filter_map(|f| api_of(&f.function)).next_back() {
        return Some(Crash::In(api));
    }
    frames.iter().any(|f| library(&f.file).is_some()).then_some(Crash::InDriver)
}

/// The graphics API a function is one of (or part of), by its name: Vulkan's `vk…` and the
/// Vulkan loader's and drivers' `vulkan::…`; OpenGL ES's and EGL's `gl…` and `egl…` (and ANGLE's
/// `GL_…` and `EGL_…`). A driver's own functions (`gles_…`, `cmpbe_…`) name none.
fn api_of(function: &str) -> Option<Driver> {
    // the name alone: no parameters or offset
    let name = function.split(['(', '+', ' ']).next().unwrap_or_default();
    if name.starts_with("vulkan::") {
        return Some(Driver::Vulkan);
    }
    let last = name.rsplit("::").next().unwrap_or_default();
    let named = |prefix: &str| {
        last.strip_prefix(prefix).and_then(|rest| rest.chars().next()).is_some_and(|c| c.is_ascii_uppercase())
    };
    if named("vk") {
        Some(Driver::Vulkan)
    } else if named("gl") || named("egl") || named("GL_") || named("EGL_") {
        Some(Driver::Gl)
    } else {
        None
    }
}

/// The driver builds before this one counted a crash in, by its frames' files: the outermost
/// frame in a graphics library, by its file's name alone (see [`library`]). Wrong for a Mali's
/// Vulkan driver called straight (a file of its OpenGL ES library), which is why it is only what
/// a record of theirs is counted again from.
fn by_library(files: &[String]) -> Option<Driver> {
    files.iter().filter_map(|file| library(file)).next_back()
}

/// Whether the library at `path` is a GPU driver's, and the API its file name goes with: Vulkan's
/// loader (libvulkan.so) or a vendor's Vulkan driver (vulkan.<chip>.so, in the system's own
/// folders); OpenGL ES's and EGL's libraries, the system's, the vendors' and ANGLE's. Only whether
/// it is one tells a crash's driver: a vendor's one library can hold both APIs' drivers.
fn library(path: &str) -> Option<Driver> {
    let path = path.to_ascii_lowercase();
    let name = path.rsplit('/').next().unwrap_or(&path);
    let system = ["/vendor/", "/system/", "/odm/", "/system_ext/", "/product/", "/apex/"]
        .iter()
        .any(|folder| path.starts_with(folder));
    if name.starts_with("libgles") || name.starts_with("libegl") || (system && path.contains("/egl/")) {
        Some(Driver::Gl)
    } else if name == "libvulkan.so" || (system && name.starts_with("vulkan.") && name.ends_with(".so")) {
        Some(Driver::Vulkan)
    } else {
        None
    }
}

/// What the drivers' crashes came to under one system: the record's third line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Crashes {
    vulkan: u32,
    gl: u32,
    /// The backend kept for good once both drivers crashed: whichever crashed less.
    settled: Option<Driver>,
    /// Whether the app was sent off Vulkan for its driver's crashes (to OpenGL ES, or settled
    /// there): OpenGL ES is then kept, whatever fails on it (see `vulkan_crashed`).
    left_vulkan: bool,
    /// When the newest run counted ended (milliseconds since 1970): none before it counts again.
    seen: i64,
    /// Whether they were counted by their frames' functions (see [`crash_of`]): false in a record
    /// from builds that counted them by their libraries' files, whose crashes still among the
    /// last runs are counted again.
    by_frames: bool,
    /// The system they crashed under (Android's build fingerprint).
    system: String,
}

impl Crashes {
    const PREFIX: &'static str = "driver crashes:";

    fn count(&self, driver: Driver) -> u32 {
        match driver {
            Driver::Vulkan => self.vulkan,
            Driver::Gl => self.gl,
        }
    }

    fn add(&mut self, driver: Driver) {
        match driver {
            Driver::Vulkan => self.vulkan += 1,
            Driver::Gl => self.gl += 1,
        }
    }

    fn take(&mut self, driver: Driver) {
        match driver {
            Driver::Vulkan => self.vulkan = self.vulkan.saturating_sub(1),
            Driver::Gl => self.gl = self.gl.saturating_sub(1),
        }
    }

    fn line(&self) -> String {
        let yes = |b: bool| if b { "yes" } else { "no" };
        format!(
            "{} vulkan {}, gl {}, settled on {}, left vulkan {}, seen {}, by frames {}, system {}",
            Crashes::PREFIX,
            self.vulkan,
            self.gl,
            self.settled.map_or("none", Driver::word),
            yes(self.left_vulkan),
            self.seen,
            yes(self.by_frames),
            self.system
        )
    }

    /// A line written by [`Crashes::line`]; none if it isn't one.
    fn parse(line: &str) -> Option<Crashes> {
        let (fields, system) = line.trim().strip_prefix(Crashes::PREFIX)?.split_once(", system ")?;
        let mut crashes = Crashes { system: system.trim().to_owned(), ..Crashes::default() };
        let mut left = None;
        for field in fields.split(',') {
            let (key, value) = field.trim().rsplit_once(' ')?;
            match key {
                "vulkan" => crashes.vulkan = value.parse().ok()?,
                "gl" => crashes.gl = value.parse().ok()?,
                "settled on" => crashes.settled = Driver::from_word(value),
                "left vulkan" => left = Some(value == "yes"),
                "seen" => crashes.seen = value.parse().ok()?,
                "by frames" => crashes.by_frames = value == "yes",
                _ => {}
            }
        }
        // (a line from before it was kept: the app was sent off Vulkan by any of its crashes)
        crashes.left_vulkan = left.unwrap_or(crashes.vulkan > 0);
        Some(crashes)
    }
}

/// What the record comes to after the last runs: its start (backend and stage), its crashes, and
/// what is logged (decisions as warnings).
#[derive(Debug, PartialEq)]
struct Decided {
    start: Option<(usize, Stage)>,
    crashes: Crashes,
    said: Vec<(log::Level, String)>,
}

/// The record after `runs` (newest first) under the system `system`, from its start `start` and
/// the crashes it kept; `order` the backends by index (asked only once a driver has crashed). None:
/// nothing to change.
fn decide(
    start: Option<(usize, Stage)>,
    kept: Option<Crashes>,
    runs: &[Ended],
    system: &str,
    order: impl FnOnce() -> Vec<wgpu::Backends>,
) -> Option<Decided> {
    let mut start = start;
    let mut said = Vec::new();
    let mut crashes = match kept {
        Some(kept) if kept.system == system => kept,
        Some(kept) => {
            // another system, and perhaps another driver: both backends get another chance
            if kept.vulkan + kept.gl > 0 {
                said.push((
                    log::Level::Warn,
                    "the system was updated since the GPU's drivers crashed the app: its first backend is tried again"
                        .to_owned(),
                ));
                start = Some((0, Stage::Made));
            }
            Crashes { seen: kept.seen, by_frames: true, system: system.to_owned(), ..Crashes::default() }
        }
        None => Crashes { by_frames: true, system: system.to_owned(), ..Crashes::default() },
    };
    let looked = runs.get(..runs.len().min(LOOKED_AT)).unwrap_or_default();
    // each crash counted once, in the first start that sees it; those a record counted by their
    // libraries' files counted again by their frames, while among the last runs
    let new: Vec<&Ended> = looked.iter().filter(|run| run.at > crashes.seen && run.crash.is_some()).collect();
    let again: Vec<&Ended> = if crashes.by_frames {
        Vec::new()
    } else {
        looked
            .iter()
            .filter(|run| run.at <= crashes.seen && (run.crash.is_some() || run.by_library.is_some()))
            .collect()
    };
    if new.is_empty() && again.is_empty() {
        return (!said.is_empty()).then_some(Decided { start, crashes, said });
    }
    // the backend the record has the app on: the driver of a crash whose frames name none
    let order = order();
    let on_index = start.map_or(0, |(backend, _)| backend);
    let on = order.get(on_index).copied().and_then(Driver::of);
    let driver = |run: &Ended| match run.crash? {
        Crash::In(driver) => Some(driver),
        Crash::InDriver => on,
    };
    let mut counted_again = 0;
    for run in &again {
        let is = driver(run);
        if run.by_library != is {
            counted_again += 1;
            if let Some(was) = run.by_library {
                crashes.take(was);
            }
            if let Some(is) = is {
                crashes.add(is);
            }
        }
    }
    crashes.by_frames = true;
    if counted_again > 0 {
        // on OpenGL ES with Vulkan's driver now known to have crashed: sent off Vulkan for it
        // (by a try that never finished), and kept there
        if crashes.vulkan > 0 && on == Some(Driver::Gl) && crashes.settled.is_none() {
            crashes.left_vulkan = true;
        }
        said.push((
            log::Level::Warn,
            format!(
                "{counted_again} of the last runs' crashes counted again by their frames: under this system, {} \
                 crashes in Vulkan's driver, {} in OpenGL ES's",
                crashes.vulkan, crashes.gl
            ),
        ));
    }
    let new: Vec<Driver> = new.into_iter().filter_map(driver).collect();
    if new.is_empty() {
        return Some(Decided { start, crashes, said });
    }
    for driver in &new {
        crashes.add(*driver);
    }
    crashes.seen = looked.iter().map(|run| run.at).fold(crashes.seen, i64::max);
    said.push((
        log::Level::Info,
        format!(
            "the last runs: {} crashed in the GPU's driver; under this system, {} crashes in Vulkan's, {} in OpenGL ES's",
            new.len(),
            crashes.vulkan,
            crashes.gl
        ),
    ));
    // whether the newest run or two of the last three crashed in the driver of the backend the
    // record has the app on, one of them new
    let other = on.and_then(|on| Some((on.other(), order.iter().position(|b| Driver::of(*b) == Some(on.other()))?)));
    let (Some(on), Some((other, other_index))) = (on, other) else {
        return Some(Decided { start, crashes, said });
    };
    let crashed_in = |run: &Ended| driver(run) == Some(on);
    let often = looked.first().is_some_and(crashed_in) || looked.iter().filter(|run| crashed_in(run)).count() >= 2;
    if !(often && new.contains(&on)) {
        return Some(Decided { start, crashes, said });
    }
    let to = match crashes.settled {
        Some(settled) => {
            said.push((
                log::Level::Warn,
                if settled == on {
                    format!("the GPU's {} driver crashed again: staying on it, as settled before", on.name())
                } else {
                    format!("the GPU's {} driver crashed: back to {}, as settled before", on.name(), settled.name())
                },
            ));
            settled
        }
        None if crashes.count(other) == 0 => {
            said.push((
                log::Level::Warn,
                format!("the GPU's {} driver crashed in the last runs: starting on {}", on.name(), other.name()),
            ));
            other
        }
        None => {
            // both have crashed: whichever crashed less, for good (even, the one not crashed last)
            let settled = if crashes.count(on) < crashes.count(other) { on } else { other };
            crashes.settled = Some(settled);
            said.push((
                log::Level::Warn,
                format!(
                    "the GPU's {} driver crashed in the last runs, as its {} driver did before ({} crashes in \
                     Vulkan's, {} in OpenGL ES's): {} from now on, until the system is updated",
                    on.name(),
                    other.name(),
                    crashes.vulkan,
                    crashes.gl,
                    settled.name()
                ),
            ));
            settled
        }
    };
    if to == Driver::Gl {
        crashes.left_vulkan = true;
    }
    start = if to == on {
        // a crash while it was being tried would send the next start on: it stays
        start.map(|(backend, stage)| (backend, if stage == Stage::Trying { Stage::Made } else { stage }))
    } else {
        Some((other_index, Stage::Made))
    };
    Some(Decided { start, crashes, said })
}

/// [`decide`] on the record in `dir` (for `build`, the app's and the system's), written back if it
/// changes. A try of Vulkan that never finished is noted first (see `start_crash`), the app built
/// from `commit`: the start decided here no longer says it.
fn update_in(
    dir: &Path,
    build: &str,
    commit: &str,
    runs: &[Ended],
    system: &str,
    order: impl Fn() -> Vec<wgpu::Backends>,
) {
    let _writing = writing();
    let path = dir.join(RECORD);
    let saved = std::fs::read_to_string(&path).unwrap_or_default();
    let start = read(&saved);
    if matches!(start, Some((_, Stage::Trying))) {
        super::start_crash::crashed_if_unfinished(dir, &saved, &super::start_crash::key_of(build, commit), &order());
    }
    let kept = after_build(&saved).lines().find_map(Crashes::parse);
    let Some(decided) = decide(start, kept, runs, system, order) else { return };
    // the pipeline a try that never finished was making, told here as the record is written
    // without it (else the start tells it, see `start_in`)
    if let (Some((backend, Stage::Trying)), Some(pipeline)) = (start, making(&saved)) {
        log::warn!("the last run crashed trying graphics backend {backend}, making pipeline {pipeline}");
    }
    for (level, line) in &decided.said {
        log::log!(*level, "{line}");
    }
    // a start changed is this build's; one left as it was keeps the build it was written in
    let (first, build) = match decided.start {
        Some((backend, stage)) if decided.start != start => (format!("{backend} {}", stage.word()), build.trim()),
        _ => (saved.lines().next().unwrap_or_default().trim().to_owned(), built_by(&saved)),
    };
    write_record(&path, &first, build, &decided.crashes.line());
}

/// Whether the record `saved` counts a crash in OpenGL ES's driver (under the system it is kept
/// for): a Vulkan device lost isn't then a reason to go there (see `lost.rs`).
#[cfg_attr(not(any(target_os = "android", target_os = "ios", test)), allow(dead_code))]
pub(super) fn opengl_crashed(saved: &str) -> bool {
    after_build(saved).lines().find_map(Crashes::parse).is_some_and(|c| c.gl > 0)
}

/// Whether the record `saved` says the app was sent off Vulkan for its driver's crashes, and not
/// settled back on it as the driver crashing less.
pub(super) fn vulkan_crashed(saved: &str) -> bool {
    after_build(saved)
        .lines()
        .find_map(Crashes::parse)
        .is_some_and(|c| c.left_vulkan && c.settled != Some(Driver::Vulkan))
}

/// Whether the record `saved` says both drivers crashed and OpenGL ES's, crashing less, was
/// settled on (under the system it is kept for).
pub(super) fn settled_on_opengl(saved: &str) -> bool {
    after_build(saved).lines().find_map(Crashes::parse).is_some_and(|c| c.settled == Some(Driver::Gl))
}

/// Vulkan drew again after its driver's crash sent the app off it (see `start_crash`): the record
/// in `dir` no longer keeps the app off Vulkan for it (its crashes still counted).
pub(super) fn vulkan_forgiven_in(dir: &Path) {
    let _writing = writing();
    let path = dir.join(RECORD);
    let saved = std::fs::read_to_string(&path).unwrap_or_default();
    let rest = after_build(&saved);
    let Some(mut crashes) = rest.lines().find_map(Crashes::parse) else { return };
    if !crashes.left_vulkan {
        return;
    }
    crashes.left_vulkan = false;
    let rest: Vec<String> = rest
        .lines()
        .map(|line| if Crashes::parse(line).is_some() { crashes.line() } else { line.to_owned() })
        .collect();
    let first = saved.lines().next().unwrap_or_default().trim().to_owned();
    write_record(&path, &first, built_by(&saved), &rest.join("\n"));
}

#[cfg(test)]
mod tests {
    use super::super::{note_in, start_in};
    use super::*;
    use wgpu::Backends;

    const BUILD: &str = "1795462404146 BLU/B160V/B160V:14/UP1A.231005.007/1746439500:user/release-keys";
    const SYSTEM: &str = "BLU/B160V/B160V:14/UP1A.231005.007/1746439500:user/release-keys";
    const UPDATED: &str = "BLU/B160V/B160V:14/UP1A.231005.007/1760000000:user/release-keys";
    /// The commit the app was built from, in the tests.
    const COMMIT: &str = "37847b53a";

    /// The tester's crash, as the log tells it: in the queue's submit, inside the GPU's Vulkan
    /// driver, under the Vulkan loader, called from the app.
    const VULKAN_CRASH: &str = "signal 11 (SIGSEGV), code 1 (SEGV_MAPERR), fault address 0x0\n\
        thread 31694 \"procraft-render\", which crashed:\n\
        \x20   #00 pc 000000000006d2f8  /vendor/lib64/hw/vulkan.mt6761.so (BuildId: dd45d29103204ebf5fbc8710499c3325)\n\
        \x20   #01 pc 0000000000021380  /system/lib64/libvulkan.so (vulkan::driver::QueueSubmit(VkQueue_T*, unsigned \
        int, VkSubmitInfo const*, VkFence_T*)+64) (BuildId: 49c34caf38fab87d5b7a927cf5f13c52)\n\
        \x20   #02 pc 00000000011b320c  /data/app/~~a==/io.github.artcraftandroid.procraft-b==/base.apk\n\
        thread 31304 \"ndroid.procraft\":\n\
        \x20   #00 pc 00000000000b5fd8  /apex/com.android.runtime/lib64/bionic/libc.so (__epoll_pwait+8)\n";

    /// A crash in the OpenGL ES driver, as a system's own text tombstone tells it.
    const GL_CRASH: &str = "pid: 4000, tid: 4321, name: procraft-render  >>> io.github.artcraftandroid.procraft <<<\n\
        signal 11 (SIGSEGV), code 1 (SEGV_MAPERR), fault addr 0x0\n\n\
        backtrace:\n\
        \x20     #00 pc 00000000001a2b3c  /vendor/lib64/egl/libGLESv2_mtk.so (BuildId: 0a)\n\
        \x20     #01 pc 0000000000012345  /system/lib64/libGLESv2.so (glDrawArrays+28) (BuildId: 0b)\n\
        \x20     #02 pc 0000000000fedcba  /data/app/~~a==/io.github.artcraftandroid.procraft-b==/base.apk\n";

    /// A crash in the app's own code, nowhere near a driver.
    const APP_CRASH: &str = "signal 11 (SIGSEGV), code 1 (SEGV_MAPERR), fault address 0x10\n\
        thread 4321 \"procraft-render\", which crashed:\n\
        \x20   #00 pc 0000000000001234  /apex/com.android.runtime/lib64/bionic/libc.so (memcpy+12)\n\
        \x20   #01 pc 0000000000fedcba  /data/app/~~a==/io.github.artcraftandroid.procraft-b==/base.apk\n";

    fn frames(trace: &str) -> Vec<crate::app_log::CrashedFrame> {
        crate::app_log::crashed_frames(trace.as_bytes())
    }

    fn files(trace: &str) -> Vec<String> {
        frames(trace).into_iter().map(|f| f.file).collect()
    }

    /// The Pixel 8's crash (Mali-G715, driver r54p3) with push #4, as its log told it: its Vulkan
    /// driver's shader compiler, inside `vkCreateGraphicsPipelines`, called straight from the app
    /// as it made the canvases' pipelines (no Vulkan loader's frame), every frame of the driver in
    /// libGLES_mali.so.
    const MALI_VULKAN_CRASH: &str = "signal 11 (SIGSEGV), code 1 (SEGV_MAPERR), fault address 0x40\n\
        the process had run 7 s\n\
        cause: null pointer dereference\n\
        thread 17657 \"DefaultDispatch\", which crashed:\n\
        \x20   x0  0000d7c868a01c28  x1  0000000000000000  x2  0000d7c868a7deb0  x3  0000d7c868a7dfa0\n\
        \x20   #00 pc 0000000001dc4a94  /vendor/lib64/egl/libGLES_mali.so (cmpbep_node_get_child+20) (BuildId: 2c2281268b83c5281ab0e28d67be8b6f28a230fa)\n\
        \x20   #01 pc 0000000001dbb2c8  /vendor/lib64/egl/libGLES_mali.so (cmpbep_spirv_get_imagesampler_and_offset_from_image_addr+104) (BuildId: 2c2281268b83c5281ab0e28d67be8b6f28a230fa)\n\
        \x20   #02 pc 0000000001e1824c  /vendor/lib64/egl/libGLES_mali.so (spir2lir::image_addr_is_yuv(cmpbe_shaderctx const*, cmpbe_node*)+44) (BuildId: 2c2281268b83c5281ab0e28d67be8b6f28a230fa)\n\
        \x20   #03 pc 0000000001e14184  /vendor/lib64/egl/libGLES_mali.so (spir2lir::SPIR2LIR::on_evaluate(spv::Op, unsigned int const*, unsigned int)+15764) (BuildId: 2c2281268b83c5281ab0e28d67be8b6f28a230fa)\n\
        \x20   #04 pc 0000000001e1c894  /vendor/lib64/egl/libGLES_mali.so (SPIR_Parser::parse(unsigned int const*, unsigned int)+2548) (BuildId: 2c2281268b83c5281ab0e28d67be8b6f28a230fa)\n\
        \x20   #05 pc 0000000001e195fc  /vendor/lib64/egl/libGLES_mali.so (spirv_compile_shader+268) (BuildId: 2c2281268b83c5281ab0e28d67be8b6f28a230fa)\n\
        \x20   #06 pc 0000000001cc6618  /vendor/lib64/egl/libGLES_mali.so (cmpbe_v2_compile_multiple_shaders+2568) (BuildId: 2c2281268b83c5281ab0e28d67be8b6f28a230fa)\n\
        \x20   #07 pc 0000000001ae9508  /vendor/lib64/egl/libGLES_mali.so (gfx::compiler::compile_shaders(gfx::shader_set const&, gfx::shader_set&, gfx::shader_state const&, gfx::mem_allocator&, gfx::compilation_dynamic_args&, cutils_cmpbe_dump_ctx**, unsigned long*, gfx::mem_blob*, gfx::pipeline_exec_info*)+1144) (BuildId: 2c2281268b83c5281ab0e28d67be8b6f28a230fa)\n\
        \x20   #08 pc 0000000001ae9ff8  /vendor/lib64/egl/libGLES_mali.so (gfx::compiler::compile_shaders_with_cache(gfx::shader_set const&, gfx::shader_set&, gfx::shader_state const&, compiler_cache*, gfx::mem_allocator&, cutils_cmpbe_dump_ctx**, bool*, unsigned long*, gfx::pipeline_exec_info*)+408) (BuildId: 2c2281268b83c5281ab0e28d67be8b6f28a230fa)\n\
        \x20   #09 pc 000000000097bee4  /vendor/lib64/egl/libGLES_mali.so (vulkan::graphics_pipeline::compile_shaders(VkGraphicsPipelineCreateInfo const&, gfx::device&, vulkan::pipeline_rendering_info const&, unsigned long, cutils_cmpbe_dump_ctx**, compiler_cache*, gfx::mem_allocator&, vulkan::compiler_and_shader_info*)+5140) (BuildId: 2c2281268b83c5281ab0e28d67be8b6f28a230fa)\n\
        \x20   #10 pc 0000000000976a2c  /vendor/lib64/egl/libGLES_mali.so (vkCreateGraphicsPipelines+1276) (BuildId: 2c2281268b83c5281ab0e28d67be8b6f28a230fa)\n\
        \x20   #11 pc 00000000012fabec  /data/app/~~ncAC2qztKrNkM7LFjzpqWQ==/io.github.artcraftandroid.procraft-5i_FSD9mPkMG0SmBCML-Lg==/base.apk\n\
        \x20   #12 pc 00000000011e1c9c  /data/app/~~ncAC2qztKrNkM7LFjzpqWQ==/io.github.artcraftandroid.procraft-5i_FSD9mPkMG0SmBCML-Lg==/base.apk\n\
        \x20   #13 pc 0000000000c7835c  /data/app/~~ncAC2qztKrNkM7LFjzpqWQ==/io.github.artcraftandroid.procraft-5i_FSD9mPkMG0SmBCML-Lg==/base.apk (uniffi_procraft_core_fn_func_warm_gpu+16)\n\
        \x20   #14 pc 00000000002e31f8  /system/framework/arm64/boot.oat (art_jni_trampoline+120) (BuildId: fc996a401a67f0dcdb5ecd265274b2ce04b0a52a)\n\
        \x20   #15 pc 00000000004de040  /apex/com.android.art/lib64/libart.so (art::Thread::CreateCallback(void*)+1392) (BuildId: 73a1687a65f8dc69602d48924d924e42)\n\
        \x20   #16 pc 0000000000085fd4  /apex/com.android.runtime/lib64/bionic/libc.so (__start_thread+68) (BuildId: 1c11eb7593faec120ef862d0d8b91391)\n\
        thread 17494 \"ndroid.procraft\":\n\
        \x20   #00 pc 00000000000eef8c  /apex/com.android.runtime/lib64/bionic/libc.so (__getdents64+12) (BuildId: 1c11eb7593faec120ef862d0d8b91391)\n";

    /// The same driver's own compiler thread crashing, its frames naming no API.
    const MALI_COMPILER_THREAD_CRASH: &str = "signal 11 (SIGSEGV), code 1 (SEGV_MAPERR), fault address 0x0\n\
        thread 17811 \"mali-compiler\", which crashed:\n\
        \x20   #00 pc 0000000001dc4a94  /vendor/lib64/egl/libGLES_mali.so (cmpbep_node_get_child+20) (BuildId: 2c)\n\
        \x20   #01 pc 0000000001cc8e6c  /vendor/lib64/egl/libGLES_mali.so (start_routine+364) (BuildId: 2c)\n\
        \x20   #02 pc 0000000000096fe4  /apex/com.android.runtime/lib64/bionic/libc.so (__pthread_start(void*)+180) (BuildId: 1c)\n";

    fn crash(at: i64, trace: &str) -> EndedRun {
        EndedRun { ended: at, crashed_natively: true, trace: Some(trace.as_bytes().to_vec()), ..EndedRun::default() }
    }

    /// A run that ended without a crash (the user closed it, the app was updated).
    fn closed(at: i64) -> EndedRun {
        EndedRun { ended: at, crashed_natively: false, trace: None, ..EndedRun::default() }
    }

    /// A record folder of its own.
    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("procraft-driver-crashes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Hands the record in `dir` how the last runs ended, as `gpu_last_runs` does, on a device
    /// whose backends are `order`; the backend the next start begins from, and the record's crashes.
    fn start_after(dir: &Path, runs: &[EndedRun], system: &str, order: &[Backends]) -> (usize, Option<Crashes>) {
        update_in(dir, BUILD, COMMIT, &ended(runs), system, || order.to_vec());
        let saved = std::fs::read_to_string(dir.join(RECORD)).unwrap_or_default();
        (start_in(dir, order), after_build(&saved).lines().find_map(Crashes::parse))
    }

    const VULKAN_FIRST: [Backends; 2] = [Backends::VULKAN, Backends::GL];

    /// A crash is told by the outermost frame naming one of the graphics APIs' functions; with
    /// none named, a crash in a graphics library is in the driver of the backend the run was on.
    /// The library's file never tells which: the Pixel 8's Vulkan crash is all in
    /// libGLES_mali.so, which builds before told as OpenGL ES's.
    #[test]
    fn a_crash_is_told_by_the_outermost_graphics_api_function_its_thread_was_in() {
        assert_eq!(crash_of(&frames(VULKAN_CRASH)), Some(Crash::In(Driver::Vulkan)));
        assert_eq!(crash_of(&frames(GL_CRASH)), Some(Crash::In(Driver::Gl)));
        assert_eq!(crash_of(&frames(APP_CRASH)), None);
        assert_eq!(crash_of(&frames(MALI_VULKAN_CRASH)), Some(Crash::In(Driver::Vulkan)));
        assert_eq!(by_library(&files(MALI_VULKAN_CRASH)), Some(Driver::Gl), "how builds before told it");
        assert_eq!(crash_of(&frames(MALI_COMPILER_THREAD_CRASH)), Some(Crash::InDriver));
        let of = |frames: &[(&str, &str)]| {
            crash_of(
                &frames
                    .iter()
                    .map(|(file, function)| crate::app_log::CrashedFrame {
                        file: (*file).to_owned(),
                        function: (*function).to_owned(),
                    })
                    .collect::<Vec<_>>(),
            )
        };
        // ANGLE's OpenGL ES over the Vulkan driver: OpenGL ES's
        assert_eq!(
            of(&[
                ("/vendor/lib64/hw/vulkan.samsung.so", "vkQueueSubmit"),
                ("/system/lib64/libGLESv2_angle.so", "rx::vk::Renderer::submitCommands(rx::vk::Context*)"),
                ("/system/lib64/libGLESv2_angle.so", "GL_Flush"),
                ("/data/app/~~a==/io.github.artcraftandroid.procraft-b==/base.apk", "")
            ]),
            Some(Crash::In(Driver::Gl))
        );
        // the system's EGL in its own namespace; a Mali's OpenGL ES (its own functions, then the API's)
        assert_eq!(
            of(&[("/system/lib64/libEGL.so", "android::eglSwapBuffersWithDamageKHRImpl")]),
            Some(Crash::In(Driver::Gl))
        );
        assert_eq!(
            of(&[
                ("/vendor/lib64/egl/libGLES_mali.so", "gles_texture_upload"),
                ("/vendor/lib64/egl/libGLES_mali.so", "glTexSubImage2D")
            ]),
            Some(Crash::In(Driver::Gl))
        );
        // a stripped Vulkan driver's own thread: in a driver, which one by the backend
        assert_eq!(
            of(&[
                ("/vendor/lib64/hw/vulkan.adreno.so", ""),
                ("/apex/com.android.runtime/lib64/bionic/libc.so", "__start_thread")
            ]),
            Some(Crash::InDriver)
        );
        // a library of the app's own named like a driver isn't one; nor is a function merely
        // starting with the letters
        assert_eq!(of(&[("/data/app/~~a==/x-b==/lib/arm64/vulkan.mine.so", "")]), None);
        assert_eq!(
            of(&[("/apex/com.android.runtime/lib64/bionic/libc.so", "globfree"), ("base.apk", "vkcache_load")]),
            None
        );
        assert_eq!(of(&[]), None);
    }

    #[test]
    fn the_crashes_line_reads_back_as_written() {
        let crashes = Crashes {
            vulkan: 5,
            gl: 1,
            settled: Some(Driver::Gl),
            left_vulkan: true,
            seen: 1_763_926_445_246,
            by_frames: true,
            system: SYSTEM.to_owned(),
        };
        assert_eq!(
            crashes.line(),
            format!(
                "driver crashes: vulkan 5, gl 1, settled on gl, left vulkan yes, seen 1763926445246, by frames yes, \
                 system {SYSTEM}"
            )
        );
        assert_eq!(Crashes::parse(&crashes.line()), Some(crashes.clone()));
        // a line written before crashes were told by their frames
        let before = format!(
            "driver crashes: vulkan 5, gl 1, settled on gl, left vulkan yes, seen 1763926445246, system {SYSTEM}"
        );
        assert_eq!(Crashes::parse(&before), Some(Crashes { by_frames: false, ..crashes }));
        assert_eq!(Crashes::parse("driver crashes: vulkan five, gl 1, settled on none, seen 1, system x"), None);
        assert_eq!(Crashes::parse("1 drew"), None);
    }

    /// The tester's device: five starts in a row crashed in its Vulkan driver half a minute in.
    /// The newest crash in it sends the next start to OpenGL ES; so do two of the last three, as
    /// the first start of an updated app sees them (the update ended the run before).
    #[test]
    fn a_crash_in_the_vulkan_driver_starts_the_next_run_on_opengl_es() {
        let dir = folder("vulkan");
        note_in(&dir, BUILD, 0, Stage::Made);
        assert_eq!(start_after(&dir, &[closed(100)], SYSTEM, &VULKAN_FIRST).0, 0);
        // a run without a driver crash writes nothing
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), format!("0 made\n{BUILD}"));
        let (start, crashes) = start_after(&dir, &[crash(200, VULKAN_CRASH), closed(100)], SYSTEM, &VULKAN_FIRST);
        assert_eq!(start, 1);
        assert_eq!(
            crashes,
            Some(Crashes {
                vulkan: 1,
                gl: 0,
                settled: None,
                left_vulkan: true,
                seen: 200,
                by_frames: true,
                system: SYSTEM.to_owned()
            })
        );
        assert_eq!(
            std::fs::read_to_string(dir.join(RECORD)).unwrap(),
            format!(
                "1 made\n{BUILD}\ndriver crashes: vulkan 1, gl 0, settled on none, left vulkan yes, seen 200, by frames yes, \
                 system {SYSTEM}"
            )
        );
        // the try on it noted as before, the crashes kept beside it; one that drew is kept for
        // the build with them there too
        note_in(&dir, BUILD, 1, Stage::Trying);
        note_in(&dir, BUILD, 1, Stage::Drew);
        note_in(&dir, BUILD, 1, Stage::Trying);
        assert_eq!(
            std::fs::read_to_string(dir.join(RECORD)).unwrap(),
            format!(
                "1 drew\n{BUILD}\ndriver crashes: vulkan 1, gl 0, settled on none, left vulkan yes, seen 200, by frames yes, \
                 system {SYSTEM}"
            )
        );
        assert_eq!(built_by(&std::fs::read_to_string(dir.join(RECORD)).unwrap()), BUILD);
        // the same runs seen again change nothing
        let before = std::fs::read_to_string(dir.join(RECORD)).unwrap();
        assert_eq!(start_after(&dir, &[crash(200, VULKAN_CRASH), closed(100)], SYSTEM, &VULKAN_FIRST).0, 1);
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), before);

        // two of the last three, the newest an update
        let dir = folder("vulkan-two");
        note_in(&dir, BUILD, 0, Stage::Made);
        let runs = [closed(500), crash(400, VULKAN_CRASH), crash(300, VULKAN_CRASH), crash(200, VULKAN_CRASH)];
        let (start, crashes) = start_after(&dir, &runs, SYSTEM, &VULKAN_FIRST);
        assert_eq!(start, 1);
        // the three looked at: two crashes counted
        assert_eq!(crashes.map(|c| (c.vulkan, c.gl, c.seen)), Some((2, 0, 500)));
        // no record at all yet: the first backend's, so the same
        let dir = folder("vulkan-unrecorded");
        assert_eq!(start_after(&dir, &[crash(200, VULKAN_CRASH)], SYSTEM, &VULKAN_FIRST).0, 1);
        for name in ["vulkan", "vulkan-two", "vulkan-unrecorded"] {
            std::fs::remove_dir_all(folder(name)).unwrap();
        }
    }

    /// A crash anywhere but the Vulkan driver, a crash in it no longer among the newest, or one
    /// while the app was on OpenGL ES, leaves the app on Vulkan.
    #[test]
    fn a_crash_elsewhere_stays_on_vulkan() {
        let dir = folder("elsewhere");
        note_in(&dir, BUILD, 0, Stage::Drew);
        let saved = std::fs::read_to_string(dir.join(RECORD)).unwrap();
        for runs in [
            vec![crash(300, APP_CRASH), crash(200, APP_CRASH), crash(100, APP_CRASH)],
            // crashed in Kotlin, or natively with no trace kept
            vec![EndedRun {
                ended: 300,
                crashed_natively: false,
                trace: Some(VULKAN_CRASH.into()),
                ..EndedRun::default()
            }],
            vec![EndedRun { ended: 300, crashed_natively: true, trace: None, ..EndedRun::default() }],
            // one crash in the driver, not the newest of the three
            vec![closed(300), crash(200, VULKAN_CRASH), closed(100)],
            // two, but older than the three looked at
            vec![closed(600), closed(500), closed(400), crash(300, VULKAN_CRASH), crash(200, VULKAN_CRASH)],
        ] {
            assert_eq!(start_after(&dir, &runs, SYSTEM, &VULKAN_FIRST).0, 0, "{runs:?}");
            assert!(std::fs::read_to_string(dir.join(RECORD)).unwrap().starts_with(&saved));
        }
        // the one crash counted, nothing more
        let saved = std::fs::read_to_string(dir.join(RECORD)).unwrap();
        assert!(
            saved.ends_with(&format!(
                "vulkan 1, gl 0, settled on none, left vulkan no, seen 300, by frames yes, system {SYSTEM}"
            )),
            "{saved}"
        );
        // on OpenGL ES (no Vulkan device made), a Vulkan driver's crash is counted, not acted on
        let dir = folder("elsewhere-gl");
        note_in(&dir, BUILD, 1, Stage::Drew);
        assert_eq!(start_after(&dir, &[crash(200, VULKAN_CRASH)], SYSTEM, &VULKAN_FIRST).0, 1);
        // and a GPU with one backend has nowhere to go
        let dir = folder("elsewhere-one");
        assert_eq!(start_after(&dir, &[crash(200, VULKAN_CRASH)], SYSTEM, &[Backends::VULKAN]).0, 0);
        for name in ["elsewhere", "elsewhere-gl", "elsewhere-one"] {
            std::fs::remove_dir_all(folder(name)).unwrap();
        }
    }

    /// Vulkan's driver crashes once: OpenGL ES. Its driver crashes once too: back to Vulkan, which
    /// crashed no more than it did, for good. Vulkan crashing again, or OpenGL ES once more
    /// (tried after a failure), changes nothing: never back and forth.
    #[test]
    fn a_crash_in_the_opengl_es_driver_goes_back_once_and_then_stops() {
        let dir = folder("back");
        note_in(&dir, BUILD, 0, Stage::Drew);
        assert_eq!(start_after(&dir, &[crash(100, VULKAN_CRASH)], SYSTEM, &VULKAN_FIRST).0, 1);
        note_in(&dir, BUILD, 1, Stage::Drew);
        let (start, crashes) =
            start_after(&dir, &[crash(200, GL_CRASH), crash(100, VULKAN_CRASH)], SYSTEM, &VULKAN_FIRST);
        assert_eq!(start, 0);
        assert_eq!(crashes.as_ref().map(|c| (c.vulkan, c.gl, c.settled)), Some((1, 1, Some(Driver::Vulkan))));
        // Vulkan crashes again (twice): it stays
        note_in(&dir, BUILD, 0, Stage::Drew);
        let runs = [crash(400, VULKAN_CRASH), crash(300, VULKAN_CRASH), crash(200, GL_CRASH)];
        let (start, crashes) = start_after(&dir, &runs, SYSTEM, &VULKAN_FIRST);
        assert_eq!(start, 0);
        assert_eq!(crashes.as_ref().map(|c| (c.vulkan, c.gl, c.settled)), Some((3, 1, Some(Driver::Vulkan))));
        // the start left as it was, with its build, and the crashes once
        let saved = std::fs::read_to_string(dir.join(RECORD)).unwrap();
        assert!(saved.starts_with(&format!("0 drew\n{BUILD}\ndriver crashes: vulkan 3")), "{saved}");
        assert_eq!(saved.lines().count(), 3, "{saved}");
        // even crashing while it was being tried (which would send the next start on; noted
        // under another build, so that the one that drew isn't kept)
        note_in(&dir, "another build", 0, Stage::Trying);
        assert!(
            std::fs::read_to_string(dir.join(RECORD)).unwrap().starts_with("0 trying\nanother build\ndriver crashes:")
        );
        assert_eq!(
            start_after(&dir, &[crash(500, VULKAN_CRASH), crash(400, VULKAN_CRASH)], SYSTEM, &VULKAN_FIRST).0,
            0
        );
        // OpenGL ES, tried after Vulkan failed with an error, crashes: back to Vulkan
        note_in(&dir, BUILD, 1, Stage::Made);
        let (start, crashes) =
            start_after(&dir, &[crash(600, GL_CRASH), crash(500, VULKAN_CRASH)], SYSTEM, &VULKAN_FIRST);
        assert_eq!(start, 0);
        assert_eq!(crashes.map(|c| (c.vulkan, c.gl, c.settled)), Some((4, 2, Some(Driver::Vulkan))));

        // Vulkan crashed more (both of two): OpenGL ES's one crash keeps it, for good
        let dir = folder("back-less");
        note_in(&dir, BUILD, 0, Stage::Drew);
        assert_eq!(
            start_after(&dir, &[crash(200, VULKAN_CRASH), crash(100, VULKAN_CRASH)], SYSTEM, &VULKAN_FIRST).0,
            1
        );
        note_in(&dir, BUILD, 1, Stage::Drew);
        let runs = [crash(300, GL_CRASH), crash(200, VULKAN_CRASH), crash(100, VULKAN_CRASH)];
        let (start, crashes) = start_after(&dir, &runs, SYSTEM, &VULKAN_FIRST);
        assert_eq!(start, 1);
        assert_eq!(crashes.map(|c| (c.vulkan, c.gl, c.settled)), Some((2, 1, Some(Driver::Gl))));
        for name in ["back", "back-less"] {
            std::fs::remove_dir_all(folder(name)).unwrap();
        }
    }

    /// A GPU that starts on OpenGL ES (an old PowerVR's) whose OpenGL ES driver crashes: Vulkan.
    #[test]
    fn a_crash_in_the_opengl_es_driver_of_a_gpu_starting_on_it_starts_on_vulkan() {
        let dir = folder("gl-first");
        note_in(&dir, BUILD, 0, Stage::Drew);
        let gl_first = [Backends::GL, Backends::VULKAN];
        let (start, crashes) = start_after(&dir, &[crash(100, GL_CRASH)], SYSTEM, &gl_first);
        assert_eq!(start, 1);
        assert_eq!(crashes.map(|c| (c.vulkan, c.gl, c.settled)), Some((0, 1, None)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The tester's record after the first test build: Vulkan's driver had crashed four times,
    /// three pipelines failed on OpenGL ES and the app went back to Vulkan ("1 made", OpenGL ES
    /// first on the GE8300). The next start is on OpenGL ES; a crash counted but not acted on, a
    /// settling on Vulkan as the driver crashing less, or a try of OpenGL ES that never finished
    /// leaves the start where the record has it.
    #[test]
    fn a_start_left_on_vulkan_after_its_driver_crashed_is_on_opengl_es() {
        let dir = folder("left");
        let gl_first = [Backends::GL, Backends::VULKAN];
        let start_with = |first: &str, crashes: &str, order: &[Backends]| {
            std::fs::write(
                dir.join(RECORD),
                format!(
                    "{first}
{BUILD}
driver crashes: {crashes}, system {SYSTEM}"
                ),
            )
            .unwrap();
            (start_in(&dir, order), vulkan_crashed(&std::fs::read_to_string(dir.join(RECORD)).unwrap()))
        };
        // the line as the first test build wrote it, with no word of leaving Vulkan
        assert_eq!(start_with("1 made", "vulkan 4, gl 0, settled on none, seen 1795469998766", &gl_first), (0, true));
        assert_eq!(
            start_with("0 drew", "vulkan 1, gl 0, settled on none, left vulkan yes, seen 1", &VULKAN_FIRST),
            (1, true)
        );
        assert_eq!(
            start_with("0 drew", "vulkan 1, gl 0, settled on none, left vulkan no, seen 1", &VULKAN_FIRST),
            (0, false)
        );
        assert_eq!(
            start_with("0 made", "vulkan 3, gl 4, settled on vulkan, left vulkan yes, seen 1", &VULKAN_FIRST),
            (0, false)
        );
        assert_eq!(
            start_with("0 trying", "vulkan 4, gl 0, settled on none, left vulkan yes, seen 1", &gl_first),
            (1, true)
        );
        // no crashes kept at all
        std::fs::write(
            dir.join(RECORD),
            format!(
                "1 made
{BUILD}"
            ),
        )
        .unwrap();
        assert_eq!(start_in(&dir, &gl_first), 1);
        procraft_gpu::vulkan_crashed(false);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A system update (a new build fingerprint, perhaps a new driver) gives Vulkan another
    /// chance; the crashes before it count no more.
    #[test]
    fn a_new_build_fingerprint_gives_vulkan_another_chance() {
        let dir = folder("updated");
        note_in(&dir, BUILD, 0, Stage::Drew);
        assert_eq!(start_after(&dir, &[crash(100, VULKAN_CRASH)], SYSTEM, &VULKAN_FIRST).0, 1);
        note_in(&dir, BUILD, 1, Stage::Drew);
        // the same system: still OpenGL ES
        assert_eq!(start_after(&dir, &[closed(200), crash(100, VULKAN_CRASH)], SYSTEM, &VULKAN_FIRST).0, 1);
        // updated, with the crash before still among the last runs
        let (start, crashes) =
            start_after(&dir, &[closed(300), closed(200), crash(100, VULKAN_CRASH)], UPDATED, &VULKAN_FIRST);
        assert_eq!(start, 0);
        assert_eq!(
            crashes,
            Some(Crashes {
                vulkan: 0,
                gl: 0,
                settled: None,
                left_vulkan: false,
                seen: 100,
                by_frames: true,
                system: UPDATED.to_owned()
            })
        );
        // Vulkan crashing under it again: OpenGL ES again
        note_in(&dir, BUILD, 0, Stage::Drew);
        let (start, crashes) = start_after(&dir, &[crash(400, VULKAN_CRASH), closed(300)], UPDATED, &VULKAN_FIRST);
        assert_eq!(start, 1);
        assert_eq!(crashes.map(|c| (c.vulkan, c.seen)), Some((1, 400)));
        // a settled choice is undone by an update too
        let dir = folder("updated-settled");
        let settled = Crashes {
            vulkan: 3,
            gl: 1,
            settled: Some(Driver::Gl),
            left_vulkan: true,
            seen: 100,
            by_frames: true,
            system: SYSTEM.to_owned(),
        };
        std::fs::write(dir.join(RECORD), format!("1 drew\n{BUILD}\n{}", settled.line())).unwrap();
        assert_eq!(start_after(&dir, &[closed(200)], UPDATED, &VULKAN_FIRST).0, 0);
        for name in ["updated", "updated-settled"] {
            std::fs::remove_dir_all(folder(name)).unwrap();
        }
    }

    /// The Pixel 8 with push #4: its Vulkan compiler crashed making the canvases' pipelines (the
    /// record left trying Vulkan). The next start counts it as Vulkan's and starts on OpenGL ES,
    /// sent off Vulkan for good under this system: OpenGL ES is kept even where pipelines fail on
    /// it (which would otherwise go back to Vulkan and crash every start). OpenGL ES's driver
    /// crashing later settles on one for good; neither goes back and forth.
    #[test]
    fn the_pixel_8s_vulkan_compiler_crash_starts_on_opengl_es_and_keeps_it() {
        let dir = folder("pixel8");
        // push #4 tried Vulkan as it made its pipelines, and crashed making Liquify's
        note_in(&dir, BUILD, 0, Stage::Trying);
        super::super::making_in(&dir, "fs_liquified", "fs_liquified");
        assert!(
            std::fs::read_to_string(dir.join(RECORD))
                .unwrap()
                .ends_with("making pipeline: fs_liquified (fs_liquified)")
        );
        let (start, crashes) = start_after(&dir, &[crash(200, MALI_VULKAN_CRASH), closed(100)], SYSTEM, &VULKAN_FIRST);
        assert_eq!(start, 1);
        assert_eq!(crashes.as_ref().map(|c| (c.vulkan, c.gl, c.left_vulkan, c.settled)), Some((1, 0, true, None)));
        let saved = std::fs::read_to_string(dir.join(RECORD)).unwrap();
        // (the pipeline told as the record is written, and left out of it)
        assert!(saved.starts_with("1 made\n"), "{saved}");
        assert_eq!(saved.lines().count(), 3, "{saved}");
        // OpenGL ES kept whatever fails on it, and the next starts stay
        assert!(vulkan_crashed(&saved));
        note_in(&dir, BUILD, 1, Stage::Trying);
        note_in(&dir, BUILD, 1, Stage::Made);
        note_in(&dir, BUILD, 1, Stage::Drew);
        for runs in [
            vec![closed(300), crash(200, MALI_VULKAN_CRASH)],
            vec![closed(400), closed(300), crash(200, MALI_VULKAN_CRASH)],
        ] {
            assert_eq!(start_after(&dir, &runs, SYSTEM, &VULKAN_FIRST).0, 1);
        }
        assert!(vulkan_crashed(&std::fs::read_to_string(dir.join(RECORD)).unwrap()));
        // the app updated (the shader mended), its device made on OpenGL ES: the record alone still
        // says OpenGL ES under this system (the new build's one try of Vulkan is `start_crash`'s,
        // see the next test)
        note_in(&dir, "another build", 1, Stage::Trying);
        note_in(&dir, "another build", 1, Stage::Made);
        assert_eq!(start_after(&dir, &[closed(500), closed(400)], SYSTEM, &VULKAN_FIRST).0, 1);
        // OpenGL ES's driver crashes too: one settled on for good (the one not crashed last, at one
        // each), and its crashing again changes nothing
        let (start, crashes) = start_after(&dir, &[crash(600, GL_CRASH), closed(500)], SYSTEM, &VULKAN_FIRST);
        assert_eq!(start, 0);
        assert_eq!(crashes.as_ref().map(|c| (c.vulkan, c.gl, c.settled)), Some((1, 1, Some(Driver::Vulkan))));
        note_in(&dir, BUILD, 0, Stage::Drew);
        let (start, crashes) =
            start_after(&dir, &[crash(700, MALI_VULKAN_CRASH), crash(600, GL_CRASH)], SYSTEM, &VULKAN_FIRST);
        assert_eq!(start, 0);
        assert_eq!(crashes.map(|c| (c.vulkan, c.gl, c.settled)), Some((2, 1, Some(Driver::Vulkan))));
        // a new system: Vulkan again
        assert_eq!(start_after(&dir, &[closed(800)], UPDATED, &VULKAN_FIRST).0, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The Pixel 8 again, as its starts go whole (`first_backend`): its Vulkan compiler's crash in
    /// the try, counted from the system's trace, keeps it on OpenGL ES in that build; the next build
    /// tries Vulkan once. Crashing again there, the crash is counted and the rest of that build is
    /// on OpenGL ES; a canvas drawn there (the shader mended) keeps Vulkan from then on, the
    /// record's crashes no longer keeping the app off it.
    #[test]
    fn the_pixel_8_tries_vulkan_once_in_each_build_after_its_compiler_crashed() {
        use super::super::{noted_for, start_by_record};
        let dir = folder("pixel8-builds");
        let built = |installed: u64| format!("{installed} {SYSTEM}");
        // each start: how the last runs ended handed over first, then the backend chosen
        let start = |installed: u64, commit: &str, runs: &[EndedRun]| {
            let build = built(installed);
            update_in(&dir, &build, commit, &ended(runs), SYSTEM, || VULKAN_FIRST.to_vec());
            start_by_record(Some(&(dir.clone(), build)), commit, &VULKAN_FIRST, None, false)
        };
        let draw = |installed: u64, commit: &str, backend: usize| {
            for stage in [Stage::Trying, Stage::Made, Stage::Trying, Stage::Drew] {
                noted_for(&dir, &built(installed), commit, &VULKAN_FIRST, backend, stage);
            }
        };
        let crash_trying_vulkan = |installed: u64, commit: &str| {
            noted_for(&dir, &built(installed), commit, &VULKAN_FIRST, 0, Stage::Trying);
            super::super::making_in(&dir, "fs_liquified", "fs_liquified");
        };
        let saved = || std::fs::read_to_string(dir.join(RECORD)).unwrap();
        let (a, b, c) = ("aaaaaaaa1", "bbbbbbbb2", "cccccccc3");
        // build a: Vulkan's compiler crashes; the next start counts it and starts on OpenGL ES
        assert_eq!(start(100, a, &[]), 0);
        crash_trying_vulkan(100, a);
        assert_eq!(start(100, a, &[crash(200, MALI_VULKAN_CRASH), closed(100)]), 1);
        assert!(vulkan_crashed(&saved()));
        draw(100, a, 1);
        assert_eq!(start(100, a, &[closed(300), crash(200, MALI_VULKAN_CRASH)]), 1);
        draw(100, a, 1);
        // build b: Vulkan tried once, and crashes again: counted, the rest of b on OpenGL ES
        assert_eq!(start(400, b, &[closed(400), closed(300), crash(200, MALI_VULKAN_CRASH)]), 0);
        crash_trying_vulkan(400, b);
        assert_eq!(start(400, b, &[crash(500, MALI_VULKAN_CRASH), closed(400), closed(300)]), 1);
        let counted = after_build(&saved()).lines().find_map(Crashes::parse);
        assert_eq!(counted.map(|c| (c.vulkan, c.gl, c.left_vulkan)), Some((2, 0, true)));
        draw(400, b, 1);
        assert_eq!(start(400, b, &[closed(600), crash(500, MALI_VULKAN_CRASH), closed(400)]), 1);
        draw(400, b, 1);
        // build c, the shader mended: tried, draws, and Vulkan is kept
        assert_eq!(start(700, c, &[closed(700), closed(600), crash(500, MALI_VULKAN_CRASH)]), 0);
        draw(700, c, 0);
        let kept = after_build(&saved()).lines().find_map(Crashes::parse);
        assert_eq!(kept.map(|c| (c.vulkan, c.left_vulkan)), Some((2, false)));
        assert!(!vulkan_crashed(&saved()));
        assert_eq!(start(700, c, &[closed(800), closed(700), closed(600)]), 0);
        assert_eq!(start(900, "dddddddd4", &[closed(900), closed(800), closed(700)]), 0);
        procraft_gpu::vulkan_crashed(false);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The record the Pixel 8 was left with by push #4, which counted its Vulkan crash as OpenGL
    /// ES's ("vulkan 0, gl 1, left vulkan no"): on OpenGL ES, but not kept there, so pipelines
    /// failing on it would go back to Vulkan and crash every start, and an OpenGL ES crash would
    /// send it back to Vulkan with nothing settled (Vulkan's crashes never counted, back and forth
    /// for good). The next start counts the crash again, still among the last runs, by its
    /// frames: Vulkan's, the app sent off it and kept on OpenGL ES.
    #[test]
    fn a_record_that_counted_a_mali_vulkan_crash_as_opengl_es_counts_it_again() {
        let dir = folder("pixel8-record");
        let build = "1795969686756 google/shiba/shiba:17/CP4A.261105.040.A1/2026111801:user/release-keys";
        let system = "google/shiba/shiba:17/CP4A.261105.040.A1/2026111801:user/release-keys";
        let crashed = 1_795_969_694_773;
        std::fs::write(
            dir.join(RECORD),
            format!(
                "1 made\n{build}\ndriver crashes: vulkan 0, gl 1, settled on none, left vulkan no, seen {crashed}, system \
                 {system}"
            ),
        )
        .unwrap();
        assert!(!vulkan_crashed(&std::fs::read_to_string(dir.join(RECORD)).unwrap()));
        assert!(opengl_crashed(&std::fs::read_to_string(dir.join(RECORD)).unwrap()));
        // the start after (the app updated, or not): the logged run ended since
        let runs = [closed(crashed + 60_000), crash(crashed, MALI_VULKAN_CRASH), closed(crashed - 3_600_000)];
        update_in(&dir, build, COMMIT, &ended(&runs), system, || VULKAN_FIRST.to_vec());
        let saved = std::fs::read_to_string(dir.join(RECORD)).unwrap();
        assert_eq!(
            saved,
            format!(
                "1 made\n{build}\ndriver crashes: vulkan 1, gl 0, settled on none, left vulkan yes, seen {crashed}, by \
                 frames yes, system {system}"
            )
        );
        assert!(vulkan_crashed(&saved));
        assert!(!opengl_crashed(&saved), "a Vulkan device lost may still go to OpenGL ES");
        assert_eq!(start_in(&dir, &VULKAN_FIRST), 1);
        // counted once: the same runs again change nothing
        update_in(&dir, build, COMMIT, &ended(&runs), system, || VULKAN_FIRST.to_vec());
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), saved);
        // a crash told the same either way (in OpenGL ES's own library and function) stays as it was
        let dir = folder("pixel8-record-gl");
        std::fs::write(
            dir.join(RECORD),
            format!("1 drew\n{BUILD}\ndriver crashes: vulkan 0, gl 1, settled on none, left vulkan no, seen 200, system {SYSTEM}"),
        )
        .unwrap();
        update_in(&dir, BUILD, COMMIT, &ended(&[crash(200, GL_CRASH)]), SYSTEM, || VULKAN_FIRST.to_vec());
        let saved = std::fs::read_to_string(dir.join(RECORD)).unwrap();
        assert!(
            saved.ends_with(&format!(
                "vulkan 0, gl 1, settled on none, left vulkan no, seen 200, by frames yes, system {SYSTEM}"
            )),
            "{saved}"
        );
        procraft_gpu::vulkan_crashed(false);
        for name in ["pixel8-record", "pixel8-record-gl"] {
            std::fs::remove_dir_all(folder(name)).unwrap();
        }
    }

    /// A crash in a GPU driver whose frames name no API is in the driver of the backend the run
    /// was on, as the record has it: Mali's own compiler thread crashing on Vulkan is Vulkan's,
    /// on OpenGL ES OpenGL ES's.
    #[test]
    fn a_driver_crash_naming_no_api_is_the_backend_the_run_was_on() {
        let dir = folder("unnamed");
        note_in(&dir, BUILD, 0, Stage::Drew);
        let (start, crashes) = start_after(&dir, &[crash(100, MALI_COMPILER_THREAD_CRASH)], SYSTEM, &VULKAN_FIRST);
        assert_eq!(start, 1);
        assert_eq!(crashes.map(|c| (c.vulkan, c.gl)), Some((1, 0)));
        let dir = folder("unnamed-gl");
        let gl_first = [Backends::GL, Backends::VULKAN];
        note_in(&dir, BUILD, 0, Stage::Drew);
        let (start, crashes) = start_after(&dir, &[crash(100, MALI_COMPILER_THREAD_CRASH)], SYSTEM, &gl_first);
        assert_eq!(start, 1);
        assert_eq!(crashes.map(|c| (c.vulkan, c.gl)), Some((0, 1)));
        for name in ["unnamed", "unnamed-gl"] {
            std::fs::remove_dir_all(folder(name)).unwrap();
        }
    }
}
