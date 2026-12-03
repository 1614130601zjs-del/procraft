//! The app's GPU device: one for every artwork, as making one compiles the canvases' pipelines (a
//! second and a half on a tablet).
//!
//! And which graphics backend it is made from (Android: Vulkan, then OpenGL ES). A driver that
//! fails says so and the next backend is tried at once, but one that crashes takes the app down
//! with it, leaving nothing to see. So the app keeps a record (in its own folder) of the backend
//! it is trying while that is at risk: while the device and its pipelines are made, and until a
//! canvas first shows on it. A start that finds a try never finished begins from the next
//! backend; one that drew a canvas is kept for good, until the app or the system is updated: new
//! shaders to compile or a new driver can crash where the old ones drew, and a backend kept for
//! good would then crash every start. A driver that crashes the app later, once drawing, is told
//! from how the last runs ended (see [`driver_crashes`]). A Vulkan driver that loses the app's
//! device again and again, or as a canvas opens, sends the rest of the run, and later starts in the
//! same build, to OpenGL ES (see [`lost`]), and so does a canvas Vulkan couldn't make at all. A
//! start left on OpenGL ES by a crash in Vulkan's try tries Vulkan once more in each later build
//! (see [`start_crash`]).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use procraft_gpu::Gpu;

mod driver_crashes;
mod lost;
mod start_crash;

pub(crate) use driver_crashes::EndedRun;
pub(crate) use lost::canvas_made;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub(crate) use lost::{canvas_failed, canvas_retried, lost, recover};

static DEVICE: Mutex<Option<Gpu>> = Mutex::new(None);

/// The backend the app's device was made from (`usize::MAX`: none yet).
static BACKEND: AtomicUsize = AtomicUsize::new(usize::MAX);

/// What is left to the system whatever the app asks for, bytes: GPU memory is charged to no
/// process, so the system can't tell who to stop when it runs out, and stops everything else first.
const LEFT_FREE: u64 = 512 << 20;

/// Less than this, bytes, is never what leaves the system short.
const SMALL_ASK: u64 = 32 << 20;

/// Whether `bytes` more of the GPU's memory would leave the system short. Only where the system
/// says what it has free (Android, whose GPU memory is the same memory as everything else's).
pub(crate) fn short_of_memory(bytes: u64) -> bool {
    bytes >= SMALL_ASK && memory_free().is_some_and(|free| bytes.saturating_add(LEFT_FREE) > free)
}

