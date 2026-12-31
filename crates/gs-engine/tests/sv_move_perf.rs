//! Cost of one SV_Move for a player hull on de_dust2: 32 player boxes at the
//! spawn points and the map's brush entities linked into the area tree, rays
//! of 32 and 512 units from the spawn points, seeded. Ignored by default. Run it
//! in release, single thread:
//!
//!     TINYHLDS_DE_DUST2=<path>/maps/de_dust2.bsp \
//!         cargo test --release -p gs-engine -- --ignored --nocapture sv_move_perf
//!
//! Each ray length is timed over `RUNS` runs after one warm-up pass; the table
//! reports the median run. The test asserts nothing about speed.

use std::hint::black_box;
use std::time::Instant;

use gs_bsp::Bsp;
use gs_engine::edict::{set_min_max_size, EdictTable, MOVETYPE_PUSH, SOLID_BBOX, SOLID_BSP};
use gs_engine::rng::ServerRng;
use gs_engine::world::{self, ModelRef, TraceVars, World, MOVE_NORMAL};

const PLAYERS: usize = 32;
/// MOVETYPE_WALK.
const MOVETYPE_WALK: u8 = 3;
const PLAYER_MINS: [f32; 3] = [-16.0, -16.0, -36.0];
const PLAYER_MAXS: [f32; 3] = [16.0, 16.0, 36.0];
const RAYS: usize = 1024;
const CALLS: usize = 200_000;
const RUNS: usize = 5;
const SEED: u64 = 1;

fn parse_vec(text: Option<&str>) -> [f32; 3] {
    let Some(text) = text else {
        return [0.0; 3];
    };
    let mut parts = text.split_ascii_whitespace().map(str::parse::<f32>);
    let mut next = || parts.next().and_then(Result::ok).unwrap_or(0.0);
    [next(), next(), next()]
}

/// Rays of `len` units: the start is a spawn point (cycled), the direction is
/// uniform on the unit sphere from the seeded server RNG.
fn rays(spawns: &[[f32; 3]], len: f32) -> Vec<([f32; 3], [f32; 3])> {
    let mut rng = ServerRng::new(SEED);
    let mut out = Vec::with_capacity(RAYS);
    for i in 0..RAYS {
        let start = spawns[i % spawns.len()];
        let dir = loop {
            let v: [f32; 3] =
                std::array::from_fn(|_| rng.below(2_000_001) as f32 / 1_000_000.0 - 1.0);
            let n2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
            if n2 > 1e-4 && n2 <= 1.0 {
                let s = len / n2.sqrt();
                break v.map(|c| c * s);
            }
        };
        out.push((start, std::array::from_fn(|k| start[k] + dir[k])));
    }
    out
}

/// Median of `RUNS` timed runs, in ns per SV_Move, and every run's value.
fn measure(world: &World, rays: &[([f32; 3], [f32; 3])]) -> (f64, Vec<f64>) {
    let pass = |n: usize| {
        for k in 0..n {
            let (s, e) = rays[k % rays.len()];
            black_box(world.sv_move(s, PLAYER_MINS, PLAYER_MAXS, e, MOVE_NORMAL, None, false));
        }
    };
    pass(RAYS);
    let mut runs: Vec<f64> = (0..RUNS)
        .map(|_| {
            let started = Instant::now();
            pass(CALLS);
            started.elapsed().as_nanos() as f64 / CALLS as f64
        })
        .collect();
    let all = runs.clone();
    runs.sort_by(f64::total_cmp);
    (runs[RUNS / 2], all)
}

#[test]
#[ignore = "perf: run in release with TINYHLDS_DE_DUST2 set"]
fn sv_move_perf() {
    let Some(path) = std::env::var_os("TINYHLDS_DE_DUST2") else {
        eprintln!("skipped: TINYHLDS_DE_DUST2 is not set");
        return;
    };
    let file = std::fs::read(&path).expect("read de_dust2.bsp");
    let bsp = Bsp::parse(&file).expect("de_dust2 parses");

    let spawns: Vec<[f32; 3]> = bsp
        .entities
        .iter()
        .filter(|e| {
            matches!(
                e.get("classname"),
                Some("info_player_start" | "info_player_deathmatch")
            )
        })
        .map(|e| parse_vec(e.get("origin")))
        .collect();
    assert!(!spawns.is_empty(), "de_dust2 has no spawn points");

    // Brush entities: every "*N" submodel except the world (submodel 0).
    let brushes: Vec<(usize, [f32; 3])> = bsp
        .entities
        .iter()
        .filter_map(|e| {
            let n: usize = e.get("model")?.strip_prefix('*')?.parse().ok()?;
            (n > 0).then(|| (n, parse_vec(e.get("origin"))))
        })
        .collect();

    // Edict 0 is the world, 1..=32 the players, then the brush entities, as in the recording's
    // scenes. Model table: index 1 is the world, 1 + n is submodel n.
    let mut models = vec![ModelRef::Other, ModelRef::Brush(0)];
    models.extend((1..bsp.models.len()).map(ModelRef::Brush));
    let mut table = EdictTable::new(PLAYERS, 1 + PLAYERS + brushes.len());
    table.edicts[0].v.modelindex = 1;
    table.edicts[0].v.solid = gs_engine::edict::SOLID_BSP;
    table.edicts[0].v.movetype = MOVETYPE_PUSH;
    for p in 0..PLAYERS {
        let e = &mut table.edicts[1 + p].v;
        e.solid = SOLID_BBOX;
        e.movetype = MOVETYPE_WALK;
        e.origin = spawns[p % spawns.len()];
        set_min_max_size(e, PLAYER_MINS, PLAYER_MAXS).expect("test bounds");
    }
    for (i, &(n, origin)) in brushes.iter().enumerate() {
        let e = &mut table.edicts[1 + PLAYERS + i].v;
        e.solid = SOLID_BSP;
        e.movetype = MOVETYPE_PUSH;
        e.modelindex = u16::try_from(1 + n).expect("model index fits u16");
        e.origin = origin;
        set_min_max_size(e, bsp.models[n].mins, bsp.models[n].maxs).expect("test bounds");
    }
    let linked = 1 + PLAYERS + brushes.len();
    table.num_edicts = linked;

    table.clear_world(bsp.models[0].mins, bsp.models[0].maxs);
    for num in 1..linked {
        world::link_edict(num, &mut table, &bsp);
    }

    let w = World {
        bsp: &bsp,
        models: &models,
        edicts: &table,
        vars: TraceVars::default(),
    };

    println!(
        "sv_move perf: de_dust2, {PLAYERS} player boxes, {} brush entities, {} spawn points, \
         {CALLS} calls per run, {RUNS} runs, seed {SEED}, single thread",
        brushes.len(),
        spawns.len()
    );
    for len in [32.0f32, 512.0] {
        let rays = rays(&spawns, len);
        let (median, runs) = measure(&w, &rays);
        let runs: Vec<String> = runs.iter().map(|ns| format!("{ns:.1}")).collect();
        println!(
            "ray {len:>5} units: median {median:.1} ns per SV_Move (runs: {})",
            runs.join(", ")
        );
    }
}
