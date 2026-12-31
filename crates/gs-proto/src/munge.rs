//! Sequence munging of packet bodies (the three original schemes).
//!
//! Only whole 4-byte words are changed; a trailing 1-3 bytes are left alone.
//! Munge and unmunge are inverses for the same table and sequence.

const MUNGIFY_TABLE: [u8; 16] = [
    0x7A, 0x64, 0x05, 0xF1, 0x1B, 0x9B, 0xA0, 0xB5, 0xCA, 0xED, 0x61, 0x0D, 0x4A, 0xDF, 0x8E, 0xC7,
];

const MUNGIFY_TABLE2: [u8; 16] = [
    0x05, 0x61, 0x7A, 0xED, 0x1B, 0xCA, 0x0D, 0x9B, 0x4A, 0xF1, 0x64, 0xC7, 0xB5, 0x8E, 0xDF, 0xA0,
];

const MUNGIFY_TABLE3: [u8; 16] = [
    0x20, 0x07, 0x13, 0x61, 0x03, 0x45, 0x17, 0x72, 0x0A, 0x2D, 0x48, 0x0C, 0x4A, 0x12, 0xA9, 0xB5,
];

/// Key byte for word `i`, byte `j`, as in the original XOR term.
fn key(table: &[u8; 16], i: usize, j: usize) -> u8 {
    let j32 = j as u32;
    (0xa5 | (j32 << j32) | j32 | u32::from(table[(i + j) & 0x0f])) as u8
}

fn munge_words(data: &mut [u8], seq: i32, table: &[u8; 16], inverse: bool) {
    let words = data.len() & !3;
    let seq = seq as u32;
    let (blocks, _) = data[..words].as_chunks_mut::<4>();
    for (i, word) in blocks.iter_mut().enumerate() {
        let mut c = u32::from_le_bytes(*word);
        // The original COM_Munge: c ^= ~seq; LongSwap; key; c ^= seq. The original COM_UnMunge: c
        // ^= seq; key; LongSwap; c ^= ~seq.
        let (pre, post) = if inverse { (seq, !seq) } else { (!seq, seq) };
        c ^= pre;
        if !inverse {
            c = c.swap_bytes();
        }
        let mut b = c.to_le_bytes();
        for (j, byte) in b.iter_mut().enumerate() {
            *byte ^= key(table, i, j);
        }
        c = u32::from_le_bytes(b);
        if inverse {
            c = c.swap_bytes();
        }
        c ^= post;
        *word = c.to_le_bytes();
    }
}

pub fn com_munge(data: &mut [u8], seq: i32) {
    munge_words(data, seq, &MUNGIFY_TABLE, false);
}

pub fn com_unmunge(data: &mut [u8], seq: i32) {
    munge_words(data, seq, &MUNGIFY_TABLE, true);
}

pub fn com_munge2(data: &mut [u8], seq: i32) {
    munge_words(data, seq, &MUNGIFY_TABLE2, false);
}

pub fn com_unmunge2(data: &mut [u8], seq: i32) {
    munge_words(data, seq, &MUNGIFY_TABLE2, true);
}

pub fn com_munge3(data: &mut [u8], seq: i32) {
    munge_words(data, seq, &MUNGIFY_TABLE3, false);
}

pub fn com_unmunge3(data: &mut [u8], seq: i32) {
    munge_words(data, seq, &MUNGIFY_TABLE3, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn munge_then_unmunge_is_identity_for_all_schemes() {
        let original: Vec<u8> = (0u8..=60).map(|b| b.wrapping_mul(37)).collect();
        for seq in [0, 1, -1, 12345, i32::MIN, i32::MAX] {
            for (f, g) in [
                (
                    com_munge as fn(&mut [u8], i32),
                    com_unmunge as fn(&mut [u8], i32),
                ),
                (com_munge2, com_unmunge2),
                (com_munge3, com_unmunge3),
            ] {
                let mut d = original.clone();
                f(&mut d, seq);
                g(&mut d, seq);
                assert_eq!(d, original, "seq {seq}");
            }
        }
    }

    #[test]
    fn trailing_bytes_are_untouched() {
        let mut d = vec![1u8, 2, 3, 4, 5, 6, 7];
        com_munge(&mut d, 99);
        assert_eq!(&d[4..], &[5, 6, 7]);
    }

    #[test]
    fn munge_changes_a_full_word() {
        let mut d = [0u8; 4];
        com_munge(&mut d, 0);
        assert_ne!(d, [0u8; 4]);
    }
}
