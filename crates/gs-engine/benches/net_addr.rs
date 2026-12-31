//! The address compare/print work that runs once for each received packet and status row.

use std::net::{Ipv4Addr, SocketAddrV4};

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use gs_engine::net::{compare_socket_adr, socket_adr_to_string};

const CALLS: usize = 4096;

fn bench(c: &mut Criterion) {
    let address = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), 27005);
    let same = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), 27005);
    let mut group = c.benchmark_group("net_addr");
    group.throughput(Throughput::Elements(CALLS as u64));
    group.bench_function("before_socketaddr", |b| {
        b.iter(|| {
            for _ in 0..CALLS {
                black_box(address == same);
                black_box(address.to_string());
            }
        })
    });
    group.bench_function("after_net_helpers", |b| {
        b.iter(|| {
            for _ in 0..CALLS {
                black_box(compare_socket_adr(address, same));
                black_box(socket_adr_to_string(address));
            }
        })
    });
    group.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
