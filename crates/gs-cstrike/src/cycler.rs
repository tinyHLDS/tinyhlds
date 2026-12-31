//! The generic cycler: a studio model that animates through its sequences, toggled by Use.
//! ChangeYaw is a no-op in the original game, so no yaw is turned.

use gs_hooks::surface::EngineApi;

use crate::consts::{DAMAGE_NO, DAMAGE_YES, MOVETYPE_NONE, SOLID_NOT, SOLID_SLIDEBOX};
use crate::entity::GameState;
use crate::factory::Keys;
use crate::kind::Kind;
use crate::player::anim::{
    reset_sequence_info, sequence_rate, studio_frame_advance, studio_frame_advance_by, Anim,
};
use crate::player::Player;
use crate::player_ents::init_bone_controllers;
use crate::small_ents::SmallEnt;
use crate::trigger::last_value;
use crate::weapons::base::{send_weapon_anim, Weapon, WEAPON_TIME_BASE};
use crate::weapons::WeaponId;

/// The health of every cycler: "no cycler should die".
const CYCLER_HEALTH: f32 = 80000.0;

/// The fields of a generic cycler: m_animate, the toggle of Use, and the CBaseAnimating
/// fields (m_flFrameRate, m_fSequenceLoops, m_fSequenceFinished) its frame advance reads.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GenericCycler {
    pub(crate) animate: bool,
    anim: Anim,
}

/// The box is the stock one of a cycler, 32 by 32 by 72. A cycler with no model is freed.
pub(crate) fn cycler_spawn(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    generic_cycler_spawn(
        hooks,
        state,
        eng,
        ent,
        last_value(keys, "model"),
        [-16.0, -16.0, 0.0],
        [16.0, 16.0, 72.0],
    )
}

/// The probe is a generic cycler 16 units up, of a fixed model and a 32-unit cube. Its class
/// becomes "cycler", and the rest of it is CCycler's.
pub(crate) fn cycler_prdroid_spawn(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    if let Some(v) = eng.ent_mut(ent) {
        v.origin[2] += 16.0;
    }
    generic_cycler_spawn(
        hooks,
        state,
        eng,
        ent,
        Some("models/prdroid.mdl"),
        [-16.0, -16.0, -16.0],
        [16.0, 16.0, 16.0],
    )
}

/// A slide box of any model, which keeps the model's name and index (m_iszModel, m_iModel): a
/// player who takes it loses both from the entity. Its GetItemInfo returns 0, so its m_iId is
/// WEAPON_NONE and its weight and clip are 0. Its touch is DefaultTouch.
pub(crate) fn cycler_weapon_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_SLIDEBOX;
    v.movetype = MOVETYPE_NONE;
    let model = v.model.clone();
    eng.precache_model(&model);
    eng.set_model(ent, &model);
    let (origin, modelindex) = eng
        .ent(ent)
        .map_or(([0.0; 3], 0), |v| (v.origin, v.modelindex));
    eng.set_origin(ent, origin);
    eng.set_size(ent, [-16.0, -16.0, 0.0], [16.0, 16.0, 16.0]);
    state.set_kind(ent, Kind::CyclerWeapon);
    let mut weapon = Weapon::new(WeaponId::None);
    weapon.touch = true;
    state.weapons.set(ent, weapon);
    state
        .small_ents
        .insert(ent, SmallEnt::WeaponCycler { model, modelindex });
    true
}

/// The owner sees the map's model, waits a second and gets animation 0.
pub(crate) fn weapon_deploy(
    game: &GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(SmallEnt::WeaponCycler { model, .. }) = game.small_ents.get(&item) else {
        return true;
    };
    if let Some(v) = eng.ent_mut(ent) {
        v.viewmodel.clone_from(model);
    }
    player.next_attack = WEAPON_TIME_BASE + 1.0;
    send_weapon_anim(eng, ent, item, 0, false, hooks);
    true
}

