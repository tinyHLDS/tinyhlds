//! The entity fields plugins read and write by name ([`gs_hooks::gamedata`]).

use std::sync::{Arc, Mutex};

use gs_engine::spawn::GameHooks;
use gs_hooks::actions::Value;
use gs_hooks::gamedata::{self, entity, Kind, Rule, FIELDS};
use gs_hooks::surface::{EngineApi, EntVars};
use gs_mod::{HostConfig, PluginHost};

use crate::double::Double;
use crate::Game;

/// An entity past the player slots, with a box.
const ENT: u16 = 40;

fn engine() -> Double {
    let mut eng = Double::new(64);
    eng.precache_model("models/a.mdl");
    let v = eng.ent_mut(ENT).expect("an edict");
    (v.classname, v.mins, v.maxs) = ("info_target".to_string(), [-1.0; 3], [1.0; 3]);
    eng
}

fn id(name: &str) -> usize {
    gamedata::find(name).expect(name)
}

/// A value the row takes and the entity does not have yet.
fn sample(name: &str) -> Value {
    let field = &FIELDS[id(name)];
    match (field.rule, field.kind) {
        (Rule::Model | Rule::Viewmodel, _) => Value::Text("models/a.mdl".to_string()),
        (Rule::Movetype, _) => Value::Int(6),
        (Rule::Size, _) if name == "mins" => Value::Vec3([-4.0, -5.0, -6.0]),
        (Rule::Size, _) => Value::Vec3([4.0, 5.0, 6.0]),
        (_, Kind::Num) => Value::Num(2.0),
        (_, Kind::Int) => match field.mask {
            Some(mask) => Value::Int(mask & 64),
            None => Value::Int(1),
        },
        (_, Kind::Vec3) => Value::Vec3([1.0, 2.0, 3.0]),
        (_, Kind::Text) => Value::Text("name".to_string()),
        (_, Kind::Ent) => Value::Int(2),
    }
}

#[test]
fn each_field_is_read_and_written_or_says_why_it_is_read_only() {
    let mut eng = engine();
    for (i, field) in FIELDS.iter().enumerate() {
        let name = field.name;
        assert_eq!(gamedata::find(name), Some(i), "{name}");
        let before = gamedata::get(&eng, ENT, i).expect(name);
        let value = sample(name);
        let wrote = gamedata::set(&mut eng, ENT, i, value.clone());
        let after = gamedata::get(&eng, ENT, i).expect(name);
        match field.read_only {
            Some(why) => {
                assert_eq!(wrote, Err(format!("{name} is read only: {why}")));
                assert_eq!(after, before, "{name}");
            }
            None => {
                assert_eq!(wrote, Ok(None), "{name}");
                assert_eq!(after, value, "{name}");
                assert_ne!(before, value, "{name}: the sample proves no write");
            }
        }
    }
}

/// One entry per field of each row above: a write changes its own field only.
#[test]
fn a_write_reaches_its_own_entvar() {
    let mut eng = engine();
    entity::set_health(&mut eng, ENT, 5.0).expect("written");
    entity::set_controller2(&mut eng, ENT, 9).expect("written");
    entity::set_owner(&mut eng, ENT, Some(3)).expect("written");
    entity::set_in_duck(&mut eng, ENT, 1).expect("written");
    let want = EntVars {
        classname: "info_target".to_string(),
        mins: [-1.0; 3],
        maxs: [1.0; 3],
        health: 5.0,
        controller: [0, 0, 9, 0],
        owner: Some(3),
        b_in_duck: 1,
        ..Default::default()
    };
    assert_eq!(eng.ent(ENT), Some(&want));
    assert_eq!(entity::health(&eng, ENT), Ok(5.0));
    assert_eq!(entity::owner(&eng, ENT), Ok(Some(3)));
    entity::set_owner(&mut eng, ENT, None).expect("written");
    assert_eq!(entity::owner(&eng, ENT), Ok(None));
}

#[test]
fn a_write_does_what_its_rule_says() {
    let mut eng = engine();
    entity::set_mins(&mut eng, ENT, [-2.0; 3]).expect("written");
    assert_eq!(entity::size(&eng, ENT), Ok([3.0; 3]), "set_size ran");
    entity::set_model(&mut eng, ENT, "models/a.mdl").expect("written");
    assert_eq!(entity::modelindex(&eng, ENT), Ok(1), "set_model ran");
    // A player's client is told to take the angles of its view.
    entity::set_angles(&mut eng, 1, [0.0, 90.0, 0.0]).expect("written");
    assert_eq!(entity::v_angle(&eng, 1), Ok([0.0, 90.0, 0.0]));
    assert_eq!(entity::fixangle(&eng, 1), Ok(1));
}

