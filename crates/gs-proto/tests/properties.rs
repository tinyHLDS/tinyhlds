//! Property checks that run on stable Rust without a fuzzer:
//! `read(write(x)) == x` over random sequences, and no-panic smoke tests for `BitReader`
//! over random buffers and for `Netchan` over forged packets (the stand-ins for the
//! cargo-fuzz targets).

use std::io::Write;

use bzip2::write::BzEncoder;
use bzip2::Compression;
use gs_proto::bits::{BitReader, BitWriter, SizeBuf, SIZEBUF_ALLOW_OVERFLOW};
use gs_proto::munge::com_munge2;
use gs_proto::netchan::{make_fragid, NetMessage, Netchan, NET_MAX_PAYLOAD};

/// xorshift64*; deterministic so failures reproduce.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
}

/// An empty buffer over bytes of an older message, which no write may let through.
fn fresh(maxsize: usize) -> SizeBuf {
    SizeBuf::new(vec![0xff; maxsize + 16], maxsize, 0, SIZEBUF_ALLOW_OVERFLOW)
}

#[derive(Debug, Clone, PartialEq)]
enum Op {
    Bit(i32),
    Bits(u32, i32),
    SBits(i32, i32),
    Str(Vec<u8>),
}

fn random_op(rng: &mut Rng) -> Op {
    match rng.range(0, 3) {
        0 => Op::Bit(rng.range(0, 1) as i32),
        1 => {
            let n = rng.range(1, 32) as i32;
            let mask = if n == 32 { u32::MAX } else { (1u32 << n) - 1 };
            Op::Bits(rng.next() as u32 & mask, n)
        }
        2 => {
            // read_sbits reads numbits-1 magnitude bits, so numbits >= 2.
            let n = rng.range(2, 31) as i32;
            let half = 1i64 << (n - 1);
            // Sign-magnitude: the magnitude has n-1 bits, so |v| < half.
            let v = rng.range(0, (2 * (half - 1)) as u64) as i64 - (half - 1);
            Op::SBits(v as i32, n)
        }
        _ => {
            // Bit strings stop at the first NUL.
            let len = rng.range(0, 20) as usize;
            Op::Str((0..len).map(|_| rng.range(1, 255) as u8).collect())
        }
    }
}

/// Reads `op` back with the same shape it was written with.
fn read_back(r: &mut BitReader, op: &Op) -> Op {
    match op {
        Op::Bit(_) => Op::Bit(r.read_one_bit()),
        Op::Bits(_, n) => Op::Bits(r.read_bits(*n), *n),
        Op::SBits(_, n) => Op::SBits(r.read_sbits(*n), *n),
        Op::Str(_) => Op::Str(r.read_bit_string()),
    }
}

#[test]
fn read_of_write_is_identity() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for case in 0..2_000 {
        let ops: Vec<Op> = (0..rng.range(1, 40)).map(|_| random_op(&mut rng)).collect();
        let mut sb = fresh(1024);
        {
            let mut w = BitWriter::start(&mut sb);
            for op in &ops {
                match op {
                    Op::Bit(v) => w.write_one_bit(*v),
                    Op::Bits(v, n) => w.write_bits(*v, *n),
                    Op::SBits(v, n) => w.write_sbits(*v, *n),
                    Op::Str(s) => w.write_bit_string(s),
                }
            }
            w.end();
        }
        assert_eq!(sb.flags() & 2, 0, "case {case}: unexpected overflow");

        let mut r = BitReader::start(&sb, 0);
        for (k, op) in ops.iter().enumerate() {
            // Bit strings contain no NUL, so they read back unchanged.
            assert_eq!(read_back(&mut r, op), *op, "case {case} op {k}");
        }
        let end = r.end();
        assert!(!end.badread, "case {case}: read past end");
    }
}

