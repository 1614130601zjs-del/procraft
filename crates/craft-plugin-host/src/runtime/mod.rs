//! The engines plugins' WebAssembly runs on, behind one interface: an interpreter (wasmi) that runs
//! everywhere, and where it is built in and can start, a compiler (wasmtime with Cranelift) that
//! runs the same modules near the speed of the app's own code.
//!
//! The same file gives the same results on either:
//! - every module is checked by the interpreter, whichever runs it, so a file runs on the iPad
//!   exactly where it runs on a desktop; a module the compiler can't take runs on the interpreter;
//! - the same WebAssembly features (no SIMD, no 64-bit memories, NaNs made canonical);
//! - the same caps: memory, tables, how deep calls go (in steps of the interpreter's, on the
//!   compiler a stack of that many frames), and fuel per call; a long call is cut short by its time
//!   and by being cancelled, looked at between slices of fuel (interpreter) or on a clock
//!   (compiler).
//!
//! The interface follows wasmi's, which wasmtime's is close to: [`Engine`], [`Module`], [`Store`],
//! [`Linker`] (host functions are plain closures taking a [`Caller`]), [`Instance`], [`TypedFunc`],
//! [`Memory`]. What differs: a store is given its limits as it is made, a store and a linker are
//! made from the module's engine ([`Module::engine`]), and a long call is [`TypedFunc::call_sliced`].

#[cfg(craft_jit)]
mod compiler;

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

/// Which engine runs a module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EngineKind {
    /// wasmi: everywhere, the iPad included.
    Interpreter,
    /// wasmtime with Cranelift, where it is built in: 64-bit Android, Windows, Linux and macOS.
    Compiler,
}

/// Whether the compiler is built into this app on this device.
pub const fn compiler_built_in() -> bool {
    cfg!(craft_jit)
}

/// The engine new modules go to: 0 not yet decided, 1 the interpreter, 2 the compiler.
static PREFERRED: AtomicU8 = AtomicU8::new(0);

/// The engine new modules go to: the compiler where it is built in, unless `CRAFT_PLUGIN_ENGINE`
/// says `interpreter` or [`prefer`] said otherwise.
pub fn preferred() -> EngineKind {
    match PREFERRED.load(Ordering::Relaxed) {
        1 => EngineKind::Interpreter,
        2 => EngineKind::Compiler,
        _ => {
            let asked = std::env::var("CRAFT_PLUGIN_ENGINE").unwrap_or_default();
            let kind = if compiler_built_in() && asked.trim() != "interpreter" {
                EngineKind::Compiler
            } else {
                EngineKind::Interpreter
            };
            prefer(kind);
            kind
        }
    }
}

/// New modules go to `kind` from now on (the compiler only where it is built in). Modules made
/// already stay where they are.
pub fn prefer(kind: EngineKind) {
    let kind = if compiler_built_in() { kind } else { EngineKind::Interpreter };
    PREFERRED.store(if kind == EngineKind::Compiler { 2 } else { 1 }, Ordering::Relaxed);
}

/// Where the compiler keeps what it compiled, by each module's hash and its own version, so a
/// plugin is compiled once, not at every start. Set before the first module is compiled (later,
/// it is passed over); without it nothing is kept.
pub fn set_cache_dir(dir: std::path::PathBuf) {
    let _ = CACHE_DIR.set(dir);
}

static CACHE_DIR: OnceLock<std::path::PathBuf> = OnceLock::new();

#[cfg(craft_jit)]
pub(crate) fn cache_dir() -> Option<&'static std::path::Path> {
    CACHE_DIR.get().map(std::path::PathBuf::as_path)
}

/// A value's type, as a module's imports and exports give them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValType {
    I32,
    I64,
    F32,
    F64,
    V128,
    FuncRef,
    ExternRef,
}

impl ValType {
    fn of_wasmi(ty: &wasmi::ValType) -> ValType {
        match ty {
            wasmi::ValType::I32 => ValType::I32,
            wasmi::ValType::I64 => ValType::I64,
            wasmi::ValType::F32 => ValType::F32,
            wasmi::ValType::F64 => ValType::F64,
            wasmi::ValType::V128 => ValType::V128,
            wasmi::ValType::FuncRef => ValType::FuncRef,
            wasmi::ValType::ExternRef => ValType::ExternRef,
        }
    }
}

/// A function's type: what it takes and what it gives back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuncType {
    params: Vec<ValType>,
    results: Vec<ValType>,
}

impl FuncType {
    pub fn params(&self) -> &[ValType] {
        &self.params
    }

    pub fn results(&self) -> &[ValType] {
        &self.results
    }
}

/// What an import or export is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternType {
    Func(FuncType),
    Memory,
    Table,
    Global,
}

impl ExternType {
    pub fn func(&self) -> Option<&FuncType> {
        match self {
            ExternType::Func(f) => Some(f),
            _ => None,
        }
    }

    pub fn memory(&self) -> Option<()> {
        matches!(self, ExternType::Memory).then_some(())
    }

    fn of_wasmi(ty: &wasmi::ExternType) -> ExternType {
        match ty {
            wasmi::ExternType::Func(f) => ExternType::Func(FuncType {
                params: f.params().iter().map(ValType::of_wasmi).collect(),
                results: f.results().iter().map(ValType::of_wasmi).collect(),
            }),
            wasmi::ExternType::Memory(_) => ExternType::Memory,
            wasmi::ExternType::Table(_) => ExternType::Table,
            wasmi::ExternType::Global(_) => ExternType::Global,
        }
    }
}

