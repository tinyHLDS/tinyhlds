//! Deltas per second for `entity_state_t`.
//!
//! The table comes from the original game's MIT copy of delta.lst (the same file the unit tests
//! use). Each iteration runs over 4096 fixed random (from, to) pairs of the table's extent, with 1
//! to 8 bytes changed per pair.

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use gs_proto::bits::{BitReader, BitWriter, SizeBuf, PAD, SIZEBUF_ALLOW_OVERFLOW};
use gs_proto::delta::{self, lst, Delta};

const LST: &str = include_str!("../../../testdata/delta.lst");
const PAIRS: usize = 4096;
const BUF: usize = 1 << 20;
const TIME: f64 = 1000.0;
const MTIME: f64 = 1000.0;

struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

struct Pairs {
    extent: usize,
    from: Vec<Vec<u8>>,
    to: Vec<Vec<u8>>,
}

fn make_pairs(extent: usize) -> Pairs {
    let mut rng = Xorshift(0x9e37_79b9_7f4a_7c15);
    let mut from = Vec::with_capacity(PAIRS);
    let mut to = Vec::with_capacity(PAIRS);
    for _ in 0..PAIRS {
        let f: Vec<u8> = (0..extent).map(|_| rng.next() as u8).collect();
        let mut t = f.clone();
        let changes = 1 + (rng.next() % 8) as usize;
        for _ in 0..changes {
            let at = (rng.next() as usize) % extent;
            t[at] = rng.next() as u8;
        }
        from.push(f);
        to.push(t);
    }
    Pairs { extent, from, to }
}

/// Writes every pair into one buffer and returns it with each stream's offset.
fn write_all(d: &Delta, p: &Pairs) -> (Vec<u8>, usize, Vec<usize>) {
    let mut sb = SizeBuf::new(vec![0u8; BUF + PAD], BUF, 0, SIZEBUF_ALLOW_OVERFLOW);
    let mut offsets = Vec::with_capacity(PAIRS);
    for (f, t) in p.from.iter().zip(&p.to) {
        offsets.push(sb.cursize());
        let mut w = BitWriter::start(&mut sb);
        delta::write_delta(f, t, false, d, TIME, &mut w);
        w.end();
    }
    let n = sb.cursize();
    let mut data = sb.bytes().to_vec();
    data.resize(BUF + PAD, 0);
    (data, n, offsets)
}

fn bench(c: &mut Criterion) {
    let d = lst::load(LST, "entity_state_t").expect("entity_state_t in delta.lst");
    let p = make_pairs(d.min_len());
    let (stream, total, offsets) = write_all(&d, &p);
    let mut group = c.benchmark_group("delta");
    group.throughput(Throughput::Elements(PAIRS as u64));

    group.bench_function("write_delta_entity_state_t", |b| {
        b.iter(|| {
            let mut sb = SizeBuf::new(vec![0u8; BUF + PAD], BUF, 0, SIZEBUF_ALLOW_OVERFLOW);
            for (f, t) in p.from.iter().zip(&p.to) {
                let mut w = BitWriter::start(&mut sb);
                black_box(delta::write_delta(f, t, false, &d, TIME, &mut w));
                w.end();
            }
            sb.cursize()
        })
    });

    let sb = SizeBuf::new(stream, BUF, total, SIZEBUF_ALLOW_OVERFLOW);
    group.bench_function("parse_delta_entity_state_t", |b| {
        b.iter(|| {
            let mut to = vec![0u8; p.extent];
            for (i, f) in p.from.iter().enumerate() {
                to.copy_from_slice(f);
                let mut r = BitReader::start(&sb, offsets[i]);
                black_box(delta::parse_delta(f, &mut to, &d, MTIME, &mut r).expect("parse"));
            }
            to.len()
        })
    });
    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
