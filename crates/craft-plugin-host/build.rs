//! `craft_jit`: the compiler is built in (the `jit` feature, on a target it runs on).

fn main() {
    println!("cargo:rustc-check-cfg=cfg(craft_jit)");
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let fits = (arch == "x86_64" || arch == "aarch64") && os != "ios" && !(os == "windows" && arch == "aarch64");
    if fits && std::env::var_os("CARGO_FEATURE_JIT").is_some() {
        println!("cargo:rustc-cfg=craft_jit");
    }
}