/// Only the next attack waits: the base Holster is not called, so the models stay.
pub(crate) fn weapon_holster(player: &mut Player) {
    player.next_attack = WEAPON_TIME_BASE + 0.5;
}

/// It plays the entity's sequence. The next attack is a time of the clock, which nothing counts
/// down, as the weapon is not predicted.
pub(crate) fn weapon_primary_attack(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let sequence = eng.ent(item).map_or(0, |v| v.sequence);
    send_weapon_anim(eng, ent, item, sequence, false, hooks);
    let next = (f64::from(eng.time()) + f64::from(0.3_f32)) as f32;
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_primary_attack = next;
    }
}

/// The entity goes to the next of 8 sequences, back to 0 when the model's one has no frame rate,
/// and plays it. The model is put back for that question only.
pub(crate) fn weapon_secondary_attack(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(&SmallEnt::WeaponCycler { modelindex, .. }) = game.small_ents.get(&item) else {
        return;
    };
    if let Some(v) = eng.ent_mut(item) {
        v.sequence = (v.sequence + 1) % 8;
        v.modelindex = modelindex;
    }
    let rate = sequence_rate(eng, item);
    let mut sequence = 0;
    if let Some(v) = eng.ent_mut(item) {
        v.modelindex = 0;
        if rate == 0.0 {
            v.sequence = 0;
        }
        sequence = v.sequence;
    }
    send_weapon_anim(eng, ent, item, sequence, false, hooks);
    let next = (f64::from(eng.time()) + f64::from(0.3_f32)) as f32;
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_secondary_attack = next;
    }
}

/// It is not solid and takes no damage, thinks 0.1 s on, and keeps the whole second it spawned at
/// as m_flStartTime (an int).
pub(crate) fn cycler_wreckage_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    let now = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.solid = SOLID_NOT;
    v.movetype = MOVETYPE_NONE;
    v.takedamage = DAMAGE_NO;
    v.effects = 0;
    v.frame = 0.0;
    v.nextthink = now + 0.1;
    let model = v.model.clone();
    if !model.is_empty() {
        eng.precache_model(&model);
        eng.set_model(ent, &model);
    }
    state.set_kind(ent, Kind::CyclerWreckage);
    state.small_ents.insert(
        ent,
        SmallEnt::Wreckage {
            start_time: now as i32,
        },
    );
    true
}

/// It thinks every 0.2 s. With a dmgtime it is removed once that has passed, and it smokes less
/// often as that comes near. Each smoke is a TE_SMOKE at a random point of its box, to the players
/// who can see it, of a random scale 50 to 99 and framerate 8 to 11. Its StudioFrameAdvance has a
/// frame rate of 0, since nothing runs ResetSequenceInfo on it: only the animation clock moves.
pub(crate) fn cycler_wreckage_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    let Some(&SmallEnt::Wreckage { start_time: start }) = state.small_ents.get(&ent) else {
        return;
    };
    studio_frame_advance(eng, &mut Anim::default(), ent);
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.nextthink = now + 0.2;
    let (dmgtime, absmin, absmax) = (v.dmgtime, v.absmin, v.absmax);
    if dmgtime != 0.0 {
        if dmgtime < now {
            crate::fire::util_remove(state, eng, ent);
            return;
        }
        if eng.random_float(0.0, dmgtime - start as f32) > f64::from(dmgtime) - f64::from(now) {
            return;
        }
    }
    let at = [0, 1, 2].map(|i| eng.random_float(absmin[i], absmax[i]) as f32);
    let scale = (eng.random_long(0, 49) + 50) as u8;
    let framerate = (eng.random_long(0, 3) + 8) as u8;
    crate::grenade::smoke_puff(state, eng, at, at, scale, framerate);
}

