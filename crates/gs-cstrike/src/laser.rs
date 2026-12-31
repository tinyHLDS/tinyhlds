//! env_laser, a CLaser: a beam entity the client draws from the laser to one of the entities its
//! LaserTarget names. While it is on, it is traced every tenth of a second (StrikeThink), it hurts
//! what the trace hits, and its end sprite follows the end.

use gs_hooks::surface::{EngineApi, TraceResult};

use crate::actors::Actors;
use crate::beam::{
    beam_damage, do_sparks, points_init, random_targetname, set_end_pos, start_pos,
    DONT_IGNORE_MONSTERS, FL_CUSTOMENTITY, SF_BEAM_STARTON,
};
use crate::consts::{EF_NODRAW, SOLID_NOT};
use crate::effects::each_key;
use crate::entity::GameState;
use crate::entvars::{alloc_string, atof, atoi};
use crate::factory::Keys;
use crate::kind::{should_toggle, Kind, UseType};
use crate::sprite;
use crate::trigger::last_value;

/// kRenderGlow.
const RENDER_GLOW: i32 = 3;

/// The fields of a CLaser that are not in its entvars.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Laser {
    /// m_pSprite: the env_sprite at the end of the beam, if EndSprite named one.
    sprite: Option<u16>,
    /// m_firePosition: where the beam ends when no entity has the target's name.
    fire_position: [f32; 3],
    /// Its think: StrikeThink, or SUB_Remove for a laser with no texture.
    think: LaserThink,
    /// Whether pev->targetname is not a null string. An empty key is not null.
    named: bool,
}

/// The think of an env_laser.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LaserThink {
    /// SUB_Remove: set with no nextthink, so it runs only after a TurnOn.
    #[default]
    Remove,
    /// CLaser::StrikeThink.
    Strike,
}

/// The keys are taken in map order with the entvars keys that share their fields. A laser with no
/// texture is kept with SUB_Remove for its think and no nextthink: it starts on (effects 0), so its
/// first use turns it off and its second turns it on, which sets the nextthink and removes it.
/// Precache sets the modelindex of the texture without SET_MODEL and precaches the EndSprite; the
/// end sprite is a new env_sprite in the glow render mode with the laser's color, amount and fx
/// (SetTransparency, which takes them as ints). With a targetname and no SF_BEAM_STARTON the laser
/// starts off.
pub(crate) fn env_laser_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let mut laser = Laser::default();
    let mut sprite_name = String::new();
    laser.named = last_value(keys, "targetname").is_some();
    each_key(eng, ent, keys, |v, key, value| match key {
        "LaserTarget" => v.message = alloc_string(value),
        "width" => v.scale = atoi(value) as f32,
        "NoiseAmplitude" => v.body = atoi(value),
        "TextureScroll" => v.animtime = atoi(value) as f32,
        "texture" => v.model = alloc_string(value),
        "EndSprite" => sprite_name = alloc_string(value),
        "framestart" => v.frame = atoi(value) as f32,
        "damage" => v.dmg = atof(value),
        _ => {}
    });
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    let model = v.model.clone();
    state.set_kind(ent, Kind::EnvLaser);
    if model.is_empty() {
        state.lasers.insert(ent, laser);
        return true;
    }
    v.solid = SOLID_NOT;
    let index = eng.precache_model(&model);
    if !sprite_name.is_empty() {
        eng.precache_model(&sprite_name);
    }
    laser.think = LaserThink::Strike;
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    v.modelindex = index as u16;
    v.flags |= FL_CUSTOMENTITY;
    let origin = v.origin;
    points_init(eng, ent, origin, origin);

    if !sprite_name.is_empty() {
        laser.sprite = sprite::sprite_create(state, eng, &sprite_name, origin, true);
    }
    state.lasers.insert(ent, laser);
    start(state, eng, ent);
    true
}

/// The laser starts as it spawned, with no precache. The beam keeps the end it had.
pub(crate) fn env_laser_restart(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if state
        .lasers
        .get(&ent)
        .is_none_or(|l| l.think == LaserThink::Remove)
    {
        return;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.flags |= FL_CUSTOMENTITY;
    }
    start(state, eng, ent);
}

/// The end of CLaser::Spawn and Restart: the end sprite takes the laser's look, and a laser
/// with a targetname and no SF_BEAM_STARTON is off.
fn start(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (color, amount, fx) = (v.rendercolor, v.renderamt, v.renderfx);
    let starts_on = v.spawnflags & SF_BEAM_STARTON != 0;
    let Some((sprite, named)) = state.lasers.get(&ent).map(|l| (l.sprite, l.named)) else {
        return;
    };
    if let Some(s) = sprite.and_then(|s| eng.ent_mut(s)) {
        s.rendermode = RENDER_GLOW;
        s.rendercolor = color.map(|c| c as i32 as f32);
        s.renderamt = amount as i32 as f32;
        s.renderfx = fx;
    }
    if named && !starts_on {
        turn_off(state, eng, ent);
    } else {
        turn_on(state, eng, ent);
    }
}

