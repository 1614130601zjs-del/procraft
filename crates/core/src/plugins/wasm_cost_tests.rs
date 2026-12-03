//! What work costs as plugin code, run by the interpreter plugins run on (wasmi, fuel counted as
//! for every plugin), against the same work in the app's own code: per pixel, so what moving a
//! feature's pixel work into a plugin would cost per stroke and per frame can be judged from it.
//!
//! The numbers are printed (and written to `PROCRAFT_GOLDENS_OUT/wasm-costs.txt` when that is set);
//! the bounds are loose, for a debug build on a busy machine. Run alone for numbers to compare.

use std::time::{Duration, Instant};

use wasmi::{Config, Engine, Linker, Module, Store};

/// Pixels a run goes over: a 512 × 512 part.
const SIDE: usize = 512;

/// One pixel's work, as a screen look does it: an RGBA pixel read, its lightness weighed from its
/// channels, written back grey with its alpha. About fifteen operations.
fn native_grey(pixels: &mut [u32]) {
    for p in pixels.iter_mut() {
        let v = *p;
        let (r, g, b, a) = (v & 255, (v >> 8) & 255, (v >> 16) & 255, v >> 24);
        let l = (r * 77 + g * 150 + b * 29) >> 8;
        *p = l | (l << 8) | (l << 16) | (a << 24);
    }
}

/// The same work as a plugin's code: `grey(n)` over the `n` pixels from 0.
fn grey_module() -> Vec<u8> {
    wat::parse_str(
        r#"(module
            (memory (export "memory") 17)
            (func (export "grey") (param $n i32)
                (local $at i32) (local $end i32) (local $v i32) (local $l i32)
                (local.set $end (i32.shl (local.get $n) (i32.const 2)))
                (block $out (loop $each
                    (br_if $out (i32.ge_u (local.get $at) (local.get $end)))
                    (local.set $v (i32.load (local.get $at)))
                    (local.set $l (i32.shr_u
                        (i32.add (i32.add
                            (i32.mul (i32.and (local.get $v) (i32.const 255)) (i32.const 77))
                            (i32.mul (i32.and (i32.shr_u (local.get $v) (i32.const 8)) (i32.const 255)) (i32.const 150)))
                            (i32.mul (i32.and (i32.shr_u (local.get $v) (i32.const 16)) (i32.const 255)) (i32.const 29)))
                        (i32.const 8)))
                    (i32.store (local.get $at)
                        (i32.or (i32.or (local.get $l) (i32.shl (local.get $l) (i32.const 8)))
                            (i32.or (i32.shl (local.get $l) (i32.const 16))
                                (i32.and (local.get $v) (i32.const 0xFF000000)))))
                    (local.set $at (i32.add (local.get $at) (i32.const 4)))
                    (br $each))))
        )"#,
    )
    .unwrap()
}

fn middle(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

#[test]
fn what_pixel_work_costs_as_plugin_code_against_the_app_s_own() {
    let n = SIDE * SIDE;
    // the app's own
    let mut pixels: Vec<u32> = (0..n as u32).map(|i| i.wrapping_mul(2_654_435_761)).collect();
    let native = middle(
        (0..9)
            .map(|_| {
                let t = Instant::now();
                native_grey(std::hint::black_box(&mut pixels));
                t.elapsed()
            })
            .collect(),
    );
    // a plugin's, on the interpreter as plugins are run (fuel counted)
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, grey_module()).unwrap();
    let mut store = Store::new(&engine, ());
    store.set_fuel(u64::MAX / 2).unwrap();
    let instance = Linker::<()>::new(&engine).instantiate_and_start(&mut store, &module).unwrap();
    let memory = instance.get_memory(&store, "memory").unwrap();
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
    memory.write(&mut store, 0, &bytes).unwrap();
    let grey = instance.get_typed_func::<i32, ()>(&store, "grey").unwrap();
    let interpreted = middle(
        (0..9)
            .map(|_| {
                let t = Instant::now();
                grey.call(&mut store, n as i32).unwrap();
                t.elapsed()
            })
            .collect(),
    );
    // the same answer
    let mut check: Vec<u32> = (0..n as u32).map(|i| i.wrapping_mul(2_654_435_761)).collect();
    native_grey(&mut check);
    let mut once = vec![0u8; n * 4];
    let fresh: Vec<u8> = (0..n as u32).flat_map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes()).collect();
    memory.write(&mut store, 0, &fresh).unwrap();
    grey.call(&mut store, n as i32).unwrap();
    memory.read(&store, 0, &mut once).unwrap();
    let back: Vec<u32> = once.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
    assert_eq!(back, check);

    let per_pixel = |d: Duration| d.as_secs_f64() * 1e9 / n as f64;
    let (wasm_ns, native_ns) = (per_pixel(interpreted), per_pixel(native));
    let over = |pixels: f64| Duration::from_secs_f64(wasm_ns * pixels / 1e9);
    let said = format!(
        "a pixel's work (~15 operations), as plugin code: {wasm_ns:.2} ns; the app's own (this build): {native_ns:.2} ns; {:.0}x
         as plugin code, a stroke's box of 1024 x 1024: {:?}; a 2048 x 2048 layer: {:?}
         as plugin code, every frame over a 2560 x 1600 screen: {:?} (a frame at 60 Hz has 16.7 ms)
",
        wasm_ns / native_ns.max(1e-3),
        over(1024.0 * 1024.0),
        over(2048.0 * 2048.0),
        over(2560.0 * 1600.0),
    );
    println!("{said}");
    if let Some(out) = std::env::var_os("PROCRAFT_GOLDENS_OUT") {
        let _ = std::fs::write(std::path::PathBuf::from(out).join("wasm-costs.txt"), &said);
    }
    // loose: an interpreter on a busy machine, in a debug build (the interpreter itself is built
    // optimised, as every dependency is)
    assert!(wasm_ns < 2_000.0, "{wasm_ns} ns a pixel");
    assert!(native_ns < 200.0, "{native_ns} ns a pixel");
}
