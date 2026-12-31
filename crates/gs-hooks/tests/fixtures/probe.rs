//! Declarations for tests/context.rs. build.rs lints them with
//! tests/fixtures/hooks.toml and generates the `hook_probe` chains from it.
//! They are not in the real hook table, which has no context owner yet.

/// The context a probe handler writes to and the original reads from.
pub trait ProbeCtx {
    fn set(&mut self, v: u32);
    fn get(&self) -> u32;
}

pub trait HookProbe {
    fn bump(&mut self, eng: &mut dyn crate::probe::ProbeCtx, n: u32) -> u32;
}
