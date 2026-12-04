//! Each engine runs a module alike: answers, host functions and memory, caps and their errors, long
//! calls cut short. Run on every engine built in.

use std::time::{Duration, Instant};

use super::*;

/// Every engine built into this app.
fn engines() -> Vec<EngineKind> {
    if compiler_built_in() {
        vec![EngineKind::Interpreter, EngineKind::Compiler]
    } else {
        vec![EngineKind::Interpreter]
    }
}

fn engine(kind: EngineKind, depth: usize) -> Engine {
    let engine = Engine::new(Config::default().consume_fuel(true).set_max_recursion_depth(depth).engine(kind));
    assert_eq!(engine.kind(), kind);
    engine
}

#[derive(Default)]
struct App {
    told: Vec<i32>,
    cancel: bool,
}

fn cancelled(app: &App) -> bool {
    app.cancel
}

const MODULE: &str = r#"(module
    (import "app" "tell" (func $tell (param i32) (result i32)))
    (import "app" "read" (func $read (param i32 i32) (result i32)))
    (memory (export "memory") 1 64)
    (data (i32.const 16) "plugin")
    (func (export "add") (param i32 i32) (result i32) (i32.add (local.get 0) (local.get 1)))
    (func (export "half") (param f32) (result f32) (f32.div (local.get 0) (f32.const 2)))
    (func (export "pack") (param f32 f32) (result i64)
        (i64.or (i64.extend_i32_u (i32.reinterpret_f32 (local.get 0)))
                (i64.shl (i64.extend_i32_u (i32.reinterpret_f32 (local.get 1))) (i64.const 32))))
    (func (export "tells") (param i32) (result i32) (call $tell (local.get 0)))
    (func (export "reads") (result i32) (call $read (i32.const 16) (i32.const 6)))
    (func (export "spin") (loop $l (br $l)))
    (func (export "count") (param i32) (result i32) (local i32)
        (block $done (loop $l
            (br_if $done (i32.ge_u (local.get 1) (local.get 0)))
            (local.set 1 (i32.add (local.get 1) (i32.const 1)))
            (br $l)))
        (local.get 1))
    (func $deep (export "deep") (param i32) (result i32)
        (if (result i32) (i32.eqz (local.get 0))
            (then (i32.const 0))
            (else (i32.add (i32.const 1) (call $deep (i32.sub (local.get 0) (i32.const 1)))))))
    (func (export "grow") (param i32) (result i32) (memory.grow (local.get 0)))
    (func (export "oob") (result i32) (i32.load (i32.const 0x7fffffff)))
)"#;

struct Running {
    store: Store<App>,
    instance: Instance,
}

fn start(kind: EngineKind, limits: StoreLimits) -> Result<Running, Error> {
    let bytes = wat::parse_str(MODULE).unwrap();
    let module = Module::new(&engine(kind, 256), &bytes)?;
    assert_eq!(module.engine().kind(), kind);
    let mut store = Store::new(module.engine(), App::default(), limits);
    assert_eq!(store.kind(), kind);
    let mut linker = Linker::new(module.engine());
    linker.func_wrap("app", "tell", |mut caller: Caller<'_, App>, n: i32| -> i32 {
        caller.data_mut().told.push(n);
        n * 2
    })?;
    linker.func_wrap("app", "read", |mut caller: Caller<'_, App>, at: i32, len: i32| -> i32 {
        let Some(memory) = caller.get_export("memory").and_then(Extern::into_memory) else { return -1 };
        let mut text = vec![0; len as usize];
        if memory.read(&caller, at as usize, &mut text).is_err() {
            return -1;
        }
        // written back upside down, after it
        text.reverse();
        let written = memory.write(&mut caller, (at + len) as usize, &text);
        if written.is_ok() && text == b"nigulp" { 1 } else { 0 }
    })?;
    store.set_fuel(1_000_000)?;
    let instance = linker.instantiate_and_start(&mut store, &module)?;
    Ok(Running { store, instance })
}

fn plain() -> StoreLimits {
    StoreLimitsBuilder::new().memory_size(4 << 20).instances(1).memories(1).tables(1).trap_on_grow_failure(true).build()
}

