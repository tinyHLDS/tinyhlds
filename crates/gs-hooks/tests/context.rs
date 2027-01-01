//! The context parameter of the codegen. The chain is generated from
//! tests/fixtures/hooks.toml by build.rs; it has an `eng` parameter after
//! `&mut self` that every handler and the original receive.

#[path = "fixtures/probe.rs"]
#[allow(dead_code)]
mod probe;

// The generated code names the crate root's items, as in the gs-hooks crate.
use gs_hooks::{ended, HookId, Priority, Slots, Status};
include!(concat!(env!("OUT_DIR"), "/probe_hooks_gen.rs"));

use gs_hooks::PRIORITY_DEFAULT;
use probe::ProbeCtx;

/// The engine side of the probe: one `u32` cell.
struct Eng(u32);

impl ProbeCtx for Eng {
    fn set(&mut self, v: u32) {
        self.0 = v;
    }

    fn get(&self) -> u32 {
        self.0
    }
}

/// A pre handler writes through `eng`; the original reads the same context
/// and sees the write.
#[test]
fn a_pre_handler_writes_through_the_context_and_the_original_sees_it() {
    let mut chain = hook_probe::bump::Chain::<Vec<String>>::default();
    chain.on_pre(PRIORITY_DEFAULT, |log, eng, args| {
        eng.set(args.n * 10);
        log.push("pre".to_string());
        Status::Ignored
    });
    let mut log = Vec::new();
    let mut eng = Eng(0);
    let ret = chain.dispatch(&mut log, &mut eng, 4, |log, eng, n| {
        log.push(format!("orig {n}"));
        eng.get() + 1
    });
    assert_eq!(ret, 41);
    assert_eq!(log, ["pre", "orig 4"]);
    assert_eq!(eng.get(), 40);
}

/// With no handler the context still reaches the original.
#[test]
fn an_empty_chain_passes_the_context_to_the_original() {
    let chain = hook_probe::bump::Chain::<()>::default();
    let mut eng = Eng(7);
    let ret = chain.dispatch(&mut (), &mut eng, 1, |_, eng, n| eng.get() + n);
    assert_eq!(ret, 8);
}

/// A post handler also receives the context.
#[test]
fn a_post_handler_receives_the_context() {
    let mut chain = hook_probe::bump::Chain::<()>::default();
    chain.on_post(PRIORITY_DEFAULT, |_, eng, _args, ret| {
        eng.set(*ret);
        Status::Ignored
    });
    let mut eng = Eng(0);
    let ret = chain.dispatch(&mut (), &mut eng, 2, |_, eng, n| {
        eng.set(n);
        n + 5
    });
    assert_eq!(ret, 7);
    assert_eq!(eng.get(), 7);
}
