//! What the app keeps about its own runs: its log, written to a file in the app's folder too (a
//! release build on Windows has no console to show it), a crash's message in it (and said in a
//! message, so the app doesn't just vanish), and which graphics backend to start from.
//!
//! A driver that fails says so, and the next backend is tried at once; one that crashes takes the
//! app down with it. So the app keeps a record of its backend, "<index> <stage>", with "drew"
//! after it once a canvas has drawn on it. A backend is at risk while it is
//! - "trying": its device, surface and canvases' pipelines being made, until the window's first
//!   frame shows (on every start);
//! - "drawing": a canvas opening on it, until the canvas's first frame shows (until a canvas has
//!   drawn on it: from then on the backend is trusted).
//!
//! A start that finds a backend at risk begins from the next. Otherwise the record says "running",
//! or "ended" once the app ends as it should. On Windows, which tells the app when the session ends
//! (a log-out or a shut-down writes "ended" too), a run that never ended counts against its backend
//! as well, however far it got. Elsewhere the next start keeps the backend: an end the app isn't
//! told of (a log-out on Linux, the app killed) looks just like a crash, and would move a backend
//! that works for good.
//!
//! The backends are tried in the order [`backend_order`] gives for this machine; "the next" is the
//! next in it, round to the first. `WGPU_BACKEND` names one by hand: then no record is kept.
//!
//! The record names the build that kept it, and on Windows the drivers of the system's GPUs then
//! (see [`record_build`]). A start of another build, or after a driver was updated, or after a
//! record an earlier version kept without one, tries the first backend in [`backend_order`] again,
//! once, wherever the record had moved to: a backend that crashed may have done so by the app's
//! fault or its driver's, either mended since. If it fails again, the record moves on from it as
//! before, and stays moved for this build.
//!
//! A crash (or a panic on the window's thread) while a backend starts, or as a canvas first draws
//! on it, starts the app again at once on the next backend, until each has been tried; then, or
//! where it can't start again, it says why it stopped (see [`stopped`]).
//!
//! A tablet's driver can take the app down too, in its WinTab (Windows): a record of it says
//! "trying" while the app starts it, "made" once it has, "crashed" after a crash in its file, then
//! the build (see [`build_name`]). A start after "trying" or "crashed" leaves WinTab off, the pen
//! coming through Windows Ink alone, until another build tries it again (see [`wintab_trying`]).
//!
//! A crash in native code is written into the log as it happens, with the frames that led to it:
//! on Windows by the app's exception filter (`native`), on Linux and a Mac by its signal handler
//! (`signals`), the system's own crash report following. Each run's part of the log begins with
//! its process, so a start tells in its own log how the runs in the run before's ended (its "last
//! runs", as the tablet tells what the system kept of them), and the question about an artwork
//! whose opening closed the app can say whether that run crashed (see `procraft_core::run_ends`).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use procraft_gpu::{Gpu, wgpu};

use crate::files;

/// The log, and the one from the run before.
const LOG: &str = "procraft.log";
const PREVIOUS_LOG: &str = "procraft-previous.log";
/// The backend being tried, or the one the last run used, how far it got and whether a canvas
/// has drawn on it.
const GPU_START: &str = "gpu-start.txt";
/// There while Direct3D 12 is being asked which GPUs there are: a driver that crashes as it is
/// asked mustn't do so at every start.
const GPU_ASKING: &str = "gpu-asking.txt";
/// The GPU the backend record is kept for, "<vendor> <device>" (see [`Chosen`]): a record kept for
/// another GPU than the one to draw with now is of no use (see [`backend_order`]).
const GPU_CHOSEN: &str = "gpu-chosen.txt";
/// How far the app last got with a tablet driver's WinTab, and the version that got there.
#[cfg_attr(not(windows), allow(dead_code))]
const WINTAB: &str = "wintab.txt";

/// This run's part in the record.
static RUN: Mutex<Run> = Mutex::new(Run::NEW);
/// The app has stopped (a crash, a panic on the window's thread): the record stays as it was then,
/// whatever the other threads do before the process ends.
static STOPPED: AtomicBool = AtomicBool::new(false);
/// Whether the system tells the app when the session is ending (Windows): there a run that never
/// ended was a crash, or the app killed.
const ENDS_TOLD: bool = cfg!(windows);
/// The log's file, let go before the app starts itself again (the new one's log takes its place).
static LOG_FILE: std::sync::Mutex<Option<std::fs::File>> = std::sync::Mutex::new(None);
/// When the window last showed a frame, and when its thread last answered the start's watch, ms
/// after the app started (none yet: 0).
static LAST_FRAME: AtomicU64 = AtomicU64::new(0);
static LAST_ANSWER: AtomicU64 = AtomicU64::new(0);
/// How often the start is logged while it isn't over, and for how long at most.
const START_WATCH: Duration = Duration::from_secs(5);
const START_WATCH_MOST: Duration = Duration::from_secs(10 * 60);
/// When the app was started.
static LAUNCHED: OnceLock<Instant> = OnceLock::new();
/// The backend record was kept for another GPU than the one the app now draws with (see
/// [`backend_order`]): the start goes as if there were none.
static FOR_ANOTHER_GPU: AtomicBool = AtomicBool::new(false);

/// The log of the run before this one (the one a crash ended, after one), else this run's: what to
/// send on when asked for it.
pub fn last_run_log() -> PathBuf {
    let dir = files::app_dir();
    let before = dir.join(PREVIOUS_LOG);
    if before.is_file() { before } else { dir.join(LOG) }
}

/// The log of run (process) `run`, if a log in the app's folder has its part, else the run
/// before's (see [`last_run_log`]): what to send on about an artwork whose opening closed it.
pub fn log_of_run(run: Option<u32>) -> PathBuf {
    run.and_then(|run| procraft_core::log_of_run(&files::app_dir(), run)).unwrap_or_else(last_run_log)
}

/// What the question about an artwork whose opening closed the app says, by how run `run` (the
/// one it closed) ended, as the logs in the app's folder tell: a crash, or not known.
pub fn opening_ended_said(run: Option<u32>) -> String {
    opening_ended_said_in(&files::app_dir(), run)
}

/// [`opening_ended_said`] with the logs in `dir`.
fn opening_ended_said_in(dir: &Path, run: Option<u32>) -> String {
    let end = run.map_or(procraft_core::RunEnd::Unknown, |run| procraft_core::run_end_in_folder(dir, run));
    procraft_core::opening_ended_app_said_after(end)
}

/// The log to the terminal and to the app folder's log file, and a crash's message into it. A
/// start the app made itself on another graphics backend goes on in the same log, so it holds
/// every backend's try (the run before them all stays the previous log).
pub fn init() {
    LAUNCHED.get_or_init(Instant::now);
    let dir = files::app_dir();
    let tried = gpu_tried();
    open_log(&dir, tried > 0);
    start_logger();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("panicked: {info}\n{}", std::backtrace::Backtrace::force_capture());
        // what led up to it: the last actions, odd strokes and the drawing's pace
        procraft_core::log_crash_trail();
        before(info);
    }));
    let again = if tried > 0 { format!(", started again with {tried} graphics backends tried") } else { String::new() };
    log::info!(
        "ProCraft {} (commit {}) on {} {}{again}",
        env!("PROCRAFT_VERSION"),
        procraft_core::build_commit(),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    watch_crashes();
    // (a start the app made itself has the run before it above, in the same log)
    if tried == 0 {
        tell_last_runs(dir);
    }
}

/// The log's file in `dir`, kept for the log's lines (see [`begin_log`]).
fn open_log(dir: &Path, again: bool) {
    let _ = std::fs::create_dir_all(dir);
    *LOG_FILE.lock().unwrap_or_else(PoisonError::into_inner) = begin_log(dir, again).ok();
}

/// The log's file in `dir`: a new one, the one before kept as the run before's, or, for a start
/// the app made itself (`again`), the same one gone on with. It says first which run (process)
/// the lines after it are of.
fn begin_log(dir: &Path, again: bool) -> std::io::Result<std::fs::File> {
    let mut file = if again {
        std::fs::OpenOptions::new().create(true).append(true).open(dir.join(LOG))?
    } else {
        let _ = std::fs::rename(dir.join(LOG), dir.join(PREVIOUS_LOG));
        std::fs::File::create(dir.join(LOG))?
    };
    let _ = file.write_all(procraft_core::process_line(std::process::id()).as_bytes());
    Ok(file)
}

/// The log, to the terminal and the log's file.
fn start_logger() {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        // a system font it can't read is left out; one line for each says nothing to act on
        .filter_module("fontdb", log::LevelFilter::Error)
        // each line with the time since the app started: where a slow start spent it shows
        .format(|out, record| {
            writeln!(out, "[{:>7} ms {:<5} {}] {}", since_launch(), record.level(), record.target(), record.args())
        })
        .target(env_logger::Target::Pipe(Box::new(Both)))
        .try_init();
}

/// A crash in native code logged as it happens, into the log's file (see `native` on Windows,
/// `signals` on Linux and a Mac).
fn watch_crashes() {
    #[cfg(windows)]
    native::watch();
    #[cfg(unix)]
    {
        // (the file's lock let go first: watching logs)
        let file = LOG_FILE.lock().unwrap_or_else(PoisonError::into_inner).as_ref().and_then(|f| f.try_clone().ok());
        if let Some(file) = file {
            signals::watch(file);
        }
    }
}

/// How the runs in the run before's log ended, told in this run's log ("last runs"), on a thread of
/// its own: the start doesn't wait for the log to be read.
fn tell_last_runs(dir: PathBuf) {
    let told = std::thread::Builder::new().name("procraft-last-runs".to_owned()).spawn(move || {
        for said in procraft_core::last_runs_in_folder(&dir) {
            log::info!(target: "last runs", "{said}");
        }
    });
    if let Err(e) = told {
        log::warn!("how the last runs ended: {e}");
    }
}

/// Writes to the terminal and, while it is kept, the log file (each line as it comes, so a crash
/// leaves what led up to it).
struct Both;

impl Write for Both {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buf);
        if let Some(file) = LOG_FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_mut() {
            let _ = file.write_all(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let _ = std::io::stderr().flush();
        if let Some(file) = LOG_FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_mut() {
            let _ = file.flush();
        }
        Ok(())
    }
}

/// Starts the app again, with the files it was given, as a new process (this one is to end at
/// once): its log let go first, so the new one can keep it. `tried`: how many graphics backends
/// this start has tried, so the new one tries only those left (see [`gpu_tried`]); none, a new
/// start. Whether the new one started.
pub fn start_again(tried: Option<usize>) -> bool {
    spawn_again(tried, true)
}

/// [`start_again`], with the files the app was given or without them; whether the new process
/// started. The log is let go only if no other thread holds it (a crash may have stopped one that
/// did).
fn spawn_again(tried: Option<usize>, with_files: bool) -> bool {
    log::info!("{}", procraft_core::RUN_STARTING_AGAIN);
    if let Ok(mut file) = LOG_FILE.try_lock() {
        file.take();
    }
    let started = std::env::current_exe().and_then(|me| {
        let mut again = std::process::Command::new(me);
        if with_files {
            again.args(std::env::args_os().skip(1));
        }
        match tried {
            Some(n) => again.env(TRIED, n.to_string()),
            None => again.env_remove(TRIED),
        };
        again.spawn()
    });
    started.inspect_err(|e| log::error!("starting again: {e}")).is_ok()
}

/// How many graphics backends were tried before the app started itself again (on a backend's
/// pipelines failing), so a start doesn't go round them for ever.
const TRIED: &str = "PROCRAFT_GPU_TRIED";

