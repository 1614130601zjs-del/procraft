//! The compiler: wasmtime with Cranelift, set up to give what the interpreter gives (the same
//! features, NaNs canonical, fuel in the interpreter's steps), its compiled modules kept on disk.
//! A long call's time and cancelling are looked at on a clock that ticks only while one runs.

use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::{
    Budget, Config, Cut, Error, ErrorKind, ExportType, Extern, ImportType, Memory, StoreLimits, WasmParams, WasmResults,
};

/// How the compiler's fuel compares with the interpreter's steps: a step of the interpreter's is
/// this many of the compiler's. The compiler counts about 0.9 of the interpreter's steps for the
/// same loops and calls (`fuel_is_spent_alike` in the tests: 9.0 million against 10.0); twice
/// that lets through at least what the interpreter's caps do, so a plugin is never stopped on the
/// compiler where it runs on the iPad, and what never ends is still stopped.
pub(crate) const FUEL_SCALE: u64 = 2;

/// How often a long call's clock ticks.
const TICK: Duration = Duration::from_millis(5);
/// How long a long call runs before its time is looked at. The interpreter looks at it only
/// between slices of its fuel (a hundred million steps and more, a second or so), so a short call
/// past its time (a busy device, time spent before it) runs to its end there; here too. What never
/// ends is still stopped, by its fuel or a second past its time.
const LEAST_RUN: Duration = Duration::from_secs(1);

/// The compiler of one [`Config`], made once and shared.
pub(crate) struct Compiler {
    engine: wasmtime::Engine,
    ticker: Arc<Ticker>,
    /// The modules compiled lately, by their bytes: a plugin started again, or a second instance
    /// of its code (a door's, an import's), isn't checked or compiled again.
    compiled: Mutex<Vec<Compiled>>,
}

/// A module compiled: its bytes, what it imports and exports (as the interpreter read them), and
/// the compiler's module.
#[derive(Clone)]
pub(crate) struct Compiled {
    pub(crate) bytes: Arc<[u8]>,
    pub(crate) imports: Arc<Vec<ImportType>>,
    pub(crate) exports: Arc<Vec<ExportType>>,
    pub(crate) module: wasmtime::Module,
}

/// How many compiled modules are kept in memory (the most recently used).
const MOST_COMPILED: usize = 32;

/// The compilers made, by their config (none where one couldn't start).
type Made = OnceLock<Mutex<Vec<(Config, Option<Arc<Compiler>>)>>>;

static MADE: Made = OnceLock::new();

impl Compiler {
    /// The compiler for `config`, if it can start here.
    pub(crate) fn shared(config: &Config) -> Option<Arc<Compiler>> {
        super::once_per_config(&MADE, config, || Some(Compiler::start(config))).flatten()
    }

    fn start(config: &Config) -> Option<Arc<Compiler>> {
        let mut c = wasmtime::Config::new();
        c.consume_fuel(config.fuel)
            .epoch_interruption(true)
            // a frame a step of the interpreter's depth, as a stack of the native thread's
            .max_wasm_stack((config.max_recursion_depth * 1024).clamp(64 << 10, 1 << 20))
            .cranelift_nan_canonicalization(true)
            .wasm_simd(false)
            .wasm_relaxed_simd(false)
            .wasm_memory64(false)
            .wasm_custom_page_sizes(false)
            .wasm_wide_arithmetic(false)
            .wasm_stack_switching(false)
            .wasm_gc(false)
            .wasm_multi_memory(true)
            .wasm_multi_value(true)
            .wasm_bulk_memory(true)
            .wasm_tail_call(true)
            .wasm_extended_const(true);
        if cfg!(target_os = "android") {
            // the app's runtime has signal handlers of its own: bounds are checked in the code
            c.signals_based_traps(false).memory_reservation(0).memory_guard_size(0);
        }
        if let Some(dir) = super::cache_dir() {
            let mut cache = wasmtime::CacheConfig::new();
            cache.with_directory(dir.join("compiled"));
            match wasmtime::Cache::new(cache) {
                Ok(cache) => {
                    c.cache(Some(cache));
                }
                Err(e) => log::warn!("plugins' compiled code isn't kept: {e}"),
            }
        }
        let engine = match wasmtime::Engine::new(&c) {
            Ok(engine) => engine,
            Err(e) => {
                log::warn!("the compiler can't start here, plugins run on the interpreter: {e}");
                return None;
            }
        };
        let ticker = Arc::new(Ticker {
            engine: engine.clone(),
            running: Mutex::new(0),
            wake: Condvar::new(),
            thread: OnceLock::new(),
        });
        Some(Arc::new(Compiler { engine, ticker, compiled: Mutex::new(Vec::new()) }))
    }

    pub(crate) fn module(&self, bytes: &[u8]) -> Result<wasmtime::Module, Error> {
        wasmtime::Module::new(&self.engine, bytes).map_err(|e| Error::new(ErrorKind::Invalid, e.to_string()))
    }

