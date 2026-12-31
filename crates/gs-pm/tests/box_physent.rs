//! The box physent of _PM_PlayerTrace and _PM_TestPlayerPosition: a physent
//! with no model traces and tests as the box of its mins and maxs.
//!
//! Each test uses the fixed rays of physents.rs and keeps only the rays the
//! world alone leaves open, so the box is the only thing that can stop them.

use gs_bsp::Bsp;
use gs_pm::{Physent, Physents, World, SOLID_NOT};

/// SOLID_SLIDEBOX, the solid of a player edict or a box entity.
const SOLID_SLIDEBOX: i32 = 3;

fn testroom() -> Bsp {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = root.join("testdata/maps/testroom.bsp");
    Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map")
}

/// A fixed LCG, so the rays are the same on every run.
fn rays(n: usize) -> Vec<([f32; 3], [f32; 3])> {
    let mut s: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = move || {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((s >> 40) as f32 / (1u64 << 24) as f32) * 1024.0 - 512.0
    };
    (0..n)
        .map(|_| {
            let a = [next(), next(), next()];
            let b = [next(), next(), next()];
            (a, b)
        })
        .collect()
}

/// A box of 16 units either side of `origin`, the way a box entity's mins and
/// maxs read (SOLID_SLIDEBOX, the default case of SV_CopyEdictToPhysent).
fn box_at(origin: [f32; 3], solid: i32, skin: i32) -> Physent {
    Physent {
        model: None,
        model_bsp: None,
        origin,
        angles: [0.0; 3],
        solid,
        skin,
        info: 1,
        mins: [-16.0; 3],
        maxs: [16.0; 3],
        studio: false,
        player: false,
    }
}

/// The world with one box physent at `origin`, as a list that has the world at 0.
fn with_box(bsp: &Bsp, origin: [f32; 3]) -> Physents<'_> {
    let mut list = Physents::world(bsp).expect("world");
    list.push(box_at(origin, SOLID_SLIDEBOX, 0))
        .expect("a box has no model");
    list
}

fn midpoint(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|k| (a[k] + b[k]) * 0.5)
}

fn long_enough(a: [f32; 3], b: [f32; 3]) -> bool {
    let d = [0, 1, 2].map(|k| b[k] - a[k]);
    d.iter().map(|v| v * v).sum::<f32>() > 200.0 * 200.0
}

/// A box physent stops a sweep through its box, and the trace reports its index in the list.
#[test]
fn a_box_physent_stops_a_trace_and_reports_its_index() {
    let bsp = testroom();
    let world = Physents::world(&bsp).expect("world");
    let mut hit = 0;
    for (start, end) in rays(2000) {
        if !long_enough(start, end) || world.trace(0, start, end).fraction != 1.0 {
            continue;
        }
        let boxed = with_box(&bsp, midpoint(start, end));
        let tr = boxed.trace(0, start, end);
        assert!(tr.fraction < 1.0, "ray {start:?} to {end:?} missed the box");
        assert_eq!(
            tr.ent, 1,
            "ray {start:?} to {end:?}: the box is physents[1]"
        );
        hit += 1;
    }
    assert!(hit > 0, "no open ray in the test room");
}

/// A point inside a box physent is solid, and the test reports the physent's index.
#[test]
fn a_box_physent_is_reported_by_the_position_test() {
    let bsp = testroom();
    let world = Physents::world(&bsp).expect("world");
    let mut seen = 0;
    for (start, end) in rays(2000) {
        if !long_enough(start, end) {
            continue;
        }
        let center = midpoint(start, end);
        if world.test_position(0, center).is_some() {
            continue;
        }
        let boxed = with_box(&bsp, center);
        // The player origin at the box's centre is inside the box for usehull 0.
        if boxed.test_position(0, center) == Some(1) {
            seen += 1;
        }
    }
    assert!(seen > 0, "no ray was tested");
    let boxed = with_box(&bsp, [0.0; 3]);
    let far = [4000.0, 4000.0, 4000.0];
    assert_ne!(
        boxed.test_position(0, far),
        Some(1),
        "a point far away is not in the box"
    );
}

/// The skip needs a model, so a box with SOLID_NOT and skin 0 is traced like any other.
#[test]
fn a_model_less_solid_not_box_with_skin_zero_is_traced() {
    let bsp = testroom();
    let mut hit = 0;
    for (start, end) in rays(2000) {
        if !long_enough(start, end) {
            continue;
        }
        let world = Physents::world(&bsp).expect("world");
        if world.trace(0, start, end).fraction != 1.0 {
            continue;
        }
        let mut list = Physents::world(&bsp).expect("world");
        list.push(box_at(midpoint(start, end), SOLID_NOT, 0))
            .expect("a box has no model");
        let tr = list.trace(0, start, end);
        assert_eq!(
            tr.ent, 1,
            "ray {start:?} to {end:?}: the SOLID_NOT box is traced"
        );
        hit += 1;
    }
    assert!(hit > 0, "no open ray in the test room");
}
