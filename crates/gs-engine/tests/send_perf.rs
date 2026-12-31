//! Build-phase scaling of the datagram worker pool on de_dust2, 32 clients, every
//! client due every tick. Ignored by default. Run it in release:
//!
//!     TINYHLDS_DE_DUST2=<path>/maps/de_dust2.bsp \
//!         cargo test --release -p gs-engine -- --ignored --nocapture send_perf
//!
//! Each worker count gets a fresh server, signed on the same way, then runs
//! `PLAY_TICKS` ticks twice over: once with clients that ack every frame with clc_delta,
//! as a real client does in play (delta records against the acked frame), and once with
//! clients that never ack (a full update with SV_FindBestBaseline on every packet). The
//! table reports the median and p99 of the build phase and of the whole tick, and an
//! FNV-1a 64 hash of every byte the server sends during the play ticks, which the
//! output checks compare across changes. The test asserts nothing about speed.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::Ack;

const PLAY_TICKS: u32 = 600;
const WORKERS: [usize; 3] = [1, 2, 4];

fn percentile(sorted: &[Duration], pct: usize) -> Duration {
    let idx = (sorted.len() * pct / 100).min(sorted.len() - 1);
    sorted[idx]
}

/// Signs on `CLIENTS` clients on the real map with `workers` build workers, then
/// times `PLAY_TICKS` play ticks. Returns (build, whole tick, packets per tick, bytes
/// per packet, FNV-1a of the bytes sent during the play ticks).
fn measure(
    game: &Path,
    file: &[u8],
    workers: usize,
    ack: Ack,
) -> (Vec<Duration>, Vec<Duration>, f64, f64, u64) {
    let mut bench = common::sign_on(game, file, workers, common::CLIENTS as u16);
    bench.play(ack);

    let mut build = Vec::with_capacity(PLAY_TICKS as usize);
    let mut whole = Vec::with_capacity(PLAY_TICKS as usize);
    let (mut packets, mut bytes) = (0usize, 0usize);
    for _ in 0..PLAY_TICKS {
        let started = Instant::now();
        let (n, b) = bench.tick();
        packets += n;
        bytes += b;
        whole.push(started.elapsed());
        build.push(bench.signon.last_build_time());
    }
    let per_tick = packets as f64 / f64::from(PLAY_TICKS);
    let per_packet = bytes as f64 / packets.max(1) as f64;
    (build, whole, per_tick, per_packet, bench.hash())
}

fn sorted(mut v: Vec<Duration>) -> Vec<Duration> {
    v.sort_unstable();
    v
}

#[test]
#[ignore = "perf: run in release with TINYHLDS_DE_DUST2 set"]
fn send_perf() {
    let Some(path) = std::env::var_os("TINYHLDS_DE_DUST2") else {
        eprintln!("skipped: TINYHLDS_DE_DUST2 is not set");
        return;
    };
    let path = PathBuf::from(path);
    let file = std::fs::read(&path).expect("read de_dust2.bsp");
    let game = path
        .parent()
        .and_then(Path::parent)
        .expect("game dir above maps/");

    for ack in [Ack::Delta, Ack::Never] {
        println!("ack {ack:?}");
        println!("workers  build p50 (us)  build p99 (us)  tick p50 (us)  tick p99 (us)  build share  pkts/tick  bytes/pkt  fnv1a(play bytes)");
        let mut base_build_p50 = None;
        for workers in WORKERS {
            let (build, whole, per_tick, per_packet, hash) = measure(game, &file, workers, ack);
            let build = sorted(build);
            let whole = sorted(whole);
            let b50 = percentile(&build, 50);
            let share = b50.as_secs_f64() / percentile(&whole, 50).as_secs_f64();
            let base = *base_build_p50.get_or_insert(b50);
            println!(
                "{workers:>7}  {:>15.1}  {:>15.1}  {:>13.1}  {:>13.1}  {:>10.0}%  {per_tick:>8.1}  {per_packet:>9.1}  {hash:016x}   build speedup {:.2}x",
                b50.as_secs_f64() * 1e6,
                percentile(&build, 99).as_secs_f64() * 1e6,
                percentile(&whole, 50).as_secs_f64() * 1e6,
                percentile(&whole, 99).as_secs_f64() * 1e6,
                share * 100.0,
                base.as_secs_f64() / b50.as_secs_f64(),
            );
        }
    }
}