#[test]
fn random_buffers_never_panic_in_reader() {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let iterations = 20_000;
    for _ in 0..iterations {
        let maxsize = rng.range(1, 64) as usize;
        let data: Vec<u8> = (0..maxsize + 16).map(|_| rng.next() as u8).collect();
        let cursize = rng.range(0, maxsize as u64) as usize;
        let sb = SizeBuf::new(data, maxsize, cursize, SIZEBUF_ALLOW_OVERFLOW);
        let start = rng.range(0, 600) as usize;
        let mut r = BitReader::start(&sb, start);
        for _ in 0..rng.range(1, 12) {
            match rng.range(0, 8) {
                0 => {
                    r.read_one_bit();
                }
                1 => {
                    r.read_bits(rng.range(1, 32) as i32);
                }
                2 => {
                    r.read_sbits(rng.range(2, 32) as i32);
                }
                3 => {
                    r.peek_bits(rng.range(1, 32) as i32);
                }
                4 => {
                    r.read_bit_string();
                }
                5 => {
                    r.read_bit_data(rng.range(0, 64) as usize);
                }
                6 => {
                    r.read_bit_angle(rng.range(1, 22) as i32);
                }
                7 => {
                    r.read_bit_coord();
                }
                _ => {
                    let mut fa = [0f32; 3];
                    r.read_bit_vec3(&mut fa);
                }
            }
        }
        // Reaching here without a panic or an out-of-bounds index is the check.
        r.end();
    }
}

fn pick<T: Copy>(rng: &mut Rng, of: &[T]) -> T {
    of[rng.range(0, of.len() as u64 - 1) as usize]
}

fn bz2(data: &[u8]) -> Vec<u8> {
    let mut encoder = BzEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(data).expect("compress");
    encoder.finish().expect("finish")
}

/// What a hostile client puts in a fragment: the start of a message or file, or noise.
fn hostile_fragment(rng: &mut Rng, bomb: &[u8]) -> Vec<u8> {
    let mut data = match rng.range(0, 5) {
        0 => b"BZ2\0".to_vec(),
        1 => [b"BZ2\0", bomb].concat(),
        2 | 3 => {
            let names: [&[u8]; 7] = [
                b"!MD5",
                b"!MD5",
                b"",
                b"../../etc/x",
                b"maps/x.bsp",
                b"/abs",
                b"a\xff\\..\\b",
            ];
            let mut file = [
                pick(rng, &names),
                b"\0",
                pick(rng, &[b"bz2", b"no\0"]),
                b"\0",
            ]
            .concat();
            let size = pick(rng, &[0u32, 1, 15, 4096, 65536, 65537, u32::MAX]);
            file.extend_from_slice(&size.to_le_bytes());
            file.extend_from_slice(bomb);
            file
        }
        _ => Vec::new(),
    };
    let noise = rng.range(0, 40);
    data.extend((0..noise).map(|_| rng.next() as u8));
    data.truncate(pick(rng, &[0, 3, 30, 1024, 1024, 1025]));
    data
}

/// A packet with a valid outer layer, so that the channel reads what is inside.
fn hostile_packet(rng: &mut Rng, sequence: u32, bomb: &[u8]) -> Vec<u8> {
    if rng.range(0, 20) == 0 {
        return (0..rng.range(0, 40)).map(|_| rng.next() as u8).collect();
    }
    let with_fragments = rng.range(0, 4) != 0;
    let w1 = sequence | u32::from(with_fragments) << 30 | (rng.next() as u32 & 1) << 31;
    let w2 = pick(rng, &[0, sequence, 0x3fff_ffff]) | (rng.next() as u32 & 1) << 31;
    let mut packet = [w1.to_le_bytes(), w2.to_le_bytes()].concat();
    let mut body = Vec::new();
    if with_fragments {
        for _ in 0..2 {
            let present = pick(rng, &[0, 1, 1, 255]);
            packet.push(present);
            if present == 0 {
                continue;
            }
            let count = pick(rng, &[0, 1, 1, 1, 2, 3, 512, 1280, 0xffff]);
            let id = pick(rng, &[0, 1, 1, 1, 2, 3, count, 0xffff]);
            let data = hostile_fragment(rng, bomb);
            let odd = rng.range(0, 8) == 0;
            let start = if odd {
                rng.next() as u16
            } else {
                body.len() as u16
            };
            let length = if odd {
                rng.next() as u16
            } else {
                data.len() as u16
            };
            packet.extend_from_slice(&make_fragid(id, count).to_le_bytes());
            packet.extend_from_slice(&start.to_le_bytes());
            packet.extend_from_slice(&length.to_le_bytes());
            body.extend_from_slice(&data);
        }
    }
    packet.extend_from_slice(&body);
    packet.extend((0..rng.range(0, 30)).map(|_| rng.next() as u8));
    packet.truncate(4010);
    com_munge2(&mut packet[8..], sequence as u8 as i32);
    packet
}

