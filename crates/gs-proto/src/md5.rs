//! MD5 (RFC 1321), hand-ported from the structure: MD5Init, MD5Update (byte-wise, with a 64-bit bit
//! count) and MD5Final. No external crate is used.

#[derive(Clone)]
pub struct Md5Context {
    buf: [u32; 4],
    bits: [u32; 2],
    input: [u8; 64],
}

impl Default for Md5Context {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn f(x: u32, y: u32, z: u32) -> u32 {
    (x & y) | (!x & z)
}

#[inline]
fn g(x: u32, y: u32, z: u32) -> u32 {
    (x & z) | (y & !z)
}

#[inline]
fn h(x: u32, y: u32, z: u32) -> u32 {
    x ^ y ^ z
}

#[inline]
fn i(x: u32, y: u32, z: u32) -> u32 {
    y ^ (x | !z)
}

/// One of the 64 steps: `a = b + rotl(a + F(b, c, d) + x + ac, s)`. The argument list mirrors the
/// FF/GG/HH/II macros.
#[inline]
#[allow(clippy::too_many_arguments)]
fn step(
    func: fn(u32, u32, u32) -> u32,
    a: &mut u32,
    b: u32,
    c: u32,
    d: u32,
    x: u32,
    s: u32,
    ac: u32,
) {
    *a = a
        .wrapping_add(func(b, c, d))
        .wrapping_add(x)
        .wrapping_add(ac);
    *a = a.rotate_left(s).wrapping_add(b);
}

/// Processes one 64-byte block.
fn transform(buf: &mut [u32; 4], block: &[u32; 16]) {
    let [mut a, mut b, mut c, mut d] = *buf;
    let x = block;

    // Round 1
    step(f, &mut a, b, c, d, x[0], 7, 0xd76a_a478);
    step(f, &mut d, a, b, c, x[1], 12, 0xe8c7_b756);
    step(f, &mut c, d, a, b, x[2], 17, 0x2420_70db);
    step(f, &mut b, c, d, a, x[3], 22, 0xc1bd_ceee);
    step(f, &mut a, b, c, d, x[4], 7, 0xf57c_0faf);
    step(f, &mut d, a, b, c, x[5], 12, 0x4787_c62a);
    step(f, &mut c, d, a, b, x[6], 17, 0xa830_4613);
    step(f, &mut b, c, d, a, x[7], 22, 0xfd46_9501);
    step(f, &mut a, b, c, d, x[8], 7, 0x6980_98d8);
    step(f, &mut d, a, b, c, x[9], 12, 0x8b44_f7af);
    step(f, &mut c, d, a, b, x[10], 17, 0xffff_5bb1);
    step(f, &mut b, c, d, a, x[11], 22, 0x895c_d7be);
    step(f, &mut a, b, c, d, x[12], 7, 0x6b90_1122);
    step(f, &mut d, a, b, c, x[13], 12, 0xfd98_7193);
    step(f, &mut c, d, a, b, x[14], 17, 0xa679_438e);
    step(f, &mut b, c, d, a, x[15], 22, 0x49b4_0821);

    // Round 2
    step(g, &mut a, b, c, d, x[1], 5, 0xf61e_2562);
    step(g, &mut d, a, b, c, x[6], 9, 0xc040_b340);
    step(g, &mut c, d, a, b, x[11], 14, 0x265e_5a51);
    step(g, &mut b, c, d, a, x[0], 20, 0xe9b6_c7aa);
    step(g, &mut a, b, c, d, x[5], 5, 0xd62f_105d);
    step(g, &mut d, a, b, c, x[10], 9, 0x0244_1453);
    step(g, &mut c, d, a, b, x[15], 14, 0xd8a1_e681);
    step(g, &mut b, c, d, a, x[4], 20, 0xe7d3_fbc8);
    step(g, &mut a, b, c, d, x[9], 5, 0x21e1_cde6);
    step(g, &mut d, a, b, c, x[14], 9, 0xc337_07d6);
    step(g, &mut c, d, a, b, x[3], 14, 0xf4d5_0d87);
    step(g, &mut b, c, d, a, x[8], 20, 0x455a_14ed);
    step(g, &mut a, b, c, d, x[13], 5, 0xa9e3_e905);
    step(g, &mut d, a, b, c, x[2], 9, 0xfcef_a3f8);
    step(g, &mut c, d, a, b, x[7], 14, 0x676f_02d9);
    step(g, &mut b, c, d, a, x[12], 20, 0x8d2a_4c8a);

    // Round 3
    step(h, &mut a, b, c, d, x[5], 4, 0xfffa_3942);
    step(h, &mut d, a, b, c, x[8], 11, 0x8771_f681);
    step(h, &mut c, d, a, b, x[11], 16, 0x6d9d_6122);
    step(h, &mut b, c, d, a, x[14], 23, 0xfde5_380c);
    step(h, &mut a, b, c, d, x[1], 4, 0xa4be_ea44);
    step(h, &mut d, a, b, c, x[4], 11, 0x4bde_cfa9);
    step(h, &mut c, d, a, b, x[7], 16, 0xf6bb_4b60);
    step(h, &mut b, c, d, a, x[10], 23, 0xbebf_bc70);
    step(h, &mut a, b, c, d, x[13], 4, 0x289b_7ec6);
    step(h, &mut d, a, b, c, x[0], 11, 0xeaa1_27fa);
    step(h, &mut c, d, a, b, x[3], 16, 0xd4ef_3085);
    step(h, &mut b, c, d, a, x[6], 23, 0x0488_1d05);
    step(h, &mut a, b, c, d, x[9], 4, 0xd9d4_d039);
    step(h, &mut d, a, b, c, x[12], 11, 0xe6db_99e5);
    step(h, &mut c, d, a, b, x[15], 16, 0x1fa2_7cf8);
    step(h, &mut b, c, d, a, x[2], 23, 0xc4ac_5665);

    // Round 4
    step(i, &mut a, b, c, d, x[0], 6, 0xf429_2244);
    step(i, &mut d, a, b, c, x[7], 10, 0x432a_ff97);
    step(i, &mut c, d, a, b, x[14], 15, 0xab94_23a7);
    step(i, &mut b, c, d, a, x[5], 21, 0xfc93_a039);
    step(i, &mut a, b, c, d, x[12], 6, 0x655b_59c3);
    step(i, &mut d, a, b, c, x[3], 10, 0x8f0c_cc92);
    step(i, &mut c, d, a, b, x[10], 15, 0xffef_f47d);
    step(i, &mut b, c, d, a, x[1], 21, 0x8584_5dd1);
    step(i, &mut a, b, c, d, x[8], 6, 0x6fa8_7e4f);
    step(i, &mut d, a, b, c, x[15], 10, 0xfe2c_e6e0);
    step(i, &mut c, d, a, b, x[6], 15, 0xa301_4314);
    step(i, &mut b, c, d, a, x[13], 21, 0x4e08_11a1);
    step(i, &mut a, b, c, d, x[4], 6, 0xf753_7e82);
    step(i, &mut d, a, b, c, x[11], 10, 0xbd3a_f235);
    step(i, &mut c, d, a, b, x[2], 15, 0x2ad7_d2bb);
    step(i, &mut b, c, d, a, x[9], 21, 0xeb86_d391);

    buf[0] = buf[0].wrapping_add(a);
    buf[1] = buf[1].wrapping_add(b);
    buf[2] = buf[2].wrapping_add(c);
    buf[3] = buf[3].wrapping_add(d);
}

fn block_words(block: &[u8; 64]) -> [u32; 16] {
    let mut w = [0u32; 16];
    for (k, word) in w.iter_mut().enumerate() {
        *word = u32::from_le_bytes([
            block[4 * k],
            block[4 * k + 1],
            block[4 * k + 2],
            block[4 * k + 3],
        ]);
    }
    w
}

impl Md5Context {
    pub fn new() -> Self {
        Self {
            buf: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476],
            bits: [0, 0],
            input: [0; 64],
        }
    }