#[cfg(test)]
std::thread_local! {
    /// What this thread's tests have free, in place of the system's.
    pub(crate) static MEMORY_FREE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn memory_free() -> Option<u64> {
    MEMORY_FREE.with(std::cell::Cell::get)
}

#[cfg(all(target_os = "android", not(test)))]
fn memory_free() -> Option<u64> {
    available_in(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

#[cfg(not(any(target_os = "android", test)))]
fn memory_free() -> Option<u64> {
    None
}

/// The memory `/proc/meminfo`'s text says is available, bytes.
#[cfg(any(target_os = "android", test))]
pub(crate) fn available_in(meminfo: &str) -> Option<u64> {
    let line = meminfo.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
    let kb: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kb * 1024)
}

/// Where the record of the backend being tried is kept (the app's own folder), and the build of
/// the app and system it is kept for (see [`set_gpu_record_folder`]); none, none kept.
static RECORD_FOLDER: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);

/// The record's file in [`RECORD_FOLDER`]: "<backend> trying|made|drew", on a second line the
/// build that wrote it, then what its GPU drivers' crashes came to (see [`driver_crashes`]), once
/// one has, and while a backend is tried the pipeline it is making ([`MAKING`]).
pub(crate) const RECORD: &str = "gpu-start.txt";

/// What the record's line naming the pipeline a try is making begins with: written before each of
/// the canvases' pipelines is compiled, so that a driver crashing the app as it compiles one is
/// told by name in the next start's log (a Pixel 8's Vulkan compiler crashed on Liquify's).
const MAKING: &str = "making pipeline:";

/// Whether a backend is being tried (see [`Stage::Trying`]): the pipelines made meanwhile are
/// named in the record.
static TRYING: AtomicBool = AtomicBool::new(false);

/// Held while the record is read and written again, so that two threads' changes don't cross.
static WRITING: Mutex<()> = Mutex::new(());

fn writing() -> MutexGuard<'static, ()> {
    WRITING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a canvas has shown in this run (so nothing is at risk any more).
#[cfg_attr(not(any(target_os = "android", target_os = "ios")), allow(dead_code))]
static SHOWN: AtomicBool = AtomicBool::new(false);

/// The app's device, held while one is made so that two aren't made at once.
pub(crate) fn kept() -> MutexGuard<'static, Option<Gpu>> {
    DEVICE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `gpu`, a device the app made for itself, is the one for drawing with no window as well.
pub fn keep_device(gpu: &Gpu) {
    *kept() = Some(gpu.clone());
}

/// Makes the app's device and its canvases' pipelines ahead of the first artwork, so that it opens
/// at once; nothing if it is made (and not lost: one lost draws nothing, and is made again). Slow:
/// call it off the main thread.
#[uniffi::export]
pub fn warm_gpu() {
    start_log();
    let mut kept = kept();
    if kept.as_ref().is_some_and(|g| !g.is_lost()) {
        return;
    }
    let from = first_backend();
    let made = std::panic::catch_unwind(|| {
        Gpu::for_canvases_from(from, trying).map(|(gpu, backend)| {
            // the last backend tried is kept whatever its pipelines did: made now if not yet
            gpu.prepare_canvases();
            (gpu, backend)
        })
    });
    match made {
        Ok(Ok((gpu, backend))) => {
            made_on(backend);
            *kept = Some(gpu);
        }
        Ok(Err(e)) => log::error!("making the GPU device: {e}"),
        Err(panic) => log::error!("making the GPU device panicked: {}", procraft_gpu::panic_message(panic.as_ref())),
    }
}

/// Keeps the record of which graphics backend the app is trying in `dir` (the app's own folder),
/// so that a driver crashing the app as its device is made, or before a canvas first shows, sends
/// the next start to the next backend. `build` names the app as installed and the system it runs
/// on, and differs once either is updated: a backend that drew a canvas is trusted only under the
/// build it drew in. Call it before [`warm_gpu`].
#[uniffi::export]
pub fn set_gpu_record_folder(dir: String, build: String) {
    start_log();
    // the canvases' pipelines kept there between runs as well, where the GPU can, for this build
    procraft_gpu::keep_pipelines_for(PathBuf::from(&dir), &build);
    procraft_gpu::tell_pipelines(making_pipeline);
    // the GPU refusing memory lowers what the layers' textures may take (see `memory_ceiling`)
    procraft_gpu::tell_out_of_memory(crate::memory_ceiling::gpu_refused);
    *RECORD_FOLDER.lock().unwrap_or_else(PoisonError::into_inner) = Some((PathBuf::from(dir), build));
}

/// The folder the GPU's start record is kept in (the app's own), if it is kept.
pub(crate) fn record_folder() -> Option<PathBuf> {
    record().map(|(dir, _)| dir)
}

/// The log, to Android's (tag "procraft") and to the app's log file once that has begun (see
/// `app_log`), with a panic's message and place in it (the platform drops what the standard error
/// says); once. On the iPad, to the file alone: the app's share of the system's log is its own.
pub(crate) fn start_log() {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            #[cfg(target_os = "android")]
            crate::app_log::install(Some(Box::new(android_logger::AndroidLogger::new(
                android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("procraft"),
            ))));
            #[cfg(target_os = "ios")]
            crate::app_log::install(None);
            let before = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                // (a poll of a device its driver lost panics in wgpu, caught and taken for the
                // loss it is: no crash, so not told as one)
                if procraft_gpu::panic_caught_here() {
                    log::warn!("a wait on the GPU gave up, caught (no crash): {info}");
                    return;
                }
                log::error!("{info}");
                // what led up to it
                crate::log_notes::tell_what_waits("as the app crashed");
                before(info);
            }));
        });
    }
}

