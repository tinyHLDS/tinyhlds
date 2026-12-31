//! One 64 KiB reliable message sent from one netchan to another over a
//! lossless, in-order, in-memory link. Each iteration builds both channels,
//! queues the message, and pumps packets (both directions, so acks flow) until
//! the receiver has the whole message. Packet copies and Munge2 are included.
//! Fragment size is 1024 bytes, so the message is 64 reliable batches sent
//! one at a time.
//!
//! `tick_32` is the steady state: 32 channels that each send a 400-byte datagram and read the
//! 60 bytes of their client, with 100 reliable bytes in one tick of eight.

use std::path::PathBuf;

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use gs_proto::netchan::{NetMessage, Netchan};

const MSG_LEN: usize = 64 * 1024;
const BLOCKSIZE: usize = 1024;

fn deliver_once(msg: &[u8]) -> usize {
    let mut a = Netchan::new(PathBuf::new(), BLOCKSIZE);
    let mut b = Netchan::new(PathBuf::new(), BLOCKSIZE);
    a.create_fragments(msg);
    let mut packets = 0usize;
    let mut out = NetMessage::default();
    while !b.incoming_ready() {
        let p = a.transmit(&[]).expect("no overflow");
        packets += 1;
        let mut m = NetMessage::new(p);
        b.process(&mut m);
        if b.incoming_ready() {
            break;
        }
        let q = b.transmit(&[]).expect("no overflow");
        packets += 1;
        let mut m = NetMessage::new(q);
        a.process(&mut m);
    }
    assert!(b.copy_normal_fragments(&mut out));
    assert_eq!(out.data.len(), msg.len());
    packets
}

fn tick(pairs: &mut [(Netchan, Netchan)], n: &mut u32) -> usize {
    *n += 1;
    let mut bytes = 0;
    for (server, client) in pairs {
        if n.is_multiple_of(8) {
            server.write(&[7; 100]);
        }
        let p = server.transmit(&[5; 400]).expect("no overflow");
        bytes += p.len();
        client.process(&mut NetMessage::new(p));
        let p = client.transmit(&[6; 60]).expect("no overflow");
        bytes += p.len();
        server.process(&mut NetMessage::new(p));
    }
    bytes
}

fn bench(c: &mut Criterion) {
    let msg: Vec<u8> = (0..MSG_LEN).map(|i| (i * 31 % 251) as u8).collect();
    let mut group = c.benchmark_group("netchan");
    group.throughput(Throughput::Bytes(MSG_LEN as u64));
    group.bench_function("reliable_64k", |b| {
        b.iter(|| deliver_once(black_box(&msg)));
    });
    let mut pairs: Vec<_> = (0..32)
        .map(|_| {
            let end = || Netchan::new(PathBuf::new(), BLOCKSIZE);
            (end(), end())
        })
        .collect();
    let mut n = 0;
    group.throughput(Throughput::Elements(32));
    group.bench_function("tick_32", |b| b.iter(|| tick(&mut pairs, &mut n)));
    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