/// An export of a module: its name and type.
#[derive(Clone, Debug)]
pub struct ExportType {
    name: String,
    ty: ExternType,
}

impl ExportType {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn ty(&self) -> &ExternType {
        &self.ty
    }
}

/// An import of a module: the module and name it is imported by, and its type.
#[derive(Clone, Debug)]
pub struct ImportType {
    module: String,
    name: String,
    ty: ExternType,
}

impl ImportType {
    pub fn module(&self) -> &str {
        &self.module
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn ty(&self) -> &ExternType {
        &self.ty
    }
}

/// What went wrong, as plugins' caps tell it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// It spent the fuel it was given.
    OutOfFuel,
    /// A long call ran past its time.
    OutOfTime,
    /// A long call was cancelled.
    Cancelled,
    /// It asked for more memory or table than its caps allow.
    Memory,
    /// It couldn't be set up: what it needs isn't there, or more than its caps from the start.
    Instantiation,
    /// It trapped: out of bounds, unreachable, divided by zero, too deep, and so on.
    Trap,
    /// The module isn't valid, or isn't one an engine takes.
    Invalid,
    /// Something else: an export it lacks, of another type, an engine's own failure.
    Other,
}

/// An error of an engine, its kind and its words.
#[derive(Clone, Debug)]
pub struct Error {
    kind: ErrorKind,
    message: String,
}

impl Error {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Error {
        Error { kind, message: message.into() }
    }

    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    fn of_wasmi(error: &wasmi::Error) -> Error {
        use wasmi::TrapCode;
        let kind = match (error.as_trap_code(), error.kind()) {
            (Some(TrapCode::OutOfFuel), _) => ErrorKind::OutOfFuel,
            (Some(TrapCode::GrowthOperationLimited), _) => ErrorKind::Memory,
            (Some(_), _) => ErrorKind::Trap,
            (None, wasmi::errors::ErrorKind::Instantiation(_)) => ErrorKind::Instantiation,
            (
                None,
                wasmi::errors::ErrorKind::Read(_)
                | wasmi::errors::ErrorKind::Wasm(_)
                | wasmi::errors::ErrorKind::Translation(_)
                | wasmi::errors::ErrorKind::UserLimits(_)
                | wasmi::errors::ErrorKind::ImplementationLimits(_),
            ) => ErrorKind::Invalid,
            _ => ErrorKind::Other,
        };
        Error { kind, message: error.to_string() }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}

impl std::error::Error for Error {}

/// How an engine is set up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Config {
    fuel: bool,
    max_recursion_depth: usize,
    kind: Option<EngineKind>,
}

impl Default for Config {
    fn default() -> Config {
        Config { fuel: false, max_recursion_depth: 1024, kind: None }
    }
}

impl Config {
    /// Whether calls spend fuel ([`Store::set_fuel`]).
    pub fn consume_fuel(&mut self, on: bool) -> &mut Config {
        self.fuel = on;
        self
    }

    /// How many calls deep a module may go.
    pub fn set_max_recursion_depth(&mut self, depth: usize) -> &mut Config {
        self.max_recursion_depth = depth;
        self
    }

    /// This engine, rather than [`preferred`]'s.
    pub fn engine(&mut self, kind: EngineKind) -> &mut Config {
        self.kind = Some(kind);
        self
    }

    fn interpreter(&self) -> wasmi::Engine {
        let mut config = wasmi::Config::default();
        config
            .consume_fuel(self.fuel)
            .enforced_limits(wasmi::EnforcedLimits::strict())
            .set_max_recursion_depth(self.max_recursion_depth);
        wasmi::Engine::new(&config)
    }
}

/// An engine, as a [`Config`] sets it up.
#[derive(Clone)]
pub struct Engine {
    config: Config,
    /// The interpreter, which checks every module and runs those the compiler doesn't.
    interpreter: wasmi::Engine,
    #[cfg(craft_jit)]
    compiler: Option<Arc<compiler::Compiler>>,
}

impl Engine {
    pub fn new(config: &Config) -> Engine {
        let kind = config.kind.unwrap_or_else(preferred);
        #[cfg(craft_jit)]
        let compiler = (kind == EngineKind::Compiler).then(|| compiler::Compiler::shared(config)).flatten();
        #[cfg(not(craft_jit))]
        let _ = kind;
        Engine {
            config: *config,
            interpreter: config.interpreter(),
            #[cfg(craft_jit)]
            compiler,
        }
    }

    /// The engine the modules it makes run on (the compiler only if it started).
    pub fn kind(&self) -> EngineKind {
        #[cfg(craft_jit)]
        if self.compiler.is_some() {
            return EngineKind::Compiler;
        }
        EngineKind::Interpreter
    }

    /// The same engine, but running modules on the interpreter.
    fn interpreting(&self) -> Engine {
        Engine {
            config: self.config,
            interpreter: self.interpreter.clone(),
            #[cfg(craft_jit)]
            compiler: None,
        }
    }
}

impl Default for Engine {
    fn default() -> Engine {
        Engine::new(&Config::default())
    }
}

/// A module, checked by the interpreter and made ready to run on its engine.
#[derive(Clone)]
pub struct Module {
    engine: Engine,
    imports: Arc<Vec<ImportType>>,
    exports: Arc<Vec<ExportType>>,
    inner: ModuleInner,
}

#[derive(Clone)]
enum ModuleInner {
    Interpreter(wasmi::Module),
    #[cfg(craft_jit)]
    Compiler(wasmtime::Module),
}

