//! The voice packet of a Steam client:
//!
//! ```text
//! u64 sender id
//! u8 11, u16 sample rate
//! u8 6, u16 length, then records of { u16 size, u16 sequence, size bytes of Opus }
//! u32 CRC32 of everything before it
//! ```
//!
//! A record size of 0xFFFF, with nothing behind it, ends the talk. All numbers are little
//! endian.

use gs_proto::crc::{crc32_final, crc32_init, crc32_process_buffer};

const PAYLOAD_SILK: u8 = 4;
const PAYLOAD_OPUS_OLD: u8 = 5;
const PAYLOAD_OPUS: u8 = 6;
const SAMPLE_RATE_TAG: u8 = 11;
/// The sender the server writes into the packets it makes: a fixed, well formed id.
const SENDER: u64 = 0x0110_0001_0000_0011;
/// The sample rate a Steam client names in its packets. The Opus frames hold sound of
/// any rate, so the decoder of the listener picks its own.
const NAMED_RATE: u16 = 24000;
/// The record size that ends the talk.
pub const END: u16 = 0xFFFF;

fn crc(bytes: &[u8]) -> u32 {
    crc32_final(crc32_process_buffer(crc32_init(), bytes))
}

/// The Opus records of a packet whose checksum holds, or none when the packet is no voice
/// that can be read.
pub fn payload(packet: &[u8]) -> Option<&[u8]> {
    if packet.len() < 12 {
        return None;
    }
    let (body, sum) = packet.split_at(packet.len() - 4);
    if crc(body).to_le_bytes() != sum {
        return None;
    }
    let mut rest = &body[8..];
    loop {
        let (&tag, after) = rest.split_first()?;
        rest = after;
        match tag {
            SAMPLE_RATE_TAG => rest = rest.get(2..)?,
            PAYLOAD_SILK | PAYLOAD_OPUS_OLD => {}
            PAYLOAD_OPUS => {
                let (len, after) = rest.split_first_chunk::<2>()?;
                return after.get(..usize::from(u16::from_le_bytes(*len)));
            }
            _ => return None,
        }
    }
}

/// The packet around `records`.
pub fn build(records: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(records.len() + 18);
    packet.extend_from_slice(&SENDER.to_le_bytes());
    packet.push(SAMPLE_RATE_TAG);
    packet.extend_from_slice(&NAMED_RATE.to_le_bytes());
    packet.push(PAYLOAD_OPUS);
    packet.extend_from_slice(&(records.len() as u16).to_le_bytes());
    packet.extend_from_slice(records);
    let sum = crc(&packet);
    packet.extend_from_slice(&sum.to_le_bytes());
    packet
}
