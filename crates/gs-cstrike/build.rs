//! Generates the copy and the store of the player, weapon and rules rows of
//! `gamedata.toml`, for src/multiplay/data.rs.

#[path = "../gs-hooks/src/gamedata_codegen.rs"]
mod gamedata_codegen;

use std::{env, fs, path::PathBuf};

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let path = root.join("gamedata.toml");
    println!("cargo:rerun-if-changed={}", path.display());
    println!("cargo:rerun-if-changed=../gs-hooks/src/gamedata_codegen.rs");
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let code = gamedata_codegen::generate_game(&text).unwrap_or_else(|e| panic!("{e}"));
    let dest = PathBuf::from(env::var("OUT_DIR").unwrap()).join("gamedata_game.rs");
    fs::write(&dest, code).unwrap_or_else(|e| panic!("write {}: {e}", dest.display()));
}