pub(crate) fn turn_off(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_NODRAW;
        v.nextthink = 0.0;
    }
    if let Some(s) = state.lasers.get(&ent).and_then(|l| l.sprite) {
        sprite::turn_off(eng, s);
    }
}

pub(crate) fn turn_on(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.effects &= !EF_NODRAW;
    }
    if let Some(s) = state.lasers.get(&ent).and_then(|l| l.sprite) {
        sprite::sprite_turn_on(state, eng, s);
    }
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.dmgtime = now;
        v.nextthink = now;
    }
}

/// The laser is on when it is drawn.
pub(crate) fn env_laser_use(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    use_type: UseType,
) {
    if !state.lasers.contains_key(&ent) {
        return;
    }
    let on = eng.ent(ent).is_some_and(|v| v.effects & EF_NODRAW == 0);
    if !should_toggle(use_type, on) {
        return;
    }
    if on {
        turn_off(state, eng, ent);
    } else {
        turn_on(state, eng, ent);
    }
}

/// The end moves to the trace's end with the sprite, the beam hurts what the trace hit, and
/// the sparks are made.
pub(crate) fn fire_at_point(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    tr: &TraceResult,
) {
    set_end_pos(eng, ent, tr.end_pos);
    if let Some(s) = state.lasers.get(&ent).and_then(|l| l.sprite) {
        eng.set_origin(s, tr.end_pos);
    }
    let spawnflags = eng.ent(ent).map_or(0, |v| v.spawnflags);
    beam_damage(state, actors, eng, ent, tr);
    let start = start_pos(eng, ent);
    do_sparks(spawnflags, eng, start, tr.end_pos);
}