/// The class name, the precache and model, the common spawn, then the box. With no model the cycler
/// is freed (the false return), as the original removes it.
fn generic_cycler_spawn(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    model: Option<&str>,
    min: [f32; 3],
    max: [f32; 3],
) -> bool {
    let Some(model) = model.filter(|m| !m.is_empty()) else {
        return false;
    };
    if let Some(v) = eng.ent_mut(ent) {
        v.classname = "cycler".to_string();
    }
    eng.precache_model(model);
    eng.set_model(ent, model);
    cycler_common_spawn(hooks, state, eng, ent);
    eng.set_size(ent, min, max);
    state.set_kind(ent, Kind::GenericCycler);
    true
}

/// The bone controllers at 0, the solid, the movetype, the damage and the health. The first think
/// is a second later. m_flFrameRate starts at 75, then ResetSequenceInfo takes the rate and the
/// loop flag of the model's sequence (a model the engine cannot read keeps the 75) and sets the
/// framerate to 1. A cycler that starts on a sequence or a frame other than 0 does not animate.
/// ChangeYaw does nothing in the original game, so it has no call here.
fn cycler_common_spawn(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    init_bone_controllers(eng, ent);
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.solid = SOLID_SLIDEBOX;
    v.movetype = MOVETYPE_NONE;
    v.takedamage = DAMAGE_YES;
    v.effects = 0;
    v.health = CYCLER_HEALTH;
    v.yaw_speed = 5.0;
    v.ideal_yaw = v.angles[1];
    v.nextthink += 1.0;
    let mut anim = Anim {
        frame_rate: 75.0,
        ground_speed: 0.0,
        ..Anim::default()
    };
    reset_sequence_info(hooks, eng, &mut anim, ent);
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    let animate = v.sequence == 0 && v.frame == 0.0;
    if !animate {
        v.framerate = 0.0;
    }
    state.cyclers.insert(ent, GenericCycler { animate, anim });
}

/// The think comes every 0.1 s. An animating cycler advances its frame. A finished sequence
/// that does not loop starts over at frame 0 (the hack that stands in for ResetSequenceInfo),
/// with a framerate of 1, or 0 for a cycler that does not animate.
pub(crate) fn cycler_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + 0.1;
    }
    let Some(row) = state.cyclers.get_mut(&ent) else {
        return;
    };
    if row.animate {
        studio_frame_advance(eng, &mut row.anim, ent);
    }
    if row.anim.sequence_finished && !row.anim.sequence_loops {
        row.anim.sequence_finished = false;
        row.anim.last_event_check = now;
        if let Some(v) = eng.ent_mut(ent) {
            v.animtime = now;
            v.framerate = if row.animate { 1.0 } else { 0.0 };
            v.frame = 0.0;
        }
    }
}

/// Use flips m_animate, and the framerate is 1 while the cycler animates and 0
/// while it does not.
pub(crate) fn cycler_use(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(row) = state.cyclers.get_mut(&ent) else {
        return;
    };
    row.animate = !row.animate;
    let framerate = if row.animate { 1.0 } else { 0.0 };
    if let Some(v) = eng.ent_mut(ent) {
        v.framerate = framerate;
    }
}