    /// Feeds `data`; may be called repeatedly.
    pub fn update(&mut self, mut data: &[u8]) {
        let len = data.len() as u32;
        let t = self.bits[0];
        self.bits[0] = t.wrapping_add(len << 3);
        if self.bits[0] < t {
            self.bits[1] = self.bits[1].wrapping_add(1);
        }
        self.bits[1] = self.bits[1].wrapping_add(len >> 29);

        let have = ((t >> 3) & 0x3f) as usize;
        if have != 0 {
            let want = 64 - have;
            if data.len() < want {
                self.input[have..have + data.len()].copy_from_slice(data);
                return;
            }
            self.input[have..64].copy_from_slice(&data[..want]);
            transform(&mut self.buf, &block_words(&self.input));
            data = &data[want..];
        }

        let (blocks, rest) = data.as_chunks::<64>();
        for block in blocks {
            transform(&mut self.buf, &block_words(block));
        }
        self.input[..rest.len()].copy_from_slice(rest);
    }

    /// Returns the 16-byte digest.
    pub fn finalize(mut self) -> [u8; 16] {
        let mut count = ((self.bits[0] >> 3) & 0x3f) as usize;
        self.input[count] = 0x80;
        count += 1;

        if 64 - count < 8 {
            self.input[count..].fill(0);
            transform(&mut self.buf, &block_words(&self.input));
            self.input[..56].fill(0);
        } else {
            self.input[count..56].fill(0);
        }

        let mut w = block_words(&self.input);
        w[14] = self.bits[0];
        w[15] = self.bits[1];
        transform(&mut self.buf, &w);

        let mut digest = [0u8; 16];
        for (k, word) in self.buf.iter().enumerate() {
            digest[4 * k..4 * k + 4].copy_from_slice(&word.to_le_bytes());
        }
        digest
    }
}

/// One-shot MD5 of `data`.
pub fn md5(data: &[u8]) -> [u8; 16] {
    let mut ctx = Md5Context::new();
    ctx.update(data);
    ctx.finalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(d: &[u8]) -> String {
        d.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn rfc1321_test_suite() {
        let cases: [(&[u8], &str); 5] = [
            (b"", "d41d8cd98f00b204e9800998ecf8427e"),
            (b"a", "0cc175b9c0f1b6a831c399e269772661"),
            (b"abc", "900150983cd24fb0d6963f7d28e17f72"),
            (b"message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
            (
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890",
                "57edf4a22be3c955ac49da2e2107b67a",
            ),
        ];
        for (input, want) in cases {
            assert_eq!(hex(&md5(input)), want);
        }
    }

    #[test]
    fn chunked_update_matches_one_shot() {
        let data: Vec<u8> = (0..300u32).map(|i| (i * 7) as u8).collect();
        for split in [1usize, 13, 63, 64, 65, 128, 299] {
            let mut ctx = Md5Context::new();
            ctx.update(&data[..split]);
            ctx.update(&data[split..]);
            assert_eq!(ctx.finalize(), md5(&data), "split {split}");
        }
    }
}
