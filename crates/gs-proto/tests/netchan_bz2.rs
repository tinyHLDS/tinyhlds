//! A normal fragment stream whose payload is `"BZ2\0"` plus a real bzip2 stream
//! must come back, after reassembly, as the original bytes. The payload is
//! built here: `create_fragments` sends a message that starts with the magic as it
//! is. The link is lossless: the loss path is covered by netchan_link.rs.

use std::io::Write;
use std::path::PathBuf;

use bzip2::write::BzEncoder;
use bzip2::Compression;
use gs_proto::netchan::{Line, NetMessage, Netchan};

const BLOCKSIZE: usize = 256;

fn bz2(data: &[u8]) -> Vec<u8> {
    let mut enc = BzEncoder::new(Vec::new(), Compression::best());
    enc.write_all(data).expect("compress");
    enc.finish().expect("finish")
}

/// Sends `payload` as one normal message and returns what the receiver gets, or None when it
/// drops the sender.
fn deliver(payload: &[u8]) -> Option<Vec<u8>> {
    let mut a = Netchan::new(PathBuf::new(), BLOCKSIZE);
    let mut b = Netchan::new(PathBuf::new(), BLOCKSIZE);
    a.create_fragments(payload);
    for _ in 0..10_000 {
        let p = a.transmit(&[]).expect("no overflow");
        let mut m = NetMessage::new(p);
        b.process(&mut m);
        if b.incoming_ready() {
            let mut out = NetMessage::default();
            let copied = b.copy_normal_fragments(&mut out);
            let drop = Line::Drop("Malformed/abnormal compressed data");
            assert_eq!(b.log.contains(&drop), !copied);
            return copied.then_some(out.data);
        }
        let q = b.transmit(&[]).expect("no overflow");
        let mut m = NetMessage::new(q);
        a.process(&mut m);
    }
    panic!("message never completed");
}

#[test]
fn bz2_fragment_stream_decompresses_to_original() {
    // 16 letters chosen by a fixed LCG: about 4 bits of entropy per byte, so
    // the bzip2 stream is still several fragments long.
    let mut state = 0x2545_F491u32;
    let original: Vec<u8> = (0..20_000)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            b'a' + ((state >> 24) & 0xf) as u8
        })
        .collect();
    let mut payload = b"BZ2\0".to_vec();
    payload.extend_from_slice(&bz2(&original));
    assert!(payload.len() > BLOCKSIZE * 4, "payload must fragment");

    assert_eq!(deliver(&payload), Some(original));
}

#[test]
fn bz2_fragment_stream_with_corrupt_stream_drops_the_sender() {
    // The header is valid but the stream is not.
    let mut payload = b"BZ2\0".to_vec();
    payload.extend_from_slice(&[b'x'; 600]);
    assert!(payload.len() > BLOCKSIZE);

    assert_eq!(deliver(&payload), None);
}