impl Module {
    /// `bytes` as a module on `engine`. The interpreter checks it whichever engine runs it; one the
    /// compiler can't take runs on the interpreter.
    pub fn new(engine: &Engine, bytes: &[u8]) -> Result<Module, Error> {
        // one compiled lately: checked then, and compiled
        #[cfg(craft_jit)]
        if let Some(found) = engine.compiler.as_ref().and_then(|c| c.cached(bytes)) {
            let (imports, exports) = (found.imports, found.exports);
            return Ok(Module { engine: engine.clone(), imports, exports, inner: ModuleInner::Compiler(found.module) });
        }
        let checked = wasmi::Module::new(&engine.interpreter, bytes).map_err(|e| {
            // (not a module: refused at once when asked again, never compiled)
            #[cfg(craft_jit)]
            if let Some(compiler) = &engine.compiler {
                compiler.refuse(bytes);
            }
            Error::of_wasmi(&e)
        })?;
        let imports = checked
            .imports()
            .map(|i| ImportType {
                module: i.module().to_owned(),
                name: i.name().to_owned(),
                ty: ExternType::of_wasmi(i.ty()),
            })
            .collect();
        let exports = checked
            .exports()
            .map(|e| ExportType { name: e.name().to_owned(), ty: ExternType::of_wasmi(e.ty()) })
            .collect();
        let (imports, exports) = (Arc::new(imports), Arc::new(exports));
        #[cfg(craft_jit)]
        if let Some(compiler) = engine.compiler.as_ref().filter(|c| !c.refuses(bytes)) {
            match compiler.module(bytes) {
                Ok(module) => {
                    compiler.keep(compiler::Compiled {
                        bytes: Arc::from(bytes),
                        imports: Arc::clone(&imports),
                        exports: Arc::clone(&exports),
                        module: module.clone(),
                    });
                    return Ok(Module {
                        engine: engine.clone(),
                        imports,
                        exports,
                        inner: ModuleInner::Compiler(module),
                    });
                }
                Err(e) => {
                    log::warn!("a plugin's module runs on the interpreter: the compiler took it not ({e})");
                    compiler.refuse(bytes);
                }
            }
        }
        Ok(Module { engine: engine.interpreting(), imports, exports, inner: ModuleInner::Interpreter(checked) })
    }

    /// Whether `bytes` is made a module on `engine` at once, nothing compiled: on the interpreter
    /// (which translates a function as it first runs), compiled lately, or found before not to
    /// compile. One that isn't takes from a tenth of a second to a second to compile (less from
    /// the disk's copy): [`warm`] it on a thread of its own first, never where the app's interface
    /// waits on it.
    pub fn ready(engine: &Engine, bytes: &[u8]) -> bool {
        #[cfg(craft_jit)]
        if let Some(compiler) = &engine.compiler {
            return compiler.knows(bytes);
        }
        let _ = (engine, bytes);
        true
    }

    /// The engine it runs on: the one its store and linker are made from.
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn imports(&self) -> impl Iterator<Item = &ImportType> {
        self.imports.iter()
    }

    pub fn exports(&self) -> impl Iterator<Item = &ExportType> {
        self.exports.iter()
    }
}

/// What waits to be made a module off the app's threads: each module's engine and bytes, and what
/// is done once it is made. One module at a time, in the order asked.
struct Warming {
    waiting: std::collections::VecDeque<Waiting>,
    /// Whether the thread they are made on is running.
    working: bool,
}

/// A module waiting to be made: its engine and bytes, and what is done once it is.
struct Waiting {
    engine: Engine,
    bytes: Arc<[u8]>,
    then: Vec<Box<dyn FnOnce() + Send>>,
}

static WARMING: std::sync::Mutex<Warming> =
    std::sync::Mutex::new(Warming { waiting: std::collections::VecDeque::new(), working: false });

std::thread_local! {
    /// Whether this is the thread [`warm`] makes modules on.
    // (already const: clippy 1.99 asks for it again when built for Android)
    #[allow(clippy::missing_const_for_thread_local)]
    static WARMING_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `bytes` made a module on `engine` on a thread of its own, so that [`Module::new`] takes it at
/// once after ([`Module::ready`]); then `done` called on that thread, whatever came of it (a module
/// the compiler refuses, or that is none, is made at once after too). Modules are made one at a
/// time, in the order asked; bytes asked for again while they wait are made once. False if that
/// thread couldn't start: nothing is made or done.
pub fn warm(engine: &Engine, bytes: Arc<[u8]>, done: impl FnOnce() + Send + 'static) -> bool {
    let mut warming = WARMING.lock().unwrap_or_else(|e| e.into_inner());
    let done: Box<dyn FnOnce() + Send> = Box::new(done);
    let same =
        |w: &&mut Waiting| w.engine.config == engine.config && w.engine.kind() == engine.kind() && *w.bytes == *bytes;
    if let Some(waiting) = warming.waiting.iter_mut().find(same) {
        waiting.then.push(done);
        return true;
    }
    warming.waiting.push_back(Waiting { engine: engine.clone(), bytes, then: vec![done] });
    if warming.working {
        return true;
    }
    let spawned = std::thread::Builder::new().name("plugin-compiler".into()).spawn(warm_each);
    match spawned {
        Ok(_) => {
            warming.working = true;
            true
        }
        Err(e) => {
            log::warn!("plugins' code can't be compiled aside: {e}");
            warming.waiting.clear();
            false
        }
    }
}

/// Whether this is the thread [`warm`] makes modules on, where compiling holds nobody up.
pub fn warming_here() -> bool {
    WARMING_HERE.with(std::cell::Cell::get)
}

/// What [`warm`]'s thread does: each module waiting made, and what waits on it done, until none
/// waits.
fn warm_each() {
    WARMING_HERE.with(|here| here.set(true));
    loop {
        let next = {
            let mut warming = WARMING.lock().unwrap_or_else(|e| e.into_inner());
            match warming.waiting.pop_front() {
                Some(next) => next,
                None => {
                    warming.working = false;
                    return;
                }
            }
        };
        let Waiting { engine, bytes, then } = next;
        // (a panic in an engine is the module's: it is refused when made again)
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Module::new(&engine, &bytes)));
        #[cfg(craft_jit)]
        if !matches!(made, Ok(Ok(_)))
            && let Some(compiler) = &engine.compiler
        {
            compiler.refuse(&bytes);
        }
        drop(made);
        for done in then {
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(done)).is_err() {
                log::warn!("what waited on a plugin's code being compiled panicked");
            }
        }
    }
}