/// How many graphics backends this start tried before it started the app again (none for a new
/// start).
pub fn gpu_tried() -> usize {
    std::env::var(TRIED).ok().and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// Whether this run keeps which backend it uses, and says why it stopped: not a test's window,
/// which may be ended any time (and whose message would wait for a click no one makes).
pub fn kept() -> bool {
    std::env::var_os("PROCRAFT_BACKGROUND").is_none()
}

/// Whether this run keeps the backend record: not a test's window, nor a run on a backend
/// `WGPU_BACKEND` names (its index is in a list of its own).
fn recorded() -> bool {
    kept() && !Gpu::backends_named()
}

/// Intel's PCI vendor number, as its GPUs give it.
const INTEL: u32 = 0x8086;

/// The order to try the graphics backends in on this machine, as indices of `Gpu::backends`
/// (made once): as they are listed, unless the GPU the app would draw with is an Intel integrated
/// one, on Windows where Vulkan comes first (see [`order_for`]).
pub fn backend_order() -> &'static [usize] {
    static ORDER: OnceLock<Vec<usize>> = OnceLock::new();
    ORDER.get_or_init(|| {
        let backends = Gpu::backends();
        let listed: Vec<usize> = (0..backends.len()).collect();
        // asked only where it changes anything: not with a backend named by hand, and not where
        // Direct3D 12 already comes first (Windows on ARM) or isn't there
        let asked = cfg!(windows)
            && !Gpu::backends_named()
            && backends.first() == Some(&wgpu::Backends::VULKAN)
            && backends.contains(&wgpu::Backends::DX12);
        if !asked {
            return listed;
        }
        // nothing to choose where the record keeps its backend, for the GPU it was kept for: and
        // asking takes a Direct3D 12 device for each GPU, which a machine that has already drawn
        // needn't risk at each start
        let (saved, chosen) = if recorded() {
            let dir = files::app_dir();
            let read = |name| std::fs::read_to_string(dir.join(name)).ok();
            (read(GPU_START).unwrap_or_default(), Chosen::read(read(GPU_CHOSEN).as_deref()))
        } else {
            (String::new(), Chosen::Missing)
        };
        // (another build starts again from the first in the order, which asking gives)
        if record_build(&saved) == Some(this_record_build())
            && keeps_backend(&saved, backends.len(), ENDS_TOLD)
            && matches!(chosen, Chosen::Gpu(..))
        {
            return listed;
        }
        let Some((picked, before, took)) = d3d12_choice() else {
            log::warn!("the last start stopped as Direct3D 12 listed the GPUs: the backends in their order");
            return listed;
        };
        // a record kept for another GPU (the one an earlier version drew with, or before the GPU
        // was picked in the settings) says nothing of this one's backends; but never once the app
        // has started itself again after a backend crashed (that run's GPU is this one's, and
        // starting over would try the backend that crashed again)
        let ids = |a: &wgpu::AdapterInfo| (a.vendor, a.device);
        let another = chosen.another(before.as_ref().map(ids), picked.as_ref().map(ids));
        if !saved.trim().is_empty() && gpu_tried() == 0 && another {
            FOR_ANOTHER_GPU.store(true, Ordering::Relaxed);
            log::info!("the backend record was kept for another GPU: the backends start over");
        }
        let order = order_for(&backends, picked.as_ref().map(|a| (a.vendor, a.device_type)));
        match picked {
            Some(gpu) if order != listed => log::info!(
                "the GPU to draw with is {} ({:?}, vendor {:#06x}; listed by Direct3D 12 in {took} ms): {} first",
                gpu.name,
                gpu.device_type,
                gpu.vendor,
                Gpu::backend_name(order.first().copied().unwrap_or(0))
            ),
            Some(gpu) => log::info!(
                "the GPU to draw with is {} ({:?}, vendor {:#06x}; listed by Direct3D 12 in {took} ms)",
                gpu.name,
                gpu.device_type,
                gpu.vendor
            ),
            None => log::info!("Direct3D 12 lists no GPU to draw with ({took} ms): the backends in their order"),
        }
        order
    })
}

/// The GPU the app draws with, of those Direct3D 12 lists (see `procraft_gpu::choose_gpu`), and the
/// one versions before drew with (see [`drawn_with`]), once a run, and how long that took (ms);
/// none where they can't be listed: the last start stopped as they were (a driver that crashes as
/// it is asked mustn't do so at every start).
#[allow(clippy::type_complexity)]
fn d3d12_choice() -> Option<&'static (Option<wgpu::AdapterInfo>, Option<wgpu::AdapterInfo>, u128)> {
    static CHOICE: OnceLock<Option<(Option<wgpu::AdapterInfo>, Option<wgpu::AdapterInfo>, u128)>> = OnceLock::new();
    CHOICE
        .get_or_init(|| {
            let asking = files::app_dir().join(GPU_ASKING);
            if recorded() {
                if asking.exists() {
                    return None;
                }
                if let Err(e) = files::write_whole(&asking, b"asking") {
                    log::warn!("keeping that the GPUs are being listed: {e}");
                }
            }
            // as Direct3D 12 sees them: Vulkan's driver is what may crash, so it isn't asked
            let started = Instant::now();
            let seen = std::panic::catch_unwind(|| Gpu::adapters(wgpu::Backends::DX12)).unwrap_or_else(|panic| {
                log::warn!("the GPUs couldn't be listed: {}", procraft_gpu::panic_message(panic.as_ref()));
                Vec::new()
            });
            if recorded() {
                let _ = std::fs::remove_file(&asking);
            }
            let gpus: Vec<(u32, wgpu::DeviceType)> = seen.iter().map(|a| (a.vendor, a.device_type)).collect();
            let before = drawn_with(&gpus).and_then(|i| seen.get(i)).cloned();
            let at = procraft_gpu::choose_gpu(&seen);
            let picked = at.and_then(|i| seen.get(i)).cloned();
            if let Some(why) = at.and_then(|i| procraft_gpu::passed_over(&seen, i)) {
                log::info!("the GPU to draw with: {why}");
            }
            Some((picked, before, started.elapsed().as_millis()))
        })
        .as_ref()
}

/// The window's device is made on `gpu`: on OpenGL under Windows, which GPU that is is logged
/// beside the one Direct3D 12 would draw with, and a mismatch warned of. OpenGL draws on the GPU
/// the drivers give the app, not the one wgpu picks: on a laptop of two GPUs it was the integrated
/// one, its frames slow, before the app asked the drivers for the faster (see `main.rs`).
pub fn gpu_drawing(gpu: &wgpu::AdapterInfo) {
    if !cfg!(windows) || gpu.backend != wgpu::Backend::Gl {
        return;
    }
    match d3d12_choice() {
        None => log::info!("OpenGL draws on {} (Direct3D 12 isn't asked which GPU it would draw with)", gpu.name),
        Some((None, ..)) => log::info!("OpenGL draws on {} (Direct3D 12 lists no GPU)", gpu.name),
        Some((Some(d3d12), ..)) if same_gpu(gpu, d3d12) => {
            log::info!("OpenGL draws on {}, the GPU Direct3D 12 would draw with", gpu.name);
        }
        Some((Some(d3d12), ..)) => log::warn!(
            "OpenGL draws on {} (vendor {:#06x}), not on {} (vendor {:#06x}) as Direct3D 12 would: the GPU the              drivers give the app",
            gpu.name,
            gpu.vendor,
            d3d12.name,
            d3d12.vendor
        ),
    }
}

/// Whether OpenGL's `gl` is the GPU `other` (another backend's): by vendor where OpenGL's says
/// which (it goes by the driver's name), else by name (OpenGL's may add to it, as "/PCIe/SSE2").
fn same_gpu(gl: &wgpu::AdapterInfo, other: &wgpu::AdapterInfo) -> bool {
    if gl.vendor != 0 && other.vendor != 0 {
        return gl.vendor == other.vendor;
    }
    let (gl, other) = (gl.name.to_lowercase(), other.name.to_lowercase());
    !other.is_empty() && (gl.starts_with(&other) || other.starts_with(&gl))
}

/// Whether the record `saved` keeps its backend for the next start, of `count`.
fn keeps_backend(saved: &str, count: usize, ends_told: bool) -> bool {
    Record::read(saved).is_some_and(|r| r.backend < count && !r.stage.counts(ends_told))
}

/// Which of `gpus` (vendor, type) versions before this one drew with: the first discrete one, else
/// the first integrated one, as wgpu picks one for high performance; none if all are software or
/// unknown. (Now an old or entry-level card gives way to a recent integrated GPU: see
/// `procraft_gpu::choose_gpu`.)
fn drawn_with(gpus: &[(u32, wgpu::DeviceType)]) -> Option<usize> {
    use wgpu::DeviceType::{DiscreteGpu, IntegratedGpu};
    let first = |kind| gpus.iter().position(|&(_, t)| t == kind);
    first(DiscreteGpu).or_else(|| first(IntegratedGpu))
}

/// The order to try `backends` in (their indices) when the app draws with `gpu` (vendor, type): an
/// Intel integrated GPU starts on Direct3D 12 and tries Vulkan last, the others in between as
/// listed. On those GPUs Vulkan is what crashes (6th to 10th generation chips, so far), and before
/// the 6th generation there is no Vulkan driver at all, while Direct3D 12 and OpenGL work; with
/// Vulkan last, the next after a Vulkan that crashed (a record from an earlier version) is
/// Direct3D 12. Any other GPU, Intel's discrete Arc too, keeps the order as listed.
fn order_for(backends: &[wgpu::Backends], gpu: Option<(u32, wgpu::DeviceType)>) -> Vec<usize> {
    let listed: Vec<usize> = (0..backends.len()).collect();
    let at = |kind| backends.iter().position(|b| *b == kind);
    let (Some(dx12), Some((INTEL, wgpu::DeviceType::IntegratedGpu))) = (at(wgpu::Backends::DX12), gpu) else {
        return listed;
    };
    let vulkan = at(wgpu::Backends::VULKAN);
    let between = listed.iter().copied().filter(|&i| i != dx12 && Some(i) != vulkan);
    std::iter::once(dx12).chain(between).chain(vulkan).collect()
}

/// The backend to start from, of those in `order`: the one the last run used, or the next if that
/// one was at risk when the run stopped (see the module's note).
pub fn gpu_start(order: &[usize]) -> usize {
    // (a record kept for another GPU is as none: see `backend_order`)
    let saved = if recorded() && !FOR_ANOTHER_GPU.load(Ordering::Relaxed) {
        std::fs::read_to_string(files::app_dir().join(GPU_START)).unwrap_or_default()
    } else {
        String::new()
    };
    let (mut run, start, again) = start_after(&saved, order, ENDS_TOLD, this_record_build());
    run.tried = gpu_tried();
    *run_now() = run;
    let Some(record) = Record::read(&saved) else { return start };
    let (index, name) = (record.backend, Gpu::backend_name(record.backend));
    match record.stage {
        Stage::Trying => log::warn!(
            "graphics backend {index} ({name}) never finished its try (the app crashed or its pipelines failed): \
             starting from {start}"
        ),
        Stage::Drawing => log::warn!(
            "the app stopped while a canvas first drew on graphics backend {index} ({name}): starting from {start}"
        ),
        Stage::Running if ENDS_TOLD => log::warn!(
            "the last run, on graphics backend {index} ({name}), ended without closing (it crashed or was \
             killed): starting from {start}"
        ),
        Stage::Running => log::info!(
            "the last run, on graphics backend {index} ({name}), ended without closing (a crash after its try, a \
             log-out, the app killed): starting from {start}"
        ),
        Stage::Ended => {}
    }
    if again {
        log::info!(
            "the backend record was kept by {} and this is {}: graphics backend {start} ({}) is tried first again, \
             once (if it fails again, this build moves on from it)",
            record_build(&saved).unwrap_or("an earlier version"),
            this_record_build(),
            Gpu::backend_name(start)
        );
    } else if record.drew && start == index {
        log::info!("a canvas has drawn on graphics backend {index} ({name}) before: it is trusted");
    }
    start
}

/// Backend `index` is about to be tried for the window: kept as trying until the window's first
/// frame shows and the canvases' pipelines are made.
pub fn gpu_trying(index: usize) {
    log::info!("trying graphics backend {index} ({})", Gpu::backend_name(index));
    let mut run = run_now();
    run.try_backend(index);
    keep(&mut run);
}

/// The window's device is made from backend `index`, on the GPU `gpu`: the record is kept for it.
pub fn gpu_made(index: usize, gpu: &wgpu::AdapterInfo) {
    run_now().made(index);
    if recorded()
        && let Err(e) = files::write_whole(&files::app_dir().join(GPU_CHOSEN), Chosen::text(gpu).as_bytes())
    {
        log::warn!("keeping which GPU the backend record is for: {e}");
    }
    // the drivers are loaded now, and one may have put its own filter in place of the app's
    #[cfg(windows)]
    native::watch_again();
    #[cfg(unix)]
    signals::watch_again();
}

/// The graphics device was lost. While a backend starts, or as a canvas first draws on it, that
/// counts against the backend, and the app is to start again on the next: how many have been
/// tried, then (see [`start_on_next`]). Else none.
pub fn device_lost() -> Option<usize> {
    let mut run = run_now();
    match run.stop(Gpu::backend_count(), ENDS_TOLD) {
        Stop::Again(tried) if kept() => {
            run.prepare(false);
            keep(&mut run);
            Some(tried)
        }
        _ => None,
    }
}

/// Starts the app again on the next backend, `tried` tried, without the files it was opened with
/// (they may have been taken in already); whether it started.
pub fn start_on_next(tried: usize) -> bool {
    spawn_again(Some(tried), false)
}

/// The window has shown a frame: the first ends a part of the start (see [`gpu_prepared`]).
pub fn gpu_shown() {
    LAST_FRAME.store(since_launch().max(1), Ordering::Relaxed);
    let mut run = run_now();
    if !run.show() {
        return;
    }
    log::info!("the window's first frame shown, {} ms after the app started", since_launch());
    keep(&mut run);
}

/// How long ago the app was started, ms.
fn since_launch() -> u64 {
    LAUNCHED.get().map_or(0, |t| u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX))
}

