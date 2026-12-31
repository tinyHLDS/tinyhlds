//! `rand()` of the C library, which shuffles the sounds of the bots. These draws are not the
//! engine's random numbers.

/// The generator of `rand()` after `srand(seed)`: the additive feedback generator of glibc,
/// `r[i] = r[i - 3] + r[i - 31]`.
#[derive(Clone)]
pub(super) struct LibcRand {
    values: [u32; 31],
    /// The oldest value, which the next draw replaces.
    at: usize,
}

impl Default for LibcRand {
    /// The engine seeds it with the clock when the server starts (`srand(time(NULL))`).
    fn default() -> Self {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        LibcRand::seeded(now.map_or(1, |since| since.as_secs() as u32))
    }
}

impl LibcRand {
    pub(super) fn seeded(seed: u32) -> Self {
        let mut values = [0; 31];
        // The C code divides a signed number here.
        let mut last = seed.max(1) as i32;
        for value in &mut values {
            *value = last as u32;
            let (high, low) = (last / 127_773, last % 127_773);
            last = 16_807 * low - 2_836 * high;
            if last < 0 {
                last += i32::MAX;
            }
        }
        let mut rand = LibcRand { values, at: 3 };
        for _ in 0..310 {
            rand.next();
        }
        rand
    }

    fn next(&mut self) -> usize {
        let sum = self.values[self.at].wrapping_add(self.values[(self.at + 28) % 31]);
        self.values[self.at] = sum;
        self.at = (self.at + 1) % 31;
        (sum >> 1) as usize
    }

    /// `std::random_shuffle` of libstdc++.
    pub(super) fn shuffle<T>(&mut self, list: &mut [T]) {
        for i in 1..list.len() {
            let j = self.next() % (i + 1);
            list.swap(i, j);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::LibcRand;

    /// The values that a C program prints for `srand(seed)` and `rand()` with glibc 2.39.
    #[test]
    fn rand_gives_the_numbers_of_glibc() {
        for (seed, expected) in [
            (1, [1_804_289_383, 846_930_886, 1_681_692_777]),
            (1_700_000_000, [280_491_303, 626_398_474, 65_378_190]),
            (4_000_000_000, [1_111_130_805, 1_380_198_982, 1_306_113_867]),
        ] {
            let mut rand = LibcRand::seeded(seed);
            let drawn: Vec<usize> = (0..3).map(|_| rand.next()).collect();
            assert_eq!(drawn, expected, "seed {seed}");
        }
    }

    /// What `std::random_shuffle` makes of 0 to 7 after `srand(1)`.
    #[test]
    fn shuffle_gives_the_order_of_libstdcxx() {
        let mut list = [0, 1, 2, 3, 4, 5, 6, 7];
        LibcRand::seeded(1).shuffle(&mut list);
        assert_eq!(list, [4, 3, 7, 6, 0, 5, 2, 1]);
    }
}