#[test]
fn each_engine_answers_alike_and_reaches_the_app_through_its_functions() {
    for kind in engines() {
        let Running { mut store, instance } = start(kind, plain()).unwrap();
        let add = instance.get_typed_func::<(i32, i32), i32>(&mut store, "add").unwrap();
        assert_eq!(add.call(&mut store, (2, 40)).unwrap(), 42, "{kind:?}");
        let half = instance.get_typed_func::<f32, f32>(&mut store, "half").unwrap();
        assert_eq!(half.call(&mut store, 3.0).unwrap(), 1.5);
        let pack = instance.get_typed_func::<(f32, f32), i64>(&mut store, "pack").unwrap();
        let bits = pack.call(&mut store, (1.0, -2.0)).unwrap() as u64;
        assert_eq!((f32::from_bits(bits as u32), f32::from_bits((bits >> 32) as u32)), (1.0, -2.0));
        let tells = instance.get_typed_func::<i32, i32>(&mut store, "tells").unwrap();
        assert_eq!(tells.call(&mut store, 21).unwrap(), 42);
        assert_eq!(store.data().told, [21]);
        let reads = instance.get_typed_func::<(), i32>(&mut store, "reads").unwrap();
        assert_eq!(reads.call(&mut store, ()).unwrap(), 1, "{kind:?}");
        let memory = instance.get_memory(&mut store, "memory").unwrap();
        assert_eq!(&memory.data(&store)[16..28], b"pluginnigulp");
        // a function of another type, or none
        assert!(instance.get_typed_func::<(), i32>(&mut store, "add").is_err());
        assert!(instance.get_typed_func::<(), ()>(&mut store, "missing").is_err());
    }
}

#[test]
fn a_module_s_imports_and_exports_are_told_as_written() {
    let bytes = wat::parse_str(MODULE).unwrap();
    for kind in engines() {
        let module = Module::new(&engine(kind, 256), &bytes).unwrap();
        let imports: Vec<_> = module.imports().map(|i| (i.module().to_owned(), i.name().to_owned())).collect();
        assert_eq!(imports, [("app".to_owned(), "tell".to_owned()), ("app".to_owned(), "read".to_owned())]);
        let pack = module.exports().find(|e| e.name() == "pack").unwrap();
        let ty = pack.ty().func().unwrap();
        assert_eq!((ty.params(), ty.results()), (&[ValType::F32, ValType::F32][..], &[ValType::I64][..]));
        assert!(module.exports().any(|e| e.name() == "memory" && e.ty().memory().is_some()));
    }
}

