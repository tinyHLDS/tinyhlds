//! func_pushable: a box that a player walks into and pushes along the floor, and that floats on
//! water. With SF_PUSH_BREAKABLE it is also a breakable, and its Use and TakeDamage are the
//! breakable's (breakable.rs).
//!
//! The player's +use pull is in player/use_key.rs. Save and restore are not ported.
//! CPushable::StopSound is `#if 0`, so it has no port.

use gs_hooks::surface::EngineApi;

use crate::actors::Actors;
use crate::breakable;
use crate::consts::{
    ATTN_NONE, ATTN_NORM, CHAN_WEAPON, FL_CLIENT, FL_FLOAT, FL_ONGROUND, IN_FORWARD, IN_USE,
    MOVETYPE_PUSHSTEP, PITCH_NORM, SND_STOP, SOLID_BBOX,
};
use crate::entity::GameState;
use crate::entvars::atoi;
use crate::factory::Keys;
use crate::kind::Kind;
use crate::toggle::length_2d_f64;

/// SF_PUSH_BREAKABLE: the pushable is also a breakable.
const SF_PUSH_BREAKABLE: i32 = 1 << 7;

/// The three push sounds, CPushable::m_soundNames.
const SOUND_NAMES: [&str; 3] = [
    "debris/pushbox1.wav",
    "debris/pushbox2.wav",
    "debris/pushbox3.wav",
];

/// The fields a func_pushable keeps (CPushable).
#[derive(Debug, PartialEq)]
pub(crate) struct Pushable {
    /// m_maxSpeed: the fastest a push moves the box, 400 less its friction key.
    pub(crate) max_speed: f32,
    /// m_soundTime: the time of the last push sound.
    pub(crate) sound_time: f32,
    /// m_lastSound: the index of the push sound last played, for its stop.
    pub(crate) last_sound: usize,
    /// The inherited CBreakable::m_Material. Plain pushables do not have a Breakable row, but their
    /// CBreakable::TraceAttack still reads this field.
    pub(crate) material: breakable::Material,
}

/// `size` is an entvars key, so DispatchKeyValue consumes it before this class can see it.
/// `buoyancy` reaches the class and must be applied at its map position because it shares
/// `pev->skin` with the entvars `skin` key.
pub(crate) fn key_value(eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) -> bool {
    if key == "buoyancy" {
        if let Some(v) = eng.ent_mut(ent) {
            v.skin = atoi(value);
        }
        return true;
    }
    false
}

/// The three push sounds come first, then the breakable's own when the box is one.
fn precache(eng: &mut dyn EngineApi) {
    for sound in SOUND_NAMES {
        eng.precache_sound(sound);
    }
}

/// The keys are applied first (key_values), as the map applies them before Spawn.
/// A breakable box runs CBreakable::Spawn (breakable.rs), and its kind is set after
/// that one's.
pub(crate) fn func_pushable_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    precache(eng);
    let material = breakable::material_from_keys(keys);
    let breakable = eng
        .ent(ent)
        .is_some_and(|v| v.spawnflags & SF_PUSH_BREAKABLE != 0);
    if breakable {
        breakable::func_breakable_spawn(state, eng, ent, keys);
    }

    let Some(model) = eng.ent(ent).map(|v| v.model.clone()) else {
        return false;
    };
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_PUSHSTEP;
        v.solid = SOLID_BBOX;
    }
    eng.set_model(ent, &model);

    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    if v.friction > 399.0 {
        v.friction = 399.0;
    }
    let max_speed = 400.0 - v.friction;
    v.flags |= FL_FLOAT;
    v.friction = 0.0;
    // Pick up off of the floor.
    v.origin[2] += 1.0;
    let origin = v.origin;
    eng.set_origin(ent, origin);
    if let Some(v) = eng.ent_mut(ent) {
        v.oldorigin = origin;
    }

    // Multiply by the area of the box's cross-section (assume 1000 units^3 standard volume).
    if let Some(v) = eng.ent_mut(ent) {
        let width = f64::from(v.maxs[0]) - f64::from(v.mins[0]);
        let depth = f64::from(v.maxs[1]) - f64::from(v.mins[1]);
        v.skin = (f64::from(v.skin) * width * depth * 0.0005) as i32;
    }

    state.set_kind(ent, Kind::FuncPushable);
    state.pushables.insert(
        ent,
        Pushable {
            max_speed,
            sound_time: 0.0,
            last_sound: 0,
            material,
        },
    );
    true
}

