//! env_explosion and the radius damage an explosion does (CBaseMonster::RadiusDamage, with).
//!
//! The spark_shower is in effects.rs.

use crate::questions;
use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use crate::actors::Actors;
use crate::combat::damage::is_player;
use crate::combat::multidamage;
use crate::combat::trace_attack::{self, Hit};
use crate::consts::{
    CONTENTS_WATER, DAMAGE_NO, DMG_BLAST, DMG_EXPLOSION, EF_NODRAW, FL_DUCKING, IGNORE_MONSTERS,
    MOVETYPE_NONE, SOLID_NOT, SVC_TEMPENTITY, TE_EXPLOSION, TE_SMOKE,
};
use crate::decal::{coord, decal_trace, Decal};
use crate::entity::GameState;
use crate::entvars::atoi;
use crate::factory::Keys;
use crate::fire;
use crate::kind::Kind;
use crate::pathtrack::{unit, unrounded};
use crate::toggle::length_f64;
use crate::trigger::last_value;

/// The spawnflags of env_explosion.
const SF_ENVEXPLOSION_NODAMAGE: i32 = 1 << 0;
const SF_ENVEXPLOSION_REPEATABLE: i32 = 1 << 1;
const SF_ENVEXPLOSION_NOFIREBALL: i32 = 1 << 2;
const SF_ENVEXPLOSION_NOSMOKE: i32 = 1 << 3;
const SF_ENVEXPLOSION_NODECAL: i32 = 1 << 4;
const SF_ENVEXPLOSION_NOSPARKS: i32 = 1 << 5;

/// The framerate and the flags of the explosion and smoke messages.
const EXPLOSION_FRAMERATE: u8 = 15;
const SMOKE_FRAMERATE: u8 = 12;
/// Seconds from the explosion to its smoke.
const SMOKE_DELAY: f32 = 0.3;

/// The state of an env_explosion: its magnitude, and the sprite scale that Spawn derives from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EnvExplosion {
    pub(crate) magnitude: i32,
    pub(crate) sprite_scale: i32,
}

pub(crate) fn env_explosion_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let magnitude = last_value(keys, "iMagnitude").map_or(0, atoi);
    state.set_kind(ent, Kind::EnvExplosion);
    explosion_spawn(state, eng, ent, magnitude);
    true
}

/// An env_explosion is intangible and invisible, with the sprite scale
/// `(magnitude - 50) * 0.6` and at least 10.
fn explosion_spawn(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16, magnitude: i32) {
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.effects = EF_NODRAW;
        v.movetype = MOVETYPE_NONE;
    }
    let sprite_scale = ((magnitude - 50) as f32 * 0.6).max(10.0) as i32;
    state.explosions.insert(
        ent,
        EnvExplosion {
            magnitude,
            sprite_scale,
        },
    );
}

/// an env_explosion made at `center`
/// and owned by `owner`, spawned and used at once. With `do_damage` false it
/// does no damage.
#[allow(clippy::too_many_arguments)]
pub(crate) fn explosion_create(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    center: [f32; 3],
    angles: [f32; 3],
    owner: u16,
    magnitude: i32,
    do_damage: bool,
) {
    let Some(e) = eng.create_entity() else {
        return;
    };
    if let Some(v) = eng.ent_mut(e) {
        v.classname = "env_explosion".to_string();
        v.angles = angles;
        v.owner = Some(owner);
        if !do_damage {
            v.spawnflags |= SF_ENVEXPLOSION_NODAMAGE;
        }
        // CBaseEntity::Create only stores the origin, and DispatchSpawn the box around it: the
        // explosion is never linked.
        v.origin = center;
        v.absmin = center.map(|c| c - 1.0);
        v.absmax = center.map(|c| c + 1.0);
    }
    state.set_kind(e, Kind::EnvExplosion);
    explosion_spawn(state, eng, e, magnitude);
    explosion_use(state, actors, eng, e);
}

/// `end + normal * (magnitude - 24) * 0.6f`, rounded once at the end.
pub(crate) fn pull_out(end: [f32; 3], normal: [f32; 3], magnitude: f64) -> [f32; 3] {
    let size = magnitude - 24.0;
    std::array::from_fn(|i| {
        (f64::from(end[i]) + f64::from(normal[i]) * size * f64::from(0.6_f32)) as f32
    })
}

