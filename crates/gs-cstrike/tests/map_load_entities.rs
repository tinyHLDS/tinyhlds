//! Perf: the entity part of a map load of de_dust2, through the game's
//! `key_value` and `spawn` calls, with the real edict slots of `LoadApi`.
//!
//! Run in release:
//!   TINYHLDS_DE_DUST2=<maps>/de_dust2.bsp cargo test -q --release -p gs-cstrike \
//!       --test map_load_entities -- --ignored --nocapture
//! The BSP parse is not timed. Five runs, each with a fresh game and edict table.

use std::time::Instant;

use gs_cstrike::Game;
use gs_engine::edict::EdictTable;
use gs_engine::spawn::{ents_for_player_slots, EngineHooks, LoadApi, Server};
use gs_hooks::surface::{EngineApi, GameDll};

const PLAYER_SLOTS: usize = 32;

#[test]
#[ignore = "perf: run in release with TINYHLDS_DE_DUST2 set"]
fn de_dust2_entity_load_median_of_five() {
    let Some(path) = std::env::var_os("TINYHLDS_DE_DUST2") else {
        println!("TINYHLDS_DE_DUST2 is not set: nothing measured");
        return;
    };
    let file = std::fs::read(&path).expect("read the de_dust2 BSP");
    let bsp = gs_bsp::Bsp::parse(&file).expect("parse the de_dust2 BSP");
    let mut millis = Vec::new();
    for run in 0..5 {
        let mut server = Server::new(Game::default());
        server.sv.max_clients = PLAYER_SLOTS;
        server.sv.edicts = EdictTable::new(PLAYER_SLOTS, ents_for_player_slots(PLAYER_SLOTS));
        let hooks = EngineHooks::default();
        let game = &mut server.game;
        let mut eng = LoadApi {
            random: &mut gs_engine::random::EngineRandom::from_idum(-1),
            sv: &mut server.sv,
            hooks: &hooks,
            cvars: &mut server.cvars,
            console: &mut gs_engine::cmd::Console::new(),
        };
        let started = Instant::now();
        for (n, ent) in bsp.entities.iter().enumerate() {
            // Entity 0 is the world, as in ED_LoadFromFile: no slot is allocated for it.
            let id = if n == 0 {
                0
            } else {
                eng.create_entity().expect("a slot for every map entity")
            };
            for (key, value) in &ent.keys {
                game.key_value(&mut eng, id, key, value);
            }
            if !game.spawn(&mut eng, id) && id != 0 {
                eng.remove_entity(id);
            }
        }
        let elapsed = started.elapsed().as_secs_f64() * 1e3;
        let unhandled: u32 = game.state.unknown.values().sum();
        println!(
            "run {run}: {} entities, {unhandled} unhandled (freed), {elapsed:.3} ms",
            bsp.entities.len()
        );
        millis.push(elapsed);
    }
    millis.sort_by(f64::total_cmp);
    println!(
        "de_dust2 entity load: median {:.3} ms (min {:.3}, max {:.3}) over 5 runs",
        millis[2], millis[0], millis[4]
    );
}