/// The box is back where the map put it. Its velocity stays. The friction key is gone by now,
/// so from the second round on the fastest push is 400.
pub(crate) fn pushable_restart(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    if v.spawnflags & SF_PUSH_BREAKABLE != 0 {
        breakable::breakable_restart(state, eng, ent);
    }
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.movetype = MOVETYPE_PUSHSTEP;
    v.solid = SOLID_BBOX;
    let model = v.model.clone();
    eng.set_model(ent, &model);
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    let max_speed = 400.0 - v.friction.min(399.0);
    v.flags |= FL_FLOAT;
    v.friction = 0.0;
    let home = v.oldorigin;
    if let Some(p) = state.pushables.get_mut(&ent) {
        p.sound_time = 0.0;
        p.max_speed = max_speed;
    }
    eng.set_origin(ent, home);
}

/// A use by something that is not a player is the breakable's use, if the box is
/// one, and does nothing else. A player who is moving pulls the box (push 0).
pub(crate) fn pushable_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let player = activator.filter(|&a| {
        let own = eng.ent(a).is_some_and(|v| v.flags & FL_CLIENT != 0);
        crate::questions::is_player(actors.hooks, eng, a, own)
    });
    let Some(player) = player else {
        if state.breakables.contains_key(&ent) {
            breakable::breakable_use(state, actors, eng, ent);
        }
        return;
    };
    let moving = eng.ent(player).is_some_and(|v| v.velocity != [0.0; 3]);
    if moving {
        move_pushable(state, eng, actors.hooks, ent, player, false);
    }
}

/// The world does not push a box (worldspawn is entity 0).
pub(crate) fn pushable_touch(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    ent: u16,
    other: u16,
) {
    if eng.ent(other).is_some_and(|v| v.classname == "worldspawn") {
        return;
    }
    move_pushable(state, eng, hooks, ent, other, true);
}

/// `push` is true for a touch and false for a player's use (the pull). The box
/// moves by the toucher's velocity: all of it for a player on the ground, a tenth
/// in water when the player is not, and a quarter for anything else. A push is
/// capped at the box's max speed.
fn move_pushable(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    ent: u16,
    toucher: u16,
    push: bool,
) {
    let Some((tflags, tground, tvel, tbutton)) = eng
        .ent(toucher)
        .map(|v| (v.flags, v.groundentity, v.velocity, v.button))
    else {
        return;
    };
    let Some((flags, waterlevel, mut vel)) =
        eng.ent(ent).map(|v| (v.flags, v.waterlevel, v.velocity))
    else {
        return;
    };
    let Some(max_speed) = state.pushables.get(&ent).map(|p| p.max_speed) else {
        return;
    };

    // Is the entity standing on this pushable? Only a box in water rises with it.
    if tflags & FL_ONGROUND != 0 && tground == Some(ent) {
        if waterlevel > 0 {
            vel[2] = step(vel[2], tvel[2], 0.1);
            set_velocity(eng, ent, vel);
        }
        return;
    }

    let own = tflags & FL_CLIENT != 0;
    let player = crate::questions::is_player(hooks, eng, toucher, own);
    // Don't push unless the player is pushing forward and NOT use (pull).
    if player && push && tbutton & (IN_FORWARD | IN_USE) == 0 {
        return;
    }

    let factor = if player {
        // Don't push away from a player who is jumping or falling, unless in water.
        if tflags & FL_ONGROUND == 0 {
            if waterlevel < 1 {
                return;
            }
            0.1
        } else {
            1.0
        }
    } else {
        0.25
    };

    vel[0] = step(vel[0], tvel[0], factor);
    vel[1] = step(vel[1], tvel[1], factor);
    let [x, y] = [f64::from(vel[0]), f64::from(vel[1])];
    let length = length_2d_f64(vel);
    let max_speed = f64::from(max_speed);
    if push && length > max_speed {
        vel[0] = (x * max_speed / length) as f32;
        vel[1] = (y * max_speed / length) as f32;
    }
    set_velocity(eng, ent, vel);

    if !player {
        return;
    }
    let now = eng.time();
    let sound_time = state.pushables.get(&ent).map_or(0.0, |p| p.sound_time);
    if f64::from(now) - f64::from(sound_time) <= f64::from(0.7_f32) {
        return;
    }
    if let Some(p) = state.pushables.get_mut(&ent) {
        p.sound_time = now;
    }
    if length > 0.0 && flags & FL_ONGROUND != 0 {
        let pick = eng.random_long(0, 2) as usize;
        if let Some(p) = state.pushables.get_mut(&ent) {
            p.last_sound = pick;
        }
        eng.emit_sound(
            ent,
            CHAN_WEAPON,
            SOUND_NAMES[pick],
            0.5,
            ATTN_NORM,
            0,
            PITCH_NORM,
        );
    } else {
        let last = state.pushables.get(&ent).map_or(0, |p| p.last_sound);
        // STOP_SOUND: an emit with no volume and the stop flag.
        eng.emit_sound(
            ent,
            CHAN_WEAPON,
            SOUND_NAMES[last],
            0.0,
            ATTN_NONE,
            SND_STOP,
            PITCH_NORM,
        );
    }
}