/// The backend to start from: the next one after a try that never finished (see the module's
/// note), else the one used last; OpenGL ES, not Vulkan, where Vulkan's driver crashed the app
/// (see [`start_in`]), lost the app's device in this build, or is known to lose it on this GPU
/// (see [`lost::start_known`]).
pub(crate) fn first_backend() -> usize {
    let order = Gpu::backends();
    if let Some(opengl) = lost::left_vulkan(&order) {
        return opengl;
    }
    let known = procraft_gpu::vulkan_known_to_lose();
    start_by_record(record().as_ref(), &crate::app_log::build_commit(), &order, known.as_deref(), Gpu::backends_named())
}

/// [`first_backend`] by the record `record` (its folder and the build it is kept for; none: not
/// kept), the app built from `commit`, of the backends `order` (`named`: only those `WGPU_BACKEND`
/// names), on a GPU whose Vulkan driver is `known` to lose the app's device (see
/// [`lost::start_known`]): a try of Vulkan that never finished noted (see [`start_crash`]), then
/// the start by the record, by Vulkan's losses, by its crashes in another build's try, and by
/// what is known of the GPU.
fn start_by_record(
    record: Option<&(PathBuf, String)>,
    commit: &str,
    order: &[procraft_gpu::wgpu::Backends],
    known: Option<&str>,
    named: bool,
) -> usize {
    let start = record.map_or(0, |(dir, build)| {
        let key = start_crash::key_of(build, commit);
        start_crash::note_unfinished(dir, &key, order);
        let start = lost::start_for(dir, build, order, start_in(dir, order));
        start_crash::start_from(dir, &key, order, start, named)
    });
    lost::start_known(record.map(|(dir, _)| dir.as_path()), order, start, known, named)
}

/// Backend `backend` is about to be tried.
pub(crate) fn trying(backend: usize) {
    note(backend, Stage::Trying);
}

/// The app's device is made, from backend `backend`.
pub(crate) fn made_on(backend: usize) {
    BACKEND.store(backend, Ordering::Relaxed);
    note(backend, Stage::Made);
}

/// A canvas is about to show on the app's device: until it has ([`Showing::shown`]), a crash
/// counts against the device's backend. The try ends when this is dropped (unless panicking,
/// which counts against it too).
#[cfg_attr(not(any(target_os = "android", target_os = "ios")), allow(dead_code))]
pub(crate) struct Showing(Option<usize>);

#[cfg_attr(not(any(target_os = "android", target_os = "ios")), allow(dead_code))]
impl Showing {
    pub(crate) fn begin() -> Showing {
        let backend = BACKEND.load(Ordering::Relaxed);
        if SHOWN.load(Ordering::Relaxed) || backend == usize::MAX {
            return Showing(None);
        }
        note(backend, Stage::Trying);
        Showing(Some(backend))
    }

    /// The canvas has shown (a frame presented): its backend draws.
    pub(crate) fn shown(&mut self) {
        if let Some(backend) = self.0.take()
            && !SHOWN.swap(true, Ordering::Relaxed)
        {
            note(backend, Stage::Drew);
        }
    }
}

impl Drop for Showing {
    fn drop(&mut self) {
        // stopped before it showed (the app away), or failed with an error: back as it was
        if let Some(backend) = self.0
            && !std::thread::panicking()
        {
            note(backend, Stage::Made);
        }
    }
}

/// How far a backend got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Being tried: a device made from it, its pipelines, or a canvas's first frame.
    Trying,
    /// The app's device is made from it.
    Made,
    /// A canvas has shown on it: kept for good.
    Drew,
}

impl Stage {
    fn word(self) -> &'static str {
        match self {
            Stage::Trying => "trying",
            Stage::Made => "made",
            Stage::Drew => "drew",
        }
    }
}