/// the original branch: the explosion is pulled off the floor it is on, then its fireball, its
/// radius damage, and its smoke think are made.
pub(crate) fn explosion_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(explosion) = state.explosions.get(&ent).copied() else {
        return;
    };
    // Invisible and intangible from now on.
    if let Some(v) = eng.ent_mut(ent) {
        v.model.clear();
        v.solid = SOLID_NOT;
    }
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let spawnflags = v.spawnflags;
    let mut origin = v.origin;

    // The trace starts 8 above the origin and goes 40 down. The x87 build takes the end from the
    // start's height before it is rounded.
    let height = f64::from(origin[2]) + 8.0;
    let tr = eng.trace_line(
        [origin[0], origin[1], height as f32],
        [origin[0], origin[1], (height - 40.0) as f32],
        IGNORE_MONSTERS,
        Some(ent),
    );
    if tr.fraction != 1.0 {
        origin = pull_out(tr.end_pos, tr.plane_normal, f64::from(explosion.magnitude));
        if let Some(v) = eng.ent_mut(ent) {
            v.origin = origin;
        }
    }

    if spawnflags & SF_ENVEXPLOSION_NODECAL == 0 {
        let scorch = if eng.random_float(0.0, 1.0) < 0.5 {
            Decal::Scorch1
        } else {
            Decal::Scorch2
        };
        decal_trace(actors.hooks, state, eng, &tr, scorch);
    }

    // The fireball: a sprite of the explosion's scale, or none without NOFIREBALL.
    let sprite_scale = if spawnflags & SF_ENVEXPLOSION_NOFIREBALL == 0 {
        explosion.sprite_scale as u8
    } else {
        0
    };
    let mut body = vec![TE_EXPLOSION];
    for c in origin {
        body.extend(coord(c));
    }
    body.extend((state.fireball_model).to_le_bytes());
    body.push(sprite_scale);
    body.push(EXPLOSION_FRAMERATE);
    body.push(0); // TE_EXPLFLAG_NONE
    eng.message(MsgDest::Pas(origin), SVC_TEMPENTITY, &body);

    if spawnflags & SF_ENVEXPLOSION_NODAMAGE == 0 {
        radius_damage(
            state,
            actors,
            eng,
            origin,
            ent,
            ent,
            explosion.magnitude as f32,
            DMG_BLAST,
        );
    }

    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + SMOKE_DELAY;
    }

    if spawnflags & SF_ENVEXPLOSION_NOSPARKS == 0 {
        let count = eng.random_long(0, 3);
        for _ in 0..count {
            crate::effects::spark_shower_create(state, eng, origin, tr.plane_normal);
        }
    }
}

/// the smoke, then the removal
/// unless the explosion is repeatable.
pub(crate) fn explosion_smoke(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(explosion) = state.explosions.get(&ent).copied() else {
        return;
    };
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let spawnflags = v.spawnflags;
    let origin = v.origin;
    if spawnflags & SF_ENVEXPLOSION_NOSMOKE == 0 {
        let mut body = vec![TE_SMOKE];
        for c in origin {
            body.extend(coord(c));
        }
        body.extend((state.smoke_model).to_le_bytes());
        body.push(explosion.sprite_scale as u8);
        body.push(SMOKE_FRAMERATE);
        eng.message(MsgDest::Pas(origin), SVC_TEMPENTITY, &body);
    }
    if spawnflags & SF_ENVEXPLOSION_REPEATABLE == 0 {
        fire::util_remove(state, eng, ent);
    }
}

/// The radius damage of an explosion or other damage at `src`. A damage above 80 is RadiusDamage, which does not look
/// for walls, with a radius of 3.5 times the damage. At 80 or less it is
/// RadiusDamage2, which does, with a random radius of 3 to 4.5 times the damage.
#[allow(clippy::too_many_arguments)]
pub(crate) fn radius_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    src: [f32; 3],
    inflictor: u16,
    attacker: u16,
    damage: f32,
    bits: i32,
) {
    if damage > 80.0 {
        radius_damage_open(
            state,
            actors,
            eng,
            src,
            inflictor,
            attacker,
            damage,
            (f64::from(damage) * 3.5) as f32,
            bits,
        );
    } else {
        let radius = (f64::from(damage) * (eng.random_float(0.5, 1.5) + 3.0)) as f32;
        radius_damage_traced(
            state, actors, eng, src, inflictor, attacker, damage, radius, bits,
        );
    }
}

/// The fields of an entity the radius damage reads.
struct Victim {
    takedamage: u8,
    waterlevel: i32,
    origin: [f32; 3],
    absmin: [f32; 3],
    absmax: [f32; 3],
    view_ofs: [f32; 3],
    center: [f32; 3],
}