/// `velocity += other * factor`, rounded once.
fn step(velocity: f32, other: f32, factor: f32) -> f32 {
    (f64::from(velocity) + f64::from(other) * f64::from(factor)) as f32
}

fn set_velocity(eng: &mut dyn EngineApi, ent: u16, to: [f32; 3]) {
    if let Some(v) = eng.ent_mut(ent) {
        v.velocity = to;
    }
}

/// A box that is a breakable takes damage as one. Any other box takes it and
/// does nothing, so the damage is handled and not left for a later class.
#[allow(clippy::too_many_arguments)]
pub(crate) fn take_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    inflictor: u16,
    attacker: u16,
    damage: f32,
    bits: i32,
) -> bool {
    if state.breakables.contains_key(&ent) {
        return breakable::take_damage(state, actors, eng, ent, inflictor, attacker, damage, bits);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::{DAMAGE_NO, DEAD_DEAD, DEAD_NO};
    use crate::double::Double;
    use crate::Game;
    use gs_hooks::surface::GameDll;

    /// A 64 by 32 box with its origin at z 10, spawned at edict 9.
    fn box_at(eng: &mut Double, state: &mut GameState, spawnflags: i32, friction: f32) {
        let v = eng.ent_mut(9).expect("an edict");
        v.classname = "func_pushable".into();
        v.spawnflags = spawnflags;
        v.origin = [0.0, 0.0, 10.0];
        v.mins = [-32.0, -16.0, 0.0];
        v.maxs = [32.0, 16.0, 64.0];
        v.friction = friction;
        // The direct Spawn helper bypasses DispatchKeyValue, so seed the already-handled
        // buoyancy field just as the map key would have.
        v.skin = 20;
        v.model = "*3".into();
        assert!(func_pushable_spawn(state, eng, 9, &[]));
    }

    fn plain_box(eng: &mut Double, state: &mut GameState) {
        box_at(eng, state, 0, 0.0);
    }

    /// Sets an entity's flags, velocity and button, as a touch reads them.
    fn toucher(eng: &mut Double, e: u16, flags: u32, velocity: [f32; 3], button: i32) {
        let v = eng.ent_mut(e).expect("an edict");
        v.flags = flags;
        v.velocity = velocity;
        v.button = button;
    }

    #[test]
    fn a_spawned_box_moves_with_the_pushstep_and_floats_above_the_floor() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        box_at(&mut eng, &mut state, 0, 0.0);

        let v = eng.ent(9).expect("an edict");
        assert_eq!(v.movetype, MOVETYPE_PUSHSTEP);
        assert_eq!(v.solid, SOLID_BBOX);
        assert_eq!(v.origin, [0.0, 0.0, 11.0], "picked up one unit");
        assert_eq!(v.friction, 0.0);
        assert_ne!(v.flags & FL_FLOAT, 0);
        assert_eq!(v.skin, 20, "int(20 * 64 * 32 * 0.0005)");
        assert_eq!(state.pushables[&9].max_speed, 400.0);
        assert_eq!(state.kind(9), Some(Kind::FuncPushable));
    }

    #[test]
    fn a_friction_above_399_is_capped_and_sets_the_max_speed() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        box_at(&mut eng, &mut state, 0, 500.0);
        assert_eq!(state.pushables[&9].max_speed, 1.0);
        assert_eq!(eng.ent(9).expect("an edict").friction, 0.0);

        let mut eng = Double::new(16);
        let mut state = GameState::default();
        box_at(&mut eng, &mut state, 0, 300.0);
        assert_eq!(state.pushables[&9].max_speed, 100.0);
    }

    #[test]
    fn size_is_the_entvars_vector_not_pushables_dead_keyvalue_branch() {
        let mut eng = Double::new(16);
        let mut game = Game::default();
        let ent = eng.create_entity().expect("pushable");
        for (key, value) in [("classname", "func_pushable"), ("size", "3")] {
            game.key_value(&mut eng, ent, key, value);
        }
        assert!(game.spawn(&mut eng, ent));
        assert_eq!(eng.ent(ent).expect("pushable").size, [3.0, 0.0, 0.0]);
    }

    #[test]
    fn buoyancy_and_skin_keep_the_handled_class_key_in_map_order() {
        let mut eng = Double::new(16);
        let mut game = Game::default();

        let after_skin = eng.create_entity().expect("pushable");
        for (key, value) in [
            ("classname", "func_pushable"),
            ("skin", "10"),
            ("buoyancy", "20"),
        ] {
            game.key_value(&mut eng, after_skin, key, value);
        }
        assert_eq!(eng.ent(after_skin).expect("pushable").skin, 20);

        let before_skin = eng.create_entity().expect("pushable");
        for (key, value) in [
            ("classname", "func_pushable"),
            ("buoyancy", "20"),
            ("skin", "10"),
        ] {
            game.key_value(&mut eng, before_skin, key, value);
        }
        assert_eq!(eng.ent(before_skin).expect("pushable").skin, 10);

        let ordinary = eng.create_entity().expect("ordinary entity");
        for (key, value) in [
            ("classname", "info_target"),
            ("skin", "10"),
            ("buoyancy", "20"),
        ] {
            game.key_value(&mut eng, ordinary, key, value);
        }
        assert_eq!(eng.ent(ordinary).expect("ordinary entity").skin, 10);
    }

    #[test]
    fn a_breakable_box_precaches_its_push_sounds_before_its_breakable_ones() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        eng.ent_mut(9).expect("an edict").classname = "func_pushable".into();
        eng.ent_mut(9).expect("an edict").spawnflags = SF_PUSH_BREAKABLE;
        eng.ent_mut(9).expect("an edict").model = "*3".into();
        let keys = [("material".to_string(), "1".to_string())];
        assert!(func_pushable_spawn(&mut state, &mut eng, 9, &keys));
        let sounds = &eng.precached_sounds;
        let first_breakable = sounds
            .iter()
            .position(|s| s == "debris/bustcrate1.wav")
            .expect("the wood breakage sound");
        let pushes: Vec<usize> = SOUND_NAMES
            .iter()
            .map(|n| sounds.iter().position(|s| s == n).expect("a push sound"))
            .collect();
        assert_eq!(pushes, [0, 1, 2], "the push sounds come first");
        assert!(pushes.iter().all(|&i| i < first_breakable));
        assert_eq!(state.kind(9), Some(Kind::FuncPushable));
        assert!(state.breakables.contains_key(&9));
    }

    #[test]
    fn a_player_on_the_ground_pushing_forward_moves_the_box_and_keeps_their_own_speed() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        eng.set_time(10.0);
        plain_box(&mut eng, &mut state);
        eng.ent_mut(9).expect("an edict").flags |= FL_ONGROUND;
        toucher(
            &mut eng,
            10,
            FL_CLIENT | FL_ONGROUND,
            [100.0, 0.0, 0.0],
            IN_FORWARD,
        );
        eng.sounds.clear();

        pushable_touch(&mut state, &mut eng, &Default::default(), 9, 10);

        assert_eq!(eng.ent(9).expect("an edict").velocity, [100.0, 0.0, 0.0]);
        assert_eq!(eng.ent(10).expect("an edict").velocity[0], 100.0);
        let pushes = eng
            .sounds
            .iter()
            .filter(|s| s.2.starts_with("debris/pushbox"))
            .count();
        assert_eq!(pushes, 1, "a push sound once");
        let (edict, channel, _, volume, _, flags, pitch) = eng.sounds[0].clone();
        assert_eq!(
            (edict, channel, volume, flags, pitch),
            (9, CHAN_WEAPON, 0.5, 0, PITCH_NORM)
        );

        // A second touch within 0.7 s moves it again but plays no sound.
        eng.set_time(10.3);
        eng.sounds.clear();
        pushable_touch(&mut state, &mut eng, &Default::default(), 9, 10);
        assert!(eng.sounds.is_empty());
    }

    #[test]
    fn a_player_who_is_not_pushing_forward_or_using_moves_nothing() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        eng.set_time(10.0);
        plain_box(&mut eng, &mut state);
        eng.ent_mut(9).expect("an edict").flags |= FL_ONGROUND;
        toucher(&mut eng, 10, FL_CLIENT | FL_ONGROUND, [100.0, 0.0, 0.0], 0);
        eng.sounds.clear();

        pushable_touch(&mut state, &mut eng, &Default::default(), 9, 10);

        assert_eq!(eng.ent(9).expect("an edict").velocity, [0.0; 3]);
        assert_eq!(eng.ent(10).expect("an edict").velocity, [100.0, 0.0, 0.0]);
        assert!(eng.sounds.is_empty());
    }

    #[test]
    fn a_push_is_capped_at_the_max_speed_of_the_box() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        eng.set_time(10.0);
        box_at(&mut eng, &mut state, 0, 300.0);
        eng.ent_mut(9).expect("an edict").flags |= FL_ONGROUND;
        toucher(
            &mut eng,
            10,
            FL_CLIENT | FL_ONGROUND,
            [300.0, 400.0, 0.0],
            IN_FORWARD,
        );

        pushable_touch(&mut state, &mut eng, &Default::default(), 9, 10);

        let v = eng.ent(9).expect("an edict").velocity;
        assert!(
            (v[0] - 60.0).abs() < 1e-4 && (v[1] - 80.0).abs() < 1e-4,
            "{v:?}"
        );
    }

    #[test]
    fn a_non_player_moves_the_box_by_a_quarter_and_is_not_changed() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        plain_box(&mut eng, &mut state);
        toucher(&mut eng, 11, 0, [100.0, 0.0, 0.0], 0);

        pushable_touch(&mut state, &mut eng, &Default::default(), 9, 11);

        assert_eq!(eng.ent(9).expect("an edict").velocity, [25.0, 0.0, 0.0]);
        assert_eq!(eng.ent(11).expect("an edict").velocity, [100.0, 0.0, 0.0]);
    }

    #[test]
    fn a_player_standing_on_a_box_in_water_only_lifts_it() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        plain_box(&mut eng, &mut state);
        eng.ent_mut(9).expect("an edict").waterlevel = 1;
        toucher(
            &mut eng,
            10,
            FL_CLIENT | FL_ONGROUND,
            [50.0, 20.0, 100.0],
            IN_FORWARD,
        );
        eng.ent_mut(10).expect("an edict").groundentity = Some(9);

        pushable_touch(&mut state, &mut eng, &Default::default(), 9, 10);

        assert_eq!(eng.ent(9).expect("an edict").velocity, [0.0, 0.0, 10.0]);
    }

    #[test]
    fn a_use_by_a_non_player_breaks_a_breakable_box_and_does_nothing_to_a_plain_one() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        eng.ent_mut(9).expect("an edict").spawnflags = SF_PUSH_BREAKABLE;
        eng.ent_mut(9).expect("an edict").model = "*3".into();
        eng.ent_mut(9).expect("an edict").classname = "func_pushable".into();
        let keys = [("material".to_string(), "1".to_string())];
        assert!(func_pushable_spawn(&mut state, &mut eng, 9, &keys));
        pushable_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            None,
        );
        let e = eng.ent(9).expect("an edict");
        assert_eq!(e.deadflag, DEAD_DEAD);
        assert_eq!(e.takedamage, DAMAGE_NO);

        let mut eng = Double::new(16);
        let mut state = GameState::default();
        plain_box(&mut eng, &mut state);
        pushable_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            None,
        );
        let e = eng.ent(9).expect("an edict");
        assert_eq!(e.deadflag, DEAD_NO);
        assert!(eng.sounds.is_empty());
        assert!(state.breakables.is_empty());
    }

    #[test]
    fn a_plain_box_takes_damage_and_stays_alive() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        plain_box(&mut eng, &mut state);
        take_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            0,
            0,
            50.0,
            0,
        );
        assert_eq!(eng.ent(9).expect("an edict").deadflag, DEAD_NO);
    }
}
