//! Loads a real map through the spawn and activate path. Needs a game dir with
//! the map, so it is skipped unless `TINYHLDS_DE_DUST2` names the .bsp file.

use std::path::PathBuf;

use gs_engine::fs::GameFs;
use gs_engine::spawn::{GameSide, LoadApi, Server, SpawnError};
use gs_hooks::surface::EngineApi;
use gs_hooks::surface::{ClientData, GameDll};
use gs_hooks::surface::{
    Encoder, EntVars, EntityState, FieldEdits, FullPackHost, GameView, PvsStatus,
};

/// Minimal game: keeps every entity, so the load exercises the key and spawn hooks.
#[derive(Default)]
struct KeepAll {
    keys: usize,
    spawned: usize,
}

impl GameView for KeepAll {
    fn add_to_full_pack(
        &self,
        _state: &mut EntityState,
        _e: u16,
        _ent: &EntVars,
        _host: &FullPackHost<'_>,
        _player: bool,
        _pvs: &mut PvsStatus,
        _visible: &dyn Fn() -> bool,
    ) -> bool {
        false
    }
    fn encode(
        &self,
        _encoder: Encoder,
        _current_player: u16,
        _from: &EntityState,
        _to: &EntityState,
        _edits: &mut FieldEdits,
    ) {
    }
}

impl gs_hooks::save::SaveGame for KeepAll {}

