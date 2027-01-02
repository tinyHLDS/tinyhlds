//! The plugin actions, through a plugin's handle and the queue the server empties.

use std::sync::{Arc, Mutex};

use gs_engine::signon::FrameHost;
use gs_engine::spawn::GameHooks;
use gs_hooks::actions::{Action, Kind, Reply, Value};
use gs_hooks::surface::{EngineApi, GameDll, MsgDest};
use gs_hooks::{Status, PRIORITY_DEFAULT};
use gs_mod::{Actions, HostConfig, Plugin, PluginHost, PluginId, PluginInfo, Registrar};

use crate::consts::FL_KILLME;
use crate::double::{Double, TraceBlock};
use crate::hostage::tests::{started, CT, T};
use crate::multiplay::WinStatus;
use crate::player::usermsg::Msg;
use crate::player::{ArmorType, Team, FL_FROZEN};
use crate::weapons::WeaponId;
use crate::Game;

type Slot = Arc<Mutex<Vec<String>>>;

/// A plugin that hands its actions out, and gives the AK again each time it is given.
struct Probe {
    out: Arc<Mutex<Option<Actions>>>,
    errors: Slot,
    again: bool,
}

impl Plugin<Game> for Probe {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: "probe",
            version: "1",
            author: "test",
        }
    }

    fn load(&mut self, reg: &mut Registrar<'_, Game>) -> Result<(), String> {
        let actions = reg.actions();
        *self.out.lock().expect("the slot") = Some(actions.clone());
        let errors = Arc::clone(&self.errors);
        let again = self.again;
        reg.post_give_named_item(PRIORITY_DEFAULT, move |eng, a, _| {
            if again && a.classname == "weapon_ak47" {
                let again =
                    actions.run_named(eng, "give_item", vec![int(a.player), text("weapon_ak47")]);
                let said = again.map_or_else(|e| e, |_| "queued".to_string());
                errors.lock().expect("the log").push(said);
            }
            Status::Ignored
        });
        Ok(())
    }
}

fn int(n: u16) -> Value {
    Value::Int(i32::from(n))
}

fn text(s: &str) -> Value {
    Value::Text(s.to_string())
}

struct World {
    game: Game,
    eng: Double,
    host: PluginHost<Game>,
    actions: Actions,
    id: PluginId,
    /// What the probe's hook was answered.
    said: Slot,
    /// The error lines of the host.
    log: Slot,
}

/// A started round with a CT and a Terrorist and one loaded plugin.
fn world() -> World {
    world_of(false)
}

/// [`world`], where `again` has the probe give each AK again.
fn world_of(again: bool) -> World {
    world_with(again, 64)
}

/// [`world_of`] with room for `edicts` entities.
fn world_with(again: bool, edicts: usize) -> World {
    let (mut game, mut eng) = (Game::default(), Double::new(edicts));
    started(&mut game, &mut eng);
    let (out, said, log) = (Arc::default(), Slot::default(), Slot::default());
    let sink = Arc::clone(&log);
    let mut host = PluginHost::new(
        HostConfig::default(),
        Arc::new(move |_, line: &str| sink.lock().expect("the log").push(line.to_string())),
    );
    host.set_actions(crate::actions::begin);
    let probe = Probe {
        out: Arc::clone(&out),
        errors: Arc::clone(&said),
        again,
    };
    let id = host
        .load(
            Box::new(probe),
            &mut GameHooks::default(),
            &mut eng,
            Some(game.combat_hooks_mut()),
        )
        .expect("the plugin loads");
    let actions = out.lock().expect("the slot").take().expect("loaded");
    World {
        game,
        eng,
        host,
        actions,
        id,
        said,
        log,
    }
}

impl World {
    fn act(&mut self, name: &str, args: Vec<Value>) -> Result<(), String> {
        self.actions
            .run_named(&mut self.eng, name, args)
            .map(|_| ())
    }

    /// The server's queue point.
    fn drain(&mut self) {
        while let Some(action) = FrameHost::<Game>::next_action(&mut self.host) {
            let ran = self.game.run_action(&mut self.eng, &action);
            FrameHost::<Game>::end_action(&mut self.host, ran);
        }
    }

    fn health(&self, ent: u16) -> f32 {
        self.eng.ent(ent).expect("an edict").health
    }
}

#[test]
fn a_wrong_argument_is_an_error_and_changes_nothing() {
    let mut w = world();
    let cases: &[(&str, Vec<Value>, &str)] = &[
        ("fly", vec![], "there is no action fly"),
        ("kill", vec![], "1 arguments are expected"),
        ("kill", vec![text("x")], "bad player"),
        ("kill", vec![Value::Int(-1)], "bad player"),
        ("kill", vec![int(0)], "there is no player 0"),
        ("kill", vec![int(33)], "there is no player 33"),
        ("kill", vec![int(2)], "there is no player 2"),
        (
            "set_health",
            vec![int(0), Value::Num(5.0)],
            "the world cannot be changed",
        ),
        (
            "set_health",
            vec![int(200), Value::Num(5.0)],
            "there is no entity 200",
        ),
        (
            "set_health",
            vec![int(CT), Value::Num(f32::NAN)],
            "NaN is not a usable number",
        ),
        (
            "set_health",
            vec![int(CT), Value::Num(f32::INFINITY)],
            "not a usable number",
        ),
        ("set_health", vec![int(CT), Value::Num(0.0)], "use kill"),
        (
            "give_item",
            vec![int(CT), text("weapon_nothing")],
            "there is no item",
        ),
        (
            "give_item",
            vec![int(CT), text("worldspawn")],
            "there is no item",
        ),
        ("give_item", vec![int(CT), Value::Int(1)], "bad item"),
        ("chat_all", vec![text("a\0b")], "no NUL"),
        ("chat_all", vec![text(&"a".repeat(2000))], "at most 1024"),
    ];
    for (name, args, want) in cases {
        let before = (w.health(CT), w.eng.sent.len());
        let got = w
            .act(name, args.clone())
            .expect_err(&format!("{name} {args:?}"));
        assert!(got.contains(want), "{name} {args:?}: {got}");
        assert_eq!((w.health(CT), w.eng.sent.len()), before, "{name}");
    }
    assert!(FrameHost::<Game>::next_action(&mut w.host).is_none());
}

#[test]
fn health_and_chat_act_at_once() {
    let mut w = world();
    w.act("set_health", vec![int(CT), Value::Int(37)])
        .expect("set_health");
    assert_eq!(w.health(CT), 37.0);
    w.eng.sent.clear();
    w.act("chat_all", vec![text("50% #off")]).expect("chat_all");
    let kind = w.game.ids.get(Msg::TextMsg);
    assert_eq!(
        w.eng.sent,
        [(MsgDest::All, kind, b"\x03%s\x0050% #off\0".to_vec())]
    );
}

#[test]
fn give_and_kill_wait_for_the_queue_point() {
    let mut w = world();
    let knives = |w: &World| w.game.players[&CT].items[..].to_vec();
    let before = knives(&w);
    w.act("give_item", vec![int(CT), text("weapon_m4a1")])
        .expect("give_item");
    w.act("kill", vec![int(T)]).expect("kill");
    assert_eq!(knives(&w), before);
    assert!(w.health(T) > 0.0);
    w.drain();
    assert!(
        knives(&w)[1].is_some(),
        "{:?} {:?} {:?} {}",
        knives(&w),
        w.log,
        w.said,
        w.health(CT)
    );
    assert!(w.health(T) <= 0.0);
    assert!(w.log.lock().expect("the log").is_empty());
}

#[test]
fn a_queued_action_that_can_no_longer_run_is_logged() {
    let mut w = world();
    w.act("kill", vec![int(T)]).expect("first");
    w.act("kill", vec![int(T)]).expect("second");
    w.drain();
    assert_eq!(
        *w.log.lock().expect("the log"),
        [format!(
            "tinyhlds: plugin probe: kill: player {T} is not alive"
        )]
    );
}