    /// The module of exactly `bytes`, if it was compiled lately.
    pub(crate) fn cached(&self, bytes: &[u8]) -> Option<Compiled> {
        let mut list = self.compiled.lock().unwrap_or_else(|e| e.into_inner());
        let at = list.iter().position(|c| *c.bytes == *bytes)?;
        let found = list.remove(at);
        list.push(found.clone());
        Some(found)
    }

    /// `compiled` kept, the one used longest ago going past [`MOST_COMPILED`].
    pub(crate) fn keep(&self, compiled: Compiled) {
        let mut list = self.compiled.lock().unwrap_or_else(|e| e.into_inner());
        if list.len() >= MOST_COMPILED {
            list.remove(0);
        }
        list.push(compiled);
    }

    pub(crate) fn store<T: Send + 'static>(&self, data: T, limits: StoreLimits) -> wasmtime::Store<Held<T>> {
        let held = Held {
            data,
            limiter: Limiter { limits, hit: false },
            long: None,
            ticker: Arc::clone(&self.ticker),
            exports: Arc::new(Vec::new()),
            memories: Vec::new(),
        };
        let mut store = wasmtime::Store::new(&self.engine, held);
        store.limiter(|held| &mut held.limiter);
        store.set_epoch_deadline(1);
        store.epoch_deadline_callback(|state| {
            let held = state.data();
            if let Some(long) = &held.long {
                if (long.cancelled)(&held.data) {
                    return Err(wasmtime::Error::new(Ended(Cut::Cancelled)));
                }
                let now = Instant::now();
                if now >= long.until + (long.later)(&held.data) && now >= long.started + LEAST_RUN {
                    return Err(wasmtime::Error::new(Ended(Cut::TooSlow)));
                }
            }
            Ok(wasmtime::UpdateDeadline::Continue(1))
        });
        store
    }

    pub(crate) fn linker<T: 'static>(&self) -> wasmtime::Linker<Held<T>> {
        wasmtime::Linker::new(&self.engine)
    }
}

/// What a store of the compiler holds: the app's data, its limits, and the long call running.
pub struct Held<T> {
    data: T,
    limiter: Limiter,
    long: Option<Long<T>>,
    ticker: Arc<Ticker>,
    /// What its instance exports, and its memories by name, as it was set up: what a host function
    /// looks up through its caller.
    exports: Arc<Vec<ExportType>>,
    memories: Vec<(String, wasmtime::Memory)>,
}

impl<T> Held<T> {
    /// The calling instance's export `name`.
    pub(crate) fn export(&self, name: &str) -> Option<Extern> {
        if let Some((_, memory)) = self.memories.iter().find(|(n, _)| n == name) {
            return Some(Extern::Memory(Memory::Compiler(*memory)));
        }
        let export = self.exports.iter().find(|e| e.name() == name)?;
        Some(if export.ty().func().is_some() { Extern::Func } else { Extern::Other })
    }

    pub(crate) fn data(&self) -> &T {
        &self.data
    }

    pub(crate) fn data_mut(&mut self) -> &mut T {
        &mut self.data
    }
}

/// A long call's end, what puts it off, and what says it was cancelled.
struct Long<T> {
    until: Instant,
    later: fn(&T) -> Duration,
    cancelled: fn(&T) -> bool,
    started: Instant,
}

/// A long call cut short, as the clock found it.
#[derive(Debug)]
struct Ended(Cut);

impl std::fmt::Display for Ended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "a long call cut short: {:?}", self.0)
    }
}

impl std::error::Error for Ended {}

/// A memory or table grown past its cap.
#[derive(Debug)]
struct OverCap;

impl std::fmt::Display for OverCap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("grown past its cap")
    }
}

impl std::error::Error for OverCap {}

/// The caps of a store, as the interpreter's limits hold them.
struct Limiter {
    limits: StoreLimits,
    hit: bool,
}

impl Limiter {
    fn grows(&mut self, desired: usize, most: Option<usize>) -> wasmtime::Result<bool> {
        if most.is_none_or(|most| desired <= most) {
            return Ok(true);
        }
        self.hit = true;
        if self.limits.trap_on_grow_failure { Err(wasmtime::Error::new(OverCap)) } else { Ok(false) }
    }
}

impl wasmtime::ResourceLimiter for Limiter {
    fn memory_growing(&mut self, _: usize, desired: usize, _: Option<usize>) -> wasmtime::Result<bool> {
        let most = self.limits.memory_size;
        self.grows(desired, most)
    }

    fn table_growing(&mut self, _: usize, desired: usize, _: Option<usize>) -> wasmtime::Result<bool> {
        let most = self.limits.table_elements;
        self.grows(desired, most)
    }

    fn instances(&self) -> usize {
        self.limits.instances
    }

    fn tables(&self) -> usize {
        self.limits.tables
    }

    fn memories(&self) -> usize {
        self.limits.memories
    }
}

/// The clock long calls are cut short by: it ticks while any runs, and sleeps otherwise.
struct Ticker {
    engine: wasmtime::Engine,
    running: Mutex<usize>,
    wake: Condvar,
    thread: OnceLock<()>,
}

/// A long call's hold on the clock.
struct Ticking(Arc<Ticker>);