fn victim(eng: &dyn EngineApi, e: u16) -> Option<Victim> {
    let v = eng.ent(e)?;
    let center = [
        (v.absmin[0] + v.absmax[0]) * 0.5,
        (v.absmin[1] + v.absmax[1]) * 0.5,
        (v.absmin[2] + v.absmax[2]) * 0.5,
    ];
    Some(Victim {
        takedamage: v.takedamage,
        waterlevel: v.waterlevel,
        origin: v.origin,
        absmin: v.absmin,
        absmax: v.absmax,
        view_ofs: v.view_ofs,
        center,
    })
}

/// Whether the radius damage skips an entity for the water at the source: a source in water spares
/// what is not in water, and the reverse.
fn skipped_for_water(v: &Victim, in_water: bool) -> bool {
    (in_water && v.waterlevel == 0) || (!in_water && v.waterlevel == 3)
}

/// `flDamage - length * falloff` with the unrounded length, rounded once where it is passed on as a
/// float.
fn adjusted_damage(damage: f32, length: f64, falloff: f32) -> f32 {
    (f64::from(damage) - length * f64::from(falloff)) as f32
}

/// CBaseEntity::BodyTarget, except for CBasePlayer's random point in the view offset and
/// CGunTarget's origin.
fn body_target(
    state: &GameState,
    actors: &Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    victim: &Victim,
) -> [f32; 3] {
    if actors.players.contains_key(&ent) {
        return crate::player::body_target(
            victim.absmin,
            victim.absmax,
            victim.view_ofs,
            eng.random_float(0.5, 1.1),
        );
    }
    if state.kind(ent) == Some(Kind::FuncGunTarget) {
        return victim.origin;
    }
    victim.center
}

/// The share of a player that `src` sees: the chest, the head, the feet and both edges, each
/// with its part. Anything else is seen whole or not at all.
fn amount_visible(actors: &Actors<'_>, eng: &mut dyn EngineApi, src: [f32; 3], ent: u16) -> f32 {
    let player = is_player(eng, actors, ent);
    let Some((origin, flags)) = eng.ent(ent).map(|v| (v.origin, v.flags)) else {
        return 0.0;
    };
    let seen = |eng: &mut dyn EngineApi, spot: [f32; 3]| {
        eng.trace_line(src, spot, IGNORE_MONSTERS, None).fraction == 1.0
    };
    if !player {
        return if seen(eng, origin) { 1.0 } else { 0.0 };
    }
    let raised = |up: f32| [origin[0], origin[1], origin[2] + up];
    let feet = if flags & FL_DUCKING != 0 {
        -14.0
    } else {
        -34.0
    };
    let mut amount = 0.0_f32;
    for (spot, part) in [(origin, 0.40), (raised(25.0), 0.20), (raised(feet), 0.20)] {
        if seen(eng, spot) {
            amount += part;
        }
    }
    // Vector2D::NormalizeInPlace of the way to the player.
    let way = [origin[0] - src[0], origin[1] - src[1]];
    let length = (f64::from(way[0]).powi(2) + f64::from(way[1]).powi(2)).sqrt();
    let dir = if length > 0.0 {
        way.map(|c| (1.0 / length * f64::from(c)) as f32)
    } else {
        [1.0, 0.0]
    };
    let edge = [-dir[1] * 13.0, dir[0] * 13.0];
    for side in [1.0, -1.0] {
        let spot = [
            origin[0] + side * edge[0],
            origin[1] + side * edge[1],
            origin[2],
        ];
        if seen(eng, spot) {
            amount += 0.10;
        }
    }
    amount
}