/// What was compiled of `bytes`, or found not to compile, forgotten in memory (the disk's copy
/// stays): compiled again when next made, as at the first run after the app is installed. For
/// tests of what that first run holds up.
pub fn forget_compiled(bytes: &[u8]) {
    #[cfg(craft_jit)]
    compiler::forget(bytes);
    let _ = bytes;
}

/// What a store may let its module have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoreLimits {
    memory_size: Option<usize>,
    table_elements: Option<usize>,
    instances: usize,
    tables: usize,
    memories: usize,
    trap_on_grow_failure: bool,
}

impl Default for StoreLimits {
    fn default() -> StoreLimits {
        StoreLimits {
            memory_size: None,
            table_elements: None,
            instances: 10_000,
            tables: 10_000,
            memories: 10_000,
            trap_on_grow_failure: false,
        }
    }
}

impl StoreLimits {
    fn interpreter(&self) -> wasmi::StoreLimits {
        let mut b = wasmi::StoreLimitsBuilder::new()
            .instances(self.instances)
            .tables(self.tables)
            .memories(self.memories)
            .trap_on_grow_failure(self.trap_on_grow_failure);
        if let Some(bytes) = self.memory_size {
            b = b.memory_size(bytes);
        }
        if let Some(elements) = self.table_elements {
            b = b.table_elements(elements);
        }
        b.build()
    }
}

/// Builds [`StoreLimits`], as wasmi's builder does.
#[derive(Clone, Copy, Debug, Default)]
pub struct StoreLimitsBuilder(StoreLimits);

impl StoreLimitsBuilder {
    pub fn new() -> StoreLimitsBuilder {
        StoreLimitsBuilder::default()
    }

    pub fn memory_size(mut self, bytes: usize) -> StoreLimitsBuilder {
        self.0.memory_size = Some(bytes);
        self
    }

    pub fn table_elements(mut self, elements: usize) -> StoreLimitsBuilder {
        self.0.table_elements = Some(elements);
        self
    }

    pub fn instances(mut self, count: usize) -> StoreLimitsBuilder {
        self.0.instances = count;
        self
    }

    pub fn tables(mut self, count: usize) -> StoreLimitsBuilder {
        self.0.tables = count;
        self
    }

    pub fn memories(mut self, count: usize) -> StoreLimitsBuilder {
        self.0.memories = count;
        self
    }

    pub fn trap_on_grow_failure(mut self, on: bool) -> StoreLimitsBuilder {
        self.0.trap_on_grow_failure = on;
        self
    }

    pub fn build(self) -> StoreLimits {
        self.0
    }
}

/// What a store of the interpreter holds: the app's data, and its limits.
pub struct Held<T> {
    data: T,
    limits: wasmi::StoreLimits,
}

/// Where a module's instance lives, with the app's data `T` its host functions reach.
pub struct Store<T: 'static> {
    inner: StoreInner<T>,
}

// a store a plugin's instance: kept inline, not boxed, so no call goes through another pointer
#[allow(clippy::large_enum_variant)]
enum StoreInner<T: 'static> {
    Interpreter(wasmi::Store<Held<T>>),
    #[cfg(craft_jit)]
    Compiler(wasmtime::Store<compiler::Held<T>>),
}

impl<T: Send + 'static> Store<T> {
    /// A store on `engine` (the module's: [`Module::engine`]) holding `data`, held to `limits`.
    pub fn new(engine: &Engine, data: T, limits: StoreLimits) -> Store<T> {
        #[cfg(craft_jit)]
        if let Some(compiler) = &engine.compiler {
            return Store { inner: StoreInner::Compiler(compiler.store(data, limits)) };
        }
        let mut store = wasmi::Store::new(&engine.interpreter, Held { data, limits: limits.interpreter() });
        store.limiter(|held| &mut held.limits);
        Store { inner: StoreInner::Interpreter(store) }
    }
}

