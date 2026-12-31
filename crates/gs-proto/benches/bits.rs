//! Writes 1 MiB of bits per iteration: 262,144 calls to `write_bits(_, 32)`,
//! each of which emits 4 bytes.

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use gs_proto::bits::{BitWriter, SizeBuf, PAD, SIZEBUF_ALLOW_OVERFLOW};

const MIB: usize = 1 << 20;
const WRITES: usize = MIB / 4;

fn write_one_mib() -> usize {
    let mut sb = SizeBuf::new(
        vec![0u8; MIB + PAD + 64],
        MIB + 64,
        0,
        SIZEBUF_ALLOW_OVERFLOW,
    );
    let mut w = BitWriter::start(&mut sb);
    for i in 0..WRITES {
        w.write_bits(black_box(i as u32 ^ 0x9e37_79b9), 32);
    }
    w.end();
    sb.cursize()
}

fn bench(c: &mut Criterion) {
    let mut group = c.benchmark_group("bits");
    group.throughput(Throughput::Bytes(MIB as u64));
    group.bench_function("write_bits_32_1MiB", |b| b.iter(write_one_mib));
    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
