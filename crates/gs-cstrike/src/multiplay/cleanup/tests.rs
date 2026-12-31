//! What a new round does to each map entity: each test spawns entities from their map keys,
//! changes them as a round would, runs CleanUpMap and looks at what a player would meet.

use gs_hooks::surface::{AlertType, EngineApi, EntVars, GameDll};

use super::clean_up_map;
use crate::consts::*;
use crate::double::Double;
use crate::fire::{fire_targets, use_entity};
use crate::kind::UseType;
use crate::Game;

/// A map with a running clock. Edicts 1-8 are the clients, as in `Double::create_entity`.
struct Map {
    game: Game,
    eng: Double,
}

impl Map {
    fn new() -> Self {
        let mut eng = Double::new(40);
        eng.set_time(10.0);
        Map {
            game: Game::default(),
            eng,
        }
    }

    fn put(&mut self, ent: u16, keys: &[(&str, &str)]) -> &mut Self {
        for (k, v) in keys {
            self.game.key_value(&mut self.eng, ent, k, v);
        }
        self.game.spawn(&mut self.eng, ent);
        self
    }

    /// A func_wall_toggle called `name`: each fire of `name` turns it off or on.
    fn lamp(&mut self, ent: u16, name: &str) -> &mut Self {
        self.put(
            ent,
            &[("classname", "func_wall_toggle"), ("targetname", name)],
        )
    }

    fn restart(&mut self) {
        let (state, mut actors) = self.game.split();
        clean_up_map(state, &mut actors, &mut self.eng, 0);
    }

    fn fire(&mut self, name: &str) {
        let (state, mut actors) = self.game.split();
        fire_targets(
            state,
            &mut actors,
            &mut self.eng,
            name,
            Some(1),
            Some(1),
            UseType::Toggle,
        );
    }

    fn use_it(&mut self, ent: u16, activator: u16) {
        let (state, mut actors) = self.game.split();
        use_entity(
            state,
            &mut actors,
            &mut self.eng,
            ent,
            Some(activator),
            Some(activator),
            UseType::Toggle,
        );
    }

    /// Runs the think of `ent` when its time has come, as SV_RunThink does.
    fn think_at(&mut self, ent: u16, time: f32) {
        self.eng.set_time(time);
        let next = self.v(ent).nextthink;
        if next > 0.0 && next <= time {
            self.v_mut(ent).nextthink = 0.0;
            self.game.think(&mut self.eng, ent);
        }
    }

    fn v(&self, ent: u16) -> &EntVars {
        self.eng.ent(ent).expect("an edict")
    }

    fn v_mut(&mut self, ent: u16) -> &mut EntVars {
        self.eng.ent_mut(ent).expect("an edict")
    }

    fn lit(&self, ent: u16) -> bool {
        self.v(ent).solid != SOLID_NOT
    }

    fn gone(&self, ent: u16) -> bool {
        self.eng.removed.contains(&ent) || self.eng.marked_for_removal(ent)
    }

    /// A client edict that walks into things and can be hurt.
    fn walker(&mut self, ent: u16) -> &mut Self {
        let v = self.v_mut(ent);
        v.classname = "player".to_string();
        v.flags |= FL_CLIENT;
        v.movetype = MOVETYPE_WALK;
        v.solid = SOLID_SLIDEBOX;
        self
    }
}

#[test]
fn a_toggled_wall_is_back_as_the_map_has_it() {
    let mut map = Map::new();
    map.lamp(10, "a");
    map.put(
        11,
        &[
            ("classname", "func_wall_toggle"),
            ("targetname", "a"),
            ("spawnflags", "1"),
        ],
    );
    map.fire("a");
    assert!(!map.lit(10) && map.lit(11));
    map.restart();
    assert!(map.lit(10) && !map.lit(11));
    assert_eq!(map.v(10).effects & EF_NODRAW, 0);
    assert_ne!(map.v(11).effects & EF_NODRAW, 0);
}