impl<T: 'static> Store<T> {
    pub fn data(&self) -> &T {
        match &self.inner {
            StoreInner::Interpreter(s) => &s.data().data,
            #[cfg(craft_jit)]
            StoreInner::Compiler(s) => s.data().data(),
        }
    }

    pub fn data_mut(&mut self) -> &mut T {
        match &mut self.inner {
            StoreInner::Interpreter(s) => &mut s.data_mut().data,
            #[cfg(craft_jit)]
            StoreInner::Compiler(s) => s.data_mut().data_mut(),
        }
    }

    /// The fuel the next calls may spend, in steps of the interpreter's.
    pub fn set_fuel(&mut self, fuel: u64) -> Result<(), Error> {
        match &mut self.inner {
            StoreInner::Interpreter(s) => s.set_fuel(fuel).map_err(|e| Error::of_wasmi(&e)),
            #[cfg(craft_jit)]
            StoreInner::Compiler(s) => compiler::set_fuel(s, fuel),
        }
    }

    /// The fuel left, in steps of the interpreter's.
    pub fn get_fuel(&self) -> Result<u64, Error> {
        match &self.inner {
            StoreInner::Interpreter(s) => s.get_fuel().map_err(|e| Error::of_wasmi(&e)),
            #[cfg(craft_jit)]
            StoreInner::Compiler(s) => compiler::get_fuel(s),
        }
    }

    /// The engine its module runs on.
    pub fn kind(&self) -> EngineKind {
        match &self.inner {
            StoreInner::Interpreter(_) => EngineKind::Interpreter,
            #[cfg(craft_jit)]
            StoreInner::Compiler(_) => EngineKind::Compiler,
        }
    }
}

/// A store, or a reference to one: what calls and lookups take.
pub trait AsStore {
    type Data: 'static;
    fn as_store(&mut self) -> &mut Store<Self::Data>;
}

impl<T: 'static> AsStore for Store<T> {
    type Data = T;
    fn as_store(&mut self) -> &mut Store<T> {
        self
    }
}

impl<S: AsStore> AsStore for &mut S {
    type Data = S::Data;
    fn as_store(&mut self) -> &mut Store<S::Data> {
        (**self).as_store()
    }
}

/// A host function's view of its store while a module calls it.
pub enum Caller<'a, T: 'static> {
    Interpreter(wasmi::Caller<'a, Held<T>>),
    #[cfg(craft_jit)]
    Compiler(wasmtime::Caller<'a, compiler::Held<T>>),
}

impl<T: 'static> Caller<'_, T> {
    pub fn data(&self) -> &T {
        match self {
            Caller::Interpreter(c) => &c.data().data,
            #[cfg(craft_jit)]
            Caller::Compiler(c) => c.data().data(),
        }
    }

    pub fn data_mut(&mut self) -> &mut T {
        match self {
            Caller::Interpreter(c) => &mut c.data_mut().data,
            #[cfg(craft_jit)]
            Caller::Compiler(c) => c.data_mut().data_mut(),
        }
    }

    /// The calling instance's export `name`.
    pub fn get_export(&self, name: &str) -> Option<Extern> {
        match self {
            Caller::Interpreter(c) => c.get_export(name).map(Extern::of_wasmi),
            #[cfg(craft_jit)]
            Caller::Compiler(c) => c.data().export(name),
        }
    }
}

/// An export of an instance.
pub enum Extern {
    Memory(Memory),
    Func,
    Other,
}

impl Extern {
    fn of_wasmi(e: wasmi::Extern) -> Extern {
        match e {
            wasmi::Extern::Memory(m) => Extern::Memory(Memory::Interpreter(m)),
            wasmi::Extern::Func(_) => Extern::Func,
            _ => Extern::Other,
        }
    }

    pub fn into_memory(self) -> Option<Memory> {
        match self {
            Extern::Memory(m) => Some(m),
            _ => None,
        }
    }

    /// Whether it is a function.
    pub fn into_func(self) -> Option<()> {
        matches!(self, Extern::Func).then_some(())
    }
}

/// A store or a caller, as reading from memory takes one.
pub trait AsContext {
    type Data: 'static;
    fn context(&self) -> Context<'_, Self::Data>;
}

/// A store or a caller, as writing to memory takes one.
pub trait AsContextMut: AsContext {
    fn context_mut(&mut self) -> ContextMut<'_, Self::Data>;
}

pub enum Context<'a, T: 'static> {
    Interpreter(wasmi::StoreContext<'a, Held<T>>),
    #[cfg(craft_jit)]
    Compiler(wasmtime::StoreContext<'a, compiler::Held<T>>),
}

pub enum ContextMut<'a, T: 'static> {
    Interpreter(wasmi::StoreContextMut<'a, Held<T>>),
    #[cfg(craft_jit)]
    Compiler(wasmtime::StoreContextMut<'a, compiler::Held<T>>),
}

impl<T: 'static> AsContext for Store<T> {
    type Data = T;
    fn context(&self) -> Context<'_, T> {
        use wasmi::AsContext as _;
        match &self.inner {
            StoreInner::Interpreter(s) => Context::Interpreter(s.as_context()),
            #[cfg(craft_jit)]
            StoreInner::Compiler(s) => Context::Compiler(wasmtime::AsContext::as_context(s)),
        }
    }
}

impl<T: 'static> AsContextMut for Store<T> {
    fn context_mut(&mut self) -> ContextMut<'_, T> {
        use wasmi::AsContextMut as _;
        match &mut self.inner {
            StoreInner::Interpreter(s) => ContextMut::Interpreter(s.as_context_mut()),
            #[cfg(craft_jit)]
            StoreInner::Compiler(s) => ContextMut::Compiler(wasmtime::AsContextMut::as_context_mut(s)),
        }
    }
}

impl<T: 'static> AsContext for Caller<'_, T> {
    type Data = T;
    fn context(&self) -> Context<'_, T> {
        use wasmi::AsContext as _;
        match self {
            Caller::Interpreter(c) => Context::Interpreter(c.as_context()),
            #[cfg(craft_jit)]
            Caller::Compiler(c) => Context::Compiler(wasmtime::AsContext::as_context(c)),
        }
    }
}

impl<T: 'static> AsContextMut for Caller<'_, T> {
    fn context_mut(&mut self) -> ContextMut<'_, T> {
        use wasmi::AsContextMut as _;
        match self {
            Caller::Interpreter(c) => ContextMut::Interpreter(c.as_context_mut()),
            #[cfg(craft_jit)]
            Caller::Compiler(c) => ContextMut::Compiler(wasmtime::AsContextMut::as_context_mut(c)),
        }
    }
}

