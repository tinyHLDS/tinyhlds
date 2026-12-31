//! Two netchan endpoints over a simulated link with 20% loss, 20% duplication
//! and reordering (a random packet is delivered from the queue each step). The
//! seed is fixed, so a failure replays exactly.
//!
//! Every reliable message must arrive exactly once and in the order it was
//! sent. Two kinds are checked:
//! - `write()` records on the reliable stream: 16-byte records, so every
//!   reliable packet is at least 16 bytes and never padded with svc_nop.
//! - `create_fragments()` messages of 1 to 3000 bytes on the normal fragment
//!   stream, with a 256-byte block size, so most of them are split into pieces.

use std::path::PathBuf;

use gs_proto::netchan::{NetMessage, Netchan};

const SEED: u64 = 0x5EED_1E6C_0FFE_E001;
const BLOCKSIZE: usize = 256;
const LOSS_PCT: u64 = 20;
const DUP_PCT: u64 = 20;
const MAX_STEPS: usize = 200_000;
/// Bytes written with `write()` and not yet received, kept well under
/// MAX_UDP_PACKET so the outgoing buffer never overflows.
const MAX_OUTSTANDING: usize = 2000;
const RECORD_LEN: usize = 16;

/// splitmix64: small, deterministic, no dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn percent(&mut self, p: u64) -> bool {
        self.next() % 100 < p
    }
}

/// Bytes of message `id`: its id, then a pattern that depends on id and index.
fn message(id: u32, len: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(len.max(4));
    v.extend_from_slice(&id.to_le_bytes());
    for i in 4..len {
        v.push((i as u32).wrapping_mul(id | 1).wrapping_add(id >> 3) as u8);
    }
    v.truncate(len);
    v
}

fn record(id: u32) -> Vec<u8> {
    message(id, RECORD_LEN)
}

/// One lossy, reordering, duplicating link between two endpoints.
struct Link {
    rng: Rng,
    /// Packets in flight to each endpoint: index 0 goes to `a`, 1 to `b`.
    queue: [Vec<Vec<u8>>; 2],
    dropped: usize,
    duplicated: usize,
    reordered: usize,
}

impl Link {
    fn new(seed: u64) -> Self {
        Self {
            rng: Rng(seed),
            queue: [Vec::new(), Vec::new()],
            dropped: 0,
            duplicated: 0,
            reordered: 0,
        }
    }

    /// Puts one packet from an endpoint on the wire towards `dest`.
    fn send(&mut self, dest: usize, packet: Vec<u8>) {
        if self.rng.percent(LOSS_PCT) {
            self.dropped += 1;
            return;
        }
        if self.rng.percent(DUP_PCT) {
            self.duplicated += 1;
            self.queue[dest].push(packet.clone());
        }
        self.queue[dest].push(packet);
    }

    /// Takes a random packet for `dest`, so later packets can overtake earlier ones.
    fn take(&mut self, dest: usize) -> Option<Vec<u8>> {
        let q = &mut self.queue[dest];
        if q.is_empty() {
            return None;
        }
        let i = self.rng.below(q.len());
        if i + 1 != q.len() {
            self.reordered += 1;
        }
        Some(q.swap_remove(i))
    }
}

/// One step for one endpoint: transmit (so acks flow even when idle), then
/// process one packet from the wire that is addressed to it.
fn step(
    link: &mut Link,
    me: &mut Netchan,
    me_id: usize,
    received: &mut Vec<u8>,
    frags: &mut Vec<Vec<u8>>,
) {
    if let Some(p) = me.transmit(&[]) {
        link.send(1 - me_id, p);
    }
    if let Some(p) = link.take(me_id) {
        // Bit 31 of the sequence word marks a reliable packet. Only those carry
        // reliable payload. Ack-only packets are padded with svc_nop bytes, which
        // process() returns as payload too, so they are skipped here.
        let reliable = p.get(3).is_some_and(|b| b & 0x80 != 0);
        let mut m = NetMessage::new(p);
        if me.process(&mut m) && reliable {
            // m.data keeps the 8-byte header; the payload starts at readcount.
            received.extend_from_slice(&m.data[m.readcount..]);
        }
    }
    while me.incoming_ready() {
        let mut m = NetMessage::default();
        assert!(me.copy_normal_fragments(&mut m), "ready but no message");
        frags.push(m.data);
    }
}