#[test]
fn a_wall_toggle_flagged_not_solid_is_drawn_but_lets_a_player_through() {
    let mut map = Map::new();
    map.put(
        10,
        &[("classname", "func_wall_toggle"), ("spawnflags", "8")],
    );
    assert_eq!(map.v(10).solid, SOLID_NOT);
    assert_eq!(map.v(10).effects & EF_NODRAW, 0);
}

/// Func_rotating has FCAP_MUST_RESET.
#[test]
fn a_fan_that_was_switched_on_stops_at_its_first_angles() {
    let mut map = Map::new();
    map.put(
        10,
        &[
            ("classname", "func_rotating"),
            ("targetname", "fan"),
            ("angles", "0 30 0"),
            ("speed", "100"),
            ("message", "fans/fan1.wav"),
            ("Volume", "10"),
        ],
    );
    map.fire("fan");
    assert_ne!(map.v(10).avelocity, [0.0; 3]);
    map.v_mut(10).angles = [0.0, 200.0, 0.0];
    map.eng.sounds.clear();
    map.restart();
    assert_eq!(map.v(10).avelocity, [0.0; 3]);
    assert_eq!(map.v(10).angles, [0.0, 30.0, 0.0]);
    let (ent, chan, _, vol, _, flags, _) = map.eng.sounds[0].clone();
    assert_eq!((ent, chan, vol, flags), (10, CHAN_STATIC, 0.0, SND_STOP));
}

/// A fan that starts on is on again 0.1 s after the round starts.
#[test]
fn a_fan_that_starts_on_is_on_again_after_the_restart() {
    let mut map = Map::new();
    map.put(
        10,
        &[
            ("classname", "func_rotating"),
            ("targetname", "fan"),
            ("speed", "100"),
            ("spawnflags", "1"),
        ],
    );
    map.think_at(10, 12.0);
    assert_ne!(map.v(10).avelocity, [0.0; 3]);
    map.v_mut(10).avelocity = [0.0; 3];
    map.v_mut(10).ltime = 20.0;
    map.restart();
    assert!((map.v(10).nextthink - 20.1).abs() < 1e-4);
    map.think_at(10, 20.2);
    assert_ne!(map.v(10).avelocity, [0.0; 3]);
}

/// The button goes back and its way back fires nothing.
#[test]
fn a_pressed_button_goes_back_without_firing() {
    let mut map = Map::new();
    map.lamp(20, "lamp");
    map.put(
        10,
        &[
            ("classname", "func_button"),
            ("target", "lamp"),
            ("wait", "-1"),
            ("spawnflags", "32"),
            ("speed", "100"),
        ],
    );
    map.v_mut(10).size = [20.0, 20.0, 20.0];
    map.use_it(10, 1);
    map.v_mut(10).ltime = 0.0;
    map.think_at(10, 30.0);
    assert_eq!(map.v(10).frame, 1.0, "pressed");
    map.restart();
    assert_eq!(map.v(10).frame, 0.0);
    let lit = map.lit(20);
    map.think_at(10, 60.0);
    assert_eq!(map.lit(20), lit, "the way back fires nothing");
    map.use_it(10, 1);
    map.think_at(10, 90.0);
    assert_eq!(map.v(10).frame, 1.0, "it can be pressed again");
}

#[test]
fn a_turned_wheel_is_back_at_its_first_angles() {
    let mut map = Map::new();
    map.put(
        10,
        &[
            ("classname", "func_rot_button"),
            ("angles", "0 45 0"),
            ("distance", "90"),
            ("wait", "-1"),
        ],
    );
    map.v_mut(10).angles = [0.0, 135.0, 0.0];
    map.restart();
    assert_eq!(map.v(10).angles, [0.0, 45.0, 0.0]);
}