impl<S: AsContext> AsContext for &S {
    type Data = S::Data;
    fn context(&self) -> Context<'_, S::Data> {
        (**self).context()
    }
}

impl<S: AsContext> AsContext for &mut S {
    type Data = S::Data;
    fn context(&self) -> Context<'_, S::Data> {
        (**self).context()
    }
}

impl<S: AsContextMut> AsContextMut for &mut S {
    fn context_mut(&mut self) -> ContextMut<'_, S::Data> {
        (**self).context_mut()
    }
}

/// Reading or writing past a memory's end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfBounds;

/// A module's linear memory.
#[derive(Clone, Copy)]
pub enum Memory {
    Interpreter(wasmi::Memory),
    #[cfg(craft_jit)]
    Compiler(wasmtime::Memory),
}

impl Memory {
    /// `buffer` filled from `offset`.
    pub fn read(&self, ctx: impl AsContext, offset: usize, buffer: &mut [u8]) -> Result<(), OutOfBounds> {
        let data = self.data(&ctx);
        let end = offset.checked_add(buffer.len()).ok_or(OutOfBounds)?;
        buffer.copy_from_slice(data.get(offset..end).ok_or(OutOfBounds)?);
        Ok(())
    }

    /// `bytes` written at `offset`.
    pub fn write(&self, mut ctx: impl AsContextMut, offset: usize, bytes: &[u8]) -> Result<(), OutOfBounds> {
        let data = self.data_mut(&mut ctx);
        let end = offset.checked_add(bytes.len()).ok_or(OutOfBounds)?;
        data.get_mut(offset..end).ok_or(OutOfBounds)?.copy_from_slice(bytes);
        Ok(())
    }

    /// All of it (none if the memory isn't of `ctx`'s engine).
    pub fn data<'a, C: AsContext>(&self, ctx: &'a C) -> &'a [u8] {
        match (self, ctx.context()) {
            (Memory::Interpreter(m), Context::Interpreter(c)) => m.data(c),
            #[cfg(craft_jit)]
            (Memory::Compiler(m), Context::Compiler(c)) => m.data(c),
            #[cfg(craft_jit)]
            _ => &[],
        }
    }

    /// All of it, to change (none if the memory isn't of `ctx`'s engine).
    pub fn data_mut<'a, C: AsContextMut>(&self, ctx: &'a mut C) -> &'a mut [u8] {
        match (self, ctx.context_mut()) {
            (Memory::Interpreter(m), ContextMut::Interpreter(c)) => m.data_mut(c),
            #[cfg(craft_jit)]
            (Memory::Compiler(m), ContextMut::Compiler(c)) => m.data_mut(c),
            #[cfg(craft_jit)]
            _ => &mut [],
        }
    }
}

/// A value a module and the app pass: what the interpreter and the compiler both take.
#[cfg(not(craft_jit))]
pub trait WasmTy: wasmi::WasmTy {}
#[cfg(not(craft_jit))]
impl<V: wasmi::WasmTy> WasmTy for V {}
#[cfg(craft_jit)]
pub trait WasmTy: wasmi::WasmTy + wasmtime::WasmTy {}
#[cfg(craft_jit)]
impl<V: wasmi::WasmTy + wasmtime::WasmTy> WasmTy for V {}

/// What a host function gives back.
#[cfg(not(craft_jit))]
pub trait WasmRet: wasmi::WasmRet {}
#[cfg(not(craft_jit))]
impl<V: wasmi::WasmRet> WasmRet for V {}
#[cfg(craft_jit)]
pub trait WasmRet: wasmi::WasmRet + wasmtime::WasmRet {}
#[cfg(craft_jit)]
impl<V: wasmi::WasmRet + wasmtime::WasmRet> WasmRet for V {}

/// What a module's function takes.
#[cfg(not(craft_jit))]
pub trait WasmParams: wasmi::WasmParams {}
#[cfg(not(craft_jit))]
impl<V: wasmi::WasmParams> WasmParams for V {}
#[cfg(craft_jit)]
pub trait WasmParams: wasmi::WasmParams + wasmtime::WasmParams {}
#[cfg(craft_jit)]
impl<V: wasmi::WasmParams + wasmtime::WasmParams> WasmParams for V {}

/// What a module's function gives back.
#[cfg(not(craft_jit))]
pub trait WasmResults: wasmi::WasmResults {}
#[cfg(not(craft_jit))]
impl<V: wasmi::WasmResults> WasmResults for V {}
#[cfg(craft_jit)]
pub trait WasmResults: wasmi::WasmResults + wasmtime::WasmResults {}
#[cfg(craft_jit)]
impl<V: wasmi::WasmResults + wasmtime::WasmResults> WasmResults for V {}

/// A closure a linker can give modules as a function: `Fn(Caller<T>, params…) -> result`.
pub trait HostFunc<T: 'static, Params, Results>: Send + Sync + 'static {
    #[doc(hidden)]
    fn link_interpreter(self, linker: &mut wasmi::Linker<Held<T>>, module: &str, name: &str) -> Result<(), Error>;
    #[cfg(craft_jit)]
    #[doc(hidden)]
    fn link_compiler(
        self,
        linker: &mut wasmtime::Linker<compiler::Held<T>>,
        module: &str,
        name: &str,
    ) -> Result<(), Error>;
}