#[test]
fn a_hook_that_calls_its_own_action_stops_at_the_depth_limit() {
    let mut w = world_of(true);
    w.act("give_item", vec![int(CT), text("weapon_ak47")])
        .expect("give_item");
    w.drain();
    let said = w.said.lock().expect("the log").clone();
    assert_eq!(said.len(), 4, "{said:?}");
    assert_eq!(said[..3], ["queued"; 3]);
    assert!(
        said[3].contains("actions inside one another"),
        "{}",
        said[3]
    );
    // The depth is gone with the queue.
    w.act("give_item", vec![int(CT), text("weapon_ak47")])
        .expect("again");
}

#[test]
fn a_paused_plugin_waits_and_an_unloaded_one_is_forgotten() {
    let mut w = world();
    w.act("kill", vec![int(T)]).expect("kill");
    assert!(w.host.unload(w.id, &mut GameHooks::default(), None));
    w.drain();
    assert!(w.health(T) > 0.0);
}

const SCRIPT: &str = r#"
hl.on_command("go", function(ent)
    hl.set_health(ent, 42)
    hl.chat_all("hi")
    hl.give_item(ent, "weapon_ak47")
    for _, bad in ipairs({
        function() hl.set_health(ent, 0/0) end,
        function() hl.kill(1.5) end,
        function() hl.kill(ent, ent) end,
        function() hl.give_item(ent) end,
    }) do
        local ok, why = pcall(bad)
        hl.log(tostring(ok) .. " " .. why)
    end
    return true
end)
hl.on_post_give_named_item(function(player, classname)
    hl.log("given " .. classname)
    if classname == "weapon_ak47" then hl.give_item(player, classname) end
    hl.set_health(player, 43)
end)
"#;

/// The client command chain as the server runs it.
fn typed(w: &mut World, hooks: &GameHooks<Game>, command: &str) {
    let handled =
        hooks
            .client_command
            .dispatch(&mut w.game, &mut w.eng, CT, command, |_, _, _, _| false);
    assert!(handled, "{command}");
}

#[test]
fn a_script_acts_and_its_own_hook_nests() {
    let mut w = world();
    let mut hooks = GameHooks::default();
    let script = gs_script::ScriptPlugin::from_source("t.lua", SCRIPT)
        .with_deadline(std::time::Duration::from_secs(5));
    w.host
        .load(
            Box::new(script),
            &mut hooks,
            &mut w.eng,
            Some(w.game.combat_hooks_mut()),
        )
        .expect("the script loads");
    w.eng.sent.clear();
    typed(&mut w, &hooks, "go");
    assert_eq!(w.health(CT), 42.0);
    let kind = w.game.ids.get(Msg::TextMsg);
    assert_eq!(
        w.eng.sent,
        [(MsgDest::All, kind, b"\x03%s\x00hi\0".to_vec())]
    );
    w.drain();
    assert_eq!(w.health(CT), 43.0);
    let log = w.log.lock().expect("the log").join("\n");
    for want in [
        "false set_health: health: NaN is not a usable number",
        "kill: bad player",
        "kill: too many arguments",
        "give_item: bad item",
        "actions inside one another",
    ] {
        assert!(log.contains(want), "{want} in {log}");
    }
    assert_eq!(log.matches("given weapon_ak47").count(), 4, "{log}");
}

#[test]
fn every_action_has_its_own_name() {
    let names: Vec<_> = gs_hooks::actions::ACTIONS.iter().map(|a| a.0).collect();
    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len());
    assert_eq!(
        Action::from_values("kill", vec![int(3)])
            .expect("kill")
            .name(),
        "kill"
    );
}

impl World {
    /// Runs one action and then the queue, with no error from either.
    fn ran(&mut self, name: &str, args: Vec<Value>) -> Reply {
        let reply = self
            .actions
            .run_named(&mut self.eng, name, args)
            .expect(name);
        self.drain();
        assert_eq!(*self.log.lock().expect("the log"), [""; 0], "{name}");
        reply
    }

    fn find(&self, class: &str) -> Vec<u16> {
        (1..512)
            .filter(|&e| {
                let v = self.eng.ent(e);
                v.is_some_and(|v| v.classname == class && v.flags & FL_KILLME == 0)
            })
            .collect()
    }

    fn origin(&self, ent: u16) -> [f32; 3] {
        self.eng.ent(ent).expect("an edict").origin
    }
}

fn vec3(v: [f32; 3]) -> Value {
    Value::Vec3(v)
}

fn num(n: f32) -> Value {
    Value::Num(n)
}

#[test]
fn entities_are_made_found_and_removed() {
    let mut w = world();
    let made = w.ran("create_entity", vec![text("info_target")]);
    let Reply::Int(made) = made else {
        panic!("{made:?}");
    };
    let made = made as u16;
    assert_eq!(w.find("info_target"), [made]);
    let found = w.ran(
        "find_entity",
        vec![int(0), text("classname"), text("info_target")],
    );
    assert_eq!(found, Reply::Int(made.into()));
    let next = w.ran(
        "find_entity",
        vec![int(made), text("classname"), text("info_target")],
    );
    assert_eq!(next, Reply::Int(0));
    w.ran("remove_entity", vec![int(made)]);
    assert!(w.find("info_target").is_empty());
    assert!(w.act("remove_entity", vec![int(CT)]).is_err());
    assert!(w.act("create_entity", vec![text("player")]).is_err());
    assert!(w.act("create_entity", vec![text("nothing")]).is_err());
    let line = || text("say \"a b\" c");
    assert_eq!(w.ran("cmd_argc", vec![line()]), Reply::Int(3));
    assert_eq!(
        w.ran("cmd_argv", vec![line(), int(1)]),
        Reply::Text("a b".to_string())
    );
    assert_eq!(
        w.ran("cmd_argv", vec![line(), int(9)]),
        Reply::Text(String::new())
    );
}

#[test]
fn damage_actions_hurt() {
    let mut w = world();
    let at = w.origin(T);
    let full = w.health(T);
    let add = |w: &mut World| {
        w.ran(
            "add_multi_damage",
            vec![int(CT), int(T), num(10.0), Value::Int(0)],
        );
    };
    w.ran("clear_multi_damage", vec![]);
    add(&mut w);
    w.ran("clear_multi_damage", vec![]);
    w.ran("apply_multi_damage", vec![int(CT), int(CT)]);
    assert_eq!(w.health(T), full);
    add(&mut w);
    w.ran("apply_multi_damage", vec![int(CT), int(CT)]);
    assert!(w.health(T) < full, "{}", w.health(T));
    let before = w.health(T);
    let v = w.eng.ent_mut(T).expect("an edict");
    (v.absmin, v.absmax) = (at, at);
    w.ran(
        "radius_damage",
        vec![vec3(at), int(CT), int(CT), num(30.0), Value::Int(0)],
    );
    assert!(w.health(T) < before, "{}", w.health(T));
}