/// The inputs are off again and the list of them is read again.
#[test]
fn a_multisource_forgets_its_inputs() {
    let mut map = Map::new();
    map.put(10, &[("classname", "multisource"), ("targetname", "ms")]);
    map.put(
        11,
        &[
            ("classname", "trigger_relay"),
            ("target", "ms"),
            ("targetname", "in"),
        ],
    );
    map.lamp(20, "door");
    let solid = |map: &mut Map| {
        let (state, actors) = map.game.split();
        crate::toggle::master_triggered(state, actors.players, &mut map.eng, "ms", None)
    };
    map.think_at(10, 11.0);
    map.fire("in");
    assert!(solid(&mut map));
    map.restart();
    assert!(!solid(&mut map));
    assert!((map.v(10).nextthink - 11.1).abs() < 1e-4);
    map.think_at(10, 12.0);
    assert!(!solid(&mut map));
    map.fire("in");
    assert!(solid(&mut map));
}

#[test]
fn sparks_that_were_switched_off_are_on_again() {
    let mut map = Map::new();
    map.put(
        10,
        &[
            ("classname", "env_spark"),
            ("targetname", "s"),
            // SF_SPARK_TOOGLE and SF_SPARK_IF_OFF: they start on.
            ("spawnflags", "96"),
        ],
    );
    let on = map.v(10).nextthink;
    assert!(on > 10.0);
    map.fire("s");
    map.v_mut(10).nextthink = 0.0;
    map.eng.sounds.clear();
    map.think_at(10, 12.0);
    assert!(map.eng.sounds.is_empty());
    map.restart();
    map.think_at(10, 20.0);
    assert!(!map.eng.sounds.is_empty(), "it sparks");
}

/// What a crate left is taken away 0.1 s after the restart.
#[test]
fn what_a_crate_left_goes_with_the_round() {
    let mut map = Map::new();
    map.eng
        .walls
        .push(([-512.0, -512.0, -80.0], [512.0, 512.0, -64.0]));
    map.put(
        10,
        &[
            ("classname", "func_breakable"),
            ("targetname", "crate"),
            ("health", "10"),
            ("material", "1"),
            // gSpawnObjects[1], item_battery.
            ("spawnobject", "1"),
        ],
    );
    // The spawn makes one battery for its precache and removes it (UTIL_PrecacheOther).
    map.eng.removed.clear();
    map.fire("crate");
    let item = map
        .eng
        .find_entity_by_string(None, gs_hooks::surface::EntField::ClassName, "item_battery")
        .expect("the crate leaves a battery");
    assert_ne!(map.v(item).spawnflags & SF_NORESPAWN, 0);
    assert_eq!(map.v(item).solid, SOLID_TRIGGER, "the battery can be taken");
    map.think_at(10, 11.0);
    map.restart();
    assert!(!map.gone(item));
    map.think_at(item, 11.2);
    assert!(map.gone(item));
}

/// Func_pushable has FCAP_MUST_RESET.
#[test]
fn a_pushed_crate_is_back_where_the_map_has_it() {
    let mut map = Map::new();
    map.put(
        10,
        &[
            ("classname", "func_pushable"),
            ("origin", "100 0 0"),
            ("friction", "50"),
            // SF_PUSH_BREAKABLE
            ("spawnflags", "128"),
            ("health", "10"),
        ],
    );
    map.v_mut(10).oldorigin = [100.0, 0.0, 0.0];
    map.v_mut(10).origin = [300.0, 0.0, 0.0];
    map.fire("nothing");
    map.restart();
    assert_eq!(map.v(10).origin, [100.0, 0.0, 0.0]);
    assert_eq!(map.v(10).solid, SOLID_BBOX);
}

#[test]
fn the_wall_chargers_are_full_again() {
    let mut map = Map::new();
    map.put(10, &[("classname", "func_healthcharger")]);
    map.put(11, &[("classname", "func_recharge")]);
    for ent in [10, 11] {
        map.v_mut(ent).frame = 1.0;
        map.v_mut(ent).ltime = 5.0;
    }
    map.eng.sounds.clear();
    map.restart();
    for ent in [10, 11] {
        assert!((map.v(ent).nextthink - 5.1).abs() < 1e-4);
        map.think_at(ent, 12.0);
        assert_eq!(map.v(ent).frame, 0.0);
    }
    let heard: Vec<_> = map.eng.sounds.iter().map(|s| (s.0, s.2.as_str())).collect();
    assert_eq!(heard, [(10, "items/medshot4.wav")]);
}