impl Ticker {
    fn start(self: &Arc<Self>) -> Ticking {
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        *running += 1;
        drop(running);
        // the clock's thread, made with the first long call
        self.thread.get_or_init(|| {
            let ticker = Arc::clone(self);
            let spawned = std::thread::Builder::new().name("plugin-clock".into()).spawn(move || ticker.run());
            if let Err(e) = spawned {
                log::warn!("plugins' long calls have no clock: {e}");
            }
        });
        self.wake.notify_all();
        Ticking(Arc::clone(self))
    }

    fn run(&self) {
        loop {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            while *running == 0 {
                running = self.wake.wait(running).unwrap_or_else(|e| e.into_inner());
            }
            drop(running);
            std::thread::sleep(TICK);
            self.engine.increment_epoch();
        }
    }
}

impl Drop for Ticking {
    fn drop(&mut self) {
        let mut running = self.0.running.lock().unwrap_or_else(|e| e.into_inner());
        *running = running.saturating_sub(1);
    }
}

/// `error` as the interpreter's would read.
pub(crate) fn error_of(error: &wasmtime::Error) -> Error {
    let kind = if let Some(trap) = error.downcast_ref::<wasmtime::Trap>() {
        match trap {
            wasmtime::Trap::OutOfFuel => ErrorKind::OutOfFuel,
            wasmtime::Trap::Interrupt => ErrorKind::OutOfTime,
            _ => ErrorKind::Trap,
        }
    } else if let Some(Ended(cut)) = error.downcast_ref::<Ended>() {
        match cut {
            Cut::TooSlow => ErrorKind::OutOfTime,
            Cut::Cancelled => ErrorKind::Cancelled,
        }
    } else if error.downcast_ref::<OverCap>().is_some() {
        ErrorKind::Memory
    } else {
        ErrorKind::Other
    };
    Error::new(kind, format!("{error:#}"))
}

pub(crate) fn set_fuel<T>(store: &mut wasmtime::Store<Held<T>>, fuel: u64) -> Result<(), Error> {
    store.set_fuel(fuel.saturating_mul(FUEL_SCALE)).map_err(|e| error_of(&e))
}

pub(crate) fn get_fuel<T>(store: &wasmtime::Store<Held<T>>) -> Result<u64, Error> {
    store.get_fuel().map(|fuel| fuel / FUEL_SCALE).map_err(|e| error_of(&e))
}

pub(crate) fn instantiate<T>(
    linker: &wasmtime::Linker<Held<T>>,
    store: &mut wasmtime::Store<Held<T>>,
    module: &wasmtime::Module,
    exports: &Arc<Vec<ExportType>>,
) -> Result<wasmtime::Instance, Error> {
    store.data_mut().limiter.hit = false;
    let instance = linker.instantiate(&mut *store, module).map_err(|e| {
        let error = error_of(&e);
        match error.kind() {
            // what it needs isn't there, or its memory or tables start past the caps
            ErrorKind::Other => Error::new(ErrorKind::Instantiation, error.message),
            ErrorKind::Memory if !store.data().limiter.limits.trap_on_grow_failure => {
                Error::new(ErrorKind::Instantiation, error.message)
            }
            _ => error,
        }
    })?;
    let memories = exports
        .iter()
        .filter(|e| e.ty().memory().is_some())
        .filter_map(|e| Some((e.name().to_owned(), instance.get_memory(&mut *store, e.name())?)))
        .collect();
    let held = store.data_mut();
    held.memories = memories;
    held.exports = Arc::clone(exports);
    Ok(instance)
}

pub(crate) fn call<P: WasmParams, R: WasmResults, T>(
    func: &wasmtime::TypedFunc<P, R>,
    store: &mut wasmtime::Store<Held<T>>,
    params: P,
) -> Result<R, Error> {
    store.data_mut().limiter.hit = false;
    func.call(&mut *store, params).map_err(|e| {
        let error = error_of(&e);
        // a cap passed with growing failing quietly is no error; one trapping, the module's
        if error.kind() == ErrorKind::Other && store.data().limiter.hit {
            Error::new(ErrorKind::Memory, error.message)
        } else {
            error
        }
    })
}

/// A long call: all the fuel it has left at once, its time and cancelling looked at as the clock
/// ticks.
pub(crate) fn call_sliced<P: WasmParams, R: WasmResults, T>(
    func: &wasmtime::TypedFunc<P, R>,
    store: &mut wasmtime::Store<Held<T>>,
    params: P,
    budget: Budget<'_, T>,
) -> Result<R, Error> {
    let Budget { left, slice: _, until, later, cancelled } = budget;
    set_fuel(store, *left)?;
    store.data_mut().long = Some(Long { until, later, cancelled, started: Instant::now() });
    let ticking = store.data().ticker.start();
    store.set_epoch_deadline(1);
    let result = call(func, store, params);
    drop(ticking);
    store.data_mut().long = None;
    *left = get_fuel(store).unwrap_or(0);
    result.map_err(|e| match e.kind() {
        // all it had left spent: as the interpreter says it
        ErrorKind::OutOfFuel => Error::new(ErrorKind::OutOfTime, e.message),
        _ => e,
    })
}
