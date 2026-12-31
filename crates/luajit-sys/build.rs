//! Builds LuaJIT 2.1 from the vendored source (luajit-src) and links it statically.
//!
//! `CFLAGS` is set in this process before the build, so `make -e` in luajit-src passes
//! it to every C compile. `LUAJIT_ENABLE_CHECKHOOK` makes JIT-compiled traces check the
//! hook mask, so the script watchdog can stop a runaway loop inside a trace. On iOS the
//! JIT is off, because Apple forbids runtime code generation.

use std::env;

fn main() {
    println!("cargo:rerun-if-env-changed=CFLAGS");
    let mut cflags = String::from("-DLUAJIT_ENABLE_CHECKHOOK");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        cflags.push_str(" -DLUAJIT_DISABLE_JIT");
    }
    env::set_var("CFLAGS", &cflags);
    let artifacts = luajit_src::Build::new().build();
    artifacts.print_cargo_metadata();
}