/// The record's folder and the build it is kept for, if it is kept.
fn record() -> Option<(PathBuf, String)> {
    RECORD_FOLDER.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn note(backend: usize, stage: Stage) {
    TRYING.store(stage == Stage::Trying, Ordering::Relaxed);
    if let Some((dir, build)) = record() {
        noted_for(&dir, &build, &crate::app_log::build_commit(), &Gpu::backends(), backend, stage);
    }
}

/// [`note_in`] for the app built from `commit`, of the backends `order`: a try of Vulkan, and a
/// canvas drawn on it, told to [`start_crash`] as well.
fn noted_for(
    dir: &Path,
    build: &str,
    commit: &str,
    order: &[procraft_gpu::wgpu::Backends],
    backend: usize,
    stage: Stage,
) {
    note_in(dir, build, backend, stage);
    if order.get(backend) != Some(&procraft_gpu::wgpu::Backends::VULKAN) {
        return;
    }
    match stage {
        Stage::Trying => start_crash::trying_vulkan(dir, &start_crash::key_of(build, commit)),
        Stage::Drew => start_crash::drew_on_vulkan(dir),
        Stage::Made => {}
    }
}

/// The canvases' pipeline `label` (entry point `entry`) is about to be compiled: named in the
/// record while a backend is tried (see [`MAKING`]).
fn making_pipeline(label: &str, entry: &str) {
    if TRYING.load(Ordering::Relaxed)
        && let Some((dir, _)) = record()
    {
        making_in(&dir, label, entry);
    }
}

/// The record held open while a try names its pipelines (see [`making_in`]): its file, the file
/// open to write, and where the line naming the pipeline begins.
static MAKING_IN: Mutex<Option<(PathBuf, std::fs::File, u64)>> = Mutex::new(None);

fn making_file() -> MutexGuard<'static, Option<(PathBuf, std::fs::File, u64)>> {
    MAKING_IN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Names pipeline `label` (entry point `entry`) in the record in `dir` as the one being made, if
/// the record says a backend is being tried. The record is held open for the try, the line written
/// in place after the rest of it (the rest never written again, so a write cut short can cost
/// only the line): written whole each time, as the record's other changes are, it cost 2 ms a
/// pipeline on a Windows PC, 0.4 s for a device's two hundred.
fn making_in(dir: &Path, label: &str, entry: &str) {
    use std::io::{Seek, SeekFrom, Write};
    let _writing = writing();
    let path = dir.join(RECORD);
    let held = making_file().as_ref().is_some_and(|(p, ..)| *p == path);
    if !held {
        let mut saved = std::fs::read_to_string(&path).unwrap_or_default();
        if !matches!(read(&saved), Some((_, Stage::Trying))) {
            return;
        }
        if making(&saved).is_some() {
            let first = saved.lines().next().unwrap_or_default().trim().to_owned();
            write_record(&path, &first, built_by(&saved), &without_making(after_build(&saved)));
            saved = std::fs::read_to_string(&path).unwrap_or_default();
        }
        let Ok(mut file) = std::fs::OpenOptions::new().write(true).open(&path) else { return };
        let mut at = saved.len() as u64;
        // (a record of one line, from before builds were kept, given an empty build's)
        if !saved.contains('\n') {
            if file.seek(SeekFrom::Start(at)).and_then(|_| file.write_all(b"\n")).is_err() {
                return;
            }
            at += 1;
        }
        *making_file() = Some((path.clone(), file, at));
    }
    let line = format!("\n{MAKING} {label} ({entry})");
    let mut held = making_file();
    if let Some((_, file, at)) = held.as_mut() {
        let written = file
            .seek(SeekFrom::Start(*at))
            .and_then(|_| file.write_all(line.as_bytes()))
            .and_then(|()| file.set_len(*at + line.len() as u64));
        if written.is_err() {
            *held = None;
        }
    }
}

/// The pipeline the record `saved` says a try was making, if it does.
fn making(saved: &str) -> Option<&str> {
    after_build(saved).lines().find_map(|line| line.trim().strip_prefix(MAKING)).map(str::trim)
}

/// The record's lines after the build's (`rest`), without the one naming a pipeline being made.
fn without_making(rest: &str) -> String {
    rest.lines().filter(|line| !line.trim().starts_with(MAKING)).collect::<Vec<_>>().join("\n")
}

/// Records in `dir`, for `build`, that `backend` got to `stage`, unless it has drawn already in
/// the same build.
fn note_in(dir: &Path, build: &str, backend: usize, stage: Stage) {
    let _writing = writing();
    let path = dir.join(RECORD);
    let saved = std::fs::read_to_string(&path).unwrap_or_default();
    let build = build.trim();
    if read(&saved) == Some((backend, Stage::Drew)) && built_by(&saved) == build {
        return;
    }
    // (a try begun or ended: no pipeline being made)
    write_record(&path, &format!("{backend} {}", stage.word()), build, &without_making(after_build(&saved)));
}

/// The record's lines after the build's (what its drivers' crashes came to), trimmed.
fn after_build(saved: &str) -> &str {
    saved.splitn(3, '\n').nth(2).map_or("", str::trim)
}

/// Writes the record at `path` whole: its `first` line, the `build` and the lines after (`rest`),
/// leaving out what is empty at its end.
fn write_record(path: &Path, first: &str, build: &str, rest: &str) {
    // (the record held open to name a try's pipelines let go first: written whole from here)
    *making_file() = None;
    let text = if !rest.is_empty() {
        format!("{first}\n{build}\n{rest}")
    } else if !build.is_empty() {
        format!("{first}\n{build}")
    } else {
        first.to_owned()
    };
    let written = crate::project::write_atomically(path, |tmp| {
        crate::storage::write(tmp, &text).map_err(|e| crate::project::file_error("the GPU record", e))
    });
    if let Err(e) = written {
        log::warn!("{e}");
    }
}

/// The backend to start from, of those in `order`, by the record in `dir`. Where Vulkan's driver
/// crashed the app (and wasn't settled on as the one crashing less, see [`driver_crashes`]), the
/// GPU is told so, and a start the record leaves on Vulkan, there after OpenGL ES failed with an
/// error, is on OpenGL ES (a try that never finished still moves on).
fn start_in(dir: &Path, order: &[procraft_gpu::wgpu::Backends]) -> usize {
    use procraft_gpu::wgpu::Backends;
    let saved = std::fs::read_to_string(dir.join(RECORD)).unwrap_or_default();
    let mut start = next_start(&saved, order.len());
    let recorded = read(&saved);
    if let Some((backend, Stage::Trying)) = recorded {
        match making(&saved) {
            Some(pipeline) => log::warn!(
                "graphics backend {backend} never finished its try (the app crashed making pipeline {pipeline}): \
                 starting from {start}"
            ),
            None => {
                log::warn!("graphics backend {backend} never finished its try (the app crashed): starting from {start}")
            }
        }
    }
    let crashed = driver_crashes::vulkan_crashed(&saved);
    procraft_gpu::vulkan_crashed(crashed);
    let opengl = order.iter().position(|b| *b == Backends::GL);
    if crashed
        && !matches!(recorded, Some((_, Stage::Trying)))
        && order.get(start) == Some(&Backends::VULKAN)
        && let Some(opengl) = opengl
    {
        log::warn!("Vulkan's driver crashed the app on this GPU: starting on OpenGL ES again, not Vulkan");
        start = opengl;
    }
    start
}

/// A record's backend and stage (its first line); none if it can't be read.
fn read(saved: &str) -> Option<(usize, Stage)> {
    let mut words = saved.lines().next()?.split_whitespace();
    let backend = words.next()?.parse().ok()?;
    let stage = match words.next()? {
        "trying" => Stage::Trying,
        "made" => Stage::Made,
        "drew" => Stage::Drew,
        _ => return None,
    };
    Some((backend, stage))
}

/// The build that wrote the record `saved` (its second line alone; empty in a record from before
/// builds were kept, or kept with none).
fn built_by(saved: &str) -> &str {
    saved.lines().nth(1).map_or("", str::trim)
}

/// The backend to start from, of `count`, after the record `saved`: the next one if its try
/// never finished, else the same; the first without a record.
fn next_start(saved: &str, count: usize) -> usize {
    let count = count.max(1);
    match read(saved) {
        Some((backend, Stage::Trying)) => (backend + 1) % count,
        Some((backend, _)) if backend < count => backend,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use procraft_gpu::wgpu::Backends;

    /// Android's backends, Vulkan first.
    const TWO: [Backends; 2] = [Backends::VULKAN, Backends::GL];

    #[test]
    fn warming_makes_the_apps_device_once() {
        warm_gpu();
        let Some(first) = kept().clone() else { return eprintln!("skipped: no GPU") };
        warm_gpu();
        let again = kept().clone().unwrap();
        assert!(first.device == again.device);
    }

    /// An artwork exported from the gallery, never shown, draws on the app's own device (on the
    /// backend chosen for the machine), not on one made from whichever backend comes first.
    #[test]
    fn an_artwork_exported_unseen_draws_on_the_apps_device() {
        warm_gpu();
        let Some(app) = kept().clone() else { return eprintln!("skipped: no GPU") };
        let s = crate::CanvasSession::new(64, 64);
        assert!(s.prepare_offscreen());
        assert!(s.shared.lock().gpu.as_ref().is_some_and(|gpu| gpu.device == app.device));
    }

    #[test]
    fn a_backend_whose_try_never_finished_gives_way_to_the_next() {
        assert_eq!(next_start("", 2), 0);
        assert_eq!(next_start("0 made", 2), 0);
        assert_eq!(next_start("1 drew", 2), 1);
        // a crash while trying the first: the second; while trying the last: round to the first
        assert_eq!(next_start("0 trying", 2), 1);
        assert_eq!(next_start("1 trying", 2), 0);
        // fewer backends now (one named by WGPU_BACKEND), or a record it can't read
        assert_eq!(next_start("1 made", 1), 0);
        assert_eq!(next_start("1 trying", 1), 0);
        assert_eq!(next_start("garbled", 2), 0);
        assert_eq!(next_start("0 sideways", 2), 0);
    }

    #[test]
    fn the_record_follows_the_tries_and_keeps_a_backend_that_drew() {
        let dir = std::env::temp_dir().join(format!("procraft-gpu-record-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join(RECORD));
        assert_eq!(start_in(&dir, &TWO), 0);
        // the first made its device; then crashed before a canvas showed
        note_in(&dir, "", 0, Stage::Trying);
        note_in(&dir, "", 0, Stage::Made);
        assert_eq!(start_in(&dir, &TWO), 0);
        note_in(&dir, "", 0, Stage::Trying);
        assert_eq!(start_in(&dir, &TWO), 1);
        // the second draws, and stays so
        note_in(&dir, "", 1, Stage::Trying);
        note_in(&dir, "", 1, Stage::Made);
        note_in(&dir, "", 1, Stage::Drew);
        note_in(&dir, "", 1, Stage::Trying);
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), "1 drew");
        assert_eq!(start_in(&dir, &TWO), 1);
        // a crash on the other, tried since (the one that drew failing with an error): back to it
        note_in(&dir, "", 0, Stage::Trying);
        assert_eq!(start_in(&dir, &TWO), 1);
        // nothing left beside it
        let files: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(Result::ok).collect();
        assert_eq!(files.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// While a backend is tried, the record names each pipeline as it is made, over the one before,
    /// the other lines kept; the try's end (or a new try) drops it. A start after a crash making
    /// one says which. And naming one is cheap enough to do for every pipeline.
    #[test]
    fn a_try_names_the_pipeline_it_is_making_in_the_record() {
        let dir = std::env::temp_dir().join(format!("procraft-gpu-record-making-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join(RECORD));
        let crashes =
            "driver crashes: vulkan 0, gl 0, settled on none, left vulkan no, seen 1, by frames yes, system s";
        // (written straight, the record held open to name pipelines let go first, as `write_record` does)
        let put = |text: &str| {
            *making_file() = None;
            std::fs::write(dir.join(RECORD), text).unwrap();
        };
        // not while the record says nothing is tried
        making_in(&dir, "filter", "fs_liquified");
        assert!(!dir.join(RECORD).exists());
        note_in(&dir, "b", 0, Stage::Drew);
        making_in(&dir, "filter", "fs_liquified");
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), "0 drew\nb");
        // tried: each pipeline named over the last, the crashes line kept
        put(&format!("0 trying\nb\n{crashes}"));
        making_in(&dir, "fs_hsb", "fs_hsb");
        making_in(&dir, "fs_liquified", "fs_liquified");
        let saved = std::fs::read_to_string(dir.join(RECORD)).unwrap();
        assert_eq!(saved, format!("0 trying\nb\n{crashes}\nmaking pipeline: fs_liquified (fs_liquified)"));
        assert_eq!(making(&saved), Some("fs_liquified (fs_liquified)"));
        // the crash's next start: from the next backend, the record still saying which
        assert_eq!(start_in(&dir, &TWO), 1);
        assert!(!driver_crashes::vulkan_crashed(&saved) && !driver_crashes::opengl_crashed(&saved));
        // the next try drops it, the crashes kept
        note_in(&dir, "b", 1, Stage::Trying);
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), format!("1 trying\nb\n{crashes}"));
        making_in(&dir, "stamp", "fs_stamp");
        note_in(&dir, "b", 1, Stage::Made);
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), format!("1 made\nb\n{crashes}"));
        // with no crashes line: the pipeline's line third
        put("0 trying\nb");
        making_in(&dir, "warp", "fs_mesh");
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), "0 trying\nb\nmaking pipeline: warp (fs_mesh)");
        assert_eq!(next_start(&std::fs::read_to_string(dir.join(RECORD)).unwrap(), 2), 1);
        // a record of one line (from before builds were kept): an empty build's line kept for it
        put("0 trying");
        making_in(&dir, "warp", "fs_mesh");
        let saved = std::fs::read_to_string(dir.join(RECORD)).unwrap();
        assert_eq!(saved, "0 trying\n\nmaking pipeline: warp (fs_mesh)");
        assert_eq!((built_by(&saved), making(&saved)), ("", Some("warp (fs_mesh)")));
        // what each costs: the canvases make about two hundred pipelines a device (written whole
        // each time, 2 ms each on a Windows PC)
        put(&format!("0 trying\nb\n{crashes}"));
        let count = 200;
        let started = std::time::Instant::now();
        for i in 0..count {
            making_in(&dir, "filter", if i % 2 == 0 { "fs_liquified" } else { "fs_liquified_bits" });
        }
        let each = started.elapsed() / count;
        println!("naming a pipeline in the record: {each:?} each, {:?} for {count}", each * count);
        assert_eq!(
            std::fs::read_to_string(dir.join(RECORD)).unwrap(),
            format!("0 trying\nb\n{crashes}\nmaking pipeline: filter (fs_liquified_bits)")
        );
        // (4-26 µs on the Legion, 90 µs on a Windows PC; the bound leaves room for a loaded PC)
        assert!(each < std::time::Duration::from_millis(1), "{each:?} each");
        // the try's end writes the record whole again, without it
        note_in(&dir, "b", 0, Stage::Made);
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), format!("0 made\nb\n{crashes}"));
        procraft_gpu::vulkan_crashed(false);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_backend_that_drew_is_tried_again_once_the_app_or_the_system_is_updated() {
        let dir = std::env::temp_dir().join(format!("procraft-gpu-record-build-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(dir.join(RECORD));
        let before = "100 brand/tablet:15/A/1:user/release-keys";
        let after = "200 brand/tablet:15/A/1:user/release-keys";
        let later = "200 brand/tablet:16/B/2:user/release-keys";
        // the first backend draws
        note_in(&dir, before, 0, Stage::Trying);
        note_in(&dir, before, 0, Stage::Made);
        note_in(&dir, before, 0, Stage::Drew);
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), format!("0 drew\n{before}"));
        // in the same build a crash making its device later doesn't count against it
        note_in(&dir, before, 0, Stage::Trying);
        assert_eq!(start_in(&dir, &TWO), 0);
        // updated, its try counts again: a crash in it (new shaders, a new driver) sends the next
        // start to the next backend, not round to the same crash
        note_in(&dir, after, 0, Stage::Trying);
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), format!("0 trying\n{after}"));
        assert_eq!(start_in(&dir, &TWO), 1);
        // that one draws, and is kept while the build stays
        note_in(&dir, after, 1, Stage::Trying);
        note_in(&dir, after, 1, Stage::Made);
        note_in(&dir, after, 1, Stage::Drew);
        note_in(&dir, after, 1, Stage::Trying);
        assert_eq!(start_in(&dir, &TWO), 1);
        // the system updated, without a crash: the same backend, drawing as before
        note_in(&dir, later, 1, Stage::Trying);
        note_in(&dir, later, 1, Stage::Made);
        assert_eq!(start_in(&dir, &TWO), 1);
        // a record from before builds were kept (one line) is another build's
        std::fs::write(dir.join(RECORD), "0 drew").unwrap();
        assert_eq!(built_by("0 drew"), "");
        // the drivers' crashes on a third line aren't the build's
        assert_eq!(built_by(&format!("0 drew\n{after}\ndriver crashes: vulkan 1")), after);
        note_in(&dir, after, 0, Stage::Trying);
        assert_eq!(start_in(&dir, &TWO), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