/// Logs, every few seconds while the start isn't over, what it still waits for, whether the
/// window's thread answers (`wake` asks it; see [`answered`]) and when it last showed a frame. A
/// log that ends there tells a slow start (still waiting, the window answering) from a stuck one
/// (the window not answering: it stands "not responding") and from one cut short (a crash logs
/// itself; with nothing, the app was ended).
pub fn watch_start(wake: winit::event_loop::EventLoopProxy<()>) {
    let watch = std::thread::Builder::new().name("procraft-start-watch".to_owned()).spawn(move || {
        let watching = Instant::now();
        while watching.elapsed() < START_WATCH_MOST {
            let asked = since_launch();
            let _ = wake.send_event(());
            std::thread::sleep(START_WATCH);
            let Some(awaited) = run_now().awaited() else { return };
            let now = since_launch();
            let (answer, frame) = (LAST_ANSWER.load(Ordering::Relaxed), LAST_FRAME.load(Ordering::Relaxed));
            let thread = if answer >= asked {
                "the window answers".to_owned()
            } else {
                format!("the window hasn't answered for {} ms", now.saturating_sub(asked))
            };
            let shown = if frame == 0 {
                "no frame shown yet".to_owned()
            } else {
                format!("its last frame {} ms ago", now.saturating_sub(frame))
            };
            log::info!("{} s after the app started, still {}; {thread}, {shown}", now / 1000, awaited.words());
        }
    });
    if let Err(e) = watch {
        log::warn!("the start's watch: {e}");
    }
}

/// The window's thread has answered the start's watch (see [`watch_start`]).
pub fn answered() {
    LAST_ANSWER.store(since_launch().max(1), Ordering::Relaxed);
}

/// The canvases' pipelines are made, `fine` without a GPU error. Once the window's first frame
/// has shown too, the backend's try is over; one that failed stays tried, whatever comes after.
pub fn gpu_prepared(fine: bool) {
    let mut run = run_now();
    run.prepare(fine);
    keep(&mut run);
    #[cfg(windows)]
    native::watch_again();
    #[cfg(unix)]
    signals::watch_again();
}

/// A canvas is opening in the window: until its first frame shows (see [`canvas_shown`]), a crash
/// counts against the backend, unless a canvas has drawn on it before.
pub fn canvas_opening() {
    let mut run = run_now();
    if run.open_canvas() {
        log::info!("a canvas opens on a graphics backend none has drawn on yet: kept as at risk until it shows");
    }
    keep(&mut run);
}

/// Whether a canvas's first frame is awaited (see [`canvas_opening`]).
pub fn canvas_awaited() -> bool {
    run_now().opening
}

/// A frame has shown, with the canvas opening drawn in it (`Some(true)`), not drawn yet
/// (`Some(false)`), or with no canvas open any more (none: it closed before it showed).
pub fn canvas_shown(drawn: Option<bool>) {
    let mut run = run_now();
    if run.canvas_frame(drawn) {
        log::info!("a canvas has drawn on this graphics backend: it is trusted from now on");
    }
    keep(&mut run);
}

/// This run is ending as it should: its backend is kept for the next, unless the canvases'
/// pipelines failed on it; and the log says so, for the next start to tell (see [`init`]).
pub fn gpu_ended() {
    log::info!("{}", procraft_core::RUN_ENDING);
    let mut run = run_now();
    run.end();
    keep(&mut run);
}

/// Whether this run starts a tablet driver's WinTab, decided as it first would, from the record
/// the run before left.
#[cfg(windows)]
static WINTAB_ON: OnceLock<bool> = OnceLock::new();
/// WinTab is being started now: a crash anywhere meanwhile is taken for its driver's.
#[cfg(windows)]
static WINTAB_STARTING: AtomicBool = AtomicBool::new(false);

/// A tablet driver's WinTab is about to be started: whether it is to be. Not if the run before
/// died in it with this build (the record saying "trying" or "crashed"): it stays off then, with
/// a line in the log, and the record is left for the runs after. Else the record says "trying"
/// until [`wintab_made`].
#[cfg(windows)]
pub fn wintab_trying() -> bool {
    let on = *WINTAB_ON.get_or_init(|| {
        let path = files::app_dir().join(WINTAB);
        // (the unit tests leave the app's own record alone)
        let saved = if cfg!(test) { String::new() } else { std::fs::read_to_string(&path).unwrap_or_default() };
        let off = wintab_off(&saved, this_build());
        if off {
            log::warn!(
                "WinTab off: the tablet's driver crashed as this build ({}) last started it, so the pen comes through Windows Ink alone (another build, or deleting {} tries WinTab again)",
                this_build(),
                path.display()
            );
        }
        !off
    });
    if on {
        WINTAB_STARTING.store(true, Ordering::SeqCst);
        keep_wintab("trying");
    }
    on
}

/// WinTab is started (or there is none to start): the record says "made".
#[cfg(windows)]
pub fn wintab_made() {
    WINTAB_STARTING.store(false, Ordering::SeqCst);
    keep_wintab("made");
}

/// A crash in `file`: true if it was the tablet driver's (in its file while this run uses WinTab,
/// or anywhere as WinTab starts), the record then saying "crashed".
#[cfg(windows)]
fn wintab_crashed(file: &str) -> bool {
    let theirs = WINTAB_STARTING.load(Ordering::SeqCst)
        || (file.eq_ignore_ascii_case("wintab32.dll") && WINTAB_ON.get() == Some(&true));
    if theirs {
        keep_wintab("crashed");
    }
    theirs
}

/// Writes the WinTab record as at `stage` with this build, whole or not at all: not for a test's
/// window (see [`kept`]), nor in the unit tests.
#[cfg(windows)]
fn keep_wintab(stage: &str) {
    if cfg!(test) || !kept() {
        return;
    }
    let record = wintab_record(stage, this_build());
    if let Err(e) = files::write_whole(&files::app_dir().join(WINTAB), record.as_bytes()) {
        log::warn!("keeping how far WinTab got: {e}");
    }
}

/// This build of the app as the WinTab record names it: its version, its .exe's size and when that
/// file was made (see [`build_name`]).
fn this_build() -> &'static str {
    static BUILD: OnceLock<String> = OnceLock::new();
    BUILD.get_or_init(|| {
        let exe = std::env::current_exe().and_then(std::fs::metadata).ok();
        let made = exe.as_ref().and_then(|m| m.created().or_else(|_| m.modified()).ok());
        let made = made.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
        build_name(env!("PROCRAFT_VERSION"), &procraft_core::build_commit(), exe.map(|m| m.len()).zip(made))
    })
}

/// The name of a build of `version` made from `commit` (see `procraft_core::build_commit`), its
/// .exe `exe` (its size in bytes, and when the file was made, in seconds since 1970; none where it
/// can't be read): `0.0.8-beta+ab8255d5a`; where the commit isn't known, by its .exe,
/// `0.0.8-beta+31457280.1764547200`; else the version alone. Every test build of a version carries
/// its number: named by that alone, one crash of a tablet's driver left WinTab off in every later
/// build of the number, installed again or not, their pens without pressure where the tablet's
/// settings have Windows Ink off.
fn build_name(version: &str, commit: &str, exe: Option<(u64, u64)>) -> String {
    match exe {
        _ if !commit.is_empty() && commit != "unknown" => format!("{version}+{commit}"),
        Some((size, made)) => format!("{version}+{size}.{made}"),
        None => version.to_owned(),
    }
}

/// The WinTab record for `stage` and the build named `build`.
#[cfg_attr(not(windows), allow(dead_code))]
fn wintab_record(stage: &str, build: &str) -> String {
    format!("{stage} {build}")
}

/// Whether WinTab stays off after the record `saved`, for the build named `build`: the run before
/// died in it ("trying" or "crashed") with the same build. Another build tries it again; no record,
/// or one that can't be read, leaves it on.
#[cfg_attr(not(windows), allow(dead_code))]
fn wintab_off(saved: &str, build: &str) -> bool {
    let mut words = saved.split_whitespace();
    matches!(words.next(), Some("trying" | "crashed")) && words.next() == Some(build) && words.next().is_none()
}

/// This run's part in the record, held.
fn run_now() -> std::sync::MutexGuard<'static, Run> {
    RUN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes the record as `run` has it now, if that changed (see [`recorded`]): whole or not at
/// all, so a crash as it is written leaves the last.
fn keep(run: &mut Run) {
    let record = run.record();
    if record == run.written || !recorded() || STOPPED.load(Ordering::SeqCst) {
        return;
    }
    run.written = record;
    if let Some(record) = record
        && let Err(e) =
            files::write_whole(&files::app_dir().join(GPU_START), record.kept_by(this_record_build()).as_bytes())
    {
        log::warn!("keeping the graphics backend: {e}");
    }
}

/// How far the app got with a backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Being tried: its device, surface and canvases' pipelines made, until the window's first
    /// frame shows.
    Trying,
    /// A canvas's first frame being drawn on it, none having drawn on it before.
    Drawing,
    /// The app is drawing with it.
    Running,
    /// The app drew with it and ended as it should.
    Ended,
}

impl Stage {
    fn word(self) -> &'static str {
        match self {
            Stage::Trying => "trying",
            Stage::Drawing => "drawing",
            Stage::Running => "running",
            Stage::Ended => "ended",
        }
    }

    /// Whether a run that stopped at this stage counts against the backend: a crash then is
    /// taken for the driver's. Where the system tells the app of the session's end (`ends_told`),
    /// any run that never ended does.
    fn counts(self, ends_told: bool) -> bool {
        match self {
            Stage::Trying | Stage::Drawing => true,
            Stage::Running => ends_told,
            Stage::Ended => false,
        }
    }
}

/// Another GPU was picked in the settings: the next start asks which to draw with again, and the
/// backend record, kept for the one before, counts for nothing then (see [`Chosen::Unknown`]).
pub fn gpu_choice_changed() {
    if recorded()
        && let Err(e) = files::write_whole(&files::app_dir().join(GPU_CHOSEN), b"changed")
    {
        log::warn!("keeping that another GPU was picked: {e}");
    }
}

/// Which GPU the backend record was kept for, as its file says (see [`GPU_CHOSEN`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chosen {
    /// No file: kept by a version before this one, for the GPU it drew with (see [`drawn_with`]).
    Missing,
    /// Another GPU was picked in the settings since (see [`gpu_choice_changed`]), or the file can't
    /// be read: for none known.
    Unknown,
    /// For the GPU of this vendor and device.
    Gpu(u32, u32),
}

impl Chosen {
    /// The file's text for the GPU `gpu`.
    fn text(gpu: &wgpu::AdapterInfo) -> String {
        format!("{:#06x} {:#06x}", gpu.vendor, gpu.device)
    }

    /// What the file `saved` says (none: no file).
    fn read(saved: Option<&str>) -> Chosen {
        let Some(saved) = saved else { return Chosen::Missing };
        let number = |w: &str| u32::from_str_radix(w.trim_start_matches("0x"), 16).ok();
        let mut words = saved.split_whitespace();
        match (words.next().and_then(number), words.next().and_then(number)) {
            (Some(vendor), Some(device)) => Chosen::Gpu(vendor, device),
            _ => Chosen::Unknown,
        }
    }

    /// Whether the record it is for was kept for another GPU than `now` (vendor, device), the one
    /// to draw with; `before` the one versions before this drew with. A GPU OpenGL drew on is told
    /// by its vendor alone (OpenGL gives no device, nor always a vendor: then it is taken for the
    /// same), and none to draw with (Direct3D 12 lists none) is taken for the same.
    fn another(self, before: Option<(u32, u32)>, now: Option<(u32, u32)>) -> bool {
        match self {
            Chosen::Missing => before != now,
            Chosen::Unknown => true,
            Chosen::Gpu(vendor, device) => {
                now.is_some_and(|(v, d)| vendor != 0 && (v != vendor || (device != 0 && d != device)))
            }
        }
    }
}

/// What the record says: a backend, how far it got, and whether a canvas has drawn on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Record {
    backend: usize,
    stage: Stage,
    drew: bool,
}

impl Record {
    fn text(self) -> String {
        format!("{} {}{}", self.backend, self.stage.word(), if self.drew { " drew" } else { "" })
    }

    /// The record's text as the build named `build` keeps it (see [`record_build`]); earlier
    /// versions read it as before, the build after what they read.
    fn kept_by(self, build: &str) -> String {
        format!("{} {build}", self.text())
    }

    /// The record `saved` (with "drew" or not, as earlier versions wrote it); none if it can't be
    /// read.
    fn read(saved: &str) -> Option<Record> {
        let mut words = saved.split_whitespace();
        let backend = words.next()?.parse().ok()?;
        let stage = match words.next()? {
            "trying" => Stage::Trying,
            "drawing" => Stage::Drawing,
            "running" => Stage::Running,
            "ended" => Stage::Ended,
            _ => return None,
        };
        Some(Record { backend, stage, drew: words.next() == Some("drew") })
    }
}

/// The backend to start from, of those in `order`, after the record `saved`: the next in `order`
/// (round to the first) if the run stopped where that counts against it (see [`Stage::counts`]),
/// else the same one; the first in `order` without a record, or for a backend not in it.
fn next_start(saved: &str, order: &[usize], ends_told: bool) -> usize {
    let first = order.first().copied().unwrap_or(0);
    let Some(record) = Record::read(saved) else { return first };
    let Some(at) = order.iter().position(|&b| b == record.backend) else { return first };
    if record.stage.counts(ends_told) { order.get(at + 1).copied().unwrap_or(first) } else { record.backend }
}