#[test]
fn bombs_gibs_grenades_boxes_and_decals_appear() {
    let mut w = world();
    let at = w.origin(T);
    w.ran("plant_bomb", vec![int(T), vec3(at), vec3([0.0; 3])]);
    assert_eq!(w.find("grenade").len(), 1);
    w.ran("spawn_head_gib", vec![int(T)]);
    assert_eq!(w.find("gib").len(), 1);
    w.ran("spawn_random_gibs", vec![int(T), int(3)]);
    assert_eq!(w.find("gib").len(), 4);
    w.ran("remove_other", vec![text("gib")]);
    assert!(w.find("gib").is_empty());
    w.ran("restart_other", vec![text("func_breakable")]);
    w.ran("reset_entities", vec![]);
    for (i, weapon) in [
        "weapon_hegrenade",
        "weapon_flashbang",
        "weapon_smokegrenade",
    ]
    .iter()
    .enumerate()
    {
        let before = w.find("grenade").len();
        w.ran(
            "spawn_grenade",
            vec![text(weapon), int(CT), vec3(at), vec3([0.0; 3]), num(1.5)],
        );
        assert_eq!(w.find("grenade").len(), before + 1, "{i} {weapon}");
    }
    w.ran("give_item", vec![int(CT), text("weapon_m4a1")]);
    let item = w.game.players[&CT].items[1].expect("the M4A1");
    w.ran(
        "create_weapon_box",
        vec![
            int(CT),
            int(item),
            text("models/w_m4a1.mdl"),
            vec3(at),
            vec3([0.0; 3]),
            vec3([0.0; 3]),
            num(30.0),
            Value::Int(1),
        ],
    );
    assert_eq!(w.find("weaponbox").len(), 1);
    assert_eq!(w.game.players[&CT].items[1], None);
    w.eng.trace_blocks.push(TraceBlock {
        fraction: 0.5,
        ..TraceBlock::default()
    });
    w.game.state.decals = crate::decal::DecalIndices([7; 42]);
    w.eng.sent.clear();
    w.ran("decal", vec![vec3(at), vec3([0.0; 3]), int(0)]);
    assert_eq!(w.eng.sent.len(), 1, "{:?}", w.eng.sent);
}

#[test]
fn money_armour_ammo_and_weapons_are_the_games_own() {
    let mut w = world();
    let account = |w: &World| w.game.players[&CT].account;
    w.ran("set_money", vec![int(CT), Value::Int(1200)]);
    assert_eq!(account(&w), 1200);
    w.ran("give_money", vec![int(CT), Value::Int(-200)]);
    assert_eq!(account(&w), 1000);
    w.eng.sent.clear();
    w.ran("set_armor", vec![int(CT), Value::Int(80), Value::Int(1)]);
    assert_eq!(w.eng.ent(CT).expect("an edict").armorvalue, 80.0);
    assert_eq!(w.game.players[&CT].kevlar, ArmorType::VestHelm);
    let kind = w.game.ids.get(Msg::ArmorType);
    assert_eq!(w.eng.sent, [(MsgDest::One(CT), kind, vec![1])]);

    w.ran("give_item", vec![int(CT), text("weapon_m4a1")]);
    w.ran("set_ammo", vec![int(CT), text("556Nato"), Value::Int(77)]);
    let index = w.game.state.registry.ammo_index(Some("556Nato")) as usize;
    assert_eq!(w.game.players[&CT].ammo[index], 77);
    w.ran(
        "set_clip",
        vec![int(CT), text("weapon_m4a1"), Value::Int(3)],
    );
    let m4 = w.game.players[&CT].items[1].expect("the rifle");
    assert_eq!(w.game.state.weapons.get(m4).expect("a weapon").clip, 3);
    w.ran("strip_weapons", vec![int(CT), Value::Int(1)]);
    assert!(w.game.players[&CT].items.iter().all(Option::is_none));
}

#[test]
fn damage_respawn_and_the_team_go_through_the_game() {
    let mut w = world();
    let health = w.health(T);
    let damage = vec![int(T), int(CT), int(CT), Value::Int(30), Value::Int(2)];
    w.ran("damage", damage);
    assert!(w.health(T) < health && w.health(T) > 0.0);
    w.ran("kill", vec![int(T)]);
    w.ran("respawn", vec![int(T)]);
    assert!(w.health(T) > 0.0);
    w.ran("set_team", vec![int(T), text("ct")]);
    assert_eq!(w.game.players[&T].team, Some(Team::CounterTerrorist));
    w.ran("set_team", vec![int(T), text("t")]);
    assert_eq!(w.game.players[&T].team, Some(Team::Terrorist));
    w.ran("set_team", vec![int(T), text("spectator")]);
    assert_eq!(w.game.players[&T].team, None);
}

#[test]
fn the_entity_state_is_set_at_once() {
    let mut w = world();
    let at = Value::Vec3([1.0, 2.0, 3.0]);
    w.act("set_origin", vec![int(CT), at.clone()])
        .expect("origin");
    w.act("set_velocity", vec![int(CT), at.clone()])
        .expect("velocity");
    w.act("set_angles", vec![int(CT), at]).expect("angles");
    w.act("freeze", vec![int(CT), Value::Int(1)])
        .expect("freeze");
    let v = w.eng.ent(CT).expect("an edict");
    assert_eq!(v.origin, [1.0, 2.0, 3.0]);
    assert_eq!(v.velocity, [1.0, 2.0, 3.0]);
    assert_eq!((v.angles, v.v_angle, v.fixangle), (v.angles, v.angles, 1));
    assert_ne!(v.flags & FL_FROZEN, 0);
    w.act("freeze", vec![int(CT), Value::Int(0)]).expect("thaw");
    assert_eq!(w.eng.ent(CT).expect("an edict").flags & FL_FROZEN, 0);
    for (args, want) in [
        (vec![int(CT), text("models/w_ak47.mdl")], "set_player_model"),
        (vec![int(40), text("models/nothing.mdl")], "not precached"),
    ] {
        let got = w.act("set_model", args).expect_err("set_model");
        assert!(got.contains(want), "{got}");
    }
    w.ran("set_player_model", vec![int(CT), text("leet")]);
    for (name, args) in [
        ("set_team", vec![int(CT), text("blue")]),
        ("set_player_model", vec![int(CT), text("a\\b")]),
        ("set_armor", vec![int(CT), Value::Int(-1), Value::Int(0)]),
        ("set_money", vec![int(CT), Value::Int(-1)]),
        (
            "set_clip",
            vec![int(CT), text("weapon_m4a1"), Value::Int(999)],
        ),
    ] {
        w.act(name, args).expect_err(name);
    }
}

#[test]
fn the_round_is_ended_restarted_and_timed() {
    let mut w = world();
    w.ran("set_round_time", vec![Value::Int(20)]);
    let left = w.game.rules.time_left(w.eng.time());
    assert!((19.0..=21.0).contains(&left), "{left}");
    w.ran("end_round", vec![text("ct")]);
    assert_eq!(w.game.rules.winner(), WinStatus::Cts);
    w.act("end_round", vec![text("t")]).expect("queued");
    w.drain();
    assert_eq!(w.log.lock().expect("the log").len(), 1);
    w.log.lock().expect("the log").clear();
    w.ran("restart_round", vec![Value::Int(3)]);
    assert_eq!(w.game.rules.restart_round_time, w.eng.time() + 3.0);
    w.act("end_round", vec![text("x")]).expect_err("winner");
    w.act("restart_round", vec![Value::Int(-1)])
        .expect_err("delay");
}

#[test]
fn messages_and_sounds_reach_the_named_clients() {
    let mut w = world();
    let kind = w.game.ids.get(Msg::TextMsg);
    w.eng.sent.clear();
    w.act("chat", vec![int(CT), text("a")]).expect("chat");
    w.act("center_print", vec![int(T), text("b")])
        .expect("center_print");
    w.ran("chat_team", vec![text("t"), text("c")]);
    assert_eq!(
        w.eng.sent,
        [
            (MsgDest::One(CT), kind, b"\x03%s\0a\0".to_vec()),
            (MsgDest::One(T), kind, b"\x04%s\0b\0".to_vec()),
            (MsgDest::One(T), kind, b"\x03%s\0c\0".to_vec()),
        ]
    );

    w.eng.sent.clear();
    let color = Value::Vec3([255.0, 0.0, 0.0]);
    let at = Value::Num(-1.0);
    let hud = vec![
        int(CT),
        Value::Int(1),
        at.clone(),
        at,
        color,
        Value::Int(2),
        text("hi"),
    ];
    w.ran("hud_text", hud);
    assert_eq!(w.eng.sent.len(), 1);
    assert!(w.eng.sent[0].2.ends_with(b"hi\0"));

    w.eng.sent.clear();
    let long = "m".repeat(200);
    let menu = vec![int(CT), Value::Int(3), Value::Int(-1), text(&long)];
    w.ran("show_menu", menu);
    let kind = w.game.ids.get(Msg::ShowMenu);
    let bytes =
        |more: u8, n: usize| [&[3, 0, 255, more][..], "m".repeat(n).as_bytes(), &[0]].concat();
    assert_eq!(
        w.eng.sent,
        [
            (MsgDest::One(CT), kind, bytes(1, 175)),
            (MsgDest::One(CT), kind, bytes(0, 25)),
        ]
    );

    w.eng.sounds.clear();
    w.act("play_sound", vec![int(CT), text("common/null.wav")])
        .expect("play_sound");
    assert_eq!(w.eng.sounds.len(), 1);
}