#[test]
fn a_trigger_auto_fires_at_every_round_unless_it_is_flagged() {
    let mut map = Map::new();
    map.lamp(20, "a").lamp(21, "b");
    map.put(10, &[("classname", "trigger_auto"), ("target", "a")]);
    // SF_AUTO_NORESET
    map.put(
        11,
        &[
            ("classname", "trigger_auto"),
            ("target", "b"),
            ("spawnflags", "2"),
        ],
    );
    map.think_at(10, 11.0);
    map.think_at(11, 11.0);
    assert!(!map.lit(20) && !map.lit(21));
    map.restart();
    assert!(map.lit(20) && map.lit(21), "the walls are restarted too");
    map.think_at(10, 12.0);
    map.think_at(11, 12.0);
    assert!(!map.lit(20));
    assert!(map.lit(21));
}

#[test]
fn a_trigger_once_works_once_in_every_round() {
    let mut map = Map::new();
    map.walker(1).lamp(20, "a");
    map.put(10, &[("classname", "trigger_once"), ("target", "a")]);
    map.game.touch(&mut map.eng, 10, 1);
    assert!(!map.lit(20));
    map.think_at(10, 11.0);
    assert!(!map.gone(10));
    map.game.touch(&mut map.eng, 10, 1);
    assert!(!map.lit(20), "not twice in a round");
    map.restart();
    assert!(map.lit(20));
    map.game.touch(&mut map.eng, 10, 1);
    assert!(!map.lit(20));
}

/// SF_TRIGGER_NORESET
#[test]
fn a_trigger_once_flagged_no_reset_is_removed_after_its_one_use() {
    let mut map = Map::new();
    map.walker(1).lamp(20, "a");
    map.put(
        10,
        &[
            ("classname", "trigger_once"),
            ("target", "a"),
            ("spawnflags", "64"),
        ],
    );
    map.game.touch(&mut map.eng, 10, 1);
    map.think_at(10, 11.0);
    assert!(map.gone(10));
}

#[test]
fn a_waiting_trigger_multiple_works_at_once_in_the_new_round() {
    let mut map = Map::new();
    map.walker(1).lamp(20, "a");
    map.put(
        10,
        &[
            ("classname", "trigger_multiple"),
            ("target", "a"),
            ("wait", "100"),
        ],
    );
    map.game.touch(&mut map.eng, 10, 1);
    assert!(!map.lit(20));
    map.restart();
    assert!(map.lit(20));
    map.game.touch(&mut map.eng, 10, 1);
    assert!(!map.lit(20));
}

/// A hurt and a push trigger are on or off as the map has them; the push keeps its direction and
/// the hurt its box.
#[test]
fn switched_hurt_and_push_triggers_are_as_the_map_has_them() {
    let mut map = Map::new();
    map.eng
        .brush_bounds
        .insert("*5".to_string(), ([-8.0; 3], [8.0; 3]));
    let keys = |class, flags| {
        [
            ("classname", class),
            ("targetname", "t"),
            ("model", "*5"),
            ("angles", "0 90 0"),
            ("spawnflags", flags),
        ]
    };
    map.put(10, &keys("trigger_hurt", "0"));
    map.put(11, &keys("trigger_hurt", "2"));
    map.put(12, &keys("trigger_push", "0"));
    map.put(13, &keys("trigger_push", "2"));
    let solids = |map: &Map| [10, 11, 12, 13].map(|e| map.v(e).solid);
    let first = [SOLID_TRIGGER, SOLID_NOT, SOLID_TRIGGER, SOLID_NOT];
    assert_eq!(solids(&map), first);
    let push = map.v(12).movedir;
    map.fire("t");
    assert_ne!(solids(&map), first);
    map.eng.set_size(10, [-16.0; 3], [16.0; 3]);
    map.restart();
    assert_eq!(solids(&map), first);
    assert_eq!(map.v(12).movedir, push);
    assert_eq!(map.v(10).maxs, [16.0; 3]);
}