impl GameDll for KeepAll {
    fn client_connect(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _name: &str) -> bool {
        true
    }
    fn touch(&mut self, _eng: &mut dyn EngineApi, _touched: u16, _other: u16) {}
    fn blocked(&mut self, _eng: &mut dyn EngineApi, _pusher: u16, _other: u16) {}
    fn client_command(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _cmd: &str) -> bool {
        false
    }
    fn client_data(
        &mut self,
        _eng: &mut dyn EngineApi,
        _ent: u16,
        _send_weapons: bool,
    ) -> ClientData {
        ClientData::default()
    }
    fn client_put_in_server(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
    fn client_disconnect(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
    fn client_user_info_changed(
        &mut self,
        _eng: &mut dyn EngineApi,
        _ent: u16,
        _info: &str,
    ) -> Option<String> {
        None
    }
    fn think(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
    fn start_frame(&mut self, _eng: &mut dyn EngineApi) {}
    fn player_pre_think(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
    fn player_post_think(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
    fn key_value(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _key: &str, _value: &str) {
        self.keys += 1;
    }
    fn spawn(&mut self, _eng: &mut dyn EngineApi, _ent: u16) -> bool {
        self.spawned += 1;
        true
    }
    fn server_activate(&mut self, _eng: &mut dyn EngineApi, _max_clients: u8) {}
    fn setup_visibility(
        &mut self,
        _eng: &mut dyn EngineApi,
        _view: u16,
        _client: u16,
    ) -> Option<[f32; 3]> {
        None
    }
}

#[test]
fn de_dust2_loads_and_activates() {
    let Some(path) = std::env::var_os("TINYHLDS_DE_DUST2") else {
        eprintln!("skipped: TINYHLDS_DE_DUST2 is not set");
        return;
    };
    let path = PathBuf::from(path);
    let file = std::fs::read(&path).expect("read de_dust2.bsp");
    let dir = path.parent().and_then(|m| m.parent()).expect("maps dir");
    let fs = GameFs::of_game(dir);

    let mut server = Server::new(KeepAll::default());
    match server.spawn_server("de_dust2", &file, 32, &fs) {
        Ok(()) => {}
        Err(SpawnError::Precache(e)) => panic!("precache: {e}"),
        Err(e) => panic!("spawn: {e}"),
    }
    server.activate();

    assert_eq!(server.sv.models.name(1), Some("maps/de_dust2.bsp"));
    assert!(server.sv.active);
    assert!(server.game.keys > 0 && server.game.spawned > 0);
    assert_eq!(server.sv.edicts.max_clients, 32);
    assert!(!server.sv.baselines.is_empty());
    assert_eq!(
        server.sv.baselines[0].number, 0,
        "the world is the first baseline"
    );
}

/// Places client 1 at `origin` with the player model and hull, as the stub game
/// does for a joining client, and keeps every entity.
struct PlaceOne {
    origin: [f32; 3],
}

impl GameView for PlaceOne {
    fn add_to_full_pack(
        &self,
        _state: &mut EntityState,
        _e: u16,
        _ent: &EntVars,
        _host: &FullPackHost<'_>,
        _player: bool,
        _pvs: &mut PvsStatus,
        _visible: &dyn Fn() -> bool,
    ) -> bool {
        false
    }
    fn encode(
        &self,
        _encoder: Encoder,
        _current_player: u16,
        _from: &EntityState,
        _to: &EntityState,
        _edits: &mut FieldEdits,
    ) {
    }
}

impl gs_hooks::save::SaveGame for PlaceOne {}

impl GameDll for PlaceOne {
    fn client_connect(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _name: &str) -> bool {
        true
    }
    fn setup_visibility(
        &mut self,
        _eng: &mut dyn EngineApi,
        _view: u16,
        _client: u16,
    ) -> Option<[f32; 3]> {
        None
    }
    fn touch(&mut self, _eng: &mut dyn EngineApi, _touched: u16, _other: u16) {}
    fn blocked(&mut self, _eng: &mut dyn EngineApi, _pusher: u16, _other: u16) {}
    fn client_command(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _cmd: &str) -> bool {
        false
    }
    fn client_data(
        &mut self,
        _eng: &mut dyn EngineApi,
        _ent: u16,
        _send_weapons: bool,
    ) -> ClientData {
        ClientData::default()
    }
    fn client_disconnect(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
    fn client_user_info_changed(
        &mut self,
        _eng: &mut dyn EngineApi,
        _ent: u16,
        _info: &str,
    ) -> Option<String> {
        None
    }
    fn client_put_in_server(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        if ent == 1 {
            eng.set_model(ent, "models/player.mdl");
            eng.set_size(ent, [-16.0, -16.0, -36.0], [16.0, 16.0, 36.0]);
            eng.set_origin(ent, self.origin);
        }
    }
    fn think(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
    fn start_frame(&mut self, _eng: &mut dyn EngineApi) {}
    fn player_pre_think(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
    fn player_post_think(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
    fn key_value(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _key: &str, _value: &str) {}
    fn spawn(&mut self, eng: &mut dyn EngineApi, ent: u16) -> bool {
        // The game precaches the player model at worldspawn, as ClientPrecache does.
        if ent == 0 {
            eng.precache_model("models/player.mdl");
        }
        true
    }
    fn server_activate(&mut self, _eng: &mut dyn EngineApi, _max_clients: u8) {}
}

#[test]
fn de_dust2_placed_player_has_its_model_and_lists_leaves() {
    let Some(path) = std::env::var_os("TINYHLDS_DE_DUST2") else {
        eprintln!("skipped: TINYHLDS_DE_DUST2 is not set");
        return;
    };
    let path = PathBuf::from(path);
    let file = std::fs::read(&path).expect("read de_dust2.bsp");
    let dir = path.parent().and_then(|m| m.parent()).expect("maps dir");
    let fs = GameFs::of_game(dir);

    // The first player start, where the stub game puts a joining client.
    let origin: [f32; 3] = {
        let bsp = gs_bsp::Bsp::parse(&file).expect("de_dust2 parses");
        let start = bsp
            .entities
            .iter()
            .find(|e| {
                e.get("classname")
                    .is_some_and(|c| c.starts_with("info_player_"))
            })
            .expect("a player start");
        let v: Vec<f32> = start
            .get("origin")
            .expect("origin")
            .split_whitespace()
            .map(|s| s.parse().expect("coordinate"))
            .collect();
        [v[0], v[1], v[2]]
    };

    let mut server = Server::new(PlaceOne { origin });
    server
        .spawn_server("de_dust2", &file, 32, &fs)
        .expect("spawn_server");
    server.activate();
    let Server {
        mut sv,
        game,
        engine_hooks,
        game_hooks,
        mut cvars,
        mut random,
        ..
    } = server;
    let mut side = GameSide {
        random: gs_engine::random::EngineRandom::from_idum(-1),
        game,
        hooks: game_hooks,
        engine_hooks: Default::default(),
        cvars: gs_engine::cvars::Cvars::engine(),
    };
    let mut eng = LoadApi {
        random: &mut random,
        sv: &mut sv,
        hooks: &engine_hooks,
        cvars: &mut cvars,
        console: &mut gs_engine::cmd::Console::new(),
    };
    side.client_put_in_server(&mut eng, 1);

    let player = &sv.edicts.edicts[1];
    let slot = sv
        .models
        .find("models/player.mdl")
        .expect("player model precached");
    assert_eq!(player.v.model, "models/player.mdl");
    assert_eq!(usize::from(player.v.modelindex), slot, "precache slot");
    assert!(player.num_leafs > 0, "the player is linked into BSP leaves");
}