#[test]
fn hostile_packets_never_panic_or_write_files() {
    let root = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("hostile_netchan");
    assert!(!root.exists());
    // One unpacks to less than a message may have, one to more.
    let bombs = [60_000, 1 << 20].map(|size| bz2(&vec![0; size]));
    assert!(bombs.iter().all(|bomb| bomb.len() < 900));
    let odd = [
        0.0,
        -1.0,
        0.5,
        4.0,
        80.0,
        65536.0,
        1e30,
        f32::NAN,
        f32::INFINITY,
    ];
    let mut rng = Rng(0x0D15_EA5E_F00D_CAFE);
    let (mut unpacked, mut dropped, mut copied_files) = (0, 0, 0);
    for session in 0..4_000 {
        let mut chan = Netchan::new(root.clone(), pick(&mut rng, &[1, 16, 256, 1024]));
        chan.env.dedicated = true;
        if session % 2 == 1 {
            let env = &mut chan.env;
            env.net_showpackets = pick(&mut rng, &odd);
            env.net_showdrop = pick(&mut rng, &odd);
            env.decompression = pick(&mut rng, &odd);
            env.decompression_max_ratio = pick(&mut rng, &odd);
            env.decompression_max_size = pick(&mut rng, &odd);
            env.decompression_min_failures = pick(&mut rng, &odd);
            env.decompression_max_failures = pick(&mut rng, &odd);
            env.decompression_min_failuretime = pick(&mut rng, &odd);
            env.decompression_punish = pick(&mut rng, &odd);
        }
        let mut sequence = 0;
        for _ in 0..20 {
            sequence += pick(&mut rng, &[0, 1, 1, 1, 1, 1000]);
            chan.env.realtime += 0.01;
            let mut msg =
                NetMessage::new(hostile_packet(&mut rng, sequence, &bombs[session / 2 % 2]));
            let len = msg.data.len();
            chan.process(&mut msg);
            assert!(msg.data.len() <= len);
            if chan.incoming_ready() {
                if chan.copy_normal_fragments(&mut msg) {
                    unpacked += usize::from(msg.data.len() > 1024);
                }
                assert!(msg.data.len() <= NET_MAX_PAYLOAD);
                if chan.copy_file_fragments(&mut msg) {
                    copied_files += 1;
                    let kept = chan
                        .tempbuffer
                        .as_ref()
                        .expect("only customizations are kept");
                    assert!(kept.len() <= NET_MAX_PAYLOAD);
                }
            }
            dropped += chan
                .log
                .drain(..)
                .filter(|line| matches!(line, gs_proto::netchan::Line::Drop(_)))
                .count();
            if rng.range(0, 3) == 0 {
                chan.write(&[7; 300]);
            }
            if let Some(packet) = chan.transmit(&[1; 50]) {
                assert!(packet.len() <= 4010);
            } else {
                chan.clear_message();
            }
        }
    }
    // The packets reach the code behind the checks.
    assert!(
        unpacked > 20 && dropped > 20 && copied_files > 20,
        "unpacked {unpacked}, dropped {dropped}, copied {copied_files}"
    );
    assert!(!root.exists(), "a dedicated server writes no received file");
}
