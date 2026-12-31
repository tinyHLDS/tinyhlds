//! Generates the hook chains from `hooks.toml` and lints the owner traits.
//! The build fails if a trait method has no `[[hook]]` entry, or if an entry
//! does not match its trait method. The lint lives in `src/codegen.rs`.

#[path = "src/codegen.rs"]
mod codegen;
#[path = "src/gamedata_codegen.rs"]
mod gamedata_codegen;

use std::{env, fs, path::PathBuf};

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let toml_path = root.join("hooks.toml");
    println!("cargo:rerun-if-changed={}", toml_path.display());
    let text = fs::read_to_string(&toml_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", toml_path.display()));

    let read = |rel: &str| fs::read_to_string(root.join(rel)).map_err(|e| format!("{rel}: {e}"));
    let out = match codegen::generate(&text, &read) {
        Ok(out) => out,
        Err(e) => panic!("hooks.toml lint failed:\n{e}"),
    };
    for src in &out.sources {
        println!("cargo:rerun-if-changed={}", root.join(src).display());
    }

    let dest = PathBuf::from(env::var("OUT_DIR").unwrap()).join("hooks_gen.rs");
    fs::write(&dest, out.code).unwrap_or_else(|e| panic!("write {}: {e}", dest.display()));

    let data_path = root.join("gamedata.toml");
    println!("cargo:rerun-if-changed={}", data_path.display());
    let data = fs::read_to_string(&data_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", data_path.display()));
    let code = gamedata_codegen::generate(&data).unwrap_or_else(|e| panic!("{e}"));
    let dest = PathBuf::from(env::var("OUT_DIR").unwrap()).join("gamedata_gen.rs");
    fs::write(&dest, code).unwrap_or_else(|e| panic!("write {}: {e}", dest.display()));

    // The context-parameter fixture, for tests/context.rs. It is generated the
    // same way but kept out of the real table.
    let probe_path = root.join("crates/gs-hooks/tests/fixtures/hooks.toml");
    println!("cargo:rerun-if-changed={}", probe_path.display());
    let probe_text = fs::read_to_string(&probe_path)
        .unwrap_or_else(|e| panic!("read {}: {e}", probe_path.display()));
    let probe = match codegen::generate(&probe_text, &read) {
        Ok(out) => out,
        Err(e) => panic!("fixture hooks.toml lint failed:\n{e}"),
    };
    for src in &probe.sources {
        println!("cargo:rerun-if-changed={}", root.join(src).display());
    }
    let probe_dest = PathBuf::from(env::var("OUT_DIR").unwrap()).join("probe_hooks_gen.rs");
    fs::write(&probe_dest, probe.code)
        .unwrap_or_else(|e| panic!("write {}: {e}", probe_dest.display()));
}
