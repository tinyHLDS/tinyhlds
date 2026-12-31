//! The shared random numbers of the weapons: UTIL_SharedRandomLong and UTIL_SharedRandomFloat. The
//! client predicts them, so the spread and the recoil of a shot match on both sides. Byte-exact
//! with the original, checked by `tests/shared_random_recorded.rs`.

#[rustfmt::skip]
const SEED_TABLE: [u32; 256] = [
    28985, 27138, 26457, 9451, 17764, 10909, 28790, 8716, 6361, 4853, 17798, 21977, 19643, 20662, 10834, 20103,
    27067, 28634, 18623, 25849, 8576, 26234, 23887, 18228, 32587, 4836, 3306, 1811, 3035, 24559, 18399, 315,
    26766, 907, 24102, 12370, 9674, 2972, 10472, 16492, 22683, 11529, 27968, 30406, 13213, 2319, 23620, 16823,
    10013, 23772, 21567, 1251, 19579, 20313, 18241, 30130, 8402, 20807, 27354, 7169, 21211, 17293, 5410, 19223,
    10255, 22480, 27388, 9946, 15628, 24389, 17308, 2370, 9530, 31683, 25927, 23567, 11694, 26397, 32602, 15031,
    18255, 17582, 1422, 28835, 23607, 12597, 20602, 10138, 5212, 1252, 10074, 23166, 19823, 31667, 5902, 24630,
    18948, 14330, 14950, 8939, 23540, 21311, 22428, 22391, 3583, 29004, 30498, 18714, 4278, 2437, 22430, 3439,
    28313, 23161, 25396, 13471, 19324, 15287, 2563, 18901, 13103, 16867, 9714, 14322, 15197, 26889, 19372, 26241,
    31925, 14640, 11497, 8941, 10056, 6451, 28656, 10737, 13874, 17356, 8281, 25937, 1661, 4850, 7448, 12744,
    21826, 5477, 10167, 16705, 26897, 8839, 30947, 27978, 27283, 24685, 32298, 3525, 12398, 28726, 9475, 10208,
    617, 13467, 22287, 2376, 6097, 26312, 2974, 9114, 21787, 28010, 4725, 15387, 3274, 10762, 31695, 17320,
    18324, 12441, 16801, 27376, 22464, 7500, 5666, 18144, 15314, 31914, 31627, 6495, 5226, 31203, 2331, 4668,
    12650, 18275, 351, 7268, 31319, 30119, 7600, 2905, 13826, 11343, 13053, 15583, 30055, 31093, 5067, 761,
    9685, 11070, 21369, 27155, 3663, 26542, 20169, 12161, 15411, 30401, 7580, 31784, 8985, 29367, 20989, 14203,
    29694, 21167, 10337, 1706, 28578, 887, 3373, 19477, 14382, 675, 7033, 15111, 26138, 12252, 30996, 21409,
    25678, 18555, 13256, 23316, 22407, 16727, 991, 9236, 5373, 29402, 6117, 15241, 27715, 19291, 19888, 19847,
];

/// Takes the generator state and returns the draw. The state is a local of the caller: glSeed is a
/// process global, but every caller seeds it first with U_Srand.
fn u_random(gl_seed: &mut u32) -> u32 {
    *gl_seed = gl_seed.wrapping_mul(69069);
    *gl_seed = gl_seed.wrapping_add(SEED_TABLE[(*gl_seed & 0xFF) as usize].wrapping_add(1));
    *gl_seed & 0x0FFF_FFFF
}

/// The initial generator state for `seed`.
fn u_srand(seed: u32) -> u32 {
    SEED_TABLE[(seed & 0xFF) as usize]
}

/// Quirks kept: the seed is `high + low + seed` (wrapping), and `range` is
/// `high - low + 1` in unsigned arithmetic, so `low == high` (range 1) draws
/// nothing and returns `low`. A `high < low` makes the C `%` by zero trap, which
/// is not tested; here it returns `low`.
pub fn shared_random_long(seed: u32, low: i32, high: i32) -> i32 {
    let range = high.wrapping_sub(low).wrapping_add(1) as u32;
    if range == 1 {
        return low;
    }
    let mut gl_seed = u_srand((high as u32).wrapping_add(low as u32).wrapping_add(seed));
    let rnum = u_random(&mut gl_seed);
    let offset = rnum.checked_rem(range).unwrap_or(0) as i32;
    low.wrapping_add(offset)
}

/// Quirks kept: the seed is `seed + bits(low) + bits(high)` (wrapping), and
/// two draws are thrown away before the one that counts. `range` is
/// `high - low` truncated to an unsigned integer, so a range under 1.0 gives
/// `low` (0.0..0.5 always returns 0.0), and 0.0..1.5 uses the range 1. The
/// result is `low + (draw & 0xFFFF) / 65536 * range`. A `high < low` makes the
/// C conversion undefined, which is not tested.
pub fn shared_random_float(seed: u32, low: f32, high: f32) -> f32 {
    let range = (high - low) as u32;
    let mut gl_seed = u_srand(
        seed.wrapping_add(low.to_bits())
            .wrapping_add(high.to_bits()),
    );
    u_random(&mut gl_seed);
    u_random(&mut gl_seed);
    if range == 0 {
        return low;
    }
    let tensixrand = u_random(&mut gl_seed) & 0xFFFF;
    let offset = tensixrand as f32 / 65536.0;
    low + offset * range as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The original UTIL_SharedRandomLong: a single-value range returns its value for any seed,
    /// with no draw.
    #[test]
    fn long_range_of_one_returns_low() {
        for seed in 0..1000 {
            assert_eq!(shared_random_long(seed, 3, 3), 3);
        }
    }

    /// The original UTIL_SharedRandomFloat: `unsigned int range = high - low` truncates 0.5 to 0,
    /// so 0.0..0.5 always returns low.
    #[test]
    fn float_range_under_one_returns_low() {
        for seed in 0..1000 {
            assert_eq!(
                shared_random_float(seed, 0.0, 0.5).to_bits(),
                0.0f32.to_bits()
            );
        }
    }
}