impl World {
    /// The server's timers and queue point at `time`.
    fn tick(&mut self, time: f32) {
        self.eng.set_time(time);
        FrameHost::<Game>::run_timers(&mut self.host, &mut self.eng);
        self.drain();
    }
}

#[test]
fn timers_run_when_due_and_go_with_their_plugin() {
    let mut w = world();
    let count = |repeat: bool, delay: f32, w: &World| {
        let runs = Slot::default();
        let sink = Arc::clone(&runs);
        let timer = Box::new(move |_: &mut dyn EngineApi, _: &Actions| {
            sink.lock().expect("the runs").push(String::new());
        });
        let id = w.actions.timer(delay, repeat, timer).expect("a timer");
        (id, runs)
    };
    w.tick(10.0);
    let (_, once) = count(false, 1.0, &w);
    let (id, again) = count(true, 1.0, &w);
    let runs = |s: &Slot| s.lock().expect("the runs").len();
    w.tick(10.5);
    assert_eq!((runs(&once), runs(&again)), (0, 0));
    w.tick(11.0);
    w.tick(12.0);
    assert_eq!((runs(&once), runs(&again)), (1, 2));
    assert!(w.actions.cancel_timer(id));
    assert!(!w.actions.cancel_timer(id));
    w.tick(13.0);
    assert_eq!(runs(&again), 2);
    for bad in [(f32::NAN, false), (-1.0, false), (0.0, true)] {
        let timer = Box::new(|_: &mut dyn EngineApi, _: &Actions| {});
        w.actions.timer(bad.0, bad.1, timer).expect_err("a delay");
    }
    let (_, gone) = count(true, 1.0, &w);
    assert!(w.host.unload(w.id, &mut GameHooks::default(), None));
    w.tick(20.0);
    assert_eq!(runs(&gone), 0);
}

impl World {
    /// The frames after an action: the engine frees what is marked for removal, telling the
    /// game first.
    fn free_removed(&mut self) {
        for ent in 1..self.eng.entity_count().1 as u16 {
            if (self.eng.ent(ent)).is_some_and(|v| v.flags & FL_KILLME != 0) {
                self.game.release_entity_private_data(&mut self.eng, ent);
                self.eng.remove_entity(ent);
            }
        }
        for _ in 0..3 {
            self.game.player_post_think(&mut self.eng, CT);
        }
    }

    /// The CT types `command`, as its client does.
    fn types(&mut self, command: &str) {
        self.game.client_command(&mut self.eng, CT, command);
    }

    fn held(&self, class: &str) -> u16 {
        *(self.find(class).iter())
            .find(|&&e| self.game.state.weapons.get(e).and_then(|w| w.owner) == Some(CT))
            .unwrap_or_else(|| panic!("the CT holds no {class}"))
    }
}

/// A plugin's removal of a held weapon leaves the inventory, the weapon in hand and the
/// ammo as the destruction of the item does, and the player can go on.
#[test]
fn a_held_weapon_can_be_removed() {
    for by_class in [false, true] {
        let mut w = world();
        w.ran("give_item", vec![int(CT), text("weapon_m4a1")]);
        w.drain();
        w.types("weapon_m4a1");
        let rifle = w.held("weapon_m4a1");
        assert_eq!(w.game.players[&CT].active, Some(rifle));
        assert!(w.game.players[&CT].has_primary);
        if by_class {
            w.ran("remove_other", vec![text("weapon_m4a1")]);
        } else {
            w.ran("remove_entity", vec![int(rifle)]);
        }
        w.drain();
        w.free_removed();
        let p = &w.game.players[&CT];
        assert_eq!(p.items[1], None);
        assert!(!p.has_primary);
        let now = p.active.expect("another weapon is in hand");
        assert_ne!(now, rifle);
        assert!(w.game.state.weapons.get(now).is_some());
        let v = w.eng.ent(CT).expect("the CT");
        assert_eq!(v.weapons & (1 << WeaponId::M4a1 as u8), 0);
        assert!(!v.viewmodel.is_empty());
        let knife = w.game.players[&CT].items[3].expect("a knife");
        w.types("weapon_knife");
        assert_eq!(w.game.players[&CT].active, Some(knife));
        // The slot is free again.
        w.ran("give_item", vec![int(CT), text("weapon_m4a1")]);
        w.drain();
        assert!(w.game.players[&CT].items[1].is_some());
        assert!(w.log.lock().expect("the log").is_empty());
    }
}

/// A removed grenade takes its ammo along, so it can be given again.
#[test]
fn a_removed_grenade_takes_its_ammo() {
    let mut w = world();
    w.ran("give_item", vec![int(CT), text("weapon_hegrenade")]);
    w.drain();
    w.types("weapon_hegrenade");
    let grenade = w.held("weapon_hegrenade");
    let ammo = w.game.state.weapons.get(grenade).expect("row").primary_ammo as usize;
    assert_eq!(w.game.players[&CT].ammo[ammo], 1);
    w.ran("remove_entity", vec![int(grenade)]);
    w.drain();
    w.free_removed();
    let p = &w.game.players[&CT];
    assert_eq!((p.ammo[ammo], p.items[4]), (0, None));
    assert_ne!(p.active, Some(grenade));
    assert!(p.active.is_some());
}

/// The player that is still joining.
const JOINER: u16 = 5;

#[derive(Clone, Copy, Debug)]
enum State {
    Spectator,
    Dead,
    /// Connected, no team picked yet.
    Joining,
    /// A team picked, the appearance menu open: not spawned yet.
    Choosing,
}

/// A world and the player of it that is in `state`.
fn in_state(state: State) -> (World, u16) {
    let mut w = world();
    let player = match state {
        State::Spectator => {
            w.act("set_team", vec![int(CT), text("spectator")])
                .expect("set_team");
            CT
        }
        State::Dead => {
            w.act("kill", vec![int(CT)]).expect("kill");
            CT
        }
        State::Joining | State::Choosing => {
            w.game.client_put_in_server(&mut w.eng, JOINER);
            w.game.player_pre_think(&mut w.eng, JOINER);
            w.game.player_pre_think(&mut w.eng, JOINER);
            if matches!(state, State::Choosing) {
                assert!(w.game.client_command(&mut w.eng, JOINER, "jointeam 2"));
            }
            JOINER
        }
    };
    w.drain();
    w.log.lock().expect("the log").clear();
    (w, player)
}