/// A laser whose think is SUB_Remove is removed instead (fire::sub_remove). The end is a random
/// entity of the target's name, or the last end when none has it. The trace from the laser to it
/// hurts what it hits, then FireAtPoint sets the end, moves the sprite there, and makes the sparks.
pub(crate) fn env_laser_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(laser) = state.lasers.get(&ent) else {
        return;
    };
    if laser.think == LaserThink::Remove {
        crate::fire::sub_remove(state, eng, ent);
        return;
    }
    let mut fire_position = laser.fire_position;
    // pev->message, the LaserTarget: the targetname of the end. It is put back below.
    let target = eng
        .ent_mut(ent)
        .map(|v| std::mem::take(&mut v.message))
        .unwrap_or_default();
    if let Some(end) = random_targetname(eng, &target) {
        fire_position = eng.ent(end).map_or(fire_position, |v| v.origin);
    }
    if let Some(laser) = state.lasers.get_mut(&ent) {
        laser.fire_position = fire_position;
    }
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.message = target;
    let origin = v.origin;
    let tr = eng.trace_line(origin, fire_position, DONT_IGNORE_MONSTERS, None);
    fire_at_point(state, actors, eng, ent, &tr);
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + 0.1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::SVC_TEMPENTITY;
    use crate::decal::{coord, Decal};
    use crate::double::{Double, TraceBlock};
    use crate::fire::use_entity;
    use crate::spark::TE_SPARKS;
    use crate::Game;
    use gs_engine::random::EngineRandom;
    use gs_hooks::surface::{GameDll, MsgDest};

    fn sparks_at(at: [f32; 3]) -> (MsgDest, u8, Vec<u8>) {
        let mut body = vec![TE_SPARKS];
        body.extend(at.into_iter().flat_map(coord));
        (MsgDest::Pvs(at), SVC_TEMPENTITY, body)
    }

    /// An env_laser that starts on strikes at once: it picks one of the entities its LaserTarget
    /// names (a RANDOM_LONG(0, n - 1) per entity found by way of CLightning::RandomTargetname),
    /// traces to it, draws the scorch for the world it hit (SF_BEAM_DECALS), and sends a TE_SPARKS
    /// at each end (SF_BEAM_SPARKSTART and SPARKEND). Its end sprite is a glow in the laser's
    /// color. Use turns it and its sprite off and on.
    #[test]
    fn env_laser_strikes_a_random_target_and_sparks_at_both_ends() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        for (e, origin) in [(13, [100.0, 0.0, 0.0]), (14, [0.0, 100.0, 0.0])] {
            let v = eng.ent_mut(e).expect("a target");
            v.targetname = "end".to_string();
            v.origin = origin;
        }
        let keys = [
            ("classname", "env_laser"),
            ("origin", "0 0 0"),
            ("LaserTarget", "end"),
            ("texture", "sprites/laserbeam.spr"),
            ("EndSprite", "sprites/glow01.spr"),
            ("rendercolor", "255 128 0"),
            ("renderamt", "150"),
            ("spawnflags", "113"),
        ];
        for (k, v) in keys {
            game.key_value(&mut eng, 12, k, v);
        }
        eng.set_time(1.0);
        let first = Decal::BigShot1 as usize;
        for (n, index) in game.state.decals.0[first..first + 5].iter_mut().enumerate() {
            *index = 50 + n as i32;
        }
        assert!(game.spawn(&mut eng, 12));
        let v = eng.ent(12).expect("the laser");
        assert_eq!((v.message.as_str(), v.nextthink), ("end", 1.0));
        let sprite = eng.ent(9).expect("the end sprite");
        assert_eq!(sprite.classname, "env_sprite");
        assert_eq!(sprite.rendermode, RENDER_GLOW);
        assert_eq!(sprite.rendercolor, [255.0, 128.0, 0.0]);
        assert_eq!(sprite.renderamt, 150.0);

        let mut original = EngineRandom::from_idum(-1);
        let _ = original.random_long(0, 0);
        let end = if original.random_long(0, 1) < 1 {
            [0.0, 100.0, 0.0]
        } else {
            [100.0, 0.0, 0.0]
        };
        let big_shot = original.random_long(0, 4) as u8;
        eng.trace_once.push(TraceBlock {
            end: Some(end),
            fraction: 0.5,
            ..TraceBlock::default()
        });
        game.think(&mut eng, 12);
        let mut hole = vec![116] /* TE_WORLDDECAL */;
        hole.extend(end.iter().flat_map(|&c| coord(c)));
        hole.push(50 + big_shot);
        assert_eq!(
            eng.sent,
            vec![
                (MsgDest::Broadcast, SVC_TEMPENTITY, hole),
                sparks_at([0.0; 3]),
                sparks_at(end)
            ]
        );
        assert_eq!(eng.ent(12).expect("the laser").angles, end);
        assert_eq!(eng.ent(9).expect("the end sprite").origin, end);
        assert_eq!(eng.ent(12).expect("the laser").nextthink, 1.1);
        assert_eq!(
            eng.random.random_long(0, 1 << 30),
            original.random_long(0, 1 << 30),
            "the draws are original's, in order"
        );

        {
            let (state, mut actors) = game.split();
            use_entity(
                state,
                &mut actors,
                &mut eng,
                12,
                None,
                Some(12),
                UseType::Toggle,
            );
        }
        let v = eng.ent(12).expect("the laser");
        assert_eq!((v.effects & EF_NODRAW, v.nextthink), (EF_NODRAW, 0.0));
        assert_eq!(eng.ent(9).expect("the end sprite").effects, EF_NODRAW);
        eng.set_time(2.0);
        {
            let (state, mut actors) = game.split();
            use_entity(
                state,
                &mut actors,
                &mut eng,
                12,
                None,
                Some(12),
                UseType::Toggle,
            );
        }
        let v = eng.ent(12).expect("the laser");
        assert_eq!((v.effects & EF_NODRAW, v.nextthink), (0, 2.0));
    }

    /// A laser with a targetname and no SF_BEAM_STARTON spawns off. One with no texture spawns on
    /// with no nextthink; its first use turns it off, its second turns it on, and the think that
    /// follows is SUB_Remove.
    #[test]
    fn env_laser_starts_off_when_named_and_idle_without_a_texture() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let keys = [
            ("classname", "env_laser"),
            ("targetname", "zap"),
            ("texture", "sprites/laserbeam.spr"),
        ];
        for (k, v) in keys {
            game.key_value(&mut eng, 12, k, v);
        }
        assert!(game.spawn(&mut eng, 12));
        let v = eng.ent(12).expect("the laser");
        assert_eq!((v.effects & EF_NODRAW, v.nextthink), (EF_NODRAW, 0.0));

        game.key_value(&mut eng, 13, "classname", "env_laser");
        assert!(game.spawn(&mut eng, 13));
        let v = eng.ent(13).expect("the laser");
        assert_eq!((v.effects, v.nextthink), (0, 0.0));
        let toggle = |game: &mut Game, eng: &mut Double| {
            let (state, mut actors) = game.split();
            use_entity(state, &mut actors, eng, 13, None, Some(13), UseType::Toggle);
        };
        toggle(&mut game, &mut eng);
        let v = eng.ent(13).expect("the laser");
        assert_eq!((v.effects, v.nextthink), (EF_NODRAW, 0.0));
        eng.set_time(3.0);
        toggle(&mut game, &mut eng);
        let v = eng.ent(13).expect("the laser");
        assert_eq!((v.effects, v.nextthink), (0, 3.0));
        assert!(eng.removed.is_empty());
        game.think(&mut eng, 13);
        assert!(eng.sent.is_empty());
        assert_eq!(eng.removed, vec![13]);
        assert!(!game.state.lasers.contains_key(&13));
    }

    /// An empty targetname key is not a null string, so a laser with it starts off.
    #[test]
    fn a_laser_with_an_empty_targetname_starts_off() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        for (k, v) in [
            ("classname", "env_laser"),
            ("targetname", ""),
            ("texture", "sprites/laserbeam.spr"),
        ] {
            game.key_value(&mut eng, 12, k, v);
        }
        assert!(game.spawn(&mut eng, 12));
        let v = eng.ent(12).expect("the laser");
        assert_eq!((v.effects & EF_NODRAW, v.nextthink), (EF_NODRAW, 0.0));
    }
}
