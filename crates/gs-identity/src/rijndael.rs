//! Rijndael with a 256-bit key and a 256-bit block (not AES, whose block has 128 bits).
//! Only decryption, which some ticket formats need for two blocks each.

const ROUNDS: usize = 14;
const WORDS: usize = 8;

const fn times(mut a: u8, mut b: u8) -> u8 {
    let mut product = 0;
    while b != 0 {
        if b & 1 != 0 {
            product ^= a;
        }
        a = (a << 1) ^ if a & 0x80 != 0 { 0x1b } else { 0 };
        b >>= 1;
    }
    product
}

const fn boxes() -> ([u8; 256], [u8; 256]) {
    let (mut forward, mut back) = ([0u8; 256], [0u8; 256]);
    let mut x = 0;
    while x < 256 {
        // The inverse in the field is x to the 254th power, and 0 stays 0.
        let mut inverse = 1u8;
        let mut n = 0;
        while n < 254 {
            inverse = times(inverse, x as u8);
            n += 1;
        }
        let s = inverse
            ^ inverse.rotate_left(1)
            ^ inverse.rotate_left(2)
            ^ inverse.rotate_left(3)
            ^ inverse.rotate_left(4)
            ^ 0x63;
        forward[x] = s;
        back[s as usize] = x as u8;
        x += 1;
    }
    (forward, back)
}

const BOXES: ([u8; 256], [u8; 256]) = boxes();

fn round_keys(key: &[u8; 32]) -> [[u8; 4]; WORDS * (ROUNDS + 1)] {
    let mut words = [[0u8; 4]; WORDS * (ROUNDS + 1)];
    for (word, bytes) in words.iter_mut().zip(key.as_chunks::<4>().0) {
        *word = *bytes;
    }
    let mut constant = 1u8;
    for i in WORDS..words.len() {
        let mut word = words[i - 1];
        if i % WORDS == 0 {
            word.rotate_left(1);
            word = word.map(|b| BOXES.0[usize::from(b)]);
            word[0] ^= constant;
            constant = times(constant, 2);
        } else if i % WORDS == 4 {
            word = word.map(|b| BOXES.0[usize::from(b)]);
        }
        for (b, old) in word.iter_mut().zip(words[i - WORDS]) {
            *b ^= old;
        }
        words[i] = word;
    }
    words
}

/// The plain bytes of one block.
pub(crate) fn decrypt(key: &[u8; 32], block: &[u8; 32]) -> [u8; 32] {
    let keys = round_keys(key);
    let add = |state: &mut [u8; 32], round: usize| {
        for (b, k) in state.iter_mut().zip(keys[round * WORDS..].iter().flatten()) {
            *b ^= k;
        }
    };
    let mut state = *block;
    add(&mut state, ROUNDS);
    for round in (0..ROUNDS).rev() {
        // The rows go back by 0, 1, 3 and 4 columns, then through the inverse box.
        let old = state;
        for (column, out) in state.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            for (row, shift) in [0, 1, 3, 4].into_iter().enumerate() {
                let from = (column + WORDS - shift) % WORDS;
                out[row] = BOXES.1[usize::from(old[from * 4 + row])];
            }
        }
        add(&mut state, round);
        if round > 0 {
            for column in state.as_chunks_mut::<4>().0 {
                let old = *column;
                for (row, out) in column.iter_mut().enumerate() {
                    *out = times(old[row], 14)
                        ^ times(old[(row + 1) % 4], 11)
                        ^ times(old[(row + 2) % 4], 13)
                        ^ times(old[(row + 3) % 4], 9);
                }
            }
        }
    }
    state
}
