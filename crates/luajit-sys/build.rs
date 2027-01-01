//! Builds LuaJIT 2.1 from the vendored source (luajit-src) and links it statically.
//!
//! `CFLAGS` is set in this process before the build, so `make -e` in luajit-src passes
//! it to every C compile. `LUAJIT_ENABLE_CHECKHOOK` makes JIT-compiled traces check the
//! hook mask, so the script watchdog can stop a runaway loop inside a trace. On iOS the
//! JIT is off, because Apple forbids runtime code generation. `src/wanted.c` is the one
//! function of ours that needs LuaJIT's inner headers.

use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-env-changed=CFLAGS");
    println!("cargo:rerun-if-changed=src/wanted.c");
    let mut cflags = String::from("-DLUAJIT_ENABLE_CHECKHOOK");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        cflags.push_str(" -DLUAJIT_DISABLE_JIT");
    }
    env::set_var("CFLAGS", &cflags);
    let artifacts = luajit_src::Build::new().build();
    // It reads LuaJIT's own headers, and refers to the library: it comes first.
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets it"));
    cc::Build::new()
        .file("src/wanted.c")
        .include(out.join("luajit-build/src"))
        .compile("luajit_wanted");
    artifacts.print_cargo_metadata();
}