/// The build, and the drivers then, that kept the record `saved` (see [`record_key`]): the word
/// after its stage and "drew"; none in a record an earlier version kept.
fn record_build(saved: &str) -> Option<&str> {
    let mut words = saved.split_whitespace().skip(2).peekable();
    words.next_if_eq(&"drew");
    words.next()
}

/// This build, and the drivers of the system's GPUs, as the backend record names them (see
/// [`record_key`]).
fn this_record_build() -> &'static str {
    static KEY: OnceLock<String> = OnceLock::new();
    KEY.get_or_init(|| {
        let drivers: Vec<&str> = crate::gpus::system_gpus().iter().filter_map(|g| g.driver.as_deref()).collect();
        record_key(this_build(), &drivers)
    })
}

/// The name of the build `build` with the GPUs' drivers `drivers` in the backend record, one word:
/// `0.0.9-beta+ab8255d5a`, `0.0.9-beta+ab8255d5a,driver=31.0.21921.1000+32.0.15.6094`.
fn record_key(build: &str, drivers: &[&str]) -> String {
    let key = if drivers.is_empty() { build.to_owned() } else { format!("{build},driver={}", drivers.join("+")) };
    key.split_whitespace().collect::<Vec<_>>().join("_")
}

/// The run after the record `saved`, the backend it starts from, of those in `order`, and whether
/// that is the first tried again: as [`Run::after`] for a record this build (`build`, see
/// [`record_key`]) kept; else the first in `order`, wherever the record had moved to (see the
/// module's note).
fn start_after(saved: &str, order: &[usize], ends_told: bool, build: &str) -> (Run, usize, bool) {
    let first = order.first().copied().unwrap_or(0);
    let again = record_build(saved) != Some(build) && next_start(saved, order, ends_told) != first;
    let (run, start) = Run::after(if again { "" } else { saved }, order, ends_told);
    (run, start, again)
}

/// How far this run has got with its backend, and so what the record is to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    /// The backend being tried for the window, and the one its device was made from.
    trying: Option<usize>,
    backend: Option<usize>,
    /// The backend a canvas has drawn on: the record's at the start, or this run's.
    drew_on: Option<usize>,
    /// The window's first frame has shown; the canvases' pipelines are made; they failed.
    shown: bool,
    prepared: bool,
    failed: bool,
    /// A canvas is opening on a backend none has drawn on, its first frame not shown yet.
    opening: bool,
    /// The app is ending as it should.
    ended: bool,
    /// What the record was last written to say.
    written: Option<Record>,
    /// How many backends have been tried, with those tried before the app started itself again:
    /// the one being tried the last of them.
    tried: usize,
}

impl Run {
    const NEW: Run = Run {
        trying: None,
        backend: None,
        drew_on: None,
        shown: false,
        prepared: false,
        failed: false,
        opening: false,
        ended: false,
        written: None,
        tried: 0,
    };

    /// A run after the record `saved`, and the backend it starts from, of those in `order` (see
    /// [`next_start`]).
    fn after(saved: &str, order: &[usize], ends_told: bool) -> (Run, usize) {
        let drew_on = Record::read(saved).filter(|r| r.drew).map(|r| r.backend);
        (Run { drew_on, ..Run::NEW }, next_start(saved, order, ends_told))
    }

    /// Backend `index` is about to be tried for the window.
    fn try_backend(&mut self, index: usize) {
        self.trying = Some(index);
        self.tried += 1;
    }

    /// The window's device is made from backend `index`.
    fn made(&mut self, index: usize) {
        self.backend = Some(index);
    }

    /// The window's first frame has shown; true the first time.
    fn show(&mut self) -> bool {
        !std::mem::replace(&mut self.shown, true)
    }

    /// The canvases' pipelines are made, `fine` without a GPU error (else the backend stays tried).
    fn prepare(&mut self, fine: bool) {
        if fine {
            self.prepared = true;
        } else {
            self.failed = true;
        }
    }

    /// The app is ending as it should.
    fn end(&mut self) {
        self.ended = true;
    }

    /// A canvas opens: at risk if no canvas has drawn on the backend. True if it is now.
    fn open_canvas(&mut self) -> bool {
        let at_risk = self.backend.is_some() && self.drew_on != self.backend && !self.opening;
        self.opening |= at_risk;
        at_risk
    }

    /// A frame shown with the canvas opening drawn (see [`canvas_shown`]): its backend is trusted.
    /// True if it is now.
    fn canvas_frame(&mut self, drawn: Option<bool>) -> bool {
        if !self.opening || drawn == Some(false) {
            return false;
        }
        // drawn, or closed before it showed: no longer at risk
        self.opening = false;
        let drew = drawn == Some(true);
        if drew {
            self.drew_on = self.backend;
        }
        drew
    }

    /// What the record is to say; none before a backend is tried.
    fn record(&self) -> Option<Record> {
        let (backend, stage) = match (self.backend, self.trying) {
            (Some(backend), _) => {
                let stage = if self.ended && !self.failed {
                    Stage::Ended
                } else if !(self.shown && self.prepared) {
                    Stage::Trying
                } else if self.opening {
                    Stage::Drawing
                } else {
                    Stage::Running
                };
                (backend, stage)
            }
            // none of those tried made a device yet
            (None, Some(trying)) => (trying, Stage::Trying),
            (None, None) => return None,
        };
        Some(Record { backend, stage, drew: self.drew_on == Some(backend) })
    }

    /// What the start still waits for; none once it is over, its pipelines failed or the app
    /// ends (or before a backend is tried).
    fn awaited(&self) -> Option<Awaited> {
        if self.ended || self.failed {
            return None;
        }
        match (self.backend, self.trying, self.shown, self.prepared) {
            (None, Some(trying), ..) => Some(Awaited::Backend(trying)),
            (None, None, ..) | (Some(_), _, true, true) => None,
            (Some(_), _, false, false) => Some(Awaited::FrameAndPipelines),
            (Some(_), _, false, true) => Some(Awaited::Frame),
            (Some(_), _, true, false) => Some(Awaited::Pipelines),
        }
    }

    /// Whether a crash now would count against the backend (see [`Stage::counts`]).
    fn at_risk(&self, ends_told: bool) -> bool {
        self.record().is_some_and(|r| r.stage.counts(ends_told))
    }

    /// What the app does if it stops now (a crash, a panic on the window's thread), with `count`
    /// backends: while its backend starts, or as a canvas first draws on it, it starts again on
    /// the next, until each has been tried; else it says so (see [`Stop`]).
    fn stop(&self, count: usize, ends_told: bool) -> Stop {
        let Some(record) = self.record() else { return Stop::Say };
        if count < 2 {
            return Stop::Say;
        }
        match record.stage {
            Stage::Trying | Stage::Drawing if self.tried < count => Stop::Again(self.tried),
            Stage::Trying | Stage::Drawing => Stop::SayAllTried,
            _ if self.at_risk(ends_told) => Stop::SayAnother,
            _ => Stop::Say,
        }
    }
}

/// What the start still waits for (see [`Run::awaited`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Awaited {
    /// A backend's device, the window's surface and the interface's pipelines, on this backend.
    Backend(usize),
    /// The window's first frame and the canvases' pipelines.
    FrameAndPipelines,
    /// The window's first frame.
    Frame,
    /// The canvases' pipelines.
    Pipelines,
}

impl Awaited {
    fn words(self) -> String {
        match self {
            Awaited::Backend(index) => format!(
                "setting up graphics backend {index} ({}): its device, the window's surface, the interface's pipelines",
                Gpu::backend_name(index)
            ),
            Awaited::FrameAndPipelines => "showing the window's first frame and making the canvases' pipelines".into(),
            Awaited::Frame => "showing the window's first frame".into(),
            Awaited::Pipelines => "making the canvases' pipelines".into(),
        }
    }
}

/// What the app does as it stops (see [`Run::stop`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stop {
    /// Starts itself again on the next backend, this many tried.
    Again(usize),
    /// Says why it stopped, and that starting it again tries another backend.
    SayAnother,
    /// Says why it stopped, and that every backend was tried.
    SayAllTried,
    /// Says why it stopped.
    Say,
    /// Says why it stopped: the tablet's driver crashed, and the next start leaves its WinTab off.
    Tablet,
}

/// The app stopped on `what` (a crash, a panic's message on the window's thread), and is to end:
/// started again on the next backend, if it can be (see [`Run::stop`]), else said, with where its
/// log is (only logged for a test's window). The backend record stays as it is now.
pub fn stopped(what: &str) {
    stop_with(what, false);
}

/// [`stopped`], on a crash in the tablet's driver (`tablet`): said, the next start leaving its
/// WinTab off, rather than the app started again on another graphics backend.
fn stop_with(what: &str, tablet: bool) {
    log::error!("{}{what}", procraft_core::RUN_STOPPED);
    STOPPED.store(true, Ordering::SeqCst);
    if !kept() {
        return;
    }
    let stop = if tablet {
        Stop::Tablet
    } else {
        run_if_free().map_or(Stop::Say, |run| run.stop(Gpu::backend_count(), ENDS_TOLD))
    };
    let stop = match stop {
        // without the files it was opened with: they may have been taken in already
        Stop::Again(tried) if apart("procraft-again", move || start_on_next(tried)) == Some(true) => {
            return;
        }
        Stop::Again(_) => Stop::SayAnother,
        stop => stop,
    };
    let text = stopped_text(what, stop);
    apart("procraft-stopped", move || files::tell("ProCraft stopped", &text));
}

/// This run's part in the record as it is now, if another thread lets go of it soon: a crash may
/// have stopped the thread holding it.
fn run_if_free() -> Option<Run> {
    for _ in 0..20 {
        match RUN.try_lock() {
            Ok(run) => return Some(*run),
            Err(std::sync::TryLockError::Poisoned(run)) => return Some(*run.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    None
}

/// Runs `work` on a thread of its own and waits for it: on the window's thread, a crash in the
/// middle of the window's own messages keeps a message from ever showing. A thread that doesn't
/// start (the crash holding the system's loader) isn't waited for. None if it didn't start or
/// panicked.
fn apart<T: Send + 'static>(name: &str, work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (started, start) = std::sync::mpsc::channel();
    let thread = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _ = started.send(());
            work()
        })
        .ok()?;
    start.recv_timeout(Duration::from_secs(3)).ok()?;
    thread.join().ok()
}

/// What [`stopped`] says, as it does after `stop`.
fn stopped_text(what: &str, stop: Stop) -> String {
    let what = what.trim().trim_end_matches('.');
    let what = if what.is_empty() { "something went wrong" } else { what };
    let after = match stop {
        Stop::SayAnother | Stop::Again(_) => "\n\nStart it again to try another graphics backend.",
        Stop::SayAllTried => "\n\nEach graphics backend has been tried. Updating the graphics driver may help.",
        Stop::Tablet => {
            "\n\nIt was the tablet's driver. ProCraft now starts without the driver's WinTab until it is updated: the pen's pressure comes through Windows Ink, if the tablet's settings have it on."
        }
        Stop::Say => "",
    };
    format!("ProCraft stopped: {what}.{after}\n\nIts log is {}", files::app_dir().join(LOG).display())
}

/// What the app says when no backend could draw the window, `why` each failed.
pub fn no_gpu_text(why: &str) -> String {
    format!(
        "No graphics backend could draw the window.\n\n{why}\n\nUpdating the graphics driver may help. ProCraft's log is {}",
        files::app_dir().join(LOG).display()
    )
}