/// A manager in the middle of its list stops, and a running clone goes.
#[test]
fn a_running_multi_manager_stops() {
    let mut map = Map::new();
    map.lamp(20, "a");
    map.put(
        10,
        &[
            ("classname", "multi_manager"),
            ("targetname", "mm"),
            ("a", "5"),
        ],
    );
    // SF_MULTIMAN_THREAD: a use runs on a clone.
    map.put(
        11,
        &[
            ("classname", "multi_manager"),
            ("targetname", "mt"),
            ("a", "5"),
            ("spawnflags", "1"),
        ],
    );
    map.fire("mm");
    map.fire("mt");
    let clone = 9;
    assert_eq!(map.v(clone).classname, "multi_manager");
    map.restart();
    assert!(map.gone(clone));
    for ent in [10, 11] {
        map.think_at(ent, 16.0);
    }
    assert!(map.lit(20), "nothing fires after the restart");
    map.fire("mm");
    map.think_at(10, 22.0);
    assert!(!map.lit(20), "it runs again when it is used");
}

/// The look the map gave the target, not the one a second use saw.
#[test]
fn env_render_gives_its_target_the_old_look_back() {
    let mut map = Map::new();
    map.put(
        20,
        &[
            ("classname", "func_wall"),
            ("targetname", "glass"),
            ("renderamt", "200"),
            ("rendermode", "2"),
            ("rendercolor", "1 2 3"),
            ("renderfx", "4"),
        ],
    );
    map.put(
        10,
        &[
            ("classname", "env_render"),
            ("targetname", "r"),
            ("target", "glass"),
            ("renderamt", "10"),
            ("rendermode", "5"),
            ("rendercolor", "9 9 9"),
            ("renderfx", "0"),
            // SF_RENDER_MASKCOLOR
            ("spawnflags", "8"),
        ],
    );
    let look = |map: &Map| {
        let v = map.v(20);
        (v.renderamt, v.rendermode, v.rendercolor, v.renderfx)
    };
    let first = look(&map);
    map.fire("r");
    map.fire("r");
    assert_ne!(look(&map), first);
    map.restart();
    assert_eq!(look(&map), first);
}

#[test]
fn a_laser_that_was_switched_off_is_on_again() {
    let mut map = Map::new();
    map.put(
        10,
        &[
            ("classname", "env_laser"),
            ("targetname", "l"),
            ("texture", "sprites/laserbeam.spr"),
            ("LaserTarget", "end"),
            // SF_BEAM_STARTON
            ("spawnflags", "1"),
        ],
    );
    map.think_at(10, 11.0);
    map.think_at(10, 12.0);
    let off = |map: &Map| map.v(10).effects & EF_NODRAW != 0;
    assert!(!off(&map));
    map.fire("l");
    assert!(off(&map));
    map.restart();
    map.think_at(10, 13.0);
    assert!(!off(&map));
}

/// A lightning made on by use is off again.
#[test]
fn a_beam_that_was_switched_on_is_off_again() {
    let mut map = Map::new();
    map.put(
        10,
        &[
            ("classname", "env_beam"),
            ("targetname", "b"),
            ("texture", "sprites/laserbeam.spr"),
            ("life", "0"),
        ],
    );
    let off = |map: &Map| map.v(10).effects & EF_NODRAW != 0;
    assert!(off(&map));
    map.fire("b");
    assert!(!off(&map));
    map.restart();
    assert!(off(&map));
}

/// An open door starts open in each round, and can close.
#[test]
fn a_rotating_door_that_starts_open_is_open_again() {
    let mut map = Map::new();
    map.put(
        10,
        &[
            ("classname", "func_door_rotating"),
            ("targetname", "d"),
            ("distance", "90"),
            ("angles", "0 10 0"),
            // SF_DOOR_START_OPEN
            ("spawnflags", "1"),
        ],
    );
    assert_eq!(map.v(10).angles, [0.0, 100.0, 0.0]);
    map.v_mut(10).angles = [0.0, 10.0, 0.0];
    map.restart();
    assert_eq!(map.v(10).angles, [0.0, 100.0, 0.0]);
}

