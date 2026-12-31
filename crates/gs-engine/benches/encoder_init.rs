//! The already-initialized reference game encoder path runs once per encoded entity.

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use gs_engine::signon::EncoderInit;
use gs_hooks::surface::Encoder;

const CALLS: usize = 4096;

fn bench(c: &mut Criterion) {
    let initialized = EncoderInit::default();
    assert!(initialized.first(Encoder::Entity));
    let mut group = c.benchmark_group("encoder_init");
    group.throughput(Throughput::Elements(CALLS as u64));
    group.bench_function("first_after_init", |b| {
        b.iter(|| {
            for _ in 0..CALLS {
                black_box(initialized.first(Encoder::Entity));
            }
        })
    });
    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
