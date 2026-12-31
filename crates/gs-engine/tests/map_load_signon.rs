//! Compares the engine-owned part of a de_dust2 load with a fixture captured from the original
//! server (see tests/fixtures/).
//!
//! The recorded runs CS, so its game-side data (player models, sounds, decals, event scripts, brush
//! origins) is recorded in the fixture but not compared. The comparison runs only when
//! `TINYHLDS_DE_DUST2` names the .bsp file.
//!
//! Compared: the names in the model table (world, `*1`..`*42`); edict 0 baseline;
//! player slots 1..=32 present with zero origin and angles; brush baseline
//! slots and model; signon entities have baselines; BSP lump order of
//! stub-spawned entities; `sv.time` is 1.0.
//!
//! Valve's server gives `*1`..`*42` the slots 2..=43 before any entity spawns. The original engine
//! gives a submodel the first free slot when its entity's `model` key is read, so a submodel is
//! compared by name, and its slot against the map's entity order.
//!
//! Flagged, not compared (CS-only): 309 sounds, 225 decals, 29 event scripts,
//! 5 generic, 170 CS models beyond the BSP (213 models in total, 43 of them
//! here); player baseline modelindex, movetype and solid (CS CreateBaseline);
//! brush baseline origin, angles, movetype and solid (CS spawn functions).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use gs_bsp::Bsp;
use gs_engine::fs::GameFs;
use gs_engine::spawn::Server;
use gs_hooks::surface::EngineApi;
use gs_hooks::surface::{ClientData, GameDll};
use gs_hooks::surface::{
    Encoder, EntVars, EntityState, FieldEdits, FullPackHost, GameView, PvsStatus,
};
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/de_dust2_signon.json");
/// World model plus `*1` to `*42`.
const MAP_MODELS: usize = 43;
const PLAYER_SLOTS: std::ops::RangeInclusive<usize> = 1..=32;

/// Stands in for the game DLL. It keeps every entity except a `light` with no targetname, which the
/// original server frees during spawn. It records what it needs for the comparison. The brush
/// `model` keys are applied by the test, since this port has no SET_MODEL hook yet.
#[derive(Default)]
struct StubGame {
    pending: BTreeMap<u16, Vec<(String, String)>>,
    kept_classnames: Vec<String>,
    kept_brush_models: Vec<(u16, String)>,
}

