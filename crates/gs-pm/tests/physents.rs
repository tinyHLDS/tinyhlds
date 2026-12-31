//! Physent list invariants: the world trace, the tie rule and the skips of
//! _PM_PlayerTrace, checked against the world-only list on random rays.

mod common;

use gs_bsp::Bsp;
use gs_pm::{Physent, Physents, World, SOLID_BSP, SOLID_NOT};

const MAPS: [&str; 3] = ["testroom", "wedge", "watertest"];

fn load(name: &str) -> Bsp {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = root.join(format!("testdata/maps/{name}.bsp"));
    Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map")
}

/// A fixed LCG, so the rays are the same on every run.
fn rays(n: usize) -> Vec<([f32; 3], [f32; 3])> {
    let mut s: u64 = 0x9e37_79b9_7f4a_7c15;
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

#[test]
fn map_physents_list_entities_as_the_server_does() {
    for name in MAPS {
        let bsp = load(name);
        let list = common::map_physents(&bsp);
        assert_eq!(
            list.list()[0].model,
            Some(0),
            "{name}: physents[0] is the world"
        );
        for pe in &list.list()[1..] {
            assert!(
                pe.solid == SOLID_BSP || pe.solid == SOLID_NOT,
                "{name}: solid {}",
                pe.solid
            );
        }
    }
}

#[test]
fn duplicate_world_physent_never_wins_a_tie() {
    for name in MAPS {
        let bsp = load(name);
        let alone = Physents::world(&bsp).expect("world");
        let mut twice = Physents::world(&bsp).expect("world");
        twice
            .push(Physent {
                model: Some(0),
                model_bsp: None,
                origin: [0.0; 3],
                angles: [0.0; 3],
                solid: SOLID_BSP,
                skin: 0,
                info: 0,
                mins: [0.0; 3],
                maxs: [0.0; 3],
                studio: false,
                player: false,
            })
            .expect("world submodel");
        for (start, end) in rays(2000) {
            assert_eq!(
                alone.trace(0, start, end),
                twice.trace(0, start, end),
                "{name}: ray {start:?} to {end:?}"
            );
        }
    }
}

#[test]
fn water_physent_is_skipped_by_the_trace() {
    for name in MAPS {
        let bsp = load(name);
        let alone = Physents::world(&bsp).expect("world");
        let mut with_water = Physents::world(&bsp).expect("world");
        with_water
            .push(Physent {
                model: Some(0),
                model_bsp: None,
                origin: [0.0; 3],
                angles: [0.0; 3],
                solid: SOLID_NOT,
                skin: -3,
                info: 0,
                mins: [0.0; 3],
                maxs: [0.0; 3],
                studio: false,
                player: false,
            })
            .expect("world submodel");
        for (start, end) in rays(2000) {
            assert_eq!(
                alone.trace(1, start, end),
                with_water.trace(1, start, end),
                "{name}: ray {start:?} to {end:?}"
            );
        }
    }
}