/// the CS branch: no line of sight, and the damage falls off linearly with the distance to the
/// victim's origin. An explosion in Condition Zero goes by what the source sees of the victim
/// and falls off with the square of the distance.
#[allow(clippy::too_many_arguments)]
fn radius_damage_open(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    src: [f32; 3],
    inflictor: u16,
    attacker: u16,
    damage: f32,
    radius: f32,
    bits: i32,
) {
    let falloff = if radius != 0.0 { damage / radius } else { 1.0 };
    let in_water = eng.point_contents(src) == CONTENTS_WATER;
    let src = [src[0], src[1], src[2] + 1.0];
    let stopped_by_walls = bits & DMG_EXPLOSION != 0
        && eng
            .cvar_get_string(CvarRef::Name("mp_hegrenade_penetration"))
            .starts_with('1');
    let mut last = None;
    // The original changes the radius, also of the search, for the rest of the blast.
    let mut radius = radius;
    while let Some(e) = eng.find_entity_in_sphere(last, src, radius) {
        last = Some(e);
        let Some(mut v) = victim(eng, e) else {
            continue;
        };
        v.center = questions::center(actors.hooks, eng, e, v.center);
        if v.takedamage == DAMAGE_NO || skipped_for_water(&v, in_water) {
            continue;
        }
        let visible =
            (bits & DMG_EXPLOSION != 0 && state.czero).then(|| amount_visible(actors, eng, src, e));
        // A func_breakable is measured to its centre (the game additions).
        let to = if eng.ent(e).is_some_and(|v| v.classname == "func_breakable") {
            v.center
        } else {
            v.origin
        };
        let length = length_f64(unrounded(src, to));
        let adjusted = match visible {
            Some(ratio) => {
                if radius == 0.0 {
                    radius = damage;
                }
                if damage == 0.0 {
                    radius = 0.0;
                }
                let short = f64::from(radius) - length;
                let square = f64::from(radius) * f64::from(radius);
                let most = f64::from(ratio) * f64::from(damage);
                (short * short * 1.25 / square * most * 1.5) as f32
            }
            None => adjusted_damage(damage, length, falloff),
        };
        // A wall between the grenade and the entity can stop the damage.
        if stopped_by_walls && visible.is_none() {
            if eng
                .trace_line(src, v.origin, IGNORE_MONSTERS, None)
                .fraction
                != 1.0
            {
                continue;
            }
            if let Some(player) = actors.players.get_mut(&e) {
                player.penetration_level = 1;
            }
        }
        // the game fixes: a player takes no hit below 1, anything else none at 0 or below.
        let own = if actors.players.contains_key(&e) {
            questions::CLASS_PLAYER
        } else {
            0
        };
        let player = questions::classify(actors.hooks, eng, e, own) == questions::CLASS_PLAYER;
        if (player && adjusted < 1.0) || adjusted <= 0.0 {
            continue;
        }
        multidamage::take_damage(state, actors, eng, e, inflictor, attacker, adjusted, bits);
    }
}

