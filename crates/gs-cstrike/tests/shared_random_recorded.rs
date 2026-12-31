//! Compares UTIL_SharedRandomLong and UTIL_SharedRandomFloat with recorded draws of the original.
//! Every draw must match, floats bit for bit.

use gs_cstrike::combat::random::{shared_random_float, shared_random_long};

const COUNT: u32 = 200;
const SEEDS: [u32; 3] = [0, 1, 1234567];

fn check_seed(seed: u32) {
    let text = recorded::recorded(&format!("shared_random-{seed}"));
    let lines: Vec<&str> = text.lines().collect();
    // Six Long pairs and nine Float pairs per seed.
    assert_eq!(lines.len(), 15 * COUNT as usize, "seed {seed}: line count");

    for line in lines {
        let f: Vec<&str> = line.split(' ').collect();
        match f[0] {
            "long" => {
                let s: u32 = f[1].parse().expect("seed");
                let lo: i32 = f[2].parse().expect("low");
                let hi: i32 = f[3].parse().expect("high");
                let want: i32 = f[4].parse().expect("value");
                assert_eq!(shared_random_long(s, lo, hi), want, "{line}");
            }
            "float" => {
                let s: u32 = f[1].parse().expect("seed");
                let lo: f32 = f[2].parse().expect("low");
                let hi: f32 = f[3].parse().expect("high");
                let want = u32::from_str_radix(f[4], 16).expect("hex bits");
                assert_eq!(shared_random_float(s, lo, hi).to_bits(), want, "{line}");
            }
            other => panic!("unknown line kind {other}: {line}"),
        }
    }
}

#[test]
fn shared_random_matches_the_original() {
    for seed in SEEDS {
        check_seed(seed);
    }
}