/// A digest of the entity load, through the GameDll calls only: which
/// entities are kept, the slot each one gets, and where a joining client is
/// put. Run on the old and the new code and compare the printed digest.
#[test]
#[ignore = "needs de_dust2.bsp: run with TINYHLDS_DE_DUST2 set"]
fn de_dust2_outcome_digest() {
    let Some(path) = std::env::var_os("TINYHLDS_DE_DUST2") else {
        println!("TINYHLDS_DE_DUST2 is not set: nothing digested");
        return;
    };
    let file = std::fs::read(&path).expect("read the de_dust2 BSP");
    let bsp = gs_bsp::Bsp::parse(&file).expect("parse the de_dust2 BSP");
    let mut server = Server::new(Game::default());
    server.sv.max_clients = PLAYER_SLOTS;
    server.sv.edicts = EdictTable::new(PLAYER_SLOTS, ents_for_player_slots(PLAYER_SLOTS));
    let hooks = EngineHooks::default();
    let game = &mut server.game;
    let mut eng = LoadApi {
        random: &mut gs_engine::random::EngineRandom::from_idum(-1),
        sv: &mut server.sv,
        hooks: &hooks,
        cvars: &mut server.cvars,
        console: &mut gs_engine::cmd::Console::new(),
    };
    let mut log = String::new();
    let mut kept = 0usize;
    for (n, ent) in bsp.entities.iter().enumerate() {
        let id = if n == 0 {
            0
        } else {
            eng.create_entity().expect("a slot for every map entity")
        };
        for (key, value) in &ent.keys {
            game.key_value(&mut eng, id, key, value);
        }
        let keep = game.spawn(&mut eng, id);
        kept += usize::from(keep);
        log.push_str(&format!("{n}:{id}:{keep};"));
        if !keep && id != 0 {
            eng.remove_entity(id);
        }
    }
    // A joining client: jointeam and joinclass place it, and client_data reads its state.
    game.client_put_in_server(&mut eng, 1);
    let at_camera = eng.ent(1).map(|v| (v.origin, v.angles, v.flags));
    assert!(game.client_command(&mut eng, 1, "jointeam 5"));
    assert!(game.client_command(&mut eng, 1, "joinclass 1"));
    let placed = eng
        .ent(1)
        .map(|v| (v.origin, v.angles, v.flags, v.model.clone()));
    let cd = game.client_data(&mut eng, 1, false);
    log.push_str(&format!(
        "{at_camera:?}|{placed:?}|{}:{}:{}",
        cd.health, cd.deadflag, cd.maxspeed
    ));
    // FNV-1a 64 over the log, so the two runs compare with one line.
    let hash = log.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    println!(
        "de_dust2 outcome digest: fnv1a {hash:016x}, {kept} of {} entities kept, camera {at_camera:?}",
        bsp.entities.len()
    );
}

/// Load check: the unknown classnames of the map named by `TINYHLDS_LOAD_BSP`,
/// then 300 frames in which every kept entity thinks and the frame hook runs.
/// The frames do not follow the engine clock: each entity is thought every frame.
/// The check is that nothing panics.
#[test]
#[ignore = "load check: run with TINYHLDS_LOAD_BSP set"]
fn map_load_names_unknown_classes_and_runs_frames() {
    let Some(path) = std::env::var_os("TINYHLDS_LOAD_BSP") else {
        println!("TINYHLDS_LOAD_BSP is not set: nothing loaded");
        return;
    };
    let file = std::fs::read(&path).expect("read the BSP");
    let bsp = gs_bsp::Bsp::parse(&file).expect("parse the BSP");
    let mut server = Server::new(Game::default());
    server.sv.max_clients = PLAYER_SLOTS;
    server.sv.edicts = EdictTable::new(PLAYER_SLOTS, ents_for_player_slots(PLAYER_SLOTS));
    let hooks = EngineHooks::default();
    let game = &mut server.game;
    let mut eng = LoadApi {
        random: &mut gs_engine::random::EngineRandom::from_idum(-1),
        sv: &mut server.sv,
        hooks: &hooks,
        cvars: &mut server.cvars,
        console: &mut gs_engine::cmd::Console::new(),
    };
    let mut kept = Vec::new();
    for (n, ent) in bsp.entities.iter().enumerate() {
        let id = if n == 0 {
            0
        } else {
            eng.create_entity().expect("a slot for every map entity")
        };
        for (key, value) in &ent.keys {
            game.key_value(&mut eng, id, key, value);
        }
        if game.spawn(&mut eng, id) && id != 0 {
            kept.push(id);
        } else if id != 0 {
            eng.remove_entity(id);
        }
    }
    println!("{} entities kept of {}", kept.len(), bsp.entities.len());
    for (name, count) in &game.state.unknown {
        println!("unknown classname {name}: {count}");
    }
    for _ in 0..300 {
        game.start_frame(&mut eng);
        for &id in &kept {
            game.think(&mut eng, id);
        }
    }
    println!("300 frames ran");
}