#[test]
fn what_isn_t_a_module_or_isn_t_taken_is_refused_alike() {
    for kind in engines() {
        let engine = engine(kind, 256);
        assert_eq!(Module::new(&engine, b"not wasm").err().map(|e| e.kind()), Some(ErrorKind::Invalid));
        // SIMD is taken by neither, so a file runs everywhere or nowhere
        let simd = wat::parse_str(r#"(module (func (export "v") (result v128) (v128.const i32x4 1 2 3 4)))"#).unwrap();
        assert_eq!(Module::new(&engine, &simd).err().map(|e| e.kind()), Some(ErrorKind::Invalid), "{kind:?}");
        let memory64 = wat::parse_str("(module (memory i64 1))").unwrap();
        assert!(Module::new(&engine, &memory64).is_err(), "{kind:?}");
    }
}

#[test]
fn caps_stop_a_module_with_the_same_error_on_each_engine() {
    for kind in engines() {
        let Running { mut store, instance } = start(kind, plain()).unwrap();
        // what never ends spends its fuel
        let spin = instance.get_typed_func::<(), ()>(&mut store, "spin").unwrap();
        store.set_fuel(100_000).unwrap();
        assert_eq!(spin.call(&mut store, ()).unwrap_err().kind(), ErrorKind::OutOfFuel, "{kind:?}");
        // memory past its cap
        let grow = instance.get_typed_func::<i32, i32>(&mut store, "grow").unwrap();
        store.set_fuel(100_000).unwrap();
        assert_eq!(grow.call(&mut store, 1).unwrap(), 1);
        assert_eq!(grow.call(&mut store, 1000).unwrap_err().kind(), ErrorKind::Memory, "{kind:?}");
        // out of bounds, too deep
        let oob = instance.get_typed_func::<(), i32>(&mut store, "oob").unwrap();
        assert_eq!(oob.call(&mut store, ()).unwrap_err().kind(), ErrorKind::Trap, "{kind:?}");
        let deep = instance.get_typed_func::<i32, i32>(&mut store, "deep").unwrap();
        store.set_fuel(10_000_000).unwrap();
        assert_eq!(deep.call(&mut store, 100).unwrap(), 100);
        assert_eq!(deep.call(&mut store, 1_000_000).unwrap_err().kind(), ErrorKind::Trap, "{kind:?}");
        // and it still runs after
        let add = instance.get_typed_func::<(i32, i32), i32>(&mut store, "add").unwrap();
        assert_eq!(add.call(&mut store, (1, 2)).unwrap(), 3);
    }
}

#[test]
fn growing_past_a_cap_without_trapping_answers_minus_one() {
    for kind in engines() {
        let limits = StoreLimitsBuilder::new().memory_size(2 << 16).build();
        let Running { mut store, instance } = start(kind, limits).unwrap();
        let grow = instance.get_typed_func::<i32, i32>(&mut store, "grow").unwrap();
        assert_eq!(grow.call(&mut store, 1).unwrap(), 1);
        assert_eq!(grow.call(&mut store, 1).unwrap(), -1, "{kind:?}");
    }
}

#[test]
fn a_module_starting_past_its_caps_never_starts() {
    for kind in engines() {
        let small = StoreLimitsBuilder::new().memory_size(1 << 10).instances(1).memories(1).build();
        let error = start(kind, small).err().map(|e| e.kind());
        assert!(matches!(error, Some(ErrorKind::Instantiation | ErrorKind::Memory)), "{kind:?}: {error:?}");
        // its start function trapping
        let bytes = wat::parse_str("(module (func $s unreachable) (start $s))").unwrap();
        let module = Module::new(&engine(kind, 256), &bytes).unwrap();
        let mut store = Store::new(module.engine(), App::default(), plain());
        store.set_fuel(1000).unwrap();
        let linker = Linker::<App>::new(module.engine());
        let error = linker.instantiate_and_start(&mut store, &module).err().map(|e| e.kind());
        assert_eq!(error, Some(ErrorKind::Trap), "{kind:?}");
    }
}

#[test]
fn a_long_call_finishes_on_its_fuel_or_is_cut_short_by_its_time_or_cancelling() {
    for kind in engines() {
        let Running { mut store, instance } = start(kind, plain()).unwrap();
        let count = instance.get_typed_func::<i32, i32>(&mut store, "count").unwrap();
        let mut left = 2_000_000_000;
        let until = Instant::now() + Duration::from_secs(30);
        let budget = Budget { left: &mut left, slice: 1_000_000, until, later: not_later, cancelled };
        assert_eq!(count.call_sliced(&mut store, 10_000_000, budget).unwrap(), 10_000_000, "{kind:?}");
        assert!(left < 2_000_000_000 && left > 1_000_000_000, "{kind:?}: {left}");
        // past its time
        let spin = instance.get_typed_func::<(), ()>(&mut store, "spin").unwrap();
        let mut left = u64::MAX / 8;
        let start = Instant::now();
        let budget = Budget {
            left: &mut left,
            slice: 1_000_000,
            until: start + Duration::from_millis(100),
            later: not_later,
            cancelled,
        };
        assert_eq!(spin.call_sliced(&mut store, (), budget).unwrap_err().kind(), ErrorKind::OutOfTime, "{kind:?}");
        assert!(start.elapsed() < Duration::from_secs(5), "{kind:?}: {:?}", start.elapsed());
        // out of what it had
        let mut left = 1_000_000;
        let budget = Budget {
            left: &mut left,
            slice: 100_000,
            until: start + Duration::from_secs(30),
            later: not_later,
            cancelled,
        };
        assert_eq!(spin.call_sliced(&mut store, (), budget).unwrap_err().kind(), ErrorKind::OutOfTime, "{kind:?}");
        // cancelled
        store.data_mut().cancel = true;
        let mut left = u64::MAX / 8;
        let budget = Budget {
            left: &mut left,
            slice: 1_000_000,
            until: start + Duration::from_secs(30),
            later: not_later,
            cancelled,
        };
        assert_eq!(spin.call_sliced(&mut store, (), budget).unwrap_err().kind(), ErrorKind::Cancelled, "{kind:?}");
    }
}

/// Fuel in the interpreter's steps on either engine: the compiler's caps let through what the
/// interpreter's do (never stopping a module the interpreter runs), and not far more.
#[test]
fn fuel_is_spent_alike() {
    let mut spent = Vec::new();
    for kind in engines() {
        let Running { mut store, instance } = start(kind, plain()).unwrap();
        let count = instance.get_typed_func::<i32, i32>(&mut store, "count").unwrap();
        let deep = instance.get_typed_func::<i32, i32>(&mut store, "deep").unwrap();
        store.set_fuel(100_000_000).unwrap();
        count.call(&mut store, 1_000_000).unwrap();
        deep.call(&mut store, 200).unwrap();
        spent.push((kind, 100_000_000 - store.get_fuel().unwrap()));
    }
    println!("fuel spent: {spent:?}");
    if let [(_, interpreter), (_, compiler)] = spent[..] {
        assert!(compiler <= interpreter, "the compiler's {compiler} against the interpreter's {interpreter}");
        assert!(compiler * 3 >= interpreter, "the compiler's {compiler} against the interpreter's {interpreter}");
    }
}

#[test]
fn the_preferred_engine_is_the_compiler_where_it_is_built_in() {
    // (other tests name theirs; this reads what new modules get)
    let kind = preferred();
    if std::env::var("CRAFT_PLUGIN_ENGINE").is_ok_and(|v| v == "interpreter") || !compiler_built_in() {
        assert_eq!(kind, EngineKind::Interpreter);
    } else {
        assert_eq!(kind, EngineKind::Compiler);
    }
    assert_eq!(Engine::default().kind(), kind);
}

#[test]
fn a_module_made_again_is_the_same_and_fast_on_the_compiler() {
    let bytes = wat::parse_str(MODULE).unwrap();
    for kind in engines() {
        let engine = engine(kind, 256);
        let first = Module::new(&engine, &bytes).unwrap();
        let t = Instant::now();
        let again = Module::new(&engine, &bytes).unwrap();
        let took = t.elapsed();
        assert_eq!(again.engine().kind(), kind);
        assert_eq!(first.exports().count(), again.exports().count());
        if kind == EngineKind::Compiler {
            assert!(took < Duration::from_millis(20), "{took:?}: compiled again");
        }
        // and a module changed by a byte (its data) is a module of its own
        let mut other = bytes.clone();
        let at = other.windows(6).position(|w| w == b"plugin").unwrap();
        other[at] = b'P';
        let changed = Module::new(&engine, &other).unwrap();
        let mut store = Store::new(changed.engine(), App::default(), plain());
        let mut linker = Linker::<App>::new(changed.engine());
        linker.func_wrap("app", "tell", |_: Caller<'_, App>, n: i32| -> i32 { n }).unwrap();
        linker.func_wrap("app", "read", |_: Caller<'_, App>, _: i32, _: i32| -> i32 { 0 }).unwrap();
        store.set_fuel(10_000).unwrap();
        let instance = linker.instantiate_and_start(&mut store, &changed).unwrap();
        let memory = instance.get_memory(&mut store, "memory").unwrap();
        assert_eq!(&memory.data(&store)[16..22], b"Plugin", "{kind:?}");
    }
}

/// A module made aside ([`warm`]) is made at once after, on either engine: what waits on it is
/// told on the thread it was made on, a module forgotten is compiled again, and what is no module
/// is refused at once after it was tried once.
#[test]
fn a_module_warmed_aside_is_made_at_once_after() {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    for kind in engines() {
        let engine = engine(kind, 256);
        // bytes made nowhere before: a data segment of their own
        let own = format!(r#"(data (i32.const 16) "plugin") (data (i32.const 64) "{}-{kind:?}")"#, since.as_nanos());
        let text = MODULE.replace(r#"(data (i32.const 16) "plugin")"#, &own);
        let bytes: Arc<[u8]> = Arc::from(wat::parse_str(&text).unwrap());
        assert_eq!(Module::ready(&engine, &bytes), kind == EngineKind::Interpreter, "{kind:?}: ready before");
        let (tx, rx) = std::sync::mpsc::channel();
        let again = tx.clone();
        let t = Instant::now();
        assert!(warm(&engine, Arc::clone(&bytes), move || tx.send(warming_here()).unwrap()));
        // asked again meanwhile: told too
        assert!(warm(&engine, Arc::clone(&bytes), move || again.send(warming_here()).unwrap()));
        for _ in 0..2 {
            assert!(rx.recv_timeout(Duration::from_secs(60)).unwrap(), "{kind:?}: told where it was made");
        }
        eprintln!("{kind:?}: made aside in {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
        assert!(!warming_here());
        assert!(Module::ready(&engine, &bytes), "{kind:?}: not ready after");
        let t = Instant::now();
        let module = Module::new(&engine, &bytes).unwrap();
        let took = t.elapsed();
        assert_eq!(module.engine().kind(), kind);
        assert!(took < Duration::from_millis(20), "{kind:?}: {took:?}, compiled again");
        // forgotten, it is compiled again, as at the first run after the app is installed
        forget_compiled(&bytes);
        assert_eq!(Module::ready(&engine, &bytes), kind == EngineKind::Interpreter, "{kind:?}: ready forgotten");
        // no module: refused at once once tried
        let junk: Arc<[u8]> = Arc::from(format!("no module {}", since.as_nanos()).into_bytes());
        let (tx, rx) = std::sync::mpsc::channel();
        assert!(warm(&engine, Arc::clone(&junk), move || tx.send(()).unwrap()));
        rx.recv_timeout(Duration::from_secs(60)).unwrap();
        assert!(Module::ready(&engine, &junk), "{kind:?}");
        assert!(Module::new(&engine, &junk).is_err());
    }
}

/// A module compiled is kept on the disk, whole, and read back rather than compiled again (as at
/// the app's next start); one kept damaged, cut short or of another module is compiled again and
/// kept again; and what is read back runs as compiled.
#[cfg(craft_jit)]
#[test]
fn a_module_compiled_is_kept_whole_on_the_disk_and_one_that_doesn_t_hold_up_is_compiled_again() {
    set_cache_dir(std::env::temp_dir().join(format!("craft-plugin-host-cache-{}", std::process::id())));
    let Some(dir) = cache_dir() else { return };
    let engine = engine(EngineKind::Compiler, 256);
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let own = format!(r#"(data (i32.const 16) "plugin") (data (i32.const 64) "kept-{}")"#, since.as_nanos());
    let bytes = wat::parse_str(MODULE.replace(r#"(data (i32.const 16) "plugin")"#, &own)).unwrap();
    let hash = crate::digest::sha256(&bytes);
    let kept = || -> Vec<std::path::PathBuf> {
        let files = std::fs::read_dir(dir.join("modules")).map(|d| d.flatten().map(|e| e.path()).collect::<Vec<_>>());
        files.unwrap_or_default().into_iter().filter(|p| p.to_string_lossy().contains(&hash)).collect()
    };
    let adds = |module: &Module| {
        let mut store = Store::new(module.engine(), App::default(), plain());
        let mut linker = Linker::<App>::new(module.engine());
        linker.func_wrap("app", "tell", |_: Caller<'_, App>, n: i32| -> i32 { n }).unwrap();
        linker.func_wrap("app", "read", |_: Caller<'_, App>, _: i32, _: i32| -> i32 { 0 }).unwrap();
        store.set_fuel(10_000).unwrap();
        let instance = linker.instantiate_and_start(&mut store, module).unwrap();
        instance.get_typed_func::<(i32, i32), i32>(&mut store, "add").unwrap().call(&mut store, (2, 3)).unwrap()
    };
    let compiled = Module::new(&engine, &bytes).unwrap();
    assert_eq!(adds(&compiled), 5);
    let files = kept();
    assert_eq!(files.len(), 1, "{files:?}");
    let path = files.first().unwrap().clone();
    // as at the next start: read back, not compiled
    forget_compiled(&bytes);
    let read = read_back(&hash);
    let again = Module::new(&engine, &bytes).unwrap();
    assert_eq!(read_back(&hash), read + 1, "compiled again");
    assert_eq!(adds(&again), 5);
    // damaged, cut short, or another module's under its name: compiled again, and kept again whole
    let whole = std::fs::read(&path).unwrap();
    let mut damaged = whole.clone();
    if let Some(last) = damaged.last_mut() {
        *last ^= 0x5a;
    }
    let short = whole.get(..whole.len() / 2).unwrap().to_vec();
    let mut other = whole.clone();
    other.get_mut(8..72).unwrap().copy_from_slice(crate::digest::sha256(b"another").as_bytes());
    for bad in [damaged, short, other, b"CRAFTCW1".to_vec(), Vec::new()] {
        std::fs::write(&path, &bad).unwrap();
        forget_compiled(&bytes);
        let read = read_back(&hash);
        let module = Module::new(&engine, &bytes).unwrap();
        assert_eq!(read_back(&hash), read, "read back what didn't hold up");
        assert_eq!(adds(&module), 5);
        assert_eq!(std::fs::read(&path).unwrap().len(), whole.len(), "not kept again whole");
    }
    let _ = std::fs::remove_file(&path);
}

/// How many times the module of SHA-256 `hash` was read back from the disk.
#[cfg(craft_jit)]
fn read_back(hash: &str) -> usize {
    super::compiler::READ_BACK.lock().unwrap().iter().filter(|h| *h == hash).count()
}
