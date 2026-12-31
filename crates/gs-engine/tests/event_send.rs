//! A client event played in a datagram build goes out in that datagram: the queue is empty
//! after every tick, and the same ticks send more bytes than a server that plays nothing.
//! Env-gated on TINYHLDS_DE_DUST2; skipped when it is unset.

mod common;

use std::path::{Path, PathBuf};

use common::{Ack, CLIENTS};

const TICKS: u32 = 20;
/// Events each client's datagram build plays, so 32 clients play 64 a tick.
const PLAYS: u16 = 2;

/// Plays `playbacks` events per client per datagram over `TICKS` play ticks. Returns the
/// bytes sent and the bench, after each tick's queue check.
fn run(game: &Path, file: &[u8], playbacks: u16) -> usize {
    let mut bench = common::sign_on_playing(game, file, 1, CLIENTS as u16, playbacks);
    bench.play(Ack::Never);
    let mut bytes = 0;
    for _ in 0..TICKS {
        let (_, sent) = bench.tick();
        bytes += sent;
        for slot in 0..CLIENTS {
            assert_eq!(
                bench.signon.events_queued(slot),
                0,
                "slot {slot} kept an event past its datagram"
            );
        }
    }
    bytes
}

#[test]
fn queued_events_go_out_in_the_datagram_built_that_tick_and_not_again() {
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

    let quiet = run(game, &file, 0);
    let playing = run(game, &file, PLAYS);
    println!("bytes over {TICKS} ticks: {quiet} with no events, {playing} with {PLAYS} a client");
    assert!(
        playing > quiet,
        "the played events reach the datagrams: {playing} <= {quiet}"
    );
}
