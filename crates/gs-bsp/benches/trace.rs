//! Traces per second on a real map. Reads `$TINYHLDS_DE_DUST2` (a Valve map the
//! operator supplies, never committed); skips when it is unset.

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use gs_bsp::Bsp;
use std::path::PathBuf;

/// Returns `None` (bench skipped) when `TINYHLDS_DE_DUST2` is unset or missing.
fn load_map() -> Option<(String, Bsp)> {
    let path = PathBuf::from(std::env::var_os("TINYHLDS_DE_DUST2")?);
    let bytes = std::fs::read(&path).ok()?;
    let bsp = Bsp::parse(&bytes).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
    Some((path.display().to_string(), bsp))
}

/// Random segments inside the world bounds, from a fixed xorshift seed.
fn segments(bsp: &Bsp, count: usize) -> Vec<([f32; 3], [f32; 3])> {
    let m = bsp.models[0];
    let mut state: u32 = 0x9E37_79B9;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        f32::from(u16::try_from(state >> 16).unwrap_or(0)) / 65536.0
    };
    let mut point = || {
        let mut p = [0.0f32; 3];
        for (i, v) in p.iter_mut().enumerate() {
            *v = m.mins[i] + (m.maxs[i] - m.mins[i]) * next();
        }
        p
    };
    (0..count).map(|_| (point(), point())).collect()
}

fn bench_traces(c: &mut Criterion) {
    let Some((name, bsp)) = load_map() else {
        eprintln!("skipping trace bench: TINYHLDS_DE_DUST2 unset or missing");
        return;
    };
    let segs = segments(&bsp, 4096);
    let mut group = c.benchmark_group(format!(
        "trace/{}",
        name.rsplit('/').next().unwrap_or("map")
    ));
    group.throughput(Throughput::Elements(1));
    for hull in 0..4 {
        let h = bsp.hull(0, hull).expect("world hull");
        group.bench_function(format!("hull{hull}"), |b| {
            let mut i = 0;
            b.iter(|| {
                let (s, e) = segs[i % segs.len()];
                i += 1;
                black_box(h.trace(black_box(s), black_box(e)))
            });
        });
    }
    group.finish();
}

criterion_group!(benches, bench_traces);
criterion_main!(benches);