macro_rules! host_func {
    ($($arg:ident $ty:ident),*) => {
        impl<T: 'static, F, R, $($ty,)*> HostFunc<T, ($($ty,)*), R> for F
        where
            F: Fn(Caller<'_, T>, $($ty),*) -> R + Send + Sync + 'static,
            R: WasmRet,
            $($ty: WasmTy,)*
        {
            fn link_interpreter(
                self,
                linker: &mut wasmi::Linker<Held<T>>,
                module: &str,
                name: &str,
            ) -> Result<(), Error> {
                linker
                    .func_wrap(module, name, move |caller: wasmi::Caller<'_, Held<T>>, $($arg: $ty),*| -> R {
                        self(Caller::Interpreter(caller), $($arg),*)
                    })
                    .map(|_| ())
                    .map_err(|e| Error::new(ErrorKind::Other, e.to_string()))
            }

            #[cfg(craft_jit)]
            fn link_compiler(
                self,
                linker: &mut wasmtime::Linker<compiler::Held<T>>,
                module: &str,
                name: &str,
            ) -> Result<(), Error> {
                linker
                    .func_wrap(module, name, move |caller: wasmtime::Caller<'_, compiler::Held<T>>, $($arg: $ty),*| -> R {
                        self(Caller::Compiler(caller), $($arg),*)
                    })
                    .map(|_| ())
                    .map_err(|e| compiler::error_of(&e))
            }
        }
    };
}

host_func!();
host_func!(a A);
host_func!(a A, b B);
host_func!(a A, b B, c C);
host_func!(a A, b B, c C, d D);
host_func!(a A, b B, c C, d D, e E);
host_func!(a A, b B, c C, d D, e E, f G);
host_func!(a A, b B, c C, d D, e E, f G, g H);
host_func!(a A, b B, c C, d D, e E, f G, g H, h I);
host_func!(a A, b B, c C, d D, e E, f G, g H, h I, i J);

/// The functions a module may import, by module and name.
pub enum Linker<T: 'static> {
    Interpreter(wasmi::Linker<Held<T>>),
    #[cfg(craft_jit)]
    Compiler(wasmtime::Linker<compiler::Held<T>>),
}

impl<T: Send + 'static> Linker<T> {
    /// A linker on `engine` (the module's: [`Module::engine`]).
    pub fn new(engine: &Engine) -> Linker<T> {
        #[cfg(craft_jit)]
        if let Some(compiler) = &engine.compiler {
            return Linker::Compiler(compiler.linker());
        }
        Linker::Interpreter(wasmi::Linker::new(&engine.interpreter))
    }

    /// `func` given to modules as `module`'s `name`.
    pub fn func_wrap<P, R>(
        &mut self,
        module: &str,
        name: &str,
        func: impl HostFunc<T, P, R>,
    ) -> Result<&mut Self, Error> {
        match self {
            Linker::Interpreter(l) => func.link_interpreter(l, module, name)?,
            #[cfg(craft_jit)]
            Linker::Compiler(l) => func.link_compiler(l, module, name)?,
        }
        Ok(self)
    }

    /// `module` set up in `store` with what this linker gives it, its start function run.
    pub fn instantiate_and_start(&self, mut store: impl AsStore<Data = T>, module: &Module) -> Result<Instance, Error> {
        match (self, &mut store.as_store().inner, &module.inner) {
            (Linker::Interpreter(l), StoreInner::Interpreter(s), ModuleInner::Interpreter(m)) => {
                l.instantiate_and_start(s, m).map(Instance::Interpreter).map_err(|e| Error::of_wasmi(&e))
            }
            #[cfg(craft_jit)]
            (Linker::Compiler(l), StoreInner::Compiler(s), ModuleInner::Compiler(m)) => {
                compiler::instantiate(l, s, m, &module.exports).map(Instance::Compiler)
            }
            #[cfg(craft_jit)]
            _ => Err(Error::new(ErrorKind::Other, "a module, store and linker of different engines")),
        }
    }
}

/// A module set up in its store.
#[derive(Clone, Copy)]
pub enum Instance {
    Interpreter(wasmi::Instance),
    #[cfg(craft_jit)]
    Compiler(wasmtime::Instance),
}

impl Instance {
    /// Its exported function `name`, if it is of that type.
    pub fn get_typed_func<P: WasmParams, R: WasmResults>(
        &self,
        mut store: impl AsStore,
        name: &str,
    ) -> Result<TypedFunc<P, R>, Error> {
        match (self, &mut store.as_store().inner) {
            (Instance::Interpreter(i), StoreInner::Interpreter(s)) => {
                i.get_typed_func::<P, R>(&*s, name).map(TypedFunc::Interpreter).map_err(|e| Error::of_wasmi(&e))
            }
            #[cfg(craft_jit)]
            (Instance::Compiler(i), StoreInner::Compiler(s)) => {
                i.get_typed_func::<P, R>(s, name).map(TypedFunc::Compiler).map_err(|e| compiler::error_of(&e))
            }
            #[cfg(craft_jit)]
            _ => Err(Error::new(ErrorKind::Other, "an instance and a store of different engines")),
        }
    }

    /// Its exported memory `name`.
    pub fn get_memory(&self, mut store: impl AsStore, name: &str) -> Option<Memory> {
        match (self, &mut store.as_store().inner) {
            (Instance::Interpreter(i), StoreInner::Interpreter(s)) => i.get_memory(&*s, name).map(Memory::Interpreter),
            #[cfg(craft_jit)]
            (Instance::Compiler(i), StoreInner::Compiler(s)) => i.get_memory(s, name).map(Memory::Compiler),
            #[cfg(craft_jit)]
            _ => None,
        }
    }
}