/// A kit of the map stays; a dropped one goes 0.1 s later.
#[test]
fn only_a_dropped_defuse_kit_goes() {
    let mut map = Map::new();
    // DROP_TO_FLOOR removes a kit with no floor under it.
    map.eng
        .walls
        .push(([-100.0, -100.0, -20.0], [100.0, 100.0, -1.0]));
    map.put(10, &[("classname", "item_thighpack")]);
    let (state, _) = map.game.split();
    let dropped =
        crate::thighpack::spawn_defuser(state, &mut map.eng, [0.0; 3], Some(1)).expect("a kit");
    map.restart();
    assert!(!map.gone(10));
    assert!(!map.gone(dropped));
    map.think_at(dropped, 10.2);
    assert!(map.gone(dropped));
    map.think_at(10, 10.2);
    assert!(!map.gone(10));
}

/// Gibs and fires that wait for their delay go too.
#[test]
fn gibs_and_delayed_fires_do_not_reach_the_new_round() {
    let mut map = Map::new();
    map.lamp(20, "a");
    map.put(
        10,
        &[
            ("classname", "trigger_relay"),
            ("targetname", "r"),
            ("target", "a"),
            ("delay", "5"),
        ],
    );
    map.fire("r");
    let waiting = 9;
    assert_eq!(map.v(waiting).classname, "DelayedUse");
    map.v_mut(15).classname = "gib".to_string();
    map.restart();
    assert!(map.gone(waiting));
    assert!(map.gone(15));
}

/// One fire of game_entity_restart for each entity that was restarted.
#[test]
fn game_entity_restart_fires_for_each_restarted_entity() {
    let mut map = Map::new();
    map.lamp(20, "a");
    map.put(
        10,
        &[
            ("classname", "trigger_counter"),
            ("targetname", "game_entity_restart"),
            ("target", "out"),
            ("count", "3"),
        ],
    );
    map.put(21, &[("classname", "func_wall"), ("targetname", "out")]);
    map.put(11, &[("classname", "light"), ("targetname", "l")]);
    map.put(12, &[("classname", "light"), ("targetname", "l")]);
    map.restart();
    // Two lights and one wall toggle: the third fire completes the count.
    assert_eq!(map.v(21).frame, 1.0);
}

/// A func_breakable at edict 10 that fires the lamp of edict 20 when it breaks, and a player
/// at edict 1.
fn breakable(keys: &[(&str, &str)]) -> Map {
    let mut map = Map::new();
    map.lamp(20, "broken");
    let mut all = vec![("classname", "func_breakable"), ("target", "broken")];
    all.extend_from_slice(keys);
    map.put(10, &all);
    let v = map.v_mut(10);
    (v.mins, v.maxs) = ([0.0; 3], [64.0, 64.0, 32.0]);
    (v.absmin, v.absmax) = ([0.0; 3], [64.0, 64.0, 32.0]);
    map.walker(1);
    map.v_mut(1).takedamage = DAMAGE_AIM;
    map
}

/// 0.01 of the speed is the damage, and it must reach the health.
#[test]
fn a_player_who_runs_into_thin_glass_fast_enough_breaks_it() {
    let mut map = breakable(&[("spawnflags", "2"), ("health", "3")]);
    map.v_mut(1).velocity = [200.0, 0.0, 0.0];
    map.game.touch(&mut map.eng, 10, 1);
    assert_eq!(map.v(10).deadflag, DEAD_NO);
    map.v_mut(1).velocity = [320.0, 0.0, 0.0];
    map.game.touch(&mut map.eng, 10, 1);
    assert_eq!(map.v(10).deadflag, DEAD_DEAD);
    assert_eq!(map.v(10).solid, SOLID_NOT);
}