/// The run must have seen every kind of fault, or it proves nothing.
fn assert_faults(link: &Link) {
    assert!(link.dropped > 0, "no packet was dropped");
    assert!(link.duplicated > 0, "no packet was duplicated");
    assert!(link.reordered > 0, "no packet was reordered");
}

fn pair() -> (Netchan, Netchan) {
    (
        Netchan::new(PathBuf::new(), BLOCKSIZE),
        Netchan::new(PathBuf::new(), BLOCKSIZE),
    )
}

#[test]
fn reliable_stream_arrives_once_and_in_order_over_lossy_link() {
    const RECORDS: u32 = 400;
    let (mut a, mut b) = pair();
    let mut link = Link::new(SEED);
    let mut written = 0u32;
    let mut stream = Vec::new();
    let mut frags = Vec::new();

    let mut steps = 0;
    while stream.len() < RECORDS as usize * RECORD_LEN {
        steps += 1;
        assert!(steps < MAX_STEPS, "stalled after {} bytes", stream.len());
        let outstanding = written as usize * RECORD_LEN - stream.len();
        if written < RECORDS && outstanding + RECORD_LEN <= MAX_OUTSTANDING {
            a.write(&record(written));
            written += 1;
        }
        step(&mut link, &mut a, 0, &mut Vec::new(), &mut Vec::new());
        step(&mut link, &mut b, 1, &mut stream, &mut frags);
    }

    // Anything still on the wire must not produce a second copy.
    for _ in 0..2000 {
        step(&mut link, &mut a, 0, &mut Vec::new(), &mut Vec::new());
        step(&mut link, &mut b, 1, &mut stream, &mut frags);
    }
    assert!(
        frags.is_empty(),
        "write() records must not use the fragment stream"
    );

    assert_faults(&link);
    let expected: Vec<u8> = (0..RECORDS).flat_map(record).collect();
    assert_eq!(stream.len(), expected.len(), "delivered byte count");
    assert!(
        stream == expected,
        "reliable stream differs from what was sent"
    );
}

#[test]
fn fragmented_messages_arrive_once_and_in_order_over_lossy_link() {
    const MESSAGES: u32 = 120;
    let mut rng = Rng(SEED ^ 0xF2A6);
    let sent: Vec<Vec<u8>> = (0..MESSAGES)
        .map(|id| {
            let len = 1 + rng.below(3000);
            message(id, len)
        })
        .collect();
    let (mut a, mut b) = pair();
    for m in &sent {
        a.create_fragments(m);
    }
    let mut link = Link::new(SEED);
    let mut received = Vec::new();
    let mut frags = Vec::new();

    let mut steps = 0;
    while frags.len() < sent.len() {
        steps += 1;
        assert!(steps < MAX_STEPS, "stalled after {} messages", frags.len());
        step(&mut link, &mut a, 0, &mut Vec::new(), &mut Vec::new());
        step(&mut link, &mut b, 1, &mut received, &mut frags);
    }

    for _ in 0..2000 {
        step(&mut link, &mut a, 0, &mut Vec::new(), &mut Vec::new());
        step(&mut link, &mut b, 1, &mut received, &mut frags);
    }
    assert!(
        received.is_empty(),
        "fragment messages must not leak onto the reliable stream"
    );
    assert_eq!(frags.len(), sent.len(), "message count");
    assert_faults(&link);
    for (i, (got, want)) in frags.iter().zip(&sent).enumerate() {
        assert!(
            got == want,
            "message {i}: {} bytes, want {} bytes",
            got.len(),
            want.len()
        );
    }
}

#[test]
fn net_drop_counts_the_packets_lost_just_before_each_accepted_one() {
    let (mut a, mut b) = pair();
    let packets: Vec<Vec<u8>> = (0..5).map(|_| a.transmit(&[]).expect("packet")).collect();
    let mut drops = Vec::new();
    for i in [0, 1, 4] {
        assert!(b.process(&mut NetMessage::new(packets[i].clone())));
        drops.push(b.net_drop());
    }
    assert_eq!(drops, [0, 0, 2]);
}
