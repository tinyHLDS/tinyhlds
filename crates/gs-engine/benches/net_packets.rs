//! Per-packet receive validation and split framing. These are the NET_QueuePacket and
//! NET_SendLong hot paths; Criterion retains the prior run for its before/after comparison.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use gs_engine::net::{frame, send_batch, server_refuses_datagram, Outgoing, SplitSeq, MAX_RECV};

const PACKETS: usize = 4096;

fn bench(c: &mut Criterion) {
    let normal = [0xff; 32];
    let mut full = [0; MAX_RECV];
    full[..4].copy_from_slice(&(-2i32).to_le_bytes());
    let mut group = c.benchmark_group("net_packets");
    group.throughput(Throughput::Elements(PACKETS as u64));
    group.bench_function("receive_validation", |b| {
        b.iter(|| {
            for packet in (0..PACKETS).map(|n| if n % 17 == 0 { &full[..] } else { &normal }) {
                black_box(server_refuses_datagram(black_box(packet)));
            }
        })
    });

    let to = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27015);
    let message = (0..MAX_RECV).map(|n| n as u8).collect::<Vec<_>>();
    group.throughput(Throughput::Bytes(message.len() as u64));
    group.bench_function("split_send", |b| {
        let mut seq = SplitSeq::default();
        let mut out = Vec::<Outgoing>::new();
        b.iter(|| {
            out.clear();
            frame(&mut seq, to, black_box(&message), &mut out);
            black_box(&out);
        })
    });

    let sender = UdpSocket::bind("127.0.0.1:0").expect("sender");
    let receiver = UdpSocket::bind("127.0.0.1:0").expect("receiver");
    receiver
        .set_nonblocking(true)
        .expect("nonblocking receiver");
    let to = match receiver.local_addr().expect("receiver address") {
        SocketAddr::V4(address) => address,
        SocketAddr::V6(_) => unreachable!(),
    };
    let running = Arc::new(AtomicBool::new(true));
    let draining = Arc::clone(&running);
    let drain = std::thread::spawn(move || {
        let mut buf = [0; 1400];
        while draining.load(Ordering::Relaxed) {
            while receiver.recv(&mut buf).is_ok() {}
            std::thread::yield_now();
        }
    });
    let packets = (0..PACKETS.min(32))
        .map(|_| Outgoing {
            to,
            data: vec![0; 256],
        })
        .collect::<Vec<_>>();
    group.throughput(Throughput::Bytes((packets.len() * 256) as u64));
    group.bench_function("batched_send", |b| {
        b.iter(|| black_box(send_batch(&sender, black_box(&packets))));
    });
    running.store(false, Ordering::Relaxed);
    drain.join().expect("drain thread");

    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