/// a victim is hit only if a trace from the
/// source to its BodyTarget reaches it. A trace that hits the victim first is a
/// TraceAttack, and the damage is then applied.
#[allow(clippy::too_many_arguments)]
fn radius_damage_traced(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    src: [f32; 3],
    inflictor: u16,
    attacker: u16,
    damage: f32,
    radius: f32,
    bits: i32,
) {
    let falloff = if radius != 0.0 { damage / radius } else { 1.0 };
    let in_water = eng.point_contents(src) == CONTENTS_WATER;
    let src = [src[0], src[1], src[2] + 1.0];
    let mut last = None;
    while let Some(e) = eng.find_entity_in_sphere(last, src, radius) {
        last = Some(e);
        let Some(mut v) = victim(eng, e) else {
            continue;
        };
        v.center = questions::center(actors.hooks, eng, e, v.center);
        if v.takedamage == DAMAGE_NO || skipped_for_water(&v, in_water) {
            continue;
        }
        let own = body_target(state, actors, eng, e, &v);
        let target = actors
            .hooks
            .body_target
            .dispatch(&mut (), eng, e, own, |_, _, _, own| own);
        let mut tr = eng.trace_line(src, target, 0, Some(inflictor));
        if !(tr.fraction == 1.0 || tr.hit == e) {
            continue;
        }
        if tr.start_solid {
            tr.end_pos = src;
            tr.fraction = 0.0;
        }
        let adjusted =
            adjusted_damage(damage, length_f64(unrounded(src, v.origin)), falloff).clamp(0.0, 75.0);
        if tr.fraction == 1.0 {
            multidamage::take_damage(state, actors, eng, e, inflictor, attacker, adjusted, bits);
        } else {
            multidamage::clear(state, eng, actors.hooks);
            trace_attack::trace_attack(
                state,
                actors,
                eng,
                e,
                &Hit {
                    attacker: inflictor,
                    damage: adjusted,
                    dir: unit(unrounded(tr.end_pos, src)),
                    tr: &tr,
                    bits,
                },
            );
            multidamage::apply(state, actors, eng, inflictor, attacker);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::actors::Actors;
    use crate::combat::multidamage::MultiDamage;
    use crate::consts::{DAMAGE_YES, DMG_BULLET};
    use crate::multiplay::Rules;
    use crate::player::Ids;
    use gs_hooks::{Status, PRIORITY_DEFAULT};

    /// A map entity that RadiusDamage2 can find and damage.
    fn traced_victim(eng: &mut crate::double::Double, ent: u16, origin: [f32; 3]) {
        let v = eng.ent_mut(ent).expect("an edict");
        v.classname = "info_target".into();
        v.takedamage = DAMAGE_YES;
        v.health = 100.0;
        v.origin = origin;
        v.absmin = origin;
        v.absmax = origin;
    }

    /// The original rounds once; two roundings give 99.735.
    #[test]
    fn an_explosion_on_a_slope_is_pulled_out_without_rounding_between() {
        let origin = pull_out([0.0, 0.0, 36.375], [0.8, 0.0, 0.6], 200.0);
        assert_eq!(origin[2].to_bits(), 99.735_01_f32.to_bits());
    }

    /// The end of the trace is 32 below the origin, and the rounding of the start 8 above it does
    /// not show in it. From the rounded start it is 0xc0b1_f1f0.
    #[test]
    fn the_end_of_the_floor_trace_comes_from_the_unrounded_height() {
        let mut state = GameState::default();
        let mut eng = crate::double::Double::new(16);
        let ent = 9;
        eng.ent_mut(ent).expect("an edict").origin = [0.0, 0.0, f32::from_bits(0x41d3_8385)];
        explosion_spawn(&mut state, &mut eng, ent, 0);
        explosion_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            ent,
        );
        let end = eng.trace_lines[0].1[2];
        assert_eq!(end.to_bits(), 0xc0b1_f1ec);
    }

    /// One of the two scorch marks is sprayed where the trace hit the floor.
    #[test]
    fn an_explosion_leaves_a_scorch_mark_on_the_floor() {
        let mut state = GameState::default();
        state.decals.0[Decal::Scorch1 as usize] = 7;
        state.decals.0[Decal::Scorch2 as usize] = 7;
        let mut eng = crate::double::Double::new(16);
        eng.walls.push(([-99.0, -99.0, -50.0], [99.0, 99.0, 0.0]));
        explosion_create(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            [0.0, 0.0, 10.0],
            [0.0; 3],
            0,
            100,
            false,
        );
        let (to, kind, body) = &eng.sent[0];
        assert_eq!((*to, *kind), (MsgDest::Broadcast, SVC_TEMPENTITY));
        // TE_WORLDDECAL, a place of three shorts, the decal.
        assert_eq!((body[0], body[7]), (116, 7));
    }

    #[test]
    fn the_sprite_scale_is_at_least_ten() {
        let mut state = GameState::default();
        let mut eng = crate::double::Double::new(16);
        explosion_spawn(&mut state, &mut eng, 9, 50);
        assert_eq!(state.explosions[&9].sprite_scale, 10);
        explosion_spawn(&mut state, &mut eng, 9, 150);
        assert_eq!(state.explosions[&9].sprite_scale, 60);
    }

    /// In Condition Zero an explosion's damage goes by what the source sees of the player: with the
    /// lines to the head and the right edge blocked, 0.7 of (350-100)^2 * 1.25 / 350^2 * 100 * 1.5.
    #[test]
    fn a_blast_in_czero_counts_how_much_of_the_player_it_sees() {
        let mut state = GameState::default();
        state.czero = true;
        let mut eng = crate::double::Double::new(16);
        let v = eng.ent_mut(1).expect("an edict");
        v.classname = "player".into();
        v.flags |= crate::consts::FL_CLIENT;
        v.takedamage = DAMAGE_YES;
        v.origin = [100.0, 0.0, 1.0];
        for end in [[100.0, 0.0, 26.0], [100.0, 13.0, 1.0]] {
            eng.trace_blocks.push(crate::double::TraceBlock {
                end: Some(end),
                fraction: 0.5,
                ..Default::default()
            });
        }
        let mut tables = crate::actors::Tables::with_players(&[1]);
        let taken = Arc::new(Mutex::new(Vec::new()));
        let seen = taken.clone();
        tables
            .hooks
            .take_damage
            .on_pre(PRIORITY_DEFAULT, move |_, _, a| {
                seen.lock().expect("the log").push(a.damage);
                Status::Supercede(false)
            });

        radius_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            [0.0; 3],
            0,
            0,
            100.0,
            crate::consts::DMG_EXPLOSION,
        );

        assert_eq!(
            eng.trace_lines.iter().map(|t| t.1).collect::<Vec<_>>(),
            [
                [100.0, 0.0, 1.0],
                [100.0, 0.0, 26.0],
                [100.0, 0.0, -33.0],
                [100.0, 13.0, 1.0],
                [100.0, -13.0, 1.0],
            ]
        );
        let ratio = 0.4_f32 + 0.2 + 0.1;
        let want =
            (250.0 * 250.0 * 1.25 / (350.0 * 350.0) * (f64::from(ratio) * 100.0) * 1.5) as f32;
        assert_eq!(*taken.lock().expect("the log"), [want]);
    }

    /// RadiusDamage measures a func_breakable to its centre (the game additions), so a blast at the
    /// centre of a brush whose origin is the world origin hurts it.
    #[test]
    fn the_open_radius_damage_measures_a_breakable_to_its_centre() {
        let mut state = GameState::default();
        let mut eng = crate::double::Double::new(16);
        eng.ent_mut(9).expect("an edict").classname = "func_breakable".into();
        let keys: Vec<(String, String)> = vec![("material".into(), "1".into())];
        crate::breakable::func_breakable_spawn(&mut state, &mut eng, 9, &keys);
        let set = |eng: &mut crate::double::Double, origin: [f32; 3]| {
            let v = eng.ent_mut(9).expect("an edict");
            v.origin = origin;
            v.absmin = [480.0, -20.0, -20.0];
            v.absmax = [520.0, 20.0, 20.0];
            v.health = 1000.0;
        };
        set(&mut eng, [0.0; 3]);
        radius_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            [500.0, 0.0, 0.0],
            0,
            0,
            100.0,
            0,
        );
        assert!(eng.ent(9).is_some_and(|v| v.health < 1000.0));
        set(&mut eng, [500.0, 0.0, 0.0]);
        radius_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            [500.0, 0.0, 0.0],
            0,
            0,
            100.0,
            0,
        );
        assert!(eng.ent(9).is_some_and(|v| v.health < 1000.0));
    }

    /// The bomb's blast on a player in a de_dust2 trace: the original keeps the root of Length
    /// unrounded, so the damage is 0x42f5492a, where an all-f32 sum gives 0x42f5492c.
    #[test]
    fn the_open_radius_damage_keeps_the_length_unrounded() {
        let src = [0x449a_2f42, 0x4520_0080, 0x430e_a19a].map(f32::from_bits);
        let origin = [0x44ad_a5a1, 0x449c_9a92, 0x4210_2000].map(f32::from_bits);
        let damage = adjusted_damage(500.0, length_f64(unrounded(src, origin)), 500.0 / 1750.0);
        assert_eq!(damage.to_bits(), 0x42f5_492a);
        // A second player: here the sum of squares must be rounded to float first.
        let origin = [0x4391_5b37, 0x44c9_7462, 0x4250_2000].map(f32::from_bits);
        let damage = adjusted_damage(500.0, length_f64(unrounded(src, origin)), 500.0 / 1750.0);
        assert_eq!(damage.to_bits(), 0x42ea_19f5);
    }

    /// RadiusDamage2 clamps its adjusted damage at 75, not 100. A victim at the raised source point
    /// would otherwise take the full 80.
    #[test]
    fn a_small_blast_caps_damage_at_seventy_five() {
        let mut state = GameState::default();
        let mut eng = crate::double::Double::new(16);
        traced_victim(&mut eng, 9, [0.0, 0.0, 1.0]);

        radius_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            [0.0; 3],
            0,
            0,
            80.0,
            DMG_BLAST,
        );

        assert_eq!(eng.ent(9).expect("the victim").health, 25.0);
    }

    /// RadiusDamage2 traces from the raised source before it hurts a target. A wall on that trace
    /// leaves the target completely untouched.
    #[test]
    fn a_small_blast_does_not_pass_through_a_wall() {
        let mut state = GameState::default();
        let mut eng = crate::double::Double::new(16);
        traced_victim(&mut eng, 9, [100.0, 0.0, 0.0]);
        eng.walls.push(([40.0, -20.0, -20.0], [60.0, 20.0, 20.0]));

        radius_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            [0.0; 3],
            2,
            3,
            40.0,
            DMG_BLAST,
        );

        assert_eq!(eng.ent(9).expect("the target").health, 100.0);
    }

    /// The source rises one unit before both its trace and the distance used for falloff. A target
    /// ten units along the floor is therefore sqrt(101) away.
    #[test]
    fn a_small_blast_measures_distance_from_its_raised_source() {
        let mut state = GameState::default();
        let mut eng = crate::double::Double::new(16);
        traced_victim(&mut eng, 9, [10.0, 0.0, 0.0]);
        let raised = [0.0, 0.0, 1.0];
        let mut reference = crate::double::Double::new(16);
        let radius = (40.0 * (reference.random_float(0.5, 1.5) + 3.0)) as f32;
        let expected = 100.0
            - adjusted_damage(
                40.0,
                length_f64(unrounded(raised, [10.0, 0.0, 0.0])),
                40.0 / radius,
            );

        radius_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            [0.0; 3],
            2,
            3,
            40.0,
            DMG_BLAST,
        );

        assert_eq!(eng.ent(9).expect("the target").health, expected);
    }

    /// A start-solid trace is rewritten to fraction zero and its end becomes the raised blast
    /// source before TraceAttack. With fraction one, omitting that rewrite would take the
    /// direct-damage branch instead; with the old end, the hook would see a nonzero direction.
    #[test]
    fn a_small_blast_resets_a_start_solid_trace_to_its_source() {
        let mut state = GameState::default();
        let mut eng = crate::double::Double::new(16);
        traced_victim(&mut eng, 9, [100.0, 0.0, 0.0]);
        eng.trace_results.push(gs_hooks::surface::TraceResult {
            hit: 9,
            fraction: 1.0,
            end_pos: [40.0, 20.0, 10.0],
            start_solid: true,
            ..gs_hooks::surface::TraceResult::default()
        });
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut hooks = gs_hooks::CombatHooks::default();
        let record = seen.clone();
        hooks
            .trace_attack
            .on_pre(PRIORITY_DEFAULT, move |_cx, _eng, args| {
                record.lock().expect("trace record").push(args.dir);
                Status::Ignored
            });
        let mut players = BTreeMap::new();
        let mut rules = Rules::default();
        let ids = Ids::default();
        let mut actors = Actors {
            players: &mut players,
            rules: &mut rules,
            ids: &ids,
            hooks: &hooks,
        };

        radius_damage(
            &mut state,
            &mut actors,
            &mut eng,
            [0.0; 3],
            2,
            3,
            40.0,
            DMG_BLAST,
        );

        assert_eq!(*seen.lock().expect("trace record"), vec![[0.0, 0.0, 1.0]]);
    }

    /// RadiusDamage2 passes the direction from the trace's end, and passes its inflictor as the
    /// TraceAttack attacker; ApplyMultiDamage then keeps inflictor and attacker in that order.
    /// BodyTarget is deliberately far away from the trace end.
    #[test]
    fn a_small_blast_uses_the_trace_end_direction_and_preserves_damage_identities() {
        let mut state = GameState::default();
        let mut eng = crate::double::Double::new(16);
        traced_victim(&mut eng, 9, [100.0, 0.0, 0.0]);
        eng.trace_results.push(gs_hooks::surface::TraceResult {
            hit: 9,
            fraction: 0.5,
            end_pos: [0.0, 3.0, 5.0],
            ..gs_hooks::surface::TraceResult::default()
        });
        let trace_seen = Arc::new(Mutex::new(Vec::new()));
        let damage_seen = Arc::new(Mutex::new(Vec::new()));
        let mut hooks = gs_hooks::CombatHooks::default();
        let trace_record = trace_seen.clone();
        hooks
            .trace_attack
            .on_pre(PRIORITY_DEFAULT, move |_cx, _eng, args| {
                trace_record
                    .lock()
                    .expect("trace record")
                    .push((args.attacker, args.dir));
                Status::Ignored
            });
        let damage_record = damage_seen.clone();
        hooks
            .take_damage
            .on_pre(PRIORITY_DEFAULT, move |_cx, _eng, args| {
                damage_record
                    .lock()
                    .expect("damage record")
                    .push((args.inflictor, args.attacker));
                Status::Ignored
            });
        let mut players = BTreeMap::new();
        let mut rules = Rules::default();
        let ids = Ids::default();
        let mut actors = Actors {
            players: &mut players,
            rules: &mut rules,
            ids: &ids,
            hooks: &hooks,
        };

        radius_damage(
            &mut state,
            &mut actors,
            &mut eng,
            [0.0; 3],
            2,
            3,
            40.0,
            DMG_BLAST,
        );

        assert_eq!(
            *trace_seen.lock().expect("trace record"),
            vec![(2, [0.0, 0.6, 0.8])],
            "the end [0, 3, 5] is measured from the raised source [0, 0, 1]"
        );
        assert_eq!(
            *damage_seen.lock().expect("damage record"),
            vec![(2, 3)],
            "ApplyMultiDamage does not swap the two entities"
        );
    }

    /// RadiusDamage2 clears the global damage accumulator before a TraceAttack. Otherwise the first
    /// AddMultiDamage applies a prior shot to its stale victim.
    #[test]
    fn a_small_blast_clears_a_previous_multidamage_queue() {
        let mut state = GameState::default();
        let mut eng = crate::double::Double::new(16);
        traced_victim(&mut eng, 8, [10_000.0, 0.0, 0.0]);
        traced_victim(&mut eng, 9, [100.0, 0.0, 0.0]);
        state.multi_damage = MultiDamage {
            entity: Some(8),
            amount: 40.0,
            bits: DMG_BULLET,
        };
        eng.trace_results.push(gs_hooks::surface::TraceResult {
            hit: 9,
            fraction: 0.5,
            ..gs_hooks::surface::TraceResult::default()
        });

        radius_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            [0.0; 3],
            2,
            3,
            40.0,
            DMG_BLAST,
        );

        assert_eq!(eng.ent(8).expect("the stale victim").health, 100.0);
    }

    /// RadiusDamage2 asks a player for BodyTarget before tracing, then sends that trace through
    /// CBasePlayer::TraceAttack. The random body point is above the box centre and a head hit gets
    /// the player's fourfold damage.
    #[test]
    fn a_small_blast_uses_a_players_random_body_target_and_trace_attack() {
        let mut state = GameState::default();
        let mut eng = crate::double::Double::new(16);
        let player = 1;
        let v = eng.ent_mut(player).expect("a player edict");
        v.classname = "player".into();
        v.takedamage = crate::consts::DAMAGE_YES;
        v.health = 100.0;
        v.origin = [10.0, 0.0, 0.0];
        v.absmin = [8.0, -2.0, -2.0];
        v.absmax = [12.0, 2.0, 2.0];
        v.view_ofs = [0.0, 0.0, 20.0];
        eng.trace_blocks.push(crate::double::TraceBlock {
            hit: player,
            fraction: 0.5,
            hitgroup: crate::combat::trace_attack::HITGROUP_HEAD,
            ..crate::double::TraceBlock::default()
        });

        let mut reference = crate::double::Double::new(16);
        let _radius = reference.random_float(0.5, 1.5);
        let body_random = reference.random_float(0.5, 1.1);
        let expected = crate::player::body_target(
            [8.0, -2.0, -2.0],
            [12.0, 2.0, 2.0],
            [0.0, 0.0, 20.0],
            body_random,
        );

        radius_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[player]).actors(),
            &mut eng,
            [0.0; 3],
            0,
            0,
            20.0,
            DMG_BLAST,
        );

        assert_eq!(eng.trace_lines[0].1, expected);
        assert!(eng.ent(player).is_some_and(|v| v.health < 50.0));
    }

    #[test]
    fn k1_body_target_is_the_point_a_blast_aims_at() {
        let mut state = GameState::default();
        let mut eng = crate::double::Double::new(16);
        let v = eng.ent_mut(1).expect("a player edict");
        v.classname = "player".into();
        v.takedamage = crate::consts::DAMAGE_YES;
        v.health = 100.0;
        let mut tables = crate::actors::Tables::with_players(&[1]);
        tables
            .hooks
            .body_target
            .on_pre(gs_hooks::PRIORITY_DEFAULT, |_, _, _| {
                gs_hooks::Status::Supercede([1.0, 2.0, 3.0])
            });
        radius_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            [0.0; 3],
            0,
            0,
            20.0,
            DMG_BLAST,
        );
        assert_eq!(eng.trace_lines[0].1, [1.0, 2.0, 3.0]);
    }

    /// CGunTarget overrides BodyTarget with its origin and inherits CBaseMonster::TraceAttack, so a
    /// head hit gets its threefold damage.
    #[test]
    fn a_small_blast_uses_a_gun_targets_origin_and_monster_trace_attack() {
        let mut state = GameState::default();
        let mut eng = crate::double::Double::new(16);
        let target = 9;
        eng.ent_mut(target).expect("a gun target edict").classname = "func_guntarget".into();
        assert!(crate::functrain::func_guntarget_spawn(
            &mut state,
            &mut eng,
            target,
            &Vec::new(),
        ));
        let v = eng.ent_mut(target).expect("a gun target edict");
        v.takedamage = crate::consts::DAMAGE_YES;
        v.health = 100.0;
        v.origin = [10.0, 0.0, 0.0];
        v.absmin = [55.0, -5.0, -5.0];
        v.absmax = [65.0, 5.0, 5.0];
        eng.trace_blocks.push(crate::double::TraceBlock {
            hit: target,
            fraction: 0.5,
            hitgroup: crate::combat::trace_attack::HITGROUP_HEAD,
            ..crate::double::TraceBlock::default()
        });

        radius_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            [0.0; 3],
            0,
            0,
            20.0,
            DMG_BLAST,
        );

        assert_eq!(eng.trace_lines[0].1, [10.0, 0.0, 0.0]);
        assert!(eng.ent(target).is_some_and(|v| v.health < 60.0));
    }
}
