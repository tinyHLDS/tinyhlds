//! The hooks.toml lint, run on the real table and on broken copies of it.
//! The build runs the same `codegen::generate` from build.rs, so a failure
//! here is the failure a build would show.

#[path = "../src/codegen.rs"]
#[allow(dead_code)]
mod codegen;

use std::fs;
use std::path::PathBuf;

const SURFACE: &str = "crates/gs-hooks/src/surface.rs";

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn real_toml() -> String {
    fs::read_to_string(repo().join("hooks.toml")).unwrap()
}

fn real_surface() -> String {
    fs::read_to_string(repo().join(SURFACE)).unwrap()
}

/// Reads repo files from disk, except `file`, which is replaced by `text`.
fn reader(file: &'static str, text: String) -> impl Fn(&str) -> Result<String, String> {
    move |rel| {
        if rel == file {
            return Ok(text.clone());
        }
        fs::read_to_string(repo().join(rel)).map_err(|e| format!("{rel}: {e}"))
    }
}

fn generate_with_surface(toml: &str, surface: String) -> Result<codegen::Output, String> {
    codegen::generate(toml, &reader(SURFACE, surface))
}

#[test]
fn the_real_table_passes_and_generates_every_hook() {
    let out = generate_with_surface(&real_toml(), real_surface()).expect("real table lints");
    for needle in [
        "pub mod engine",
        "pub mod precache_model",
        "pub mod game_dll",
        "pub mod client_connect",
        "pub mod think",
        "pub mod combat",
        "pub mod movement",
        "pub mod net",
        "pub fn dispatch_split",
        "pub fn dispatch",
    ] {
        assert!(out.code.contains(needle), "generated code lacks `{needle}`");
    }
    // One source file per owner: net, engine, ids, studio, game_dll, combat and movement.
    assert_eq!(out.sources, vec![SURFACE.to_string(); 7]);
}

/// The failure the PLAN asks for: a trait method added without a hooks.toml
/// entry fails the build, and the message says which entry to add.
#[test]
fn a_trait_method_without_an_entry_fails_the_build() {
    let surface = real_surface().replace(
        "    fn think(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16);",
        "    fn think(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16);\n    fn free_entity(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16);",
    );
    assert_ne!(surface, real_surface(), "the edit must land");
    let err = generate_with_surface(&real_toml(), surface)
        .err()
        .expect("lint must fail");
    assert!(
        err.contains(
            "GameDll::free_entity in crates/gs-hooks/src/surface.rs has no hooks.toml entry"
        ),
        "{err}"
    );
    assert!(err.contains("method = \"free_entity\""), "{err}");
}

#[test]
fn an_entry_with_no_trait_method_fails() {
    let toml = format!(
        "{}\n[[hook]]\nowner = \"Engine\"\nmethod = \"remove_entity\"\nargs = [[\"ent\", \"u16\"]]\n",
        real_toml()
    );
    let err = generate_with_surface(&toml, real_surface())
        .err()
        .expect("must fail");
    assert!(
        err.contains("Engine::remove_entity") && err.contains("names no method"),
        "{err}"
    );
}

#[test]
fn an_entry_that_differs_from_the_trait_fails() {
    let toml = real_toml().replace(
        "args = [[\"ent\", \"u16\"], [\"name\", \"&str\"]]\nret = \"bool\"",
        "args = [[\"ent\", \"u16\"], [\"name\", \"&str\"]]\nret = \"u32\"",
    );
    let err = generate_with_surface(&toml, real_surface())
        .err()
        .expect("must fail");
    assert!(
        err.contains("GameDll::client_connect") && err.contains("does not match"),
        "{err}"
    );
}

#[test]
fn a_method_must_take_mut_self() {
    let surface = real_surface().replace(
        "fn think(&mut self, eng: &mut dyn crate::surface::EngineApi, ent: u16);",
        "fn think(&self, eng: &mut dyn crate::surface::EngineApi, ent: u16);",
    );
    let err = generate_with_surface(&real_toml(), surface)
        .err()
        .expect("must fail");
    assert!(
        err.contains("GameDll::think") && err.contains("&mut self"),
        "{err}"
    );
}

#[test]
fn an_unknown_key_in_hooks_toml_fails() {
    let toml = real_toml().replace("ret = \"u32\"", "ret = \"u32\"\nreturns = \"u32\"");
    let err = generate_with_surface(&toml, real_surface())
        .err()
        .expect("must fail");
    assert!(
        err.starts_with("hooks.toml:") && err.contains("returns"),
        "{err}"
    );
}

const PROBE_SURFACE: &str = "crates/gs-hooks/tests/fixtures/probe.rs";

fn probe_toml() -> String {
    fs::read_to_string(repo().join("crates/gs-hooks/tests/fixtures/hooks.toml")).unwrap()
}

fn probe_surface() -> String {
    fs::read_to_string(repo().join(PROBE_SURFACE)).unwrap()
}

/// The fixture table lints against its own trait file, and the context is not
/// a hook argument, so the chain takes `eng` as a parameter but not as an Args field.
#[test]
fn the_context_fixture_lints_and_the_context_is_not_a_hook_argument() {
    let out = codegen::generate(&probe_toml(), &reader(PROBE_SURFACE, probe_surface()))
        .expect("fixture lints");
    assert!(
        out.code
            .contains("eng: &mut dyn crate :: probe :: ProbeCtx"),
        "{}",
        out.code
    );
    assert!(
        !out.code.contains("pub eng:"),
        "context must not be an Args field"
    );
}

#[test]
fn a_context_with_another_name_than_the_trait_fails() {
    let surface = probe_surface().replace("eng: &mut dyn", "ctx: &mut dyn");
    let err = codegen::generate(&probe_toml(), &reader(PROBE_SURFACE, surface))
        .err()
        .expect("must fail");
    assert!(
        err.contains("HookProbe::bump") && err.contains("must take `eng:"),
        "{err}"
    );
}

#[test]
fn a_context_listed_as_a_hook_argument_fails() {
    let toml = probe_toml().replace(
        "args = [[\"n\", \"u32\"]]",
        "args = [[\"eng\", \"&mut dyn crate::probe::ProbeCtx\"], [\"n\", \"u32\"]]",
    );
    let err = codegen::generate(&toml, &reader(PROBE_SURFACE, probe_surface()))
        .err()
        .expect("must fail");
    assert!(
        err.contains("HookProbe::bump") && err.contains("does not match"),
        "{err}"
    );
}

#[test]
fn a_trait_method_without_the_context_fails() {
    let surface = probe_surface().replace("eng: &mut dyn crate::probe::ProbeCtx, ", "");
    let err = codegen::generate(&probe_toml(), &reader(PROBE_SURFACE, surface))
        .err()
        .expect("must fail");
    assert!(
        err.contains("HookProbe::bump") && err.contains("must take"),
        "{err}"
    );
}

#[test]
fn a_context_must_be_a_name_and_a_type() {
    let toml = probe_toml().replace(
        "context = [\"eng\", \"&mut dyn crate::probe::ProbeCtx\"]",
        "context = [\"eng\"]",
    );
    let err = codegen::generate(&toml, &reader(PROBE_SURFACE, probe_surface()))
        .err()
        .expect("must fail");
    assert!(err.contains("context must be [name, type]"), "{err}");
}