/// A crash in the system's or a driver's own code (Windows): logged with the file it happened in
/// and the frames that led there, then the app started again on the next backend or the crash
/// said (see [`stopped`]), rather than the app vanishing.
#[cfg(windows)]
#[allow(unsafe_code)]
mod native {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use procraft_core::{CRASH_TARGET, CrashLine, RUN_CRASHED};
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_POINTERS, RtlCaptureStackBackTrace, SetUnhandledExceptionFilter,
    };
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW,
        GetModuleHandleExW,
    };
    use windows::core::PCWSTR;

    /// What a filter returns: the process ends (as it would have), or the crash goes on to the
    /// system.
    const EXCEPTION_EXECUTE_HANDLER: i32 = 1;
    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

    /// A crash is being said (one crashing as it is said goes to the system).
    static CRASHED: AtomicBool = AtomicBool::new(false);

    /// A stack overflow: little stack is left for the code that sees it.
    const STACK_OVERFLOW: u32 = 0xC000_00FD;
    /// What ends the process if no code handles it: an access violation, a page that can't be
    /// read, an illegal or privileged instruction, a stack overflow.
    const FATAL: [u32; 5] = [0xC000_0005, 0xC000_0006, 0xC000_001D, 0xC000_0096, STACK_OVERFLOW];
    /// How many of them are logged as they happen, and how many have been seen.
    const MOST_SEEN: u32 = 8;
    static SEEN: AtomicU32 = AtomicU32::new(0);
    /// `EXCEPTION_CONTINUE_SEARCH`, as a vectored handler returns it.
    const GO_ON: i32 = 0;
    /// How many frames of the crashed thread are read, with the filter's own and the system's
    /// that called it.
    const FRAMES: usize = 80;

    pub fn watch() {
        // SAFETY: both are handlers as the system calls them, for the whole process
        unsafe {
            SetUnhandledExceptionFilter(Some(crashed));
            AddVectoredExceptionHandler(0, Some(seen));
        }
    }

    /// Puts the filter back if something has put its own in its place (only the last set is
    /// called: a driver's runtime replacing it would leave a crash with no word at all).
    pub fn watch_again() {
        // SAFETY: as in `watch`
        let before = unsafe { SetUnhandledExceptionFilter(Some(crashed)) };
        if before.map(|filter| filter as *const ()) != Some(crashed as *const ()) {
            log::warn!("something had replaced the app's crash filter: put back");
        }
    }

    /// Logs an exception that would end the process as it happens, before any code handles it: a
    /// driver may handle it itself, but what ends the process with no filter called (the driver's
    /// own abort, say) then still leaves where it went wrong.
    unsafe extern "system" fn seen(info: *mut EXCEPTION_POINTERS) -> i32 {
        // SAFETY: the system gives the exception's pointers, valid while the handler runs
        let record = unsafe { info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) };
        let Some(record) = record else { return GO_ON };
        let code = record.ExceptionCode.0.cast_unsigned();
        if FATAL.contains(&code) && code != STACK_OVERFLOW && SEEN.fetch_add(1, Ordering::Relaxed) < MOST_SEEN {
            let file = module_of(record.ExceptionAddress as usize).map_or_else(|| "the app's code".to_owned(), |m| m.0);
            log::warn!("an exception {code:#010X} in {file} (it ends the app if nothing handles it)");
        }
        GO_ON
    }

    /// A crash no code handled: its exception's code, the file of the code it happened in and the
    /// frames that led there, logged; the app started again or the crash said (see
    /// [`super::stopped`]); then the app ends.
    unsafe extern "system" fn crashed(info: *const EXCEPTION_POINTERS) -> i32 {
        if CRASHED.swap(true, Ordering::SeqCst) {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        // SAFETY: the system gives the crash's pointers, valid while the filter runs
        let record = unsafe { info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) };
        let (code, address) =
            record.map_or((0, 0), |r| (r.ExceptionCode.0.cast_unsigned(), r.ExceptionAddress as usize));
        // the frames read on this thread, as no other can: not after a stack overflow, with next
        // to no stack left to read them with
        let mut frames = [0usize; FRAMES];
        let count = if code == STACK_OVERFLOW { 0 } else { frames_here(&mut frames) };
        // on a stack of its own: after a stack overflow this one has next to none left, and a
        // second crash here would end the app with no word
        if super::apart("procraft-crash", move || said(code, address, frames.get(..count).unwrap_or_default()))
            .is_none()
        {
            said(code, address, frames.get(..count).unwrap_or_default());
        }
        EXCEPTION_EXECUTE_HANDLER
    }

    /// This thread's frames, innermost first, into `out`; how many.
    fn frames_here(out: &mut [usize; FRAMES]) -> usize {
        let mut captured = [std::ptr::null_mut::<core::ffi::c_void>(); FRAMES];
        // SAFETY: fills at most `captured`'s length of it with this thread's return addresses
        let count = usize::from(unsafe { RtlCaptureStackBackTrace(0, &mut captured, None) });
        for (to, from) in out.iter_mut().zip(captured.iter().take(count)) {
            *to = *from as usize;
        }
        count.min(FRAMES)
    }

    /// The crash logged, with `frames` (the crashed thread's, read in the filter), and the app
    /// started again or the crash said: the tablet driver's (see [`super::wintab_crashed`]) said as
    /// such, its WinTab left off from the next start.
    fn said(code: u32, address: usize, frames: &[usize]) {
        let file = module_of(address).map_or_else(|| "the app's code".to_owned(), |m| m.0);
        let what = meaning(code);
        log::error!(target: CRASH_TARGET, "{RUN_CRASHED}exception {code:#010X} ({what}) in {file} at {address:#x}");
        log::error!(target: CRASH_TARGET, "backtrace, the innermost frame first:");
        // from the frame it happened in (the filter's own frames and the system's that called it
        // left out), or with that frame first where the frames don't reach it
        let (shown, first) = match frames.iter().position(|&f| f == address) {
            Some(at) => (frames.get(at..).unwrap_or_default(), 0),
            None => {
                log::error!(target: CRASH_TARGET, "{}", frame_line(&mut CrashLine::new(), 0, address));
                (frames, 1)
            }
        };
        let mut line = CrashLine::new();
        for (index, &pc) in shown.iter().enumerate() {
            log::error!(target: CRASH_TARGET, "{}", frame_line(&mut line, first + index, pc));
        }
        // what led up to it (never waiting on what another thread holds)
        procraft_core::log_crash_trail();
        let tablet = super::wintab_crashed(&file);
        super::stop_with(&format!("it crashed in {file} (exception {code:#010X})"), tablet);
    }

    /// A frame's line: its place, its address, and the file whose code that is.
    fn frame_line(line: &mut CrashLine, index: usize, pc: usize) -> &str {
        line.clear().frame(index, pc as u64);
        match module_of(pc) {
            Some((name, base)) => line.module(name.as_bytes(), pc.saturating_sub(base) as u64),
            None => line.text(" (in no file's code)"),
        };
        line.as_str()
    }

    /// What an exception that ends the app is.
    fn meaning(code: u32) -> &'static str {
        match code {
            0xC000_0005 => "an access violation",
            0xC000_0006 => "a page that couldn't be read in",
            0xC000_001D => "an illegal instruction",
            0xC000_0096 => "a privileged instruction",
            STACK_OVERFLOW => "a stack overflow",
            0xC000_0374 => "a corrupted heap",
            0xC000_0409 => "a fast fail",
            _ => "an exception",
        }
    }

    /// The name of the file (a DLL, the app) whose code is at `address`, and where it is loaded.
    fn module_of(address: usize) -> Option<(String, usize)> {
        let mut module = HMODULE::default();
        let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        // SAFETY: with FROM_ADDRESS the name is read as an address in a module, not as text
        unsafe { GetModuleHandleExW(flags, PCWSTR(std::ptr::without_provenance(address)), &mut module) }.ok()?;
        let mut name = [0u16; 512];
        // SAFETY: `name` is a buffer to fill, its length given
        let len = unsafe { GetModuleFileNameW(Some(module), &mut name) } as usize;
        let path = String::from_utf16_lossy(name.get(..len)?);
        let file = path.rsplit(['\\', '/']).next().map(str::to_owned).filter(|n| !n.is_empty())?;
        Some((file, module.0 as usize))
    }
}

/// A crash in native code on Linux or a Mac, logged by a signal handler as the process goes.
#[cfg(unix)]
mod signals;

