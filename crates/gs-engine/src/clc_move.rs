//! The clc_move message: SV_ParseMove's header, checksum and usercmd deltas, and MSG_ReadUsercmd.

use gs_pm::UserCmd;
use gs_proto::bits::{BitError, BitReader, SizeBuf, PAD};
use gs_proto::crc::com_block_sequence_crc_byte;
use gs_proto::delta::{parse_delta, Delta, DeltaError};
use gs_proto::msg::normalize_usercmd_angles;
use gs_proto::munge::com_unmunge;
use gs_proto::netchan::{NetMessage, NET_MAX_PAYLOAD};

/// `CMD_MAXBACKUP`.
pub const CMD_MAXBACKUP: usize = 64;
/// One usercmd_t in its wire layout. Deltas are taken against these bytes.
pub use gs_proto::msg::{UserCmdImage, USERCMD_EXTENT};

/// The `lerp_msec` field of a usercmd: the i16 at bytes 0-1 of the layout (layout.rs USERCMD_T).
pub fn lerp_msec(img: &UserCmdImage) -> i16 {
    i16::from_le_bytes([img[0], img[1]])
}

/// The commands and header of one clc_move, as SV_ParseMove reads them. A client keeps one for
/// all its moves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParsedMove {
    /// The packet loss in percent: `packetLossByte & 0x7F`.
    pub packet_loss: u8,
    /// Commands sent for the newest packets.
    pub numcmds: usize,
    /// Older commands repeated from earlier packets.
    pub numbackup: usize,
    /// All `numcmds + numbackup` commands. Index 0 is the most recent
    /// (`CMD_MOSTRECENT`), and the last index is the oldest.
    pub cmds: Vec<UserCmdImage>,
    /// Whether the checksum matched the unmunged bytes. The caller decides
    /// what a mismatch costs.
    pub checksum_ok: bool,
}

/// Why a clc_move could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveError {
    /// The length is zero or runs past the message buffer: the client is dropped.
    InvalidLength(i32),
    /// `numcmds + numbackup` is past the limit: the client is dropped.
    TooManyCmds(i32),
    /// A read ran past the packet or a delta was malformed: the original stops reading the packet.
    BadRead,
    /// MSG_ReadBits called Sys_Error for a client delta field wider than 32 bits.
    Fatal(BitError),
}

/// Up to the command run: reads
/// `mlen`, the checksum byte, unmunges the body with `sequence`, then reads
/// the packet loss, the counts and the usercmds into `out`. The usercmds are deltas,
/// oldest first, each against the one before it (the first against a null cmd).
/// On return `msg.readcount` is past the last bit read, and after an error `msg.badread` is set.
///
/// `loopback` gets the top bit of the loss byte (the client wants to hear its own voice,
/// `voice_loopback`) as soon as that byte is read, so a move that fails later still sets it.
/// A count past the end reads as -1, as MSG_ReadByte gives, so a sum below zero is too many.
///
/// A length past the packet but inside the message buffer is no error of its own. The bytes
/// there, which the original has from older packets, are zeros here.
pub fn read_move(
    msg: &mut NetMessage,
    usercmd: &Delta,
    sequence: u32,
    mtime0: f64,
    loopback: &mut bool,
    out: &mut ParsedMove,
) -> Result<(), MoveError> {
    let mlen = msg.read_byte().map_or(-1, i32::from);
    let cbchecksum = msg.read_byte().unwrap_or(0xFF);
    let start = msg.readcount;
    let end = start + mlen.max(0) as usize;
    if mlen <= 0 || end > NET_MAX_PAYLOAD {
        msg.badread = true;
        return Err(MoveError::InvalidLength(mlen));
    }
    // The bit reader wants room behind the bytes. It borrows the packet for the read.
    let cursize = msg.data.len();
    msg.data.resize(cursize.max(end) + PAD, 0);
    com_unmunge(&mut msg.data[start..end], sequence as i32);
    let buf = SizeBuf::new(std::mem::take(&mut msg.data), cursize, cursize, 0);
    let read = read_cmds(&buf, &mut msg.readcount, usercmd, mtime0, loopback, out);
    // The checksum covers the unmunged bytes from the loss byte to the end of the usercmds.
    if read.is_ok() {
        let body = &buf.bytes()[start..msg.readcount];
        let calc = com_block_sequence_crc_byte(body, body.len(), sequence as i32);
        out.checksum_ok = calc == cbchecksum;
    }
    msg.data = buf.into_data();
    msg.data.truncate(cursize);
    msg.badread |= read.is_err();
    read
}

