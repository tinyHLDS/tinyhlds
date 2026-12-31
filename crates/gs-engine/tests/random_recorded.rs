//! Compares RandomLong and RandomFloat with recorded draws of the original generator. For each seed,
//! the recording has a long and then a float per step; every draw must match, floats bit for bit.

use gs_engine::random::EngineRandom;

const COUNT: u32 = 2000;
const SEEDS: [u32; 3] = [0, 1, 1234567];

fn check_seed(seed: u32) {
    let text = recorded::recorded(&format!("random-{seed}"));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2 * COUNT as usize, "seed {seed}: line count");

    // the recording sets idum = -seed - 1 before its first draw.
    let mut rng = EngineRandom::from_idum(-(seed as i32) - 1);
    for (i, pair) in lines.chunks(2).enumerate() {
        let long: Vec<i64> = pair[0]
            .strip_prefix("long ")
            .unwrap_or_else(|| panic!("seed {seed} line {i}: {}", pair[0]))
            .split(' ')
            .map(|t| t.parse().expect("int"))
            .collect();
        let got = rng.random_long(long[0] as i32, long[1] as i32);
        assert_eq!(
            i64::from(got),
            long[2],
            "seed {seed} step {i}: long {} {}",
            long[0],
            long[1]
        );

        let fl: Vec<&str> = pair[1]
            .strip_prefix("float ")
            .unwrap_or_else(|| panic!("seed {seed} line {i}: {}", pair[1]))
            .split(' ')
            .collect();
        let lo: f32 = fl[0].parse().expect("f32");
        let hi: f32 = fl[1].parse().expect("f32");
        let want = u32::from_str_radix(fl[2], 16).expect("hex bits");
        let got = (rng.random_float(lo, hi) as f32).to_bits();
        assert_eq!(got, want, "seed {seed} step {i}: float {lo} {hi}");
    }
}

#[test]
fn random_long_and_float_match_the_original() {
    for seed in SEEDS {
        check_seed(seed);
    }
}
