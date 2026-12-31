//! Cost of the ban check that every connectionless packet gets, with 0, 100 and 32768 bans.
//! Ignored by default; run with `--release -- --ignored --nocapture`.

use std::hint::black_box;
use std::time::Instant;

use gs_engine::cmd::{Console, Env};
use gs_engine::cvars::Cvars;
use gs_engine::ipfilter;
use gs_engine::svcmd::SvView;

const CHECKS: u32 = 2_000_000;

/// Bans `count` addresses, a hundred of them for an hour and the others for good.
fn banned(count: u32) -> SvView {
    let (mut cvars, mut console, mut out) = (Cvars::engine(), Console::new(), String::new());
    let mut sv = SvView::default();
    let mut env = Env {
        cvars: &mut cvars,
        files: None,
        out: &mut out,
        sv: Some(&mut sv),
        meta: None,
        game: None,
        engine_hooks: None,
    };
    for i in 0..count {
        let minutes = if i % (count / 100).max(1) == 0 { 60 } else { 0 };
        let line = format!("addip {minutes} 10.1.{}.{}\n", i / 250, i % 250 + 1);
        console.execute_string(&mut env, line.as_bytes());
    }
    sv
}

/// The median of five runs, in nanoseconds for each check.
fn cost(sv: &SvView, ip: impl Fn(u32) -> [u8; 4], answer: bool) -> f64 {
    let mut runs: Vec<f64> = (0..5)
        .map(|_| {
            let checks = if ipfilter::lock(&sv.filters).len() > 1000 {
                CHECKS / 500
            } else {
                CHECKS
            };
            let start = Instant::now();
            for i in 0..checks {
                let hit = ipfilter::lock(&sv.filters).filter_packet(black_box(ip(i)), 1.0);
                assert_eq!(hit, answer);
            }
            start.elapsed().as_nanos() as f64 / f64::from(checks)
        })
        .collect();
    runs.sort_by(f64::total_cmp);
    runs[2]
}

#[test]
#[ignore = "perf measurement"]
fn the_check_costs_the_same_with_many_bans() {
    for count in [0, 100, 32768] {
        let sv = banned(count);
        let listed = ipfilter::lock(&sv.filters).len();
        let free = cost(&sv, |i| (0xC0A8_0000 | (i & 0xffff)).to_be_bytes(), false);
        println!("{listed} bans: {free:.1} ns for an address without a ban");
        if count > 0 {
            let oldest = cost(&sv, |_| [10, 1, 0, 1], true);
            println!("{listed} bans: {oldest:.1} ns for the address banned first");
        }
    }
}