#[test]
fn a_bad_write_is_an_error_and_changes_nothing() {
    let mut eng = engine();
    let text = |s: &str| Value::Text(s.to_string());
    let cases: &[(u16, &str, Value, &str)] = &[
        (0, "health", Value::Num(5.0), "the world cannot be changed"),
        (200, "health", Value::Num(5.0), "there is no entity 200"),
        (ENT, "health", Value::Num(0.0), "out of range"),
        (ENT, "health", Value::Num(f32::NAN), "out of range"),
        (ENT, "health", text("5"), "wrong type"),
        (
            ENT,
            "origin",
            Value::Vec3([0.0, f32::INFINITY, 0.0]),
            "out of range",
        ),
        (
            ENT,
            "velocity",
            Value::Vec3([0.0, 2.0e9, 0.0]),
            "out of range",
        ),
        (ENT, "owner", Value::Int(200), "there is no such entity"),
        (ENT, "owner", Value::Int(-2), "there is no such entity"),
        (ENT, "solid", Value::Int(4), "out of range"),
        (ENT, "movetype", Value::Int(1), "is expected"),
        (ENT, "movetype", Value::Int(7), "is expected"),
        (ENT, "controller0", Value::Int(256), "out of range"),
        // FL_CLIENT
        (ENT, "flags", Value::Int(8), "only some bits"),
        (
            ENT,
            "mins",
            Value::Vec3([2.0, 0.0, 0.0]),
            "mins cannot pass maxs",
        ),
        (
            ENT,
            "maxs",
            Value::Vec3([-2.0, 0.0, 0.0]),
            "mins cannot pass maxs",
        ),
        (ENT, "model", text("models/b.mdl"), "not precached"),
        (ENT, "viewmodel", text("models/b.mdl"), "not precached"),
        (1, "model", text("models/a.mdl"), "set_player_model"),
        (ENT, "targetname", text(&"x".repeat(1025)), "at most 1024"),
        (ENT, "targetname", text("a\0"), "at most 1024"),
    ];
    let before = (eng.ent(1).cloned(), eng.ent(ENT).cloned());
    for (ent, name, value, why) in cases {
        let got = gamedata::set(&mut eng, *ent, id(name), value.clone()).expect_err(why);
        assert!(got.contains(why), "{name} {value:?}: {got}");
    }
    assert_eq!((eng.ent(1).cloned(), eng.ent(ENT).cloned()), before);
    assert!(gamedata::get(&eng, ENT, FIELDS.len()).is_err());
    assert_eq!(gamedata::find("Health"), None);
    // A map brush keeps what keeps the traces sound.
    for (solid, movetype) in [(4, 7), (0, 13)] {
        let v = eng.ent_mut(ENT).expect("an edict");
        (v.solid, v.movetype) = (solid, movetype);
        for name in ["solid", "movetype"] {
            let got = gamedata::set(&mut eng, ENT, id(name), Value::Int(0));
            assert!(got.expect_err(name).contains("a map brush keeps"));
        }
    }
}

const SCRIPT: &str = r##"
local HEALTH = hl.field("health")
hl.on_client_command(function(player, args)
    hl.set(player, HEALTH, 42)
    hl.set(player, "velocity", 1, 2, 3)
    hl.set(player, "owner", player)
    hl.set(player, "owner", nil)
    hl.set(player, "targetname", "hero")
    hl.log(table.concat({hl.get(player, "health"), hl.get(player, HEALTH),
        hl.get(player, "targetname"), tostring(hl.get(player, "owner")),
        select("#", hl.get(player, "velocity"))}, " "))
    for _, bad in ipairs({
        function() hl.get(player, "nothing") end,
        function() hl.get(player, 100000) end,
        function() hl.get(-1, "health") end,
        function() hl.set(player, "health", "x") end,
        function() hl.set(player, "health", 1, 2) end,
        function() hl.set(player, "classname", "x") end,
        function() hl.set(player, "velocity", 1, 2) end,
    }) do
        local ok, why = pcall(bad)
        hl.log(tostring(ok) .. " " .. why)
    end
end)
"##;

#[test]
fn a_script_reads_and_writes_fields_by_name_and_by_number() {
    let (mut game, mut eng) = (Game::default(), engine());
    let log = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&log);
    let mut host = PluginHost::new(
        HostConfig::default(),
        Arc::new(move |_, line: &str| sink.lock().expect("the log").push(line.to_string())),
    );
    let mut hooks = GameHooks::default();
    let script = gs_script::ScriptPlugin::from_source("t.lua", SCRIPT)
        .with_deadline(std::time::Duration::from_secs(5));
    host.load(
        Box::new(script),
        &mut hooks,
        &mut eng,
        Some(game.combat_hooks_mut()),
    )
    .expect("the script loads");
    hooks
        .client_command
        .dispatch(&mut game, &mut eng, 1, "go", |_, _, _, _| false);
    assert_eq!(entity::health(&eng, 1), Ok(42.0));
    assert_eq!(entity::velocity(&eng, 1), Ok([1.0, 2.0, 3.0]));
    let log = log.lock().expect("the log").join("\n");
    for want in [
        "42 42 hero nil 3",
        "there is no field nothing",
        "there is no field 100000",
        "an entity number is expected",
        "bad value for health",
        "too many arguments",
        "classname is read only",
        "bad value for velocity",
    ] {
        assert!(log.contains(want), "{want}: {log}");
    }
    assert!(!log.contains("true "), "{log}");
}
