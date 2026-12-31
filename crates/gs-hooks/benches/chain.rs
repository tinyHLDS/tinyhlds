//! Cost of a hooked call at its call site: a direct call, an empty chain, and a
//! chain with one native handler that returns `Ignored`. The PLAN budget is: an
//! empty chain at most 1 ns over the direct call, one handler at most 5 ns.
//!
//! Each sample runs `CALLS` calls in a loop, as an engine call site would, so
//! divide the reported time by 1024 for the per-call cost. The chain goes
//! through `black_box` on every call, so its empty check cannot be hoisted out
//! of the loop. The variants run twice, interleaved, to show drift.
//!
//! Single-call samples with out-of-line wrappers were tried first: the harness
//! and wrapper frames swamped a call this short and the direct call measured
//! slower than the empty chain.

use criterion::{black_box, criterion_group, criterion_main, Criterion};
use gs_hooks::engine::precache_model::Chain;
use gs_hooks::{Status, PRIORITY_DEFAULT};

const CALLS: u32 = 1024;

/// The original call. It reads its state, so LLVM cannot fold it to a
/// constant, and it stays out of line, as an engine function would.
#[inline(never)]
fn orig(cx: &mut u64, name: &str) -> u32 {
    (*cx as u32).wrapping_add(name.len() as u32)
}

fn bench(c: &mut Criterion) {
    let name = "de_dust2";
    let empty = Chain::<u64>::default();
    let mut one = Chain::<u64>::default();
    one.on_pre(PRIORITY_DEFAULT, |_, _| Status::Ignored);

    let mut group = c.benchmark_group("hook_chain_x1024");
    for round in 0..2 {
        group.bench_function(format!("direct/{round}"), |b| {
            let mut cx = 0u64;
            b.iter(|| {
                let mut acc = 0u32;
                for _ in 0..CALLS {
                    acc = acc.wrapping_add(orig(&mut cx, black_box(name)));
                }
                acc
            });
        });
        // Control: the direct call plus the same `black_box` of the chain that
        // the chain variants pay. Its excess over `direct` is harness cost.
        group.bench_function(format!("direct_with_chain_load/{round}"), |b| {
            let mut cx = 0u64;
            b.iter(|| {
                let mut acc = 0u32;
                for _ in 0..CALLS {
                    black_box(&empty);
                    acc = acc.wrapping_add(orig(&mut cx, black_box(name)));
                }
                acc
            });
        });
        for (label, chain) in [("empty_chain", &empty), ("one_native_handler", &one)] {
            group.bench_function(format!("{label}/{round}"), |b| {
                let mut cx = 0u64;
                b.iter(|| {
                    let mut acc = 0u32;
                    for _ in 0..CALLS {
                        let r = black_box(chain).dispatch(&mut cx, black_box(name), orig);
                        acc = acc.wrapping_add(r);
                    }
                    acc
                });
            });
        }
    }
    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
