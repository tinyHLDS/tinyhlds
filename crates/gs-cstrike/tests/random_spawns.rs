//! The spots of `mp_randomspawn` on real maps: every map of a game folder that has a .nav
//! file gets them through a server activation, and each is looked at again here.
//!
//! Run in release:
//!   TINYHLDS_GAME_DIR=<cstrike folder> cargo test -q --release -p gs-cstrike \
//!       --test random_spawns -- --nocapture

use std::path::PathBuf;
use std::time::Instant;

use gs_cstrike::Game;
use gs_engine::fs::GameFs;
use gs_engine::spawn::{LoadApi, Server};
use gs_engine::world::{point_contents, trace_hull, trace_model_with_vars, TraceVars};
use gs_hooks::surface::{EngineApi, GameDll};

/// The server after the load, the origin and angles of each spot, and the time of the load.
type Loaded = (Server<Game>, Vec<([f32; 3], [f32; 3])>, f64);

fn load(game: &std::path::Path, map: &str) -> Loaded {
    let bsp = std::fs::read(game.join(format!("maps/{map}.bsp"))).expect("read the map");
    let fs = GameFs::of_game(game);
    let mut server = Server::new(Game::default());
    let mut eng = LoadApi {
        random: &mut server.random,
        sv: &mut server.sv,
        hooks: &server.engine_hooks,
        cvars: &mut server.cvars,
        console: &mut server.console,
    };
    // What a game_init.cfg of a server with bots says: the first registration stays.
    eng.cvar_register("bot_enable", "1", 0);
    server.game.game_init(&mut eng);
    assert!(
        server.spawn_server(map, &bsp, 32, &fs).is_ok(),
        "{map} loads"
    );
    let started = Instant::now();
    server.activate();
    let millis = started.elapsed().as_secs_f64() * 1e3;
    let edicts = &server.sv.edicts.edicts[..server.sv.edicts.num_edicts];
    let spots = edicts
        .iter()
        .filter(|e| !e.free && e.v.classname == "info_spawn_point")
        .map(|e| (e.v.origin, e.v.angles))
        .collect();
    (server, spots, millis)
}

/// What a standing player finds at a spot, asked of the engine's own traces.
fn look(server: &Server<Game>, map: &str, origin: [f32; 3]) {
    let sv = &server.sv;
    let (bsp, models, edicts) = (sv.world.as_deref(), sv.models.model_refs(), &sv.edicts);
    let hull = |a, b| trace_hull(bsp, models, edicts, a, b, 0, 1, None);
    let at = |dz: f32| [origin[0], origin[1], origin[2] + dz];
    let at_spot = format!("{map} {origin:?}");
    assert!(!hull(at(1.0), at(1.0)).start_solid, "in a wall: {at_spot}");
    let floor = hull(at(1.0), at(-64.0));
    assert!(floor.fraction < 1.0, "no floor: {at_spot}");
    assert!(origin[2] - floor.end_pos[2] < 1.0, "in the air: {at_spot}");
    assert!(floor.plane_normal[2] >= 0.7, "steep: {at_spot}");
    for dz in [-35.0, 0.0, 35.0] {
        let contents = point_contents(bsp, models, edicts, at(dz));
        assert_eq!(contents, -1, "contents: {at_spot}");
    }
    for (e, edict) in edicts.edicts[..edicts.num_edicts].iter().enumerate() {
        if edict.free || edict.v.classname != "trigger_hurt" {
            continue;
        }
        let vars = TraceVars::default();
        let hurt = trace_model_with_vars(bsp, models, edicts, vars, at(1.0), at(1.0), 1, e as u16);
        assert!(!hurt.start_solid, "in a hurt trigger: {at_spot}");
    }
}

#[test]
fn every_map_with_a_mesh_gets_good_spots() {
    let Some(game) = std::env::var_os("TINYHLDS_GAME_DIR").map(PathBuf::from) else {
        eprintln!("skipping: TINYHLDS_GAME_DIR is unset");
        return;
    };
    let mut maps: Vec<String> = std::fs::read_dir(game.join("maps"))
        .expect("the maps")
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|name| name.strip_suffix(".nav").map(str::to_string))
        .collect();
    maps.sort();
    assert!(!maps.is_empty(), "no map has a .nav file");
    for map in &maps {
        let (server, spots, millis) = load(&game, map);
        println!("{map}: {} spots, activation {millis:.1} ms", spots.len());
        assert!((32..=128).contains(&spots.len()), "{map}");
        for (i, &(origin, _)) in spots.iter().enumerate() {
            look(&server, map, origin);
            for &(other, _) in &spots[..i] {
                let apart: f32 = (0..3).map(|k| (origin[k] - other[k]).powi(2)).sum();
                assert!(apart >= 64.0 * 64.0, "{map}: two at {origin:?}");
            }
        }
        assert_eq!(load(&game, map).1, spots, "{map}: another load");
    }
}
