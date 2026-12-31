//! The split sequence is process-wide, so a client can distinguish an old map's pieces from a
//! later map's reply.

#[allow(dead_code)] // Each integration test compiles these shared helpers separately.
mod common;

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use tinyhlds::{start, Level, Log};

fn long_rules_split_sequences(sock: &UdpSocket, to: SocketAddr) -> Vec<i32> {
    sock.send_to(b"\xff\xff\xff\xffV\xff\xff\xff\xff", to)
        .expect("send A2S_RULES");
    let mut packet = [0; 2048];
    let (len, _) = sock.recv_from(&mut packet).expect("long A2S_RULES reply");
    assert!(
        packet[..len].starts_with(&[0xfe, 0xff, 0xff, 0xff]),
        "long A2S_RULES must use NET_SendLong"
    );
    vec![i32::from_le_bytes(packet[4..8].try_into().unwrap())]
}

fn drain_replies(sock: &UdpSocket) {
    let mut packet = [0; 2048];
    while sock.recv_from(&mut packet).is_ok() {}
}

fn wait_for_line(rx: &Receiver<String>, expected: &str) {
    loop {
        let line = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("console output while changing maps");
        if line.starts_with(expected) {
            return;
        }
    }
}

/// NET_SendLong's static sequence belongs to the process, rather than a map. Ending a map and
/// starting the next one must retain it so a remote client cannot mistake new split replies for
/// old ones.
#[test]
fn a_split_reply_sequence_continues_across_a_map_change() {
    let Some(game) =
        common::game_dir_or_skip("a_split_reply_sequence_continues_across_a_map_change")
    else {
        return;
    };
    let mut options = common::dust2(game, 0);
    options.cvars.extend([
        ("servercfgfile".to_string(), "no-such.cfg".to_string()),
        ("sv_contact".to_string(), "x".repeat(2000)),
    ]);
    let (line_tx, line_rx) = mpsc::channel();
    let log: Log = Box::new(move |_: Level, text: &str| {
        for line in text.lines() {
            let _ = line_tx.send(line.to_owned());
        }
    });
    let running = start(options, log).expect("start");
    let to = SocketAddr::V4(running.local_addr());
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind client");
    sock.set_read_timeout(Some(Duration::from_secs(2)))
        .expect("set timeout");

    let before = long_rules_split_sequences(&sock, to);
    running
        .send_console("shutdownserver")
        .expect("shutdownserver");
    running.send_console("status").expect("status");
    wait_for_line(&line_rx, "Can't \"status\", not connected");
    sock.set_nonblocking(true).expect("nonblocking drain");
    drain_replies(&sock);
    sock.set_nonblocking(false).expect("blocking replies");
    running.send_console("map de_dust2").expect("map");
    running
        .send_console("echo next map started")
        .expect("next-map marker");
    wait_for_line(&line_rx, "next map started");
    let after = long_rules_split_sequences(&sock, to);
    assert_eq!(
        after[0],
        before[before.len() - 1] + 1,
        "a map change reset NET_SendLong's sequence: before={before:?} after={after:?}"
    );
    running.stop().expect("stop");
}