/// How a long call ended short of finishing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    /// It needed more fuel than it had left, or ran past its time.
    TooSlow,
    /// It was cancelled.
    Cancelled,
}

/// A long call's budget: the fuel it has `left` (what it didn't spend goes back), the slices it is
/// given in, when it must end (`until`, put off by what `later` says of the store's data: time spent
/// waiting that doesn't count), and what says it was cancelled. Its time and cancelling are asked
/// between slices (interpreter) or as a clock ticks (compiler).
pub struct Budget<'a, T> {
    pub left: &'a mut u64,
    pub slice: u64,
    pub until: Instant,
    pub later: fn(&T) -> std::time::Duration,
    pub cancelled: fn(&T) -> bool,
}

/// Nothing to put a long call's end off by.
pub fn not_later<T>(_: &T) -> std::time::Duration {
    std::time::Duration::ZERO
}

/// A module's exported function, typed.
pub enum TypedFunc<P, R> {
    Interpreter(wasmi::TypedFunc<P, R>),
    #[cfg(craft_jit)]
    Compiler(wasmtime::TypedFunc<P, R>),
}

impl<P, R> Clone for TypedFunc<P, R> {
    fn clone(&self) -> TypedFunc<P, R> {
        match self {
            TypedFunc::Interpreter(f) => TypedFunc::Interpreter(*f),
            #[cfg(craft_jit)]
            TypedFunc::Compiler(f) => TypedFunc::Compiler(f.clone()),
        }
    }
}

impl<P: WasmParams, R: WasmResults> TypedFunc<P, R> {
    /// It called with `params`, on the store's fuel.
    pub fn call<S: AsStore>(&self, mut store: S, params: P) -> Result<R, Error> {
        match (self, &mut store.as_store().inner) {
            (TypedFunc::Interpreter(f), StoreInner::Interpreter(s)) => {
                f.call(s, params).map_err(|e| Error::of_wasmi(&e))
            }
            #[cfg(craft_jit)]
            (TypedFunc::Compiler(f), StoreInner::Compiler(s)) => compiler::call(f, s, params),
            #[cfg(craft_jit)]
            _ => Err(Error::new(ErrorKind::Other, "a function and a store of different engines")),
        }
    }

    /// It called with `params` as a long call, on `budget`: an error of kind
    /// [`ErrorKind::OutOfTime`] or [`ErrorKind::Cancelled`] if it was cut short.
    pub fn call_sliced<S: AsStore>(&self, mut store: S, params: P, budget: Budget<'_, S::Data>) -> Result<R, Error> {
        match (self, &mut store.as_store().inner) {
            (TypedFunc::Interpreter(f), StoreInner::Interpreter(s)) => interpreter_sliced(f, s, params, budget),
            #[cfg(craft_jit)]
            (TypedFunc::Compiler(f), StoreInner::Compiler(s)) => compiler::call_sliced(f, s, params, budget),
            #[cfg(craft_jit)]
            _ => Err(Error::new(ErrorKind::Other, "a function and a store of different engines")),
        }
    }
}

/// A long call on the interpreter: fuel in slices, its time and cancelling looked at between them.
fn interpreter_sliced<P: WasmParams, R: WasmResults, T: 'static>(
    func: &wasmi::TypedFunc<P, R>,
    store: &mut wasmi::Store<Held<T>>,
    params: P,
    budget: Budget<'_, T>,
) -> Result<R, Error> {
    let Budget { left, slice, until, later, cancelled } = budget;
    let give = (*left).min(slice);
    *left -= give;
    store.set_fuel(give).map_err(|e| Error::of_wasmi(&e))?;
    let mut call = func.call_resumable(&mut *store, params).map_err(|e| Error::of_wasmi(&e))?;
    loop {
        match call {
            wasmi::TypedResumableCall::Finished(result) => {
                // what the slice had left goes back
                *left += store.get_fuel().unwrap_or(0);
                return Ok(result);
            }
            wasmi::TypedResumableCall::HostTrap(_) => {
                return Err(Error::new(ErrorKind::Trap, "a host function trapped"));
            }
            wasmi::TypedResumableCall::OutOfFuel(paused) => {
                let need = paused.required_fuel();
                if cancelled(&store.data().data) {
                    return Err(Error::new(ErrorKind::Cancelled, "cancelled"));
                }
                if need > *left || *left == 0 || Instant::now() >= until + later(&store.data().data) {
                    return Err(Error::new(ErrorKind::OutOfTime, "out of its fuel or its time"));
                }
                let give = (*left).min(slice.max(need));
                *left -= give;
                store.set_fuel(give).map_err(|e| Error::of_wasmi(&e))?;
                call = paused.resume(&mut *store).map_err(|e| Error::of_wasmi(&e))?;
            }
        }
    }
}

/// Engines of each config, made once: the compiler's are costly to make and share a clock.
#[cfg(craft_jit)]
pub(crate) fn once_per_config<E: Clone>(
    made: &'static OnceLock<std::sync::Mutex<Vec<(Config, E)>>>,
    config: &Config,
    make: impl FnOnce() -> Option<E>,
) -> Option<E> {
    let mut list = made.get_or_init(|| std::sync::Mutex::new(Vec::new())).lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, e)) = list.iter().find(|(c, _)| c == config) {
        return Some(e.clone());
    }
    let engine = make()?;
    list.push((*config, engine.clone()));
    Some(engine)
}

#[cfg(test)]
mod tests;