#[test]
fn every_action_on_a_player_who_is_not_playing() {
    let origin = Value::Vec3([0.0; 3]);
    let mut seen = Vec::new();
    for &(name, params) in gs_hooks::actions::ACTIONS {
        let on_player = params.iter().any(|p| p.1 == Kind::Player) || name == "damage";
        if !on_player {
            continue;
        }
        seen.push(name);
        for state in [
            State::Spectator,
            State::Dead,
            State::Joining,
            State::Choosing,
        ] {
            let (mut w, p) = in_state(state);
            let args = params
                .iter()
                .map(|&(arg, kind)| match (arg, kind) {
                    (_, Kind::Player) | ("victim", _) => int(p),
                    ("item", Kind::Text) => text("weapon_ak47"),
                    ("item", _) => int(p),
                    ("weapon", _) => text("weapon_hegrenade"),
                    ("class", _) => text("weapon_usp"),
                    ("ammo", _) => text("556Nato"),
                    ("team", _) => text("t"),
                    ("model", _) if name == "set_player_model" => text("leet"),
                    ("model", _) => text("models/w_ak47.mdl"),
                    ("text", _) => text("hi"),
                    ("channel" | "seconds" | "keys", _) => Value::Int(1),
                    (_, Kind::Int) => Value::Int(1),
                    (_, Kind::Num) => Value::Num(1.0),
                    (_, Kind::Vec3) => origin.clone(),
                    (_, Kind::Bool) => Value::Int(1),
                    (_, Kind::Ent | Kind::AnyEnt) => int(0),
                    (_, Kind::Text) => text("x"),
                })
                .collect();
            let at_once = w.act(name, args);
            w.drain();
            let got =
                at_once.err().unwrap_or_default() + &w.log.lock().expect("the log").join("; ");
            match refusal(name, state) {
                Some(want) => assert!(got.contains(want), "{name} {state:?}: {got:?}"),
                None => assert_eq!(got, "", "{name} {state:?}"),
            }
        }
    }
    assert!(seen.len() >= 20, "{seen:?}");
}

/// What the game cannot do for such a player; `None` is done.
fn refusal(name: &str, state: State) -> Option<&'static str> {
    match (name, state) {
        ("give_item" | "kill" | "plant_bomb" | "strip_weapons" | "damage", _) => {
            Some("is not alive")
        }
        // The item given is the player itself.
        ("create_weapon_box", _) => Some("is no weapon of player"),
        ("set_clip", _) => Some("has no weapon_hegrenade"),
        ("set_team" | "respawn", State::Spectator | State::Joining) => Some("is in no team"),
        ("respawn", State::Choosing) => Some("is still joining"),
        ("move_bot", _) => Some("only a player of create_bot"),
        _ => None,
    }
}

/// A joiner has no team yet, as a spectator has none, but it is no spectator.
#[test]
fn a_joiner_asked_to_spectate_becomes_one_or_is_told() {
    let (mut w, p) = in_state(State::Joining);
    w.act("set_team", vec![int(p), text("spectator")])
        .expect("set_team");
    w.drain();
    let log = w.log.lock().expect("the log").join("; ");
    assert!(w.game.players[&p].spectator || !log.is_empty(), "{log:?}");
}

/// A plugin that keeps the slots picked on its menus.
struct Menus(Arc<Mutex<Vec<(u16, u8)>>>, Arc<Mutex<Option<Actions>>>);

impl Plugin<Game> for Menus {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: "menus",
            version: "1",
            author: "test",
        }
    }

    fn load(&mut self, reg: &mut Registrar<'_, Game>) -> Result<(), String> {
        *self.1.lock().expect("the slot") = Some(reg.actions());
        let picked = Arc::clone(&self.0);
        reg.on_menu_select(move |_, player, key| {
            picked.lock().expect("the picks").push((player, key));
        });
        Ok(())
    }
}

/// A client's command, through the chain the server runs it on. True when a plugin took it.
fn client_says(w: &mut World, hooks: &mut GameHooks<Game>, ent: u16, cmd: &str) -> bool {
    let mut taken = true;
    hooks
        .client_command
        .dispatch(&mut w.game, &mut w.eng, ent, cmd, |game, eng, ent, cmd| {
            taken = false;
            game.client_command(eng, ent, cmd)
        });
    taken
}

#[test]
fn a_pick_on_a_plugin_menu_goes_to_the_plugin_that_showed_it() {
    let mut w = world();
    let mut hooks = GameHooks::default();
    let picked = Arc::default();
    w.host.set_menus(crate::actions::take_plugin_menu);
    let own = Arc::default();
    let menus = Menus(Arc::clone(&picked), Arc::clone(&own));
    w.host
        .load(Box::new(menus), &mut hooks, &mut w.eng, None)
        .expect("the plugin loads");
    let show = |w: &mut World| {
        // Keys 1 and 2.
        let args = vec![int(CT), Value::Int(3), Value::Int(-1), text("1. a\n2. b\n")];
        w.act("show_menu", args).expect("show_menu");
        w.drain();
    };
    let picks = |p: &Mutex<Vec<(u16, u8)>>| std::mem::take(&mut *p.lock().expect("the picks"));

    // The menu is the probe's, which has no handler: the other plugin gets nothing.
    show(&mut w);
    assert!(!client_says(&mut w, &mut hooks, CT, "menuselect 2"));
    assert_eq!(picks(&picked), []);

    // The plugin that showed the menu is the one asked.
    w.actions = own.lock().expect("the slot").take().expect("loaded");
    assert!(
        !client_says(&mut w, &mut hooks, CT, "menuselect 1"),
        "none is open"
    );
    show(&mut w);
    assert!(
        !client_says(&mut w, &mut hooks, T, "menuselect 2"),
        "not shown to T"
    );
    assert!(
        !client_says(&mut w, &mut hooks, CT, "menuselect 3"),
        "no such key"
    );
    assert!(client_says(&mut w, &mut hooks, CT, "menuselect 2"));
    assert_eq!(picks(&picked), [(CT, 2)]);
    assert!(
        !client_says(&mut w, &mut hooks, CT, "menuselect 2"),
        "closed"
    );

    // A menu of the game's replaces the plugin's.
    show(&mut w);
    assert!(client_says(&mut w, &mut hooks, CT, "menuselect 1"));
    show(&mut w);
    w.game.client_command(&mut w.eng, CT, "radio1");
    assert!(!client_says(&mut w, &mut hooks, CT, "menuselect 1"));
    assert_eq!(picks(&picked), [(CT, 1)]);

    // A menu shown for 5 seconds takes a pick until then, and not after.
    let timed = |w: &mut World, seconds: i32| {
        let args = vec![int(CT), Value::Int(3), Value::Int(seconds), text("1. a\n")];
        w.act("show_menu", args).expect("show_menu");
        w.drain();
    };
    timed(&mut w, 5);
    w.eng.now += 4.9;
    assert!(client_says(&mut w, &mut hooks, CT, "menuselect 1"));
    timed(&mut w, 5);
    w.eng.now += 5.0;
    assert!(!client_says(&mut w, &mut hooks, CT, "menuselect 1"));
    // 0, like -1 above, has no end.
    timed(&mut w, 0);
    w.eng.now += 1000.0;
    assert!(client_says(&mut w, &mut hooks, CT, "menuselect 1"));
    assert_eq!(picks(&picked), [(CT, 1), (CT, 1)], "the two in time");
}

/// A [`world`] with what good arguments name, and the CT's pistol and an entity that is
/// made and not spawned.
fn argument_world() -> (World, u16, u16, u16) {
    let mut w = world();
    w.eng.precache_model("models/w_ak47.mdl");
    let pistol = w.find("weapon_usp")[0];
    let made = crate::factory::create_named(&mut w.eng, "info_target").expect("an entity");
    let armoury = crate::factory::create_named(&mut w.eng, "armoury_entity").expect("an entity");
    w.ran("spawn_entity", vec![int(armoury)]);
    // move_bot takes only a player that create_bot made.
    w.game.state.bots.scripted.insert(CT, Default::default());
    (w, pistol, made, armoury)
}