/// It creaks when a player stands on it and breaks after its `delay`.
#[test]
fn a_floor_breaks_some_time_after_a_player_stands_on_it() {
    let mut map = breakable(&[("spawnflags", "4"), ("health", "3"), ("delay", "2")]);
    map.eng.sounds.clear();
    map.v_mut(1).absmin[2] = 20.0;
    map.game.touch(&mut map.eng, 10, 1);
    assert!(map.eng.sounds.is_empty(), "he stands beside it");
    map.v_mut(1).absmin[2] = 31.0;
    map.game.touch(&mut map.eng, 10, 1);
    map.game.touch(&mut map.eng, 10, 1);
    assert_eq!(map.eng.sounds.len(), 1, "one creak");
    assert_eq!(map.v(10).deadflag, DEAD_NO);
    map.think_at(10, 2.5);
    assert_eq!(map.v(10).deadflag, DEAD_DEAD);
}

/// A grenade goes through glass that is drawn see-through.
#[test]
fn a_grenade_breaks_only_glass_that_is_drawn_see_through() {
    for (rendermode, broken) in [("0", false), ("2", true)] {
        let mut map = breakable(&[("health", "50"), ("rendermode", rendermode)]);
        map.v_mut(30).classname = "grenade".to_string();
        map.game.touch(&mut map.eng, 10, 30);
        assert_eq!(map.v(10).deadflag == DEAD_DEAD, broken, "mode {rendermode}");
    }
}

/// What stood on it falls.
#[test]
fn a_crate_on_a_broken_floor_falls() {
    let mut map = breakable(&[("targetname", "floor"), ("health", "10")]);
    map.put(11, &[("classname", "func_pushable")]);
    map.put(12, &[("classname", "func_pushable")]);
    for (ent, x) in [(11, 0.0), (12, 500.0)] {
        let v = map.v_mut(ent);
        (v.absmin, v.absmax) = ([x, 0.0, 33.0], [x + 32.0, 32.0, 65.0]);
        v.flags |= FL_ONGROUND;
    }
    map.fire("floor");
    map.think_at(10, 11.0);
    assert_eq!(map.v(11).flags & FL_ONGROUND, 0);
    assert_ne!(map.v(12).flags & FL_ONGROUND, 0);
}

/// A hurt metal breakable draws from metal1, metal3 and metal2 in this order, and a computer sounds
/// like glass.
#[test]
fn hurt_metal_and_computers_make_their_own_sounds() {
    for (material, names) in [
        ("2", ["metal1", "metal3", "metal2"]),
        ("6", ["glass1", "glass2", "glass3"]),
    ] {
        let mut map = breakable(&[("spawnflags", "4"), ("health", "3"), ("material", material)]);
        map.v_mut(1).absmin[2] = 31.0;
        let mut twin = map.eng.random.clone();
        map.eng.sounds.clear();
        map.game.touch(&mut map.eng, 10, 1);
        let pitch = match twin.random_long(0, 2) {
            0 => 95 + twin.random_long(0, 34),
            _ => PITCH_NORM,
        };
        let vol = twin.random_float(0.75, 1.0) as f32;
        let name = names[twin.random_long(0, 2) as usize];
        assert_eq!(
            map.eng.sounds,
            [(
                10,
                CHAN_VOICE,
                format!("debris/{name}.wav"),
                vol,
                ATTN_NORM,
                0,
                pitch
            )]
        );
    }
}

/// A relay that targets itself stops after 128 levels, and an entity that is about to be freed is
/// not used.
#[test]
fn a_relay_that_fires_itself_stops_and_a_dying_entity_is_not_used() {
    let mut map = Map::new();
    map.put(
        10,
        &[
            ("classname", "trigger_relay"),
            ("targetname", "loop"),
            ("target", "loop"),
        ],
    );
    map.eng.alerts.clear();
    map.fire("loop");
    assert_eq!(
        map.eng.alerts,
        [(
            AlertType::Warning,
            "trigger_relay \"loop\" triggered itself over 128 times.\n".to_string()
        )]
    );

    map.lamp(11, "lamp");
    map.v_mut(11).flags |= FL_KILLME;
    map.fire("lamp");
    assert!(map.lit(11));
}
