#![no_main]

//! Feeds arbitrary bytes to `BitReader`. The first byte selects the buffer
//! size and start offset, the rest are the message bytes and then the
//! operations. Any panic other than the documented `numbits` precondition is a
//! bug in the port.

use gs_proto::bits::{BitReader, SizeBuf, SIZEBUF_ALLOW_OVERFLOW};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&head, rest)) = data.split_first() else {
        return;
    };
    let maxsize = rest.len().max(1);
    let mut buf = rest.to_vec();
    buf.resize(maxsize + 16, 0);
    let sb = SizeBuf::new(
        buf,
        maxsize,
        rest.len().min(maxsize),
        SIZEBUF_ALLOW_OVERFLOW,
    );
    let start = usize::from(head) % (maxsize + 1);
    let mut r = BitReader::start(&sb, start);

    for &op in rest.iter().take(32) {
        match op % 9 {
            0 => {
                r.read_one_bit();
            }
            1 => {
                r.read_bits(i32::from(op % 32) + 1);
            }
            2 => {
                // read_sbits needs at least two bits (sign plus magnitude).
                r.read_sbits(i32::from(op % 31) + 2);
            }
            3 => {
                r.peek_bits(i32::from(op % 32) + 1);
            }
            4 => {
                r.read_bit_string();
            }
            5 => {
                r.read_bit_data(usize::from(op) % 64);
            }
            6 => {
                r.read_bit_angle(i32::from(op % 22) + 1);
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
    r.end();
});