impl GameView for StubGame {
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

impl gs_hooks::save::SaveGame for StubGame {}

impl GameDll for StubGame {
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
    fn key_value(&mut self, _eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) {
        self.pending
            .entry(ent)
            .or_default()
            .push((key.to_owned(), value.to_owned()));
    }
    fn spawn(&mut self, eng: &mut dyn EngineApi, ent: u16) -> bool {
        // The game precaches the player model at worldspawn (ClientPrecache).
        if ent == 0 {
            eng.precache_model("models/player.mdl");
        }
        let keys = self.pending.remove(&ent).unwrap_or_default();
        let get = |k: &str| {
            keys.iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
        };
        let classname = get("classname").unwrap_or("").to_owned();
        let keep = !(classname == "light" && get("targetname").is_none());
        if keep {
            if let Some(model) = get("model").filter(|m| m.starts_with('*')) {
                self.kept_brush_models.push((ent, model.to_owned()));
            }
            self.kept_classnames.push(classname);
        }
        keep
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

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("fixture parses")
}

fn int(v: &Value) -> i64 {
    v.as_i64().expect("integer field")
}

fn vec3(v: &Value) -> [f32; 3] {
    let a = v.as_array().expect("vec3 field");
    [0, 1, 2].map(|i| a[i].as_f64().expect("float field") as f32)
}

/// Resource count per kind in the fixture, keyed by the `ResType` number.
fn kind_counts(f: &Value) -> BTreeMap<i64, usize> {
    let mut out = BTreeMap::new();
    for r in f["resources"].as_array().expect("resources") {
        *out.entry(int(&r["kind"])).or_insert(0) += 1;
    }
    out
}

#[test]
fn fixture_counts_match_the_capture() {
    let f = fixture();
    assert_eq!(f["schema"], 1);
    assert_eq!(f["max_clients"], 32);
    let counts = kind_counts(&f);
    // ResType: 0 sound, 2 model, 3 decal, 4 generic, 5 event script.
    assert_eq!(counts.get(&0), Some(&309), "sounds");
    assert_eq!(counts.get(&2), Some(&213), "models");
    assert_eq!(counts.get(&3), Some(&225), "decals");
    assert_eq!(counts.get(&4), Some(&5), "generic");
    assert_eq!(counts.get(&5), Some(&29), "event scripts");
    assert_eq!(f["resources"].as_array().unwrap().len(), 781);
    assert_eq!(f["baselines"].as_array().unwrap().len(), 75);
    assert_eq!(f["signon_entities"].as_array().unwrap().len(), 10);
    assert_eq!(f["instanced_baselines"], 0);
}

#[test]
fn de_dust2_engine_matches_signon_fixture() {
    let Some(path) = std::env::var_os("TINYHLDS_DE_DUST2") else {
        eprintln!("skipped: TINYHLDS_DE_DUST2 is not set");
        return;
    };
    let path = PathBuf::from(path);
    let file = std::fs::read(&path).expect("read de_dust2.bsp");
    let dir = path.parent().and_then(|m| m.parent()).expect("maps dir");
    let fs = GameFs::of_game(dir);
    let f = fixture();

    let mut server = Server::new(StubGame::default());
    server
        .spawn_server("de_dust2", &file, 32, &fs)
        .expect("spawn_server");
    // SET_MODEL for brush entities: the modelindex comes from the `*k` name.
    let brush = std::mem::take(&mut server.game.kept_brush_models);
    for (ent, model) in &brush {
        let idx = server.sv.models.find(model).expect("brush model precached");
        server.sv.edicts.edicts[usize::from(*ent)].v.modelindex = idx as u16;
    }
    server.activate();
    let sv = &server.sv;

    // Models: the world, models/player.mdl (which the stub precaches at worldspawn), then
    // each submodel at the first entity that names it.
    let fixture_models: BTreeMap<usize, &str> = f["resources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| int(&r["kind"]) == 2)
        .map(|r| (int(&r["index"]) as usize, r["name"].as_str().unwrap()))
        .collect();
    let bsp = Bsp::parse(&file).expect("bsp");
    let mut expected_models = vec![fixture_models[&1], "models/player.mdl"];
    for (key, model) in bsp.entities.iter().flat_map(|e| &e.keys) {
        if key == "model" && model.starts_with('*') && !expected_models.contains(&model.as_str()) {
            expected_models.push(model);
        }
    }
    assert_eq!(
        expected_models.len(),
        MAP_MODELS + 1,
        "every submodel is used"
    );
    // Slot 0 is empty.
    assert_eq!(sv.models.len(), expected_models.len() + 1);
    for (i, name) in expected_models.iter().enumerate() {
        assert_eq!(sv.models.name(i + 1), Some(*name), "model {}", i + 1);
    }

    // Edict 0 (the world) baseline.
    let baselines: BTreeMap<usize, &Value> = f["baselines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (int(&b["num"]) as usize, b))
        .collect();
    let engine: BTreeMap<usize, &gs_engine::spawn::Baseline> =
        sv.baselines.iter().map(|b| (b.number, b)).collect();
    let world_f = baselines[&0];
    let world_e = engine[&0];
    assert_eq!(
        world_e.modelindex as i64,
        int(&world_f["modelindex"]),
        "world modelindex"
    );
    assert_eq!(
        world_e.movetype as i64,
        int(&world_f["movetype"]),
        "world movetype"
    );
    assert_eq!(world_e.solid as i64, int(&world_f["solid"]), "world solid");
    assert_eq!(world_e.origin, vec3(&world_f["origin"]), "world origin");
    assert_eq!(world_e.angles, vec3(&world_f["angles"]), "world angles");

    // Players 1..=32: the same slots are present. CS player models are flagged.
    for slot in PLAYER_SLOTS {
        assert!(baselines.contains_key(&slot), "fixture player slot {slot}");
        let e = engine
            .get(&slot)
            .unwrap_or_else(|| panic!("player slot {slot} missing"));
        assert_eq!(e.origin, [0.0; 3], "player {slot} origin");
        assert_eq!(e.angles, [0.0; 3], "player {slot} angles");
    }

    // Brush baselines: same slot numbers, same model.
    let brush_f: BTreeSet<usize> = baselines.keys().copied().filter(|n| *n > 32).collect();
    let brush_e: BTreeSet<usize> = engine.keys().copied().filter(|n| *n > 32).collect();
    assert_eq!(brush_e, brush_f, "brush baseline slots");
    for slot in &brush_f {
        let model = int(&baselines[slot]["modelindex"]) as usize;
        assert_eq!(
            sv.models.name(usize::from(engine[slot].modelindex)),
            fixture_models.get(&model).copied(),
            "brush slot {slot} model"
        );
    }

    // Every signon entity from the original server has a baseline in the engine.
    for n in f["signon_entities"].as_array().unwrap() {
        let n = int(n) as usize;
        assert!(engine.contains_key(&n), "signon entity {n} has no baseline");
    }

    // Stub-spawned entities: spawn runs in BSP lump order, with the same keep rule.
    let expected: Vec<String> = bsp
        .entities
        .iter()
        .filter(|e| {
            let get = |k: &str| {
                e.keys
                    .iter()
                    .find(|(key, _)| key == k)
                    .map(|(_, v)| v.as_str())
            };
            !(get("classname") == Some("light") && get("targetname").is_none())
        })
        .map(|e| {
            e.keys
                .iter()
                .find(|(k, _)| k == "classname")
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        })
        .collect();
    assert_eq!(
        server.game.kept_classnames, expected,
        "lump order of kept entities"
    );

    assert_eq!(sv.time, 1.0, "server clock at spawn");
    assert!(sv.active);
}
