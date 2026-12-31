//! Seedable server RNG. A xorshift64* generator: small, fast, and the same
//! sequence for the same seed. This is tinyhlds's own design, not a port.

/// The server's random source. Never seeded with zero, which xorshift cannot leave.
#[derive(Clone, Debug)]
pub struct ServerRng {
    state: u64,
}

impl ServerRng {
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    pub fn next_u32(&mut self) -> u32 {
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        (self.state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }

    /// A value in `0..n`. `n` must be non-zero.
    pub fn below(&mut self, n: u32) -> u32 {
        debug_assert!(n > 0);
        // Multiply-shift: no modulo bias worth caring about at these sizes.
        ((u64::from(self.next_u32()) * u64::from(n)) >> 32) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_gives_the_same_sequence() {
        let mut a = ServerRng::new(42);
        let mut b = ServerRng::new(42);
        let xs: Vec<u32> = (0..8).map(|_| a.next_u32()).collect();
        let ys: Vec<u32> = (0..8).map(|_| b.next_u32()).collect();
        assert_eq!(xs, ys);
        assert_ne!(ServerRng::new(1).next_u32(), ServerRng::new(2).next_u32());
    }

    #[test]
    fn below_stays_in_range() {
        let mut r = ServerRng::new(7);
        for _ in 0..10_000 {
            assert!(r.below(32) < 32);
        }
        let mut z = ServerRng::new(0);
        assert_ne!(z.next_u32(), 0);
    }
}