/// A value of `arg` that `name` takes.
fn good_value(name: &str, arg: &str, kind: Kind, pistol: u16, made: u16, armoury: u16) -> Value {
    match (arg, kind) {
        ("item", Kind::Ent) => int(pistol),
        (_, Kind::Player) => int(CT),
        ("victim", _) => int(T),
        ("ent", _) if name == "set_thing" => int(armoury),
        ("field", _) if name == "set_thing" => text("count"),
        ("ent", _) if name != "set_health" => int(made),
        ("ent", _) => int(CT),
        (_, Kind::Ent | Kind::AnyEnt) => int(0),
        ("team", _) => text("t"),
        ("winner", _) => text("ct"),
        ("item", _) => text("weapon_ak47"),
        ("classname", _) => text("info_target"),
        ("class", _) => text("weapon_usp"),
        ("field", _) if matches!(name, "item_info" | "set_item_info") => text("clip"),
        ("event", _) if name == "call_class" => text("think"),
        ("field", Kind::Int) => Value::Int(gs_hooks::gamedata::PLAYER_BASE as i32),
        ("field", _) => text("classname"),
        ("list", _) => text("mymod/rifle"),
        ("ammo", _) => text("45acp"),
        ("weapon", _) if name == "set_clip" => text("weapon_usp"),
        ("weapon", _) => text("weapon_hegrenade"),
        ("model", _) if name == "set_player_model" => text("leet"),
        ("model", _) => text("models/w_ak47.mdl"),
        ("buffer", _) => text("userinfo"),
        ("address", _) => text("127.0.0.1"),
        (_, Kind::Text) => text("x"),
        (_, Kind::Bool) => Value::Int(0),
        (_, Kind::Int) => Value::Int(1),
        (_, Kind::Num) => Value::Num(1.0),
        (_, Kind::Vec3) => Value::Vec3([0.0; 3]),
    }
}

/// The values no argument of `kind` takes, with what the error says.
fn wrong_by_kind(kind: Kind, made: u16) -> Vec<(Value, &'static str)> {
    let mut wrong = match kind {
        Kind::Player | Kind::Ent | Kind::AnyEnt => vec![
            (text("x"), "bad"),
            (Value::Num(1.0), "bad"),
            (Value::Int(-1), "bad"),
            (Value::Int(70_000), "bad"),
            (int(200), "there is no"),
        ],
        Kind::Bool => vec![(Value::Int(2), "bad"), (text("x"), "bad")],
        Kind::Int => vec![(Value::Num(1.0), "bad"), (text("x"), "bad")],
        Kind::Num => vec![
            (text("x"), "bad"),
            (Value::Num(f32::NAN), "not a usable number"),
            (Value::Num(f32::INFINITY), "not a usable number"),
            (Value::Num(2.0e9), "not a usable number"),
        ],
        Kind::Vec3 => vec![
            (Value::Int(1), "bad"),
            (Value::Vec3([0.0, f32::NAN, 0.0]), "not a usable number"),
            (
                Value::Vec3([0.0, 0.0, f32::INFINITY]),
                "not a usable number",
            ),
        ],
        Kind::Text => vec![
            (Value::Int(1), "bad"),
            (text("a\0b"), "no NUL"),
            (text(&"a".repeat(2000)), "at most 1024"),
        ],
    };
    match kind {
        // No slot, an empty slot, and an entity that is no player.
        Kind::Player => wrong.extend(
            [0, 2, 9, made]
                .into_iter()
                .map(|e| (int(e), "there is no player")),
        ),
        Kind::Ent => wrong.push((int(0), "the world cannot be changed")),
        _ => {}
    }
    wrong
}

/// The values of the right kind that `name` does not take for `arg`. Every number and
/// text is listed here, also one that takes all values of its kind, so that a new
/// argument fails the test until it is.
fn wrong_by_meaning(name: &str, arg: &str, kind: Kind) -> Vec<(Value, &'static str)> {
    let texts = |all: &[&str], want: &'static str| all.iter().map(|&t| (text(t), want)).collect();
    let ints = |all: &[i32], want: &'static str| {
        all.iter()
            .map(|&n| (Value::Int(n), want))
            .collect::<Vec<_>>()
    };
    let below = |n: f32, want: &'static str| vec![(Value::Num(n), want)];
    match (name, arg) {
        ("set_health", "health") => below(0.5, "use kill"),
        ("give_item", "item") => texts(&["weapon_nothing", "worldspawn"], "there is no item"),
        ("create_entity", "classname") => {
            texts(&["worldspawn", "player", "no_such"], "can be created")
        }
        ("restart_other" | "remove_other", "classname") => {
            texts(&["worldspawn", "player"], "cannot be restarted or removed")
        }
        ("find_entity", "field") => texts(&["origin"], "is expected"),
        ("spawn_random_gibs", "count") => ints(&[0, 65], "1 to 64"),
        ("decal", "decal") => ints(&[-1, 10_000], "there is no decal"),
        ("create_weapon_box" | "set_model", "model") => {
            texts(&["models/none.mdl"], "is not precached")
        }
        ("create_weapon_box", "life") | ("spawn_grenade", "time") => {
            below(-1.0, "0 or more seconds")
        }
        ("set_ammo", "ammo") => texts(&["nothing"], "there is no ammo"),
        ("call_class", "event") => texts(&["x", "respawn"], "can be called"),
        ("item_info" | "set_item_info" | "set_weapon_hud", "class") => texts(&["weapon_nothing"], "there is no item"),
        ("item_info" | "set_item_info", "field") => texts(&["cost"], "has no field"),
        ("set_weapon_hud", "list") => texts(&["a b", "../x"], "is not a name"),
        ("set_item_info", "value") => ints(&[0, 255], "1 to 254"),
        ("set_clip", "weapon") => texts(&["weapon_nothing"], "has no"),
        ("set_ammo" | "set_clip", "count") => ints(&[-1, 256], "0 to 255"),
        ("set_money", "amount") => ints(&[-1], "0 or more"),
        ("set_data", "field") => ints(&[-1, 999, 999_999], "there is no field"),
        ("set_data", "bits") => ints(&[-1], "out of range"),
        ("set_data", "identity") => Vec::new(),
        ("set_armor", "armor") => ints(&[-1, 1000], "0 to 999"),
        ("set_team", "team") => texts(&["blue"], "is expected"),
        ("chat_team", "team") => texts(&["spectator"], "ct or t"),
        ("damage" | "radius_damage" | "add_multi_damage", "damage") => below(-1.0, "0 or more"),
        ("drop_client" | "update_user_info", "slot") => ints(&[0, 200], "there is no slot"),
        ("emit_sound2", "receiver") => ints(&[-1, 200], "there is no slot"),
        ("check_challenge", "address") => texts(&["x", "1.2.3"], "is not an address"),
        ("add_resource", "kind") => ints(&[-1, 8], "a bad field"),
        ("add_resource", "flags") => ints(&[-1, 256], "a bad field"),
        ("add_resource", "index") => ints(&[-1, 4096], "a bad field"),
        ("add_resource", "name") => texts(&[""], "a bad field"),
        ("play_reliable_event", "event") => ints(&[0, 1024], "there is no event"),
        ("set_info_value" | "info_buffer_size" | "info_buffer", "buffer") => {
            texts(&["x"], "is expected")
        }
        ("set_key", "key") => texts(&["classname", "Solid"], "is not set this way"),
        ("set_class", "class") => vec![
            (text(""), "of 1 to 63 bytes"),
            (text("player"), "is not given"),
            (text("a\nb"), "of 1 to 63 bytes"),
        ],
        ("playback_event", "event") => ints(&[0, 1024], "there is no event"),
        ("set_player_model", "model") => texts(&["", "../leet"], "is no model name"),
        ("end_round", "winner") => texts(&["blue"], "is expected"),
        ("restart_round", "delay") => below(-1.0, "0 or more"),
        ("set_round_time", "seconds") => ints(&[-1, 3601], "0 to 3600"),
        ("hud_text", "channel") => ints(&[0, 5], "1 to 4"),
        ("hud_text", "color") => vec![
            (Value::Vec3([-1.0, 0.0, 0.0]), "0 to 255"),
            (Value::Vec3([0.0, 0.0, 256.0]), "0 to 255"),
        ],
        ("set_thing", "field") => texts(&["classname"], "has no value"),
        ("set_thing", "value") => below(-1.0, "has no value"),
        ("show_menu", "keys") => ints(&[-1, 1024], "0 to 1023"),
        ("show_menu", "seconds") => ints(&[-2, 128], "-1 to 127"),
        ("create_bot", "name") => texts(&["", " "], "a name is expected"),
        ("create_bot", "team") => texts(&["blue", "spectator"], "is expected"),
        ("move_bot", "buttons") => ints(&[-1, 65_536], "0 to 65535"),
        ("spawn_grenade", "weapon") => texts(&["weapon_ak47"], "is no grenade"),
        // Any value of the kind.
        ("chat_all" | "chat" | "chat_team" | "center_print" | "hud_text" | "show_menu", "text")
        | ("cmd_argc" | "cmd_argv", "line")
        | ("cmd_argv", "index")
        | ("find_entity", "value")
        | ("play_sound", "sample")
        | ("radius_damage" | "add_multi_damage", "bits")
        | ("damage", "bits")
        | ("give_money", "amount")
        | ("move_bot", "pitch" | "yaw" | "forward" | "side" | "up")
        | ("hud_text", "x" | "y" | "hold")
        // What the engine calls take as it comes: it refuses on its own state.
        | ("drop_client", "reason")
        | ("filter_user", "id")
        | ("check_challenge", "challenge")
        | ("sound_index" | "start_sound" | "emit_sound2", "sample")
        | ("consistency_file", "filename")
        | ("add_resource", "size")
        | ("start_sound" | "emit_sound2", "channel" | "volume" | "attenuation" | "flags" | "pitch")
        | ("emit_sound2", "emit_flags")
        | ("play_reliable_event", "delay" | "fparam1" | "fparam2" | "iparam1" | "iparam2")
        | ("strip_unprintable", "text")
        | ("remove_command", "name")
        | ("command_matches", "prefix")
        | ("next_command" | "next_cvar", "after")
        | ("set_info_value", "key" | "value")
        | ("set_key", "value")
        | (
            "playback_event",
            "flags" | "delay" | "fparam1" | "fparam2" | "iparam1" | "iparam2",
        ) => Vec::new(),
        _ if matches!(kind, Kind::Int | Kind::Num | Kind::Text) => {
            panic!("list the values {name} does not take for {arg}")
        }
        _ => Vec::new(),
    }
}