/// A crash on purpose, in a process of its own (this test binary run again), leaves its record in
/// its log, and the next start tells it; the question about an artwork whose opening closed the
/// app follows what the log recorded.
#[cfg(test)]
mod crash_tests {
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitStatus, Stdio};

    use procraft_core::RunEnd;

    /// How the child crashes ("bad access" or "overflow"), and the folder its log is begun in.
    const HOW: &str = "PROCRAFT_CRASH_CHILD";
    const DIR: &str = "PROCRAFT_CRASH_DIR";

    /// What the crash tests start as a child process: its log begun and crashes watched as the
    /// app does it, then a crash. Nothing without the child's variables.
    #[test]
    #[ignore = "started by the crash tests in a process of its own, to crash"]
    fn crashing_child() {
        let (Some(how), Some(dir)) = (std::env::var_os(HOW), std::env::var_os(DIR)) else { return };
        #[cfg(unix)]
        no_core_dump();
        super::LAUNCHED.get_or_init(std::time::Instant::now);
        super::open_log(Path::new(&dir), false);
        super::start_logger();
        super::watch_crashes();
        log::info!("about to crash: {}", how.to_string_lossy());
        if how == "overflow" {
            let _ = std::hint::black_box(overflow(0));
        } else {
            bad_access();
        }
    }

    /// No core dump of the child's crash: its record is all the test reads.
    #[cfg(unix)]
    #[allow(unsafe_code)]
    fn no_core_dump() {
        let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        // SAFETY: only lowers this process's own limit
        unsafe { libc::setrlimit(libc::RLIMIT_CORE, &none) };
    }

    /// A write where nothing is mapped.
    #[allow(unsafe_code)]
    #[inline(never)]
    fn bad_access() {
        // SAFETY: none: it crashes, on purpose
        unsafe { std::ptr::write_volatile(std::ptr::without_provenance_mut::<u8>(0x10), 1) };
    }

    /// Calls itself until the stack runs out, a page of it a call.
    #[inline(never)]
    fn overflow(depth: u64) -> u64 {
        let mut room = [0u8; 4096];
        room[0] = depth as u8;
        std::hint::black_box(&mut room);
        if std::hint::black_box(depth) == u64::MAX {
            return 0;
        }
        overflow(depth + 1).wrapping_add(u64::from(room[1]))
    }

    /// The child run, crashing `how`, with its log in a folder of its own named after `name`: the
    /// folder, the child's process and how it ended.
    fn crash(how: &str, name: &str) -> (PathBuf, u32, ExitStatus) {
        let dir = std::env::temp_dir().join(format!("procraft-crash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "startup::crash_tests::crashing_child", "--ignored", "--nocapture", "--test-threads=1"])
            .env(HOW, how)
            .env(DIR, &dir)
            // a test's window: nothing said in a message that waits for a click
            .env("PROCRAFT_BACKGROUND", "1")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let process = child.id();
        let status = child.wait().unwrap();
        (dir, process, status)
    }

    /// The log the child left.
    fn left(dir: &Path) -> String {
        std::fs::read_to_string(dir.join(super::LOG)).unwrap()
    }

    /// The next start in the child's folder: its log begun (the child's kept as the run before's),
    /// and what it tells of the last runs, as one text.
    fn next_start(dir: &Path) -> String {
        drop(super::begin_log(dir, false).unwrap());
        procraft_core::last_runs_in_folder(dir).join("\n")
    }

    /// This test binary's file name, as the crash's frames name the file of its code.
    fn this_file() -> String {
        std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned()
    }

    /// What the child's log and the next start must say of any crash: the record's first line
    /// with `said` in it, its frames with this binary's file among them, the next start's line on
    /// its process, and the question asked as after a crash.
    fn told(dir: &Path, process: u32, said: &str) {
        let log = left(dir);
        assert!(log.starts_with(&format!("process {process}\n")), "{log}");
        let crashed = format!(" ERROR crash] {}{said}", procraft_core::RUN_CRASHED);
        assert!(log.contains(&crashed), "{crashed:?} not in\n{log}");
        assert!(log.contains(" ERROR crash] backtrace, the innermost frame first:\n"), "{log}");
        assert!(log.contains(" ERROR crash]   #00 0x"), "{log}");
        assert!(log.contains(&format!(" {}+0x", this_file())), "{log}");
        let last = next_start(dir);
        assert!(last.contains(&format!("process {process}: it crashed: {said}")), "{last}");
        assert!(last.contains("\n    backtrace, the innermost frame first:\n      #00 0x"), "{last}");
        let after_crash = procraft_core::opening_ended_app_said_after(RunEnd::Crashed);
        assert_eq!(super::opening_ended_said_in(dir, Some(process)), after_crash);
        assert_eq!(procraft_core::log_of_run(dir, process), Some(dir.join(super::PREVIOUS_LOG)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_bad_access_leaves_its_signal_and_frames_in_the_log_and_the_next_start_tells_it() {
        use std::os::unix::process::ExitStatusExt;
        let (dir, process, status) = crash("bad access", "bad-access");
        // the system's own handling went on after: the process ended by the signal
        assert!(matches!(status.signal(), Some(libc::SIGSEGV | libc::SIGBUS)), "{status:?}");
        let log = left(&dir);
        assert!(log.contains(" at address 0x10, code "), "{log}");
        assert!(log.contains(", on thread \""), "{log}");
        told(&dir, process, "signal ");
    }

    #[cfg(unix)]
    #[test]
    fn a_stack_overflow_is_caught_on_a_stack_of_its_own() {
        use std::os::unix::process::ExitStatusExt;
        let (dir, process, status) = crash("overflow", "overflow");
        assert!(matches!(status.signal(), Some(libc::SIGSEGV | libc::SIGBUS)), "{status:?}");
        let log = left(&dir);
        assert!(log.contains("next to the stack's end: a stack overflow"), "{log}");
        // the overflow is deeper than the frames written
        assert!(log.contains(" ERROR crash]   #63 0x"), "{log}");
        told(&dir, process, "signal ");
    }

    #[cfg(windows)]
    #[test]
    fn an_access_violation_leaves_its_exception_and_frames_in_the_log_and_the_next_start_tells_it() {
        let (dir, process, status) = crash("bad access", "bad-access");
        assert_eq!(status.code().map(i32::cast_unsigned), Some(0xC000_0005), "{status:?}");
        // from the frame it happened in: the filter's own frames, and the system's that called it,
        // left out
        let log = left(&dir);
        assert!(!log.to_lowercase().contains(" kernelbase.dll+"), "{log}");
        told(&dir, process, &format!("exception 0xC0000005 (an access violation) in {} at 0x", this_file()));
    }

    #[cfg(windows)]
    #[test]
    fn a_stack_overflow_is_logged_with_where_it_overflowed() {
        let (dir, process, status) = crash("overflow", "overflow");
        assert_eq!(status.code().map(i32::cast_unsigned), Some(0xC000_00FD), "{status:?}");
        told(&dir, process, "exception 0xC00000FD (a stack overflow) in ");
    }

    /// The question says "crashed" when the run's part of a log has the crash's record or the app
    /// stopping itself, in this run's log, the run before's or the one kept for a run that closed
    /// opening an artwork; else (it ended as it should, or no log has it) not known.
    #[test]
    fn the_question_after_an_opening_closed_the_app_says_what_the_log_recorded() {
        use procraft_core::{RUN_CRASHED, RUN_ENDING, RUN_STOPPED};
        let dir = std::env::temp_dir().join(format!("procraft-crash-said-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let line = |level: &str, target: &str, message: &str| format!("[{:>7} ms {level:<5} {target}] {message}\n", 3);
        let before = [
            "process 41\n".to_owned(),
            line("ERROR", "crash", &format!("{RUN_CRASHED}signal 11 (SIGSEGV, a bad memory access) at address 0x0")),
            "process 42\n".to_owned(),
            line("INFO", "procraft::startup", RUN_ENDING),
        ]
        .concat();
        std::fs::write(dir.join(super::PREVIOUS_LOG), before).unwrap();
        let kept = format!("process 40\n{}", line("ERROR", "procraft::startup", &format!("{RUN_STOPPED}a panic")));
        std::fs::write(dir.join("procraft-crashed.log"), kept).unwrap();
        std::fs::write(dir.join(super::LOG), "process 43\n").unwrap();
        let (crashed, unknown) = (
            procraft_core::opening_ended_app_said_after(RunEnd::Crashed),
            procraft_core::opening_ended_app_said_after(RunEnd::Unknown),
        );
        assert_ne!(crashed, unknown);
        let said = |run| super::opening_ended_said_in(&dir, run);
        assert_eq!(said(Some(41)), crashed);
        assert_eq!(said(Some(40)), crashed);
        assert_eq!(said(Some(42)), unknown);
        assert_eq!(said(Some(43)), unknown);
        assert_eq!(said(Some(44)), unknown);
        assert_eq!(said(None), unknown);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Record, Run, Stage, build_name, next_start, record_build, record_key, start_after, stopped_text, wintab_off,
        wintab_record,
    };

    /// The record a run leaves if it stops now with nothing more written (a crash, a log-out, the
    /// app killed): the record is written each time what it says changes.
    fn left(run: &Run) -> String {
        run.record().map(Record::text).unwrap_or_default()
    }

    /// A run after `saved` with two backends, its window's device made from the one it starts
    /// from, its first frame shown and its canvases' pipelines made, on a system that tells of the
    /// session's end (`ends_told`: Windows) or doesn't (Linux, a Mac).
    fn started_on(saved: &str, ends_told: bool) -> Run {
        let (mut run, start) = Run::after(saved, &[0, 1], ends_told);
        run.try_backend(start);
        run.made(start);
        run.show();
        run.prepare(true);
        run
    }

    /// [`started_on`] Linux or a Mac.
    fn started_after(saved: &str) -> Run {
        started_on(saved, false)
    }

    #[test]
    fn a_backend_at_risk_gives_way_to_the_next_and_any_other_is_kept() {
        assert_eq!(next_start("", &[0, 1, 2], false), 0);
        assert_eq!(next_start("0 ended", &[0, 1, 2], false), 0);
        assert_eq!(next_start("2 ended drew", &[0, 1, 2], false), 2);
        // stopped while trying the first (before its first frame) or as a canvas first drew on
        // it: the second; on the last: round to the first
        assert_eq!(next_start("0 trying", &[0, 1, 2], false), 1);
        assert_eq!(next_start("0 trying drew", &[0, 1, 2], false), 1);
        assert_eq!(next_start("1 drawing", &[0, 1, 2], false), 2);
        assert_eq!(next_start("2 trying", &[0, 1, 2], false), 0);
        // stopped while running where the system doesn't say when it ends: a log-out looks just the same
        assert_eq!(next_start("0 running", &[0, 1, 2], false), 0);
        assert_eq!(next_start("1 running drew", &[0, 1, 2], false), 1);
        // fewer backends now, a backend there isn't, or a record it can't read: the first
        assert_eq!(next_start("1 ended", &[0], false), 0);
        assert_eq!(next_start("1 trying", &[0], false), 0);
        assert_eq!(next_start("garbled", &[0, 1, 2], false), 0);
        assert_eq!(next_start("0 sideways", &[0, 1, 2], false), 0);
        assert_eq!(next_start(&format!("{} trying", usize::MAX), &[0, 1, 2], false), 0);
        assert_eq!(next_start("7 ended drew", &[1, 2, 0], false), 1);
    }

    use super::{Chosen, INTEL, drawn_with, keeps_backend, order_for};
    use procraft_gpu::wgpu::Backends;
    use procraft_gpu::wgpu::DeviceType::{Cpu, DiscreteGpu, IntegratedGpu, Other};

    /// Windows on x64's backends, as `Gpu::backends` lists them.
    const WINDOWS: [Backends; 3] = [Backends::VULKAN, Backends::DX12, Backends::GL];
    const NVIDIA: u32 = 0x10DE;
    const AMD: u32 = 0x1002;
    const MICROSOFT: u32 = 0x1414;

    /// The order for a machine whose GPUs (vendor, type) are `gpus`, as Direct3D 12 lists them.
    fn order_with(backends: &[Backends], gpus: &[(u32, procraft_gpu::wgpu::DeviceType)]) -> Vec<usize> {
        order_for(backends, drawn_with(gpus).and_then(|i| gpus.get(i).copied()))
    }

    #[test]
    fn opengl_s_gpu_is_told_apart_from_direct3d_12_s_by_vendor_or_name() {
        use super::same_gpu;
        use procraft_gpu::wgpu;
        let gpu = |name: &str, vendor: u32, backend| wgpu::AdapterInfo {
            name: name.to_owned(),
            vendor,
            ..wgpu::AdapterInfo::new(wgpu::DeviceType::Other, backend)
        };
        let rtx = gpu("NVIDIA GeForce RTX 2050", 0x10de, wgpu::Backend::Dx12);
        // a laptop's OpenGL on the integrated GPU, Direct3D 12 on the discrete one
        assert!(!same_gpu(&gpu("Intel(R) Iris(R) Xe Graphics", 0x8086, wgpu::Backend::Gl), &rtx));
        assert!(same_gpu(&gpu("NVIDIA GeForce RTX 2050/PCIe/SSE2", 0x10de, wgpu::Backend::Gl), &rtx));
        // a driver OpenGL can't name the vendor of: by name
        let radeon = gpu("AMD Radeon RX 6600", 0x1002, wgpu::Backend::Dx12);
        assert!(same_gpu(&gpu("AMD Radeon RX 6600", 0, wgpu::Backend::Gl), &radeon));
        assert!(!same_gpu(&gpu("Radeon Graphics", 0, wgpu::Backend::Gl), &radeon));
    }

    #[test]
    fn an_intel_integrated_gpu_starts_on_direct3d_12_and_tries_vulkan_last() {
        // an HD 530 beside Windows's own software renderer: Direct3D 12, OpenGL, Vulkan
        assert_eq!(order_with(&WINDOWS, &[(INTEL, IntegratedGpu), (MICROSOFT, Cpu)]), [1, 2, 0]);
        assert_eq!(order_with(&WINDOWS, &[(MICROSOFT, Cpu), (INTEL, IntegratedGpu)]), [1, 2, 0]);
        // a list with no Vulkan, or Direct3D 12 first already: Direct3D 12 first, the rest as listed
        assert_eq!(order_with(&[Backends::GL, Backends::DX12], &[(INTEL, IntegratedGpu)]), [1, 0]);
        assert_eq!(order_with(&[Backends::DX12, Backends::VULKAN, Backends::GL], &[(INTEL, IntegratedGpu)]), [0, 2, 1]);
        // no Direct3D 12 to start on: as listed
        assert_eq!(order_with(&[Backends::VULKAN, Backends::GL], &[(INTEL, IntegratedGpu)]), [0, 1]);
    }

    #[test]
    fn a_discrete_gpu_or_another_maker_s_keeps_the_backends_as_listed() {
        // NVIDIA or AMD, on their own or beside an Intel integrated GPU (a laptop draws with the
        // discrete one)
        assert_eq!(order_with(&WINDOWS, &[(NVIDIA, DiscreteGpu), (MICROSOFT, Cpu)]), [0, 1, 2]);
        assert_eq!(order_with(&WINDOWS, &[(INTEL, IntegratedGpu), (NVIDIA, DiscreteGpu)]), [0, 1, 2]);
        assert_eq!(order_with(&WINDOWS, &[(AMD, DiscreteGpu), (INTEL, IntegratedGpu)]), [0, 1, 2]);
        // AMD's integrated GPUs
        assert_eq!(order_with(&WINDOWS, &[(AMD, IntegratedGpu)]), [0, 1, 2]);
        // Intel's discrete Arc, on its own or beside an Intel integrated GPU
        assert_eq!(order_with(&WINDOWS, &[(INTEL, DiscreteGpu)]), [0, 1, 2]);
        assert_eq!(order_with(&WINDOWS, &[(INTEL, IntegratedGpu), (INTEL, DiscreteGpu)]), [0, 1, 2]);
        // nothing to draw with but software or an unknown GPU, or nothing listed
        assert_eq!(order_with(&WINDOWS, &[(MICROSOFT, Cpu)]), [0, 1, 2]);
        assert_eq!(order_with(&WINDOWS, &[(INTEL, Other)]), [0, 1, 2]);
        assert_eq!(order_with(&WINDOWS, &[]), [0, 1, 2]);
    }

    #[test]
    fn the_gpus_are_asked_about_only_when_the_record_keeps_no_backend() {
        // a backend that ended well is kept, and nothing needs choosing
        assert!(keeps_backend("0 ended", 3, true));
        assert!(keeps_backend("1 ended drew", 3, true));
        // a first start, one at risk, a backend there isn't: chosen
        assert!(!keeps_backend("", 3, true));
        assert!(!keeps_backend("0 trying", 3, true));
        assert!(!keeps_backend("1 drawing drew", 3, false));
        assert!(!keeps_backend("7 ended", 3, true));
        // a run that never ended counts only where the system says when it ends
        assert!(!keeps_backend("0 running drew", 3, true));
        assert!(keeps_backend("0 running drew", 3, false));
    }

    /// The record kept for another GPU counts for nothing: the report's PC, which drew on Vulkan
    /// with its GT 710, starts on Direct3D 12 with its Intel UHD 630 (whose Vulkan driver is the
    /// kind that crashes), not on the Vulkan the record trusted. A record of this version's is
    /// for the GPU its file names; one from before, for the GPU wgpu took then; one from before
    /// another GPU was picked in the settings, for none.
    #[test]
    fn a_record_kept_for_another_gpu_counts_for_nothing() {
        use procraft_gpu::wgpu;
        let gt710 = (NVIDIA, 0x128b);
        let uhd630 = (INTEL, 0x3e92);
        // the file as written and read again
        let info = wgpu::AdapterInfo {
            vendor: gt710.0,
            device: gt710.1,
            ..wgpu::AdapterInfo::new(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan)
        };
        assert_eq!(Chosen::read(Some(&Chosen::text(&info))), Chosen::Gpu(gt710.0, gt710.1));
        assert_eq!(Chosen::read(None), Chosen::Missing);
        assert_eq!(Chosen::read(Some("changed")), Chosen::Unknown);
        assert_eq!(Chosen::read(Some("")), Chosen::Unknown);
        // a record from before: the GT 710 drew; now the UHD 630 does
        assert!(Chosen::Missing.another(Some(gt710), Some(uhd630)));
        assert!(!Chosen::Missing.another(Some(gt710), Some(gt710)));
        // this version's
        assert!(Chosen::Gpu(gt710.0, gt710.1).another(Some(gt710), Some(uhd630)));
        assert!(!Chosen::Gpu(uhd630.0, uhd630.1).another(Some(gt710), Some(uhd630)));
        // since another GPU was picked
        assert!(Chosen::Unknown.another(Some(gt710), Some(gt710)));
        // kept by a run on OpenGL, which gives no device (nor, on some drivers, a vendor)
        assert!(!Chosen::Gpu(INTEL, 0).another(Some(gt710), Some(uhd630)));
        assert!(Chosen::Gpu(NVIDIA, 0).another(Some(gt710), Some(uhd630)));
        assert!(!Chosen::Gpu(0, 0).another(Some(gt710), Some(uhd630)));
        // Direct3D 12 listing nothing to draw with
        assert!(!Chosen::Gpu(gt710.0, gt710.1).another(Some(gt710), None));
        // and so the start, from the report's order on the Intel GPU
        let intel = [1, 2, 0];
        assert_eq!(next_start("0 ended drew", &intel, true), 0, "the record as it was kept");
        assert_eq!(next_start("", &intel, true), 1, "no record: Direct3D 12 first");
    }

    #[test]
    fn on_an_intel_integrated_gpu_the_record_follows_its_order() {
        let intel = [1, 2, 0];
        // a first start: Direct3D 12
        assert_eq!(next_start("", &intel, true), 1);
        // a backend that has drawn is kept, Vulkan too (a machine whose Vulkan works, from an
        // earlier version)
        assert_eq!(next_start("1 ended drew", &intel, true), 1);
        assert_eq!(next_start("0 ended drew", &intel, true), 0);
        // stopped at risk: Direct3D 12, then OpenGL, then Vulkan, then round
        assert_eq!(next_start("1 trying", &intel, true), 2);
        assert_eq!(next_start("2 drawing", &intel, true), 0);
        // Vulkan crashed (an earlier version started there): Direct3D 12 next
        assert_eq!(next_start("0 trying", &intel, true), 1);
        assert_eq!(next_start("0 running drew", &intel, true), 1);
        // a run's own start follows it too
        let (_, start) = Run::after("", &intel, true);
        assert_eq!(start, 1);
    }

    #[test]
    fn the_record_reads_back_as_written_and_as_earlier_versions_wrote_it() {
        for stage in [Stage::Trying, Stage::Drawing, Stage::Running, Stage::Ended] {
            for drew in [false, true] {
                let record = Record { backend: 2, stage, drew };
                assert_eq!(Record::read(&record.text()), Some(record));
            }
        }
        assert_eq!(Record::read("1 running"), Some(Record { backend: 1, stage: Stage::Running, drew: false }));
        assert_eq!(Record::read("0 ended\n"), Some(Record { backend: 0, stage: Stage::Ended, drew: false }));
        assert_eq!(Record::read("0 ended sideways"), Some(Record { backend: 0, stage: Stage::Ended, drew: false }));
        assert_eq!(Record::read("drew 0"), None);
    }

    /// A run started after the record `saved` by the build `build`, of three backends, on Windows
    /// (where a run that never ended counts against its backend): the backend it starts from, and
    /// whether that is the first tried again for the build.
    fn started_by(saved: &str, build: &str) -> (Run, usize, bool) {
        let (mut run, start, again) = start_after(saved, &[0, 1, 2], true, build);
        run.try_backend(start);
        run.made(start);
        run.show();
        run.prepare(true);
        (run, start, again)
    }

    /// The record `run` leaves, as the build `build` keeps it.
    fn left_by(run: &Run, build: &str) -> String {
        run.record().map(|r| r.kept_by(build)).unwrap_or_default()
    }

    #[test]
    fn another_build_tries_the_first_backend_again_once_and_moves_on_for_good_if_it_fails() {
        // build A: Direct3D 12 crashed while drawing, after a canvas had drawn on it: moved on
        let (mut run, start, again) = started_by("1 running drew a", "a");
        assert_eq!((start, again), (2, false));
        assert!(run.open_canvas());
        assert!(run.canvas_frame(Some(true)));
        run.end();
        assert_eq!(left_by(&run, "a"), "2 ended drew a");
        // the same build keeps it, trusted
        let (run, start, again) = started_by(&left_by(&run, "a"), "a");
        assert_eq!((start, again, run.drew_on), (2, false, Some(2)));
        assert_eq!(left_by(&run, "a"), "2 running drew a");
        // build B tries the first again, untrusted, once
        let (run, start, again) = started_by("2 ended drew a", "b");
        assert_eq!((start, again, run.drew_on), (0, true, None));
        assert_eq!(left_by(&run, "b"), "0 running b");
        // it crashes as it starts: B moves on, and stays moved, a trusted backend kept
        assert_eq!(start_after("0 trying b", &[0, 1, 2], true, "b").1, 1);
        let (mut run, start, again) = started_by("0 trying b", "b");
        assert_eq!((start, again), (1, false));
        run.open_canvas();
        run.canvas_frame(Some(true));
        assert_eq!(left_by(&run, "b"), "1 running drew b");
        let (mut run, start, again) = started_by(&left_by(&run, "b"), "b");
        assert_eq!((start, again), (2, false), "a crash while drawing moves on within the build too");
        run.end();
        let (_, start, again) = started_by(&left_by(&run, "b"), "b");
        assert_eq!((start, again), (2, false));
        // where the record already starts from the first, nothing is tried again: a trusted first
        // stays trusted
        let (run, start, again) = started_by("0 ended drew a", "b");
        assert_eq!((start, again, run.drew_on), (0, false, Some(0)));
        // a driver updated: another key, the same build
        let before = record_key("0.0.9-beta+ab8255d5a", &["31.0.21921.1000"]);
        let after = record_key("0.0.9-beta+ab8255d5a", &["31.0.24000.1"]);
        let (_, start, again) = started_by(&format!("2 ended drew {before}"), &after);
        assert_eq!((start, again), (0, true));
        let (_, start, again) = started_by(&format!("2 ended drew {after}"), &after);
        assert_eq!((start, again), (2, false));
    }

    #[test]
    fn a_record_an_earlier_version_kept_reads_as_another_build_s() {
        // no build named: the first again if it had moved; nothing else changes
        assert_eq!(started_by("2 running drew", "b").1, 0);
        assert_eq!(start_after("2 ended drew", &[0, 1, 2], true, "b").1, 0);
        assert!(start_after("2 ended drew", &[0, 1, 2], true, "b").2);
        assert!(start_after("1 ended", &[0, 1, 2], false, "b").2);
        assert!(start_after("0 trying", &[0, 1, 2], false, "b").2, "the first, crashed: tried again");
        assert!(!start_after("0 ended drew", &[0, 1, 2], true, "b").2);
        assert!(!start_after("", &[0, 1, 2], true, "b").2);
        assert!(!start_after("garbled", &[0, 1, 2], true, "b").2);
        assert_eq!(start_after("7 ended", &[1, 2, 0], true, "b").1, 1);
        // the build is the word after the stage and "drew"
        assert_eq!(record_build("2 ended drew"), None);
        assert_eq!(record_build("2 ended"), None);
        assert_eq!(record_build(""), None);
        assert_eq!(record_build("2 ended drew b\r\n"), Some("b"));
        assert_eq!(record_build("2 ended b"), Some("b"));
        // and earlier versions read the record as before
        assert_eq!(Record::read("2 running drew b"), Some(Record { backend: 2, stage: Stage::Running, drew: true }));
        assert_eq!(Record::read("2 running b"), Some(Record { backend: 2, stage: Stage::Running, drew: false }));
        for stage in [Stage::Trying, Stage::Drawing, Stage::Running, Stage::Ended] {
            for drew in [false, true] {
                let record = Record { backend: 1, stage, drew };
                assert_eq!(Record::read(&record.kept_by("b")), Some(record));
                assert_eq!(record_build(&record.kept_by("b")), Some("b"));
            }
        }
    }

    #[test]
    fn the_record_names_the_build_and_drivers_in_one_word() {
        assert_eq!(record_key("0.0.9-beta+ab8255d5a", &[]), "0.0.9-beta+ab8255d5a");
        assert_eq!(
            record_key("0.0.9-beta+ab8255d5a", &["31.0.21921.1000", "32.0.15.6094"]),
            "0.0.9-beta+ab8255d5a,driver=31.0.21921.1000+32.0.15.6094"
        );
        assert_eq!(record_key("0.0.9 beta", &["a b"]), "0.0.9_beta,driver=a_b");
        let key = record_key("0.0.9 beta", &["a\tb"]);
        assert_eq!(record_build(&Record { backend: 0, stage: Stage::Ended, drew: true }.kept_by(&key)), Some(&*key));
    }

    #[test]
    fn a_crash_before_a_canvas_has_drawn_moves_to_the_next_backend() {
        // as the device is made: the next start takes the second
        let (mut run, start) = Run::after("", &[0, 1], false);
        assert_eq!(start, 0);
        run.try_backend(0);
        assert_eq!(left(&run), "0 trying");
        assert_eq!(next_start(&left(&run), &[0, 1], false), 1);
        // after the window's first frame but before the pipelines are made
        run.made(0);
        run.show();
        assert_eq!(next_start(&left(&run), &[0, 1], false), 1);
        // the gallery shows: nothing at risk
        run.prepare(true);
        assert_eq!(left(&run), "0 running");
        // a canvas opens: at risk while its layers go up and until its first frame shows
        assert!(run.open_canvas());
        assert!(!run.open_canvas());
        assert_eq!(left(&run), "0 drawing");
        assert!(!run.canvas_frame(Some(false)));
        assert_eq!(left(&run), "0 drawing");
        assert_eq!(next_start(&left(&run), &[0, 1], false), 1);
        // the next start, on the second, is at risk as a canvas opens there as well
        let mut next = started_after(&left(&run));
        assert_eq!(next.backend, Some(1));
        assert!(next.open_canvas());
        assert_eq!(left(&next), "1 drawing");
    }

    #[test]
    fn a_backend_a_canvas_has_drawn_on_is_kept_whatever_ends_the_run_after() {
        let mut run = started_after("");
        run.open_canvas();
        assert!(run.canvas_frame(Some(true)));
        assert_eq!(left(&run), "0 running drew");
        // a crash, a log-out or the app killed from now on: the same backend
        assert_eq!(next_start(&left(&run), &[0, 1], false), 0);
        // the next run starts on it, tried again until its first frame, and kept as trusted
        let mut next = started_after(&left(&run));
        assert_eq!(left(&next), "0 running drew");
        assert!(!next.open_canvas());
        assert_eq!(left(&next), "0 running drew");
        assert!(!next.canvas_frame(Some(true)));
        next.end();
        assert_eq!(left(&next), "0 ended drew");
        assert_eq!(next_start(&left(&next), &[0, 1], false), 0);
    }

    #[test]
    fn a_trusted_backend_that_crashes_as_it_starts_gives_way_and_the_next_is_tried_afresh() {
        // a driver updated since: the trusted backend crashes as its device or pipelines are made
        let (mut run, start) = Run::after("0 ended drew", &[0, 1], false);
        assert_eq!(start, 0);
        run.try_backend(0);
        assert_eq!(left(&run), "0 trying drew");
        assert_eq!(next_start(&left(&run), &[0, 1], false), 1);
        // the second hasn't drawn a canvas: at risk as one opens
        let mut next = started_after(&left(&run));
        assert_eq!(left(&next), "1 running");
        assert!(next.open_canvas());
        assert_eq!(next_start(&left(&next), &[0, 1], false), 0);
    }

    #[test]
    fn quitting_or_logging_out_never_moves_a_backend() {
        // quit in the gallery, before any canvas has drawn
        let mut run = started_after("");
        run.end();
        assert_eq!(left(&run), "0 ended");
        assert_eq!(next_start(&left(&run), &[0, 1], false), 0);
        // quit while a canvas opens
        let mut run = started_after("");
        run.open_canvas();
        run.end();
        assert_eq!(left(&run), "0 ended");
        assert_eq!(next_start(&left(&run), &[0, 1], false), 0);
        // quit before the window's first frame
        let (mut run, _) = Run::after("", &[0, 1], false);
        run.try_backend(0);
        run.made(0);
        run.end();
        assert_eq!(next_start(&left(&run), &[0, 1], false), 0);
        // a log-out (nothing written) in the gallery, or with a canvas that closed before it showed
        let mut run = started_after("1 running");
        assert_eq!(next_start(&left(&run), &[0, 1], false), 1);
        run.open_canvas();
        assert!(!run.canvas_frame(None));
        assert_eq!(left(&run), "1 running");
        assert_eq!(next_start(&left(&run), &[0, 1], false), 1);
    }

    #[test]
    fn a_backend_whose_pipelines_failed_stays_tried_whatever_comes_after() {
        let (mut run, _) = Run::after("", &[0, 1], false);
        run.try_backend(0);
        run.made(0);
        run.prepare(false);
        run.show();
        run.open_canvas();
        run.canvas_frame(Some(true));
        assert_eq!(left(&run), "0 trying drew");
        run.end();
        assert_eq!(next_start(&left(&run), &[0, 1], false), 1);
    }

    #[test]
    fn a_canvas_opened_before_the_start_is_over_is_at_risk_until_it_shows() {
        // the app opened with a file: its canvas opens before the pipelines are made
        let (mut run, _) = Run::after("", &[0, 1], false);
        run.try_backend(0);
        run.made(0);
        assert!(run.open_canvas());
        assert_eq!(left(&run), "0 trying");
        run.show();
        run.prepare(true);
        assert_eq!(left(&run), "0 drawing");
        run.canvas_frame(Some(true));
        assert_eq!(left(&run), "0 running drew");
    }

    #[test]
    fn backends_that_fail_with_an_error_leave_the_last_tried() {
        // none made a device: the next start goes on from after the last
        let (mut run, _) = Run::after("", &[0, 1], false);
        run.try_backend(0);
        run.try_backend(1);
        run.end();
        assert_eq!(left(&run), "1 trying");
        assert_eq!(next_start(&left(&run), &[0, 1], false), 0);
        // the trusted one failing with an error, the next made: that one isn't trusted
        let (mut run, start) = Run::after("0 running drew", &[0, 1], false);
        run.try_backend(start);
        run.try_backend(1);
        run.made(1);
        run.show();
        run.prepare(true);
        assert_eq!(left(&run), "1 running");
        assert!(run.open_canvas());
    }

    #[test]
    fn on_windows_a_crash_after_a_canvas_has_drawn_still_moves_to_the_next_backend() {
        let mut run = started_on("", true);
        run.open_canvas();
        assert!(run.canvas_frame(Some(true)));
        assert_eq!(left(&run), "0 running drew");
        // it never ended: a crash or a kill, not a log-out (that writes "ended")
        assert!(run.at_risk(true));
        assert_eq!(next_start(&left(&run), &[0, 1], true), 1);
        // in the gallery before any canvas too
        assert_eq!(next_start("0 running", &[0, 1], true), 1);
        // the next start, on the second, isn't trusted: a canvas opening there is at risk
        let mut next = started_on(&left(&run), true);
        assert_eq!(next.backend, Some(1));
        assert!(next.open_canvas());
        assert_eq!(left(&next), "1 drawing");
        // a run that ended (quit, a log-out, a shut-down) keeps its backend
        run.end();
        assert_eq!(left(&run), "0 ended drew");
        assert!(!run.at_risk(true));
        assert_eq!(next_start(&left(&run), &[0, 1], true), 0);
    }

    #[test]
    fn on_linux_or_a_mac_a_crash_after_a_canvas_has_drawn_keeps_the_backend() {
        let mut run = started_on("", false);
        run.open_canvas();
        assert!(run.canvas_frame(Some(true)));
        assert_eq!(left(&run), "0 running drew");
        // a crash then looks just like a log-out: no mark against it
        assert!(!run.at_risk(false));
        assert_eq!(next_start(&left(&run), &[0, 1], false), 0);
        assert_eq!(next_start("0 running", &[0, 1], false), 0);
        // and the next start trusts it
        let mut next = started_on(&left(&run), false);
        assert_eq!(next.backend, Some(0));
        assert!(!next.open_canvas());
        // a crash before a canvas drew still moves on, on both
        for ends_told in [false, true] {
            let mut run = started_on("", ends_told);
            run.open_canvas();
            assert!(run.at_risk(ends_told));
            assert_eq!(next_start(&left(&run), &[0, 1], ends_told), 1);
        }
    }

    #[test]
    fn a_stop_says_what_happened_and_where_the_log_is() {
        let text = super::stopped_text("wgpu error: Validation Error.\n", Stop::Say);
        assert!(text.starts_with("ProCraft stopped: wgpu error: Validation Error."), "{text}");
        assert!(text.contains("procraft.log"), "{text}");
        assert!(!text.contains("graphics"), "{text}");
        let text = super::stopped_text("", Stop::Say);
        assert!(text.starts_with("ProCraft stopped: something went wrong."), "{text}");
        let text = super::stopped_text("it crashed in igvk64.dll (exception 0xC0000005)", Stop::SayAnother);
        assert!(text.contains("Start it again to try another graphics backend."), "{text}");
        let text = super::stopped_text("it crashed in a driver (exception 0xC0000005)", Stop::SayAllTried);
        assert!(text.contains("Each graphics backend has been tried."), "{text}");
        assert!(!text.contains("Start it again"), "{text}");
    }

    use super::Stop;

    /// A run on the first of `count` backends, `tried` of them tried before it (the app started
    /// itself again), its device being made.
    fn trying(count: usize, tried: usize) -> Run {
        let order: Vec<usize> = (0..count).collect();
        let (mut run, start) = Run::after("", &order, true);
        run.tried = tried;
        run.try_backend(start);
        run
    }

    #[test]
    fn a_crash_as_a_backend_starts_starts_the_app_again_on_the_next_until_each_is_tried() {
        // the first of three crashes as its device, surface or pipelines are made, or before the
        // window's first frame: started again, one tried
        let mut run = trying(3, 0);
        assert_eq!(run.stop(3, true), Stop::Again(1));
        run.made(0);
        assert_eq!(run.stop(3, true), Stop::Again(1));
        run.show();
        assert_eq!(run.stop(3, true), Stop::Again(1));
        // the next start (one tried): the second crashes too, started again, two tried
        assert_eq!(trying(3, 1).stop(3, true), Stop::Again(2));
        // the last crashes: each has been tried, so it says so instead of going round
        assert_eq!(trying(3, 2).stop(3, true), Stop::SayAllTried);
        // on Linux or a Mac alike
        assert_eq!(trying(2, 0).stop(2, false), Stop::Again(1));
        assert_eq!(trying(2, 1).stop(2, false), Stop::SayAllTried);
        // a backend failing with an error in the same start counts as tried
        let mut run = trying(3, 0);
        run.try_backend(1);
        assert_eq!(run.stop(3, true), Stop::Again(2));
    }

    #[test]
    fn a_crash_as_a_canvas_first_draws_starts_the_app_again_too() {
        let mut run = started_on("", true);
        run.tried = 1;
        assert!(run.open_canvas());
        assert_eq!(run.stop(2, true), Stop::Again(1));
        assert_eq!(run.stop(2, false), Stop::Again(1));
        // on the last backend left: said
        run.tried = 2;
        assert_eq!(run.stop(2, true), Stop::SayAllTried);
    }

    #[test]
    fn a_crash_once_started_is_said_as_before() {
        // in the gallery, the backend's try over, before any canvas: on Windows the next start
        // takes the next backend, so it says so; elsewhere it keeps it
        let mut run = started_on("", true);
        run.tried = 1;
        assert_eq!(run.stop(2, true), Stop::SayAnother);
        assert_eq!(run.stop(2, false), Stop::Say);
        // after a canvas has drawn
        run.open_canvas();
        run.canvas_frame(Some(true));
        assert_eq!(run.stop(2, true), Stop::SayAnother);
        assert_eq!(run.stop(2, false), Stop::Say);
        // on a backend a canvas has drawn on before, a canvas opening isn't a start's
        let mut run = started_on("0 ended drew", true);
        run.tried = 1;
        assert!(!run.open_canvas());
        assert_eq!(run.stop(2, false), Stop::Say);
        // ending as it should
        run.end();
        assert_eq!(run.stop(2, true), Stop::Say);
    }

    #[test]
    fn a_process_that_ends_with_no_word_moves_the_next_start_on_as_a_crash_does() {
        // nothing runs as the process goes (a driver's own abort, a stack overflow): what counts
        // is what the record already says
        for ends_told in [false, true] {
            let mut run = trying(2, 0);
            assert_eq!(next_start(&left(&run), &[0, 1], ends_told), 1);
            run.made(0);
            run.show();
            assert_eq!(next_start(&left(&run), &[0, 1], ends_told), 1);
        }
        // once started, in the gallery or a canvas: on Windows
        assert_eq!(next_start(&left(&started_on("", true)), &[0, 1], true), 1);
    }

    #[test]
    fn a_backend_losing_its_device_as_it_starts_stays_tried_however_the_app_ends() {
        let mut run = trying(2, 0);
        run.made(0);
        run.show();
        assert_eq!(run.stop(2, true), Stop::Again(1));
        // as `device_lost` marks it; the app then ends as it should, to start on the next
        run.prepare(false);
        run.end();
        assert_eq!(next_start(&left(&run), &[0, 1], true), 1);
    }

    #[test]
    fn with_one_backend_or_none_tried_yet_a_crash_is_only_said() {
        // one backend (named by WGPU_BACKEND): nothing to go on to
        assert_eq!(trying(1, 0).stop(1, true), Stop::Say);
        // before any backend is tried
        let (run, _) = Run::after("", &[0, 1], true);
        assert_eq!(run.stop(2, true), Stop::Say);
    }

    #[test]
    fn the_start_s_watch_says_what_it_waits_for_until_the_start_is_over() {
        use super::Awaited;
        let (mut run, _) = Run::after("", &[0, 1], true);
        assert_eq!(run.awaited(), None);
        // a backend being set up, then the next after it failed with an error
        run.try_backend(0);
        assert_eq!(run.awaited(), Some(Awaited::Backend(0)));
        run.try_backend(1);
        assert_eq!(run.awaited(), Some(Awaited::Backend(1)));
        // its device made: the first frame and the pipelines, then the one left
        run.made(1);
        assert_eq!(run.awaited(), Some(Awaited::FrameAndPipelines));
        run.show();
        assert_eq!(run.awaited(), Some(Awaited::Pipelines));
        run.prepare(true);
        assert_eq!(run.awaited(), None);
        // the pipelines made before the first frame
        let mut run = trying(2, 0);
        run.made(0);
        run.prepare(true);
        assert_eq!(run.awaited(), Some(Awaited::Frame));
        // pipelines that failed (the app starts again, or the next start takes the next), or the
        // app ending: nothing more to wait for
        let mut run = trying(2, 0);
        run.made(0);
        run.prepare(false);
        assert_eq!(run.awaited(), None);
        let mut run = trying(2, 0);
        run.end();
        assert_eq!(run.awaited(), None);
    }

    /// Test builds of one version, one after another (as testers install them), the first crashing
    /// in the tablet's driver as WinTab starts: WinTab stays off in the later starts of that build
    /// alone, and each later build tries it again. Named by the version alone, as they were, it
    /// stayed off in every later build of the number, installed again or not, the pen without
    /// pressure where Windows Ink is off.
    #[test]
    fn a_driver_crash_leaves_wintab_off_in_that_build_alone_not_in_later_builds_of_its_version() {
        // (build, a start in it crashes in the driver)
        let installed = [(0, true), (0, false), (0, false), (1, false), (2, false), (2, false), (3, false)];
        let on_per_start = |name: &dyn Fn(usize) -> String| {
            let mut saved = String::new();
            installed
                .iter()
                .map(|&(build, crashes)| {
                    let name = name(build);
                    let on = !wintab_off(&saved, &name);
                    if on {
                        saved = wintab_record(if crashes { "crashed" } else { "made" }, &name);
                    }
                    on
                })
                .collect::<Vec<bool>>()
        };
        let commits = ["50ea50bfa", "c19a87913", "ab8255d5f", "544f254a1"];
        let exe = |b: usize| Some((31_457_280 + b as u64 * 512, 1_764_547_200 + b as u64 * 3600));
        let by_commit = on_per_start(&|b| build_name("0.0.8-beta", commits[b], exe(b)));
        let by_exe = on_per_start(&|b| build_name("0.0.8-beta", "unknown", exe(b)));
        let by_version = on_per_start(&|_| build_name("0.0.8-beta", "unknown", None));
        let count = |on: &[bool]| on.iter().skip(1).filter(|&&on| on).count();
        println!(
            "after a driver crash in the first of 4 builds, WinTab on in {} of 6 later starts (named by commit), \
             {} of 6 (by .exe), {} of 6 (by version alone)",
            count(&by_commit),
            count(&by_exe),
            count(&by_version)
        );
        assert_eq!(by_commit, [true, false, false, true, true, true, true]);
        assert_eq!(by_exe, by_commit);
        assert_eq!(by_version, [true, false, false, false, false, false, false]);
        assert_eq!(build_name("0.0.8-beta", "ab8255d5f", exe(0)), "0.0.8-beta+ab8255d5f");
        assert_eq!(build_name("0.0.8-beta", "unknown", exe(0)), "0.0.8-beta+31457280.1764547200");
        assert_eq!(build_name("0.0.8-beta", "", None), "0.0.8-beta");
        // a record an earlier build left, named by its version alone, leaves WinTab on now
        assert!(!wintab_off("trying 0.0.8-beta", &build_name("0.0.8-beta", "ab8255d5f", None)));
    }

    #[test]
    fn a_run_that_died_in_the_tablet_drivers_wintab_leaves_it_off_until_another_version() {
        let version = "0.0.7-beta";
        // the run before died as WinTab started, or in the driver's file: off
        assert!(wintab_off(&wintab_record("trying", version), version));
        assert!(wintab_off(&wintab_record("crashed", version), version));
        assert!(wintab_off("crashed 0.0.7-beta\r\n", version), "as another editor saves it");
        // started, and the run went on: on
        assert!(!wintab_off(&wintab_record("made", version), version));
        // a later version tries it again
        assert!(!wintab_off("crashed 0.0.7-beta", "0.0.8-beta"));
        assert!(!wintab_off("trying 0.0.7-beta", "0.0.7"));
        // no record, or one that can't be read: on
        for saved in ["", "crashed", "trying 0.0.7-beta drew", "off 0.0.7-beta", "0 trying"] {
            assert!(!wintab_off(saved, version), "{saved:?}");
        }
    }

    #[test]
    fn a_crash_in_the_tablets_driver_says_so_and_what_the_next_start_does() {
        let text = stopped_text("it crashed in wintab32.dll (exception 0xC0000005)", Stop::Tablet);
        assert!(text.starts_with("ProCraft stopped: it crashed in wintab32.dll (exception 0xC0000005).\n\n"), "{text}");
        assert!(text.contains("tablet's driver") && text.contains("Windows Ink"), "{text}");
        assert!(!text.contains("graphics backend"), "{text}");
    }
}