/// An animating cycler moves to its next sequence, back to sequence 0 past the model's last (whose
/// frame rate is 0), at frame 0. One that does not animate steps its frame on by a tenth of a
/// second at framerate 1, and stops again. It returns false, as the original does; the console line
/// is at_console, which a dedicated server does not print. The dispatch in multidamage.rs is its
/// caller.
pub(crate) fn cycler_take_damage(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> bool {
    let Some(row) = state.cyclers.get_mut(&ent) else {
        return false;
    };
    if row.animate {
        if let Some(v) = eng.ent_mut(ent) {
            v.sequence += 1;
        }
        reset_sequence_info(hooks, eng, &mut row.anim, ent);
        if row.anim.frame_rate == 0.0 {
            if let Some(v) = eng.ent_mut(ent) {
                v.sequence = 0;
            }
            reset_sequence_info(hooks, eng, &mut row.anim, ent);
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.frame = 0.0;
        }
    } else {
        if let Some(v) = eng.ent_mut(ent) {
            v.framerate = 1.0;
        }
        studio_frame_advance_by(eng, &mut row.anim, ent, 0.1);
        if let Some(v) = eng.ent_mut(ent) {
            v.framerate = 0.0;
        }
    }
    false
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::double::Double;
    use crate::Game;
    use gs_hooks::surface::GameDll;

    fn spawn(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) -> bool {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent)
    }

    const CYCLER: &[(&str, &str)] = &[("classname", "cycler"), ("model", "models/scientist.mdl")];

    /// A cycler is a solid, damageable box of 32 by 32 by 72 that does not die.
    #[test]
    fn a_cycler_is_a_solid_box_that_takes_damage_and_never_dies() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.set_time(1.0);
        assert!(spawn(&mut game, &mut eng, 1, CYCLER));
        let v = eng.ent(1).expect("an edict");
        assert_eq!(v.solid, SOLID_SLIDEBOX);
        assert_eq!(v.movetype, MOVETYPE_NONE);
        assert_eq!(v.takedamage, DAMAGE_YES);
        assert_eq!(v.health, CYCLER_HEALTH);
        assert_eq!(v.mins, [-16.0, -16.0, 0.0]);
        assert_eq!(v.maxs, [16.0, 16.0, 72.0]);
        assert_eq!(v.model, "models/scientist.mdl");
        assert!((v.nextthink - 1.0).abs() < 1e-4, "a second after spawn");
        assert_eq!(game.state.kind(1), Some(Kind::GenericCycler));
    }

    /// A cycler with no model is freed.
    #[test]
    fn a_cycler_without_a_model_is_freed() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        assert!(!spawn(&mut game, &mut eng, 1, &[("classname", "cycler")]));
    }

    /// A cycler that starts on sequence 0 and frame 0 animates, and Use stops it, with a frame rate
    /// of 0.
    #[test]
    fn use_toggles_the_frame_rate_of_an_animating_cycler() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        spawn(&mut game, &mut eng, 1, CYCLER);
        eng.ent_mut(1).expect("an edict").framerate = 1.0;
        cycler_use(&mut game.state, &mut eng, 1);
        assert_eq!(eng.ent(1).expect("an edict").framerate, 0.0, "stopped");
        cycler_use(&mut game.state, &mut eng, 1);
        assert_eq!(eng.ent(1).expect("an edict").framerate, 1.0, "animating");
    }

    /// A cycler that starts on another sequence does not animate until it is used.
    #[test]
    fn a_cycler_that_starts_on_another_sequence_waits_for_use() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.ent_mut(1).expect("an edict").sequence = 2;
        spawn(&mut game, &mut eng, 1, CYCLER);
        assert_eq!(eng.ent(1).expect("an edict").framerate, 0.0);
        cycler_use(&mut game.state, &mut eng, 1);
        assert_eq!(eng.ent(1).expect("an edict").framerate, 1.0);
    }

    /// The think is every 0.1 s.
    #[test]
    fn the_think_comes_every_tenth_of_a_second() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        spawn(&mut game, &mut eng, 1, CYCLER);
        eng.set_time(3.0);
        game.think(&mut eng, 1);
        assert!((eng.ent(1).expect("an edict").nextthink - 3.1).abs() < 1e-4);
    }

    /// cycler_prdroid is a generic cycler 16 units up, of the probe model and a 32-unit cube, so a
    /// hit and a use reach it as they reach a cycler.
    #[test]
    fn a_probe_is_a_cycler_raised_16_units() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[("classname", "cycler_prdroid"), ("origin", "0 0 100")]
        ));
        let v = eng.ent(1).expect("an edict");
        assert_eq!(v.origin, [0.0, 0.0, 116.0]);
        assert_eq!((v.mins, v.maxs), ([-16.0; 3], [16.0; 3]));
        assert_eq!(
            (v.model.as_str(), v.classname.as_str()),
            ("models/prdroid.mdl", "cycler")
        );
        assert_eq!(game.state.kind(1), Some(Kind::GenericCycler));
        assert!(!cycler_take_damage(
            &Default::default(),
            &mut game.state,
            &mut eng,
            1
        ));
        assert_eq!(eng.ent(1).expect("an edict").sequence, 1);
    }

    /// cycler_weapon is a slide box of 32 by 32 by 16 with its model.
    #[test]
    fn a_weapon_cycler_is_a_box_of_its_model() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "cycler_weapon"),
                ("model", "models/w_ak47.mdl")
            ]
        ));
        let v = eng.ent(1).expect("an edict");
        assert_eq!((v.solid, v.movetype), (SOLID_SLIDEBOX, MOVETYPE_NONE));
        assert_eq!((v.mins, v.maxs), ([-16.0, -16.0, 0.0], [16.0, 16.0, 16.0]));
        assert_eq!(v.model, "models/w_ak47.mdl");
    }

    /// Pins CWreckage::Spawn and Think: the start is the whole second of the spawn, a smoke is
    /// skipped when RANDOM_FLOAT(0, dmgtime - start) passes the time left, else it is a TE_SMOKE at
    /// a random point of the box, and past dmgtime it is removed.
    #[test]
    fn wreckage_smokes_until_its_dmgtime() {
        use gs_engine::random::EngineRandom;
        use gs_hooks::surface::MsgDest;
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.set_time(3.7);
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[("classname", "cycler_wreckage"), ("dmgtime", "10")]
        ));
        let v = eng.ent(1).expect("an edict");
        assert_eq!((v.solid, v.takedamage), (SOLID_NOT, DAMAGE_NO));
        assert!((v.nextthink - 3.8).abs() < 1e-6);
        {
            let v = eng.ent_mut(1).expect("an edict");
            v.absmin = [0.0; 3];
            v.absmax = [10.0, 20.0, 30.0];
        }
        let mut want = EngineRandom::from_idum(-1);
        let mut smokes = 0;
        for time in [4.0_f32, 5.0, 6.0, 7.0, 8.0, 9.0] {
            eng.sent.clear();
            eng.set_time(time);
            game.think(&mut eng, 1);
            assert!((eng.ent(1).expect("an edict").nextthink - (time + 0.2)).abs() < 1e-5);
            if want.random_float(0.0, 10.0 - 3.0) > 10.0 - f64::from(time) {
                assert!(eng.sent.is_empty(), "skipped at {time}");
                continue;
            }
            smokes += 1;
            let at = [
                want.random_float(0.0, 10.0) as f32,
                want.random_float(0.0, 20.0) as f32,
                want.random_float(0.0, 30.0) as f32,
            ];
            let scale = (want.random_long(0, 49) + 50) as u8;
            let framerate = (want.random_long(0, 3) + 8) as u8;
            let (dest, _, body) = &eng.sent[0];
            assert_eq!(*dest, MsgDest::Pvs(at));
            assert_eq!(body[body.len() - 2..], [scale, framerate]);
        }
        assert!(smokes > 0);
        eng.set_time(10.5);
        game.think(&mut eng, 1);
        assert!(eng.marked_for_removal(1));
    }

    /// A model of two sequences of numframes `frames` at `fps` each: sequence 0 does not loop,
    /// sequence 1 does (STUDIO_LOOPING). No bones, so it is a header and the sequence table.
    pub(crate) fn two_sequence_model() -> gs_studio::Model {
        let mut d = vec![0_u8; 244 + 2 * 176];
        let put = |d: &mut Vec<u8>, at: usize, v: [u8; 4]| d[at..at + 4].copy_from_slice(&v);
        put(&mut d, 0, 0x5453_4449_i32.to_le_bytes());
        put(&mut d, 4, 10_i32.to_le_bytes());
        put(&mut d, 164, 2_i32.to_le_bytes());
        put(&mut d, 168, 244_i32.to_le_bytes());
        put(&mut d, 172, 1_i32.to_le_bytes());
        for (i, flags) in [0_i32, 1].into_iter().enumerate() {
            let s = 244 + i * 176;
            put(&mut d, s + 32, 10.0_f32.to_le_bytes());
            put(&mut d, s + 36, flags.to_le_bytes());
            put(&mut d, s + 56, 11_i32.to_le_bytes());
        }
        gs_studio::Model::parse(&d).expect("a two-sequence model")
    }

    /// Pins CCycler::Spawn, Think and TakeDamage with the model's sequences: the frame advances at
    /// the sequence's rate (256 * 10 fps / 10 frames), a non-looping sequence starts over at its
    /// end, a looping one wraps, a hit past the last sequence goes back to 0, and a hit on a
    /// stopped cycler steps its frame by a tenth of a second.
    #[test]
    fn a_cycler_animates_at_the_rate_of_its_models_sequence() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.studio.insert(
            "models/scientist.mdl".to_string(),
            std::sync::Arc::new(two_sequence_model()),
        );
        eng.set_time(1.0);
        assert!(spawn(&mut game, &mut eng, 1, CYCLER));
        let v = eng.ent(1).expect("an edict");
        assert_eq!((v.animtime, v.framerate), (1.0, 1.0), "ResetSequenceInfo");

        eng.set_time(1.25);
        game.think(&mut eng, 1);
        let want = (1.25_f32 - 1.0) * 256.0;
        assert_eq!(eng.ent(1).expect("an edict").frame, want);

        // Past the end of sequence 0, which does not loop: it starts over.
        eng.set_time(2.5);
        game.think(&mut eng, 1);
        let v = eng.ent(1).expect("an edict");
        assert_eq!((v.frame, v.animtime, v.framerate), (0.0, 2.5, 1.0));

        // Sequence 1 loops: the frame wraps.
        assert!(!cycler_take_damage(
            &Default::default(),
            &mut game.state,
            &mut eng,
            1
        ));
        assert_eq!(eng.ent(1).expect("an edict").sequence, 1);
        eng.set_time(3.75);
        game.think(&mut eng, 1);
        let frame = (3.75_f32 - 2.5) * 256.0;
        let wrapped = frame - (frame / 256.0) as i32 as f32 * 256.0;
        assert_eq!(eng.ent(1).expect("an edict").frame, wrapped);

        // Sequence 2 is not the model's: its rate is 0, so the cycler goes back to sequence 0.
        assert!(!cycler_take_damage(
            &Default::default(),
            &mut game.state,
            &mut eng,
            1
        ));
        assert_eq!(eng.ent(1).expect("an edict").sequence, 0);

        // Stopped by Use, a hit steps the frame by 0.1 s at framerate 1, then stops it again.
        cycler_use(&mut game.state, &mut eng, 1);
        assert!(!cycler_take_damage(
            &Default::default(),
            &mut game.state,
            &mut eng,
            1
        ));
        let v = eng.ent(1).expect("an edict");
        assert_eq!((v.frame, v.framerate), (0.1 * 256.0, 0.0));
    }

    /// A hit on an animating cycler moves it on to its next sequence at frame 0.
    #[test]
    fn a_hit_moves_an_animating_cycler_to_its_next_sequence() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        spawn(&mut game, &mut eng, 1, CYCLER);
        eng.ent_mut(1).expect("an edict").frame = 4.0;
        assert!(!cycler_take_damage(
            &Default::default(),
            &mut game.state,
            &mut eng,
            1
        ));
        let v = eng.ent(1).expect("an edict");
        assert_eq!((v.sequence, v.frame), (1, 0.0));
    }
}