#[test]
fn every_argument_of_every_action_is_checked() {
    for &(name, params) in gs_hooks::actions::ACTIONS {
        // The good arguments do run, so an error below is that of the one wrong value.
        let (mut w, pistol, made, armoury) = argument_world();
        let good: Vec<Value> = params
            .iter()
            .map(|&(arg, kind)| good_value(name, arg, kind, pistol, made, armoury))
            .collect();
        // Only a dead player is respawned.
        if name == "respawn" {
            w.ran("kill", good.clone());
        }
        w.act(name, good.clone())
            .unwrap_or_else(|e| panic!("{name} {good:?}: {e}"));
        w.drain();
        assert_eq!(*w.log.lock().expect("the log"), [""; 0], "{name} {good:?}");

        let (mut w, pistol, made, armoury) = argument_world();
        let good: Vec<Value> = params
            .iter()
            .map(|&(arg, kind)| good_value(name, arg, kind, pistol, made, armoury))
            .collect();
        let state = |w: &World| (w.health(CT), w.health(T), w.eng.sent.len());
        let before = state(&w);

        let mut counts = vec![[&good[..], &[int(CT)]].concat()];
        if !good.is_empty() {
            counts.push(good[1..].to_vec());
        }
        for args in counts {
            let got = w.act(name, args).expect_err(name);
            assert!(got.contains("arguments are expected"), "{name}: {got}");
        }

        for (at, &(arg, kind)) in params.iter().enumerate() {
            let mut wrong = wrong_by_kind(kind, made);
            wrong.extend(wrong_by_meaning(name, arg, kind));
            for (value, want) in wrong {
                let mut args = good.clone();
                args[at] = value;
                let said = format!("{name} {arg} {:?}", args[at]);
                // What only the game's state can tell is an error at the queue's point.
                let got = match w.act(name, args) {
                    Err(e) => e,
                    Ok(()) => {
                        w.drain();
                        std::mem::take(&mut *w.log.lock().expect("the log")).join("\n")
                    }
                };
                assert!(got.contains(want), "{said}: {got:?}");
                assert!(
                    FrameHost::<Game>::next_action(&mut w.host).is_none(),
                    "{said}"
                );
                assert_eq!(state(&w), before, "{said}");
            }
        }
    }
}

#[test]
fn a_model_set_before_the_spawn_does_not_stop_it() {
    let mut w = world();
    w.eng.precache_model("models/w_ak47.mdl");
    let made = w
        .actions
        .run_named(&mut w.eng, "create_entity", vec![text("info_target")])
        .expect("create_entity");
    let Reply::Int(ent) = made else {
        panic!("{made:?}");
    };
    w.act(
        "set_model",
        vec![Value::Int(ent), text("models/w_ak47.mdl")],
    )
    .expect("set_model");
    w.drain();
    assert_eq!(*w.log.lock().expect("the log"), [""; 0]);
}

#[test]
fn a_living_player_is_not_respawned_and_a_knife_holds_no_clip() {
    let mut w = world();
    let origin = w.eng.ent(T).expect("an edict").origin;
    w.act("respawn", vec![int(T)]).expect("queued");
    w.act(
        "set_clip",
        vec![int(T), text("weapon_knife"), Value::Int(3)],
    )
    .expect("queued");
    w.drain();
    let log = w.log.lock().expect("the log").join("; ");
    assert!(log.contains("is alive"), "{log}");
    assert!(log.contains("weapon_knife has no clip"), "{log}");
    assert_eq!(w.eng.ent(T).expect("an edict").origin, origin);
    let knife = w.game.players[&T].items[3].expect("the knife");
    assert!(w.game.state.weapons.get(knife).expect("a weapon").clip < 0);
}

#[test]
fn a_long_line_is_cut_at_a_character_boundary() {
    let mut w = world();
    // 2 bytes a character: 187 is in the middle of the 94th.
    let long = "\u{e9}".repeat(300);
    for (name, args) in [
        ("chat_all", vec![text(&long)]),
        ("center_print", vec![int(CT), text(&long)]),
    ] {
        w.eng.sent.clear();
        w.act(name, args).expect(name);
        let (_, _, body) = &w.eng.sent[0];
        assert_eq!(body.len(), 191, "{name}");
        assert_eq!(body[4..190], *"\u{e9}".repeat(93).as_bytes(), "{name}");
    }
}

#[test]
fn an_owner_who_left_before_the_queue_runs_gets_no_bomb_or_grenade() {
    for (name, args) in [
        ("plant_bomb", vec![int(T), vec3([0.0; 3]), vec3([0.0; 3])]),
        (
            "spawn_grenade",
            vec![
                text("weapon_hegrenade"),
                int(T),
                vec3([0.0; 3]),
                vec3([0.0; 3]),
                num(1.5),
            ],
        ),
    ] {
        let mut w = world();
        w.act(name, args).expect(name);
        w.game.client_disconnect(&mut w.eng, T);
        w.drain();
        assert!(w.find("grenade").is_empty(), "{name}");
        assert_eq!(w.log.lock().expect("the log").len(), 1, "{name}");
    }
}

#[test]
fn a_respawn_with_a_blocked_spawn_spot_stays_where_the_player_died() {
    let mut w = world();
    w.game
        .combat_hooks_mut()
        .get_player_spawn_spot
        .on_pre(PRIORITY_DEFAULT, |_, _, _| Status::Supercede(None));
    let at = w.origin(T);
    w.ran("kill", vec![int(T)]);
    w.ran("respawn", vec![int(T)]);
    assert!(w.health(T) > 0.0);
    let after = w.origin(T);
    assert_eq!(after[..2], at[..2], "{after:?}");
}