/// The unmunged body of a move: the loss byte, the counts and the usercmds.
fn read_cmds(
    buf: &SizeBuf,
    readcount: &mut usize,
    usercmd: &Delta,
    mtime0: f64,
    loopback: &mut bool,
    out: &mut ParsedMove,
) -> Result<(), MoveError> {
    let mut read_byte = || {
        let b = *buf.bytes().get(*readcount)?;
        *readcount += 1;
        Some(b)
    };
    let loss_byte = read_byte().unwrap_or(0xFF);
    *loopback = loss_byte >> 7 != 0;
    let numbackup = read_byte().map_or(-1, i32::from);
    let numcmds = read_byte().map_or(-1, i32::from);
    let totalcmds = numcmds + numbackup;
    if !(0..CMD_MAXBACKUP as i32 - 1).contains(&totalcmds) {
        return Err(MoveError::TooManyCmds(totalcmds));
    }
    // A missing count with a sum of zero or more reads no command and ends as a bad read.
    let (Ok(numbackup), Ok(numcmds)) = (usize::try_from(numbackup), usize::try_from(numcmds))
    else {
        return Err(MoveError::BadRead);
    };
    (out.packet_loss, out.numcmds, out.numbackup) = (loss_byte & 0x7F, numcmds, numbackup);
    out.cmds.clear();
    out.cmds.resize(numcmds + numbackup, [0; USERCMD_EXTENT]);

    let mut from = [0u8; USERCMD_EXTENT];
    // SV_ParseMove reads from the oldest command (the last index) to the newest.
    for to in out.cmds.iter_mut().rev() {
        let mut br = BitReader::start(buf, *readcount);
        match parse_delta(&from, to, usercmd, mtime0, &mut br) {
            Ok(_) => {}
            Err(DeltaError::Bits(error)) => return Err(MoveError::Fatal(error)),
            Err(DeltaError::Overrun) => return Err(MoveError::BadRead),
        }
        let end = br.end();
        if end.badread {
            return Err(MoveError::BadRead);
        }
        *readcount = end.readcount;
        // MSG_ReadUsercmd normalizes the view angles, and the next delta is taken from that.
        normalize_usercmd_angles(to);
        from = *to;
    }
    Ok(())
}

/// The usercmd_t fields the movement reads, at the offsets of the layout table.
pub fn decode(img: &UserCmdImage) -> UserCmd {
    UserCmd {
        msec: img[2],
        viewangles: [f32_at(img, 4), f32_at(img, 8), f32_at(img, 12)],
        forwardmove: f32_at(img, 16),
        sidemove: f32_at(img, 20),
        upmove: f32_at(img, 24),
        lightlevel: img[28],
        buttons: u16::from_le_bytes([img[30], img[31]]),
        impulse: img[32],
    }
}

