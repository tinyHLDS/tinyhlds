//! Perf: StartFrame of de_dust2 in a running round, with players on both teams.
//!
//! Run in release:
//!   TINYHLDS_DE_DUST2=<maps>/de_dust2.bsp cargo test -q --release -p gs-cstrike \
//!       --test rules_frame -- --ignored --nocapture

use std::time::Instant;

use gs_cstrike::Game;
use gs_engine::edict::EdictTable;
use gs_engine::spawn::{ents_for_player_slots, EngineHooks, LoadApi, Server};
use gs_hooks::surface::{EngineApi, GameDll};

const PLAYER_SLOTS: usize = 32;
const PLAYERS: u16 = 10;
/// Under the 5 minutes of a round, so that the clock never ends it.
const FRAMES: u32 = 15_000;

#[test]
#[ignore = "perf: run in release with TINYHLDS_DE_DUST2 set"]
fn de_dust2_start_frame_median_of_nine() {
    let Some(path) = std::env::var_os("TINYHLDS_DE_DUST2") else {
        println!("TINYHLDS_DE_DUST2 is not set: nothing measured");
        return;
    };
    let file = std::fs::read(&path).expect("read the de_dust2 BSP");
    let bsp = gs_bsp::Bsp::parse(&file).expect("parse the de_dust2 BSP");
    let mut nanos = Vec::new();
    for _ in 0..9 {
        let mut server = Server::new(Game::default());
        server.sv.max_clients = PLAYER_SLOTS;
        server.sv.edicts = EdictTable::new(PLAYER_SLOTS, ents_for_player_slots(PLAYER_SLOTS));
        let hooks = EngineHooks::default();
        let mut console = gs_engine::cmd::Console::new();
        let mut random = gs_engine::random::EngineRandom::from_idum(-1);
        let game = &mut server.game;
        macro_rules! eng {
            () => {
                LoadApi {
                    random: &mut random,
                    sv: &mut server.sv,
                    hooks: &hooks,
                    cvars: &mut server.cvars,
                    console: &mut console,
                }
            };
        }
        let mut eng = eng!();
        game.game_init(&mut eng);
        for (n, ent) in bsp.entities.iter().enumerate() {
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
        game.server_activate(&mut eng, PLAYER_SLOTS as u8);
        for ent in 1..=PLAYERS {
            game.client_put_in_server(&mut eng, ent);
            game.client_command(
                &mut eng,
                ent,
                if ent % 2 == 0 {
                    "jointeam 1"
                } else {
                    "jointeam 2"
                },
            );
            game.client_command(&mut eng, ent, "joinclass 1");
        }
        // The game commences and the freeze time ends before the clock of the test starts.
        let mut time = 1.0;
        let mut frame = |server_time: f64| {
            server.sv.time = server_time;
            game.start_frame(&mut eng!());
        };
        for _ in 0..64 * 15 {
            time += 1.0 / 64.0;
            frame(time);
        }
        let started = Instant::now();
        for _ in 0..FRAMES {
            time += 1.0 / 64.0;
            frame(time);
        }
        nanos.push(started.elapsed().as_secs_f64() * 1e9 / f64::from(FRAMES));
    }
    nanos.sort_by(f64::total_cmp);
    println!(
        "StartFrame, {PLAYERS} players: median {:.1} ns (min {:.1}, max {:.1}) of 9 runs",
        nanos[4], nanos[0], nanos[8]
    );
}