#[test]
fn item_info_changes_the_class_and_tells_the_clients() {
    let (mut w, ..) = argument_world();
    let usp = || text("weapon_usp");
    w.eng.sent.clear();
    for (field, value) in [("max_ammo", 33), ("clip", 5)] {
        w.ran("set_item_info", vec![usp(), text(field), Value::Int(value)]);
    }
    // No m3 exists, so its slot can move; a usp does, so its own cannot.
    w.ran(
        "set_item_info",
        vec![text("weapon_m3"), text("slot"), Value::Int(4)],
    );
    w.drain();
    let registry = &w.game.state.registry;
    let m3 = registry.info(crate::weapons::WeaponId::M3).expect("m3");
    assert_eq!(m3.slot, 3);
    let info = registry.info(crate::weapons::WeaponId::Usp).expect("usp");
    assert_eq!((info.max_ammo1, info.max_clip, info.slot), (33, 5, 1));
    assert_eq!(registry.max_clip(crate::weapons::WeaponId::Usp), 5);
    let mut lists = w
        .eng
        .sent
        .iter()
        .filter(|m| m.0 == gs_hooks::surface::MsgDest::All && m.2.starts_with(b"weapon_usp\0"));
    let last = lists.next_back().expect("a WeaponList");
    // The ammo slot, the carry limit, no second ammo, the HUD slot from 0.
    assert_eq!(&last.2[12..16], [33, 255, 255, 1]);
    // Another list for one client: the same numbers under its name, and back.
    let own = last.2.clone();
    w.eng.sent.clear();
    for list in ["mymod/pistol", ""] {
        let to = Value::Int(i32::from(CT));
        w.ran("set_weapon_hud", vec![to, usp(), text(list)]);
    }
    w.drain();
    let told: Vec<_> = (w.eng.sent.iter())
        .filter(|m| m.0 == gs_hooks::surface::MsgDest::One(CT))
        .map(|m| m.2.clone())
        .collect();
    assert_eq!(told, [[b"mymod/pistol\0", &own[11..]].concat(), own]);
}

/// The settings that wait for a spawn are bounded, the oldest out first. Renaming objects
/// that have spawned keeps nothing there, so it pushes none of them out.
#[test]
fn renaming_spawned_objects_keeps_the_settings_of_one_that_waits() {
    // More than the taps keep.
    let renamed = 4200;
    let mut w = world_with(false, renamed + 200);
    let made = w
        .actions
        .run_named(&mut w.eng, "create_entity", vec![text("trigger_multiple")])
        .expect("create_entity");
    let Reply::Int(ent) = made else {
        panic!("{made:?}");
    };
    w.act("set_key", vec![Value::Int(ent), text("wait"), text("7")])
        .expect("set_key");
    for _ in 0..renamed {
        let other = w.eng.create_entity().expect("an edict");
        w.eng.ent_mut(other).expect("the entity").classname = "info_target".to_string();
        let other = Value::Int(other.into());
        w.act("set_class", vec![other, text("my_mark")])
            .expect("set_class");
    }
    w.drain();
    let ent = u16::try_from(ent).expect("an edict");
    assert_eq!(w.game.state.multi_triggers[&ent].wait, 7.0);
    assert_eq!(*w.log.lock().expect("the log"), [""; 0]);
}

/// An object renamed before its spawn is spawned as what it was made, and keeps the name.
#[test]
fn an_object_renamed_before_its_spawn_spawns_as_what_it_was_made() {
    let mut w = world();
    let made = w
        .actions
        .run_named(&mut w.eng, "create_entity", vec![text("trigger_multiple")])
        .expect("create_entity");
    let Reply::Int(ent) = made else {
        panic!("{made:?}");
    };
    for name in ["my_door", "my_gate"] {
        w.act("set_class", vec![Value::Int(ent), text(name)])
            .expect("set_class");
    }
    w.drain();
    let ent = u16::try_from(ent).expect("an edict");
    assert!(w.game.state.multi_triggers.contains_key(&ent));
    assert_eq!(w.eng.ent(ent).expect("the entity").classname, "my_gate");
    assert_eq!(*w.log.lock().expect("the log"), [""; 0]);
}

#[test]
fn call_class_asks_a_question_through_the_listeners() {
    let mut w = world();
    let answers: Arc<Mutex<Vec<bool>>> = Arc::default();
    let heard = Arc::clone(&answers);
    let hooks = w.game.combat_hooks_mut();
    hooks
        .is_player
        .on_pre(PRIORITY_DEFAULT, |_, _, _| Status::Override(false));
    hooks
        .is_player
        .on_post(PRIORITY_DEFAULT, move |_, _, _, answer| {
            heard.lock().expect("the answers").push(*answer);
            Status::Ignored
        });
    let asked = |hooks| {
        vec![
            int(1),
            text("is_player"),
            int(0),
            Value::Int(i32::from(hooks)),
        ]
    };
    assert_eq!(w.ran("call_class", asked(true)), Reply::None);
    assert_eq!(*answers.lock().expect("the answers"), [false]);
    let error = w
        .actions
        .run_named(&mut w.eng, "call_class", asked(false))
        .expect_err("no handler would hear it");
    assert!(error.contains("needs them"), "{error}");
}

#[test]
fn changed_item_flags_are_the_flags_the_game_reads() {
    use crate::weapons::{base, WeaponId};
    let (mut w, ..) = argument_world();
    let m3 = |w: &World| base::fire_event_flags(&w.game.state.registry, &w.eng, T, WeaponId::M3);
    let dry = m3(&w);
    w.eng.ent_mut(T).expect("the player").waterlevel = 3;
    // The m3 does not fire under water; with the flag taken away it does.
    assert_eq!(m3(&w), dry);
    w.ran(
        "set_item_info",
        vec![text("weapon_m3"), text("flags"), Value::Int(0)],
    );
    assert_eq!(base::item_flags(&w.game.state.registry, WeaponId::M3), 0);
    assert_eq!(m3(&w), 0);
}

#[test]
fn a_bot_of_a_plugin_joins_and_sends_what_the_plugin_gives() {
    let mut w = world();
    let Reply::Int(bot) = w.ran("create_bot", vec![text("Guard"), text("ct")]) else {
        panic!("the slot is expected");
    };
    let ent = bot as u16;
    assert!(ent != CT && ent != T);
    assert_eq!(w.game.players[&ent].team, Some(Team::CounterTerrorist));
    assert!(w.game.players[&ent].bot.is_none());

    // Each frame has one command, which lasts as long as the frame.
    let frame = |w: &mut World| {
        w.eng.set_time(w.eng.time() + 0.01);
        let first = w.game.bot_frame(&mut w.eng).expect("a command");
        assert!(w.game.bot_frame(&mut w.eng).is_none());
        first
    };
    let still = frame(&mut w);
    assert_eq!((still.ent, still.forwardmove, still.buttons), (ent, 0.0, 0));
    let num = Value::Num;
    let go = [-120.0, 45.0, 250.0, -10.0, 5.0].map(num).to_vec();
    w.ran(
        "move_bot",
        [vec![int(ent)], go, vec![Value::Int(3)]].concat(),
    );
    for _ in 0..2 {
        let cmd = frame(&mut w);
        assert_eq!(cmd.viewangles, [-89.0, 45.0, 0.0]);
        assert_eq!(
            (cmd.forwardmove, cmd.sidemove, cmd.upmove),
            (250.0, -10.0, 5.0)
        );
        assert_eq!(cmd.buttons, 3);
        assert!((9..=11).contains(&cmd.msec), "{}", cmd.msec);
    }

    w.game.client_disconnect(&mut w.eng, ent);
    assert!(w.game.bot_frame(&mut w.eng).is_none());
}

#[test]
fn a_server_without_a_free_slot_has_no_room_for_a_bot() {
    let mut w = world();
    let bot = || vec![text("Guard"), text("t")];
    while w.act("create_bot", bot()).is_ok() {
        w.drain();
    }
    let why = w.act("create_bot", bot()).expect_err("full");
    assert!(why.contains("there is no free slot"), "{why}");
}