fn f32_at(img: &UserCmdImage, at: usize) -> f32 {
    f32::from_le_bytes([img[at], img[at + 1], img[at + 2], img[at + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use gs_proto::bits::BitWriter;
    use gs_proto::delta::write_delta;
    use gs_proto::munge::com_munge;
    use std::path::Path;

    const SEQ: u32 = 7;

    fn image(c: &UserCmd) -> UserCmdImage {
        let mut img = [0u8; USERCMD_EXTENT];
        img[2] = c.msec;
        for (i, a) in c.viewangles.iter().enumerate() {
            img[4 + 4 * i..8 + 4 * i].copy_from_slice(&a.to_le_bytes());
        }
        img[16..20].copy_from_slice(&c.forwardmove.to_le_bytes());
        img[20..24].copy_from_slice(&c.sidemove.to_le_bytes());
        img[24..28].copy_from_slice(&c.upmove.to_le_bytes());
        img[28] = c.lightlevel;
        img[30..32].copy_from_slice(&c.buttons.to_le_bytes());
        img[32] = c.impulse;
        img
    }

    fn usercmd_table() -> Delta {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
        let tables =
            crate::signon::load_delta_tables(&crate::fs::GameFs::of_game(&dir)).expect("delta.lst");
        tables
            .into_iter()
            .find(|d| d.name == "usercmd_t")
            .expect("usercmd_t")
    }

    /// Builds the clc_move bytes after the clc op: length, checksum, then the
    /// munged body. `cmds[0]` is the newest, and `numcmds` of them are new.
    fn encode(cmds: &[UserCmdImage], numcmds: u8, loss: u8, d: &Delta) -> Vec<u8> {
        let mut sb = SizeBuf::new(vec![0u8; 512 + PAD], 512, 0, 0);
        sb.write_byte(loss);
        sb.write_byte((cmds.len() as u8) - numcmds);
        sb.write_byte(numcmds);
        // MSG_WriteUsercmd: each command is its own bit run, byte aligned.
        let mut from = [0u8; USERCMD_EXTENT];
        for to in cmds.iter().rev() {
            let mut bw = BitWriter::start(&mut sb);
            write_delta(&from, to, true, d, 0.0, &mut bw);
            bw.end();
            from = *to;
        }
        let mut body = sb.bytes().to_vec();
        let checksum = com_block_sequence_crc_byte(&body, body.len(), SEQ as i32);
        com_munge(&mut body, SEQ as i32);
        let mut out = vec![body.len() as u8, checksum];
        out.extend_from_slice(&body);
        out
    }

    fn sample(msec: u8, yaw: f32, fwd: f32) -> UserCmdImage {
        image(&UserCmd {
            msec,
            viewangles: [0.0, yaw, 0.0],
            forwardmove: fwd,
            sidemove: -20.0,
            upmove: 0.0,
            lightlevel: 3,
            buttons: 0x0009,
            impulse: 0,
        })
    }

    fn read(msg: &mut NetMessage, d: &Delta, loopback: &mut bool) -> Result<ParsedMove, MoveError> {
        let mut parsed = ParsedMove::default();
        read_move(msg, d, SEQ, 0.0, loopback, &mut parsed).map(|()| parsed)
    }

    #[test]
    fn usercmd_deltas_round_trip_with_packet_loss_and_checksum() {
        let d = usercmd_table();
        let newest = sample(10, 90.0, 400.0);
        let older = sample(9, 85.0, 400.0);
        let bytes = encode(&[newest, older], 1, 0x85, &d);

        let mut msg = NetMessage::new(bytes.clone());
        let parsed = read(&mut msg, &d, &mut false).expect("parse");
        assert_eq!(
            parsed.packet_loss, 0x05,
            "the high bit is loopback, not loss"
        );
        assert_eq!((parsed.numcmds, parsed.numbackup), (1, 1));
        assert!(parsed.checksum_ok);
        assert_eq!(msg.readcount, bytes.len());
        // The view angles are sent quantized (16-bit angles), so they match within a hundredth.
        for (got, want) in [(&parsed.cmds[0], &newest), (&parsed.cmds[1], &older)] {
            let (g, w) = (decode(got), decode(want));
            assert_eq!(
                (g.msec, g.forwardmove, g.sidemove),
                (w.msec, w.forwardmove, w.sidemove)
            );
            assert_eq!(
                (g.lightlevel, g.buttons, g.impulse),
                (w.lightlevel, w.buttons, w.impulse)
            );
            assert!(
                (g.viewangles[1] - w.viewangles[1]).abs() < 0.01,
                "{g:?} vs {w:?}"
            );
        }

        // A flipped body byte changes the unmunged bytes, so the checksum fails or the read does.
        let mut bad = bytes;
        let last = bad.len() - 1;
        bad[last] ^= 0x10;
        let mut msg = NetMessage::new(bad);
        let outcome = read(&mut msg, &d, &mut false);
        assert!(outcome.map_or(true, |p| !p.checksum_ok));
    }

    /// A client reaches MSG_ReadBits through usercmd_t. The original engine Sys_Errors rather than
    /// letting that client abort the process with a language runtime panic.
    #[test]
    fn a_client_usercmd_with_33_bits_gets_the_engine_fatal() {
        let d = usercmd_table();
        let mut fields = d.fields().to_vec();
        fields[1].significant_bits = 33; // msec, which sample() changes from the null command.
        let bad = Delta::new(d.name.clone(), d.encoder.clone(), fields);
        let bytes = encode(&[sample(10, 90.0, 400.0)], 1, 0, &bad);

        let outcome = read(&mut NetMessage::new(bytes), &bad, &mut false);
        assert_eq!(outcome, Err(MoveError::Fatal(BitError::ReadBits(33))));
        assert_eq!(
            BitError::ReadBits(33).message(),
            "MSG_ReadBits: invalid numbits 33\n"
        );
    }

    /// x86 reads a negative field count through undefined memory; a malicious client must not
    /// turn that legacy undefined behavior into a Rust process panic.
    #[test]
    fn a_client_usercmd_with_a_negative_bit_count_only_badreads() {
        let d = usercmd_table();
        let mut fields = d.fields().to_vec();
        fields[1].significant_bits = -1; // msec, which sample() changes from the null command.
        let bad = Delta::new(d.name.clone(), d.encoder.clone(), fields);
        let bytes = encode(&[sample(10, 90.0, 400.0)], 1, 0, &bad);

        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            read(&mut NetMessage::new(bytes), &bad, &mut false)
        }));
        assert_eq!(
            result.expect("a malformed usercmd must not panic"),
            Err(MoveError::BadRead)
        );
    }

    /// A move body of just these header bytes, munged like a client sends it.
    fn header_only(header: &[u8]) -> NetMessage {
        let mut body = header.to_vec();
        com_munge(&mut body, SEQ as i32);
        let mut out = vec![body.len() as u8, 0];
        out.extend_from_slice(&body);
        NetMessage::new(out)
    }

    #[test]
    fn loopback_is_set_even_when_the_move_fails() {
        let d = usercmd_table();
        // Both counts missing read as -1: a sum below zero is too many commands.
        let mut loopback = false;
        let outcome = read(&mut header_only(&[0x80]), &d, &mut loopback);
        assert_eq!(outcome, Err(MoveError::TooManyCmds(-2)));
        assert!(
            loopback,
            "the bit is kept from the loss byte before the drop"
        );
        // One backup and a missing numcmds sum to zero: no drop, the read is bad.
        let mut loopback = false;
        let outcome = read(&mut header_only(&[0x85, 1]), &d, &mut loopback);
        assert_eq!(outcome, Err(MoveError::BadRead));
        assert!(loopback);
        // A clear bit clears it again.
        let outcome = read(&mut header_only(&[0x05, 0]), &d, &mut loopback);
        assert_eq!(outcome, Err(MoveError::TooManyCmds(-1)));
        assert!(!loopback);
    }

    #[test]
    fn a_zero_length_move_is_an_invalid_length() {
        let d = usercmd_table();
        let mut msg = NetMessage::new(vec![0, 0, 0]);
        assert_eq!(
            read(&mut msg, &d, &mut false),
            Err(MoveError::InvalidLength(0))
        );
    }

    /// The length is checked against the buffer of the message, so one that is past the packet
    /// is only a bad read, and the packet keeps its size.
    #[test]
    fn a_length_past_the_packet_is_a_bad_read() {
        let d = usercmd_table();
        let mut msg = NetMessage::new(vec![200, 0, 1]);
        let outcome = read(&mut msg, &d, &mut false);
        assert!(outcome.is_err_and(|e| !matches!(e, MoveError::InvalidLength(_))));
        assert!(msg.badread);
        assert_eq!(msg.data.len(), 3);

        let mut full = NetMessage::new(vec![200; NET_MAX_PAYLOAD]);
        full.readcount = NET_MAX_PAYLOAD - 10;
        let outcome = read(&mut full, &d, &mut false);
        assert_eq!(outcome, Err(MoveError::InvalidLength(200)));
    }

    /// Whatever a client sends in a move, the reads end and stay inside the packet.
    #[test]
    fn no_move_breaks_the_reader() {
        let d = usercmd_table();
        let good = encode(&[sample(10, 90.0, 400.0), sample(9, 85.0, 400.0)], 1, 0, &d);
        let mut rng = 1_u32;
        let mut next = move || {
            rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (rng >> 16) as usize
        };
        let mut parsed = ParsedMove::default();
        for round in 0..20_000 {
            let mut bytes = good.clone();
            for _ in 0..next() % 6 {
                let at = next() % bytes.len();
                bytes[at] = next() as u8;
            }
            bytes.truncate(next() % (bytes.len() + 1));
            let len = bytes.len();
            let mut msg = NetMessage::new(bytes);
            let read = read_move(&mut msg, &d, SEQ, 0.0, &mut false, &mut parsed);
            assert_eq!(read.is_err(), msg.badread, "round {round}");
            assert!(msg.readcount <= len && msg.data.len() == len);
            assert!(parsed.cmds.len() < CMD_MAXBACKUP);
        }
    }
}
