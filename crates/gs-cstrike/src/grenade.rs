//! The thrown grenade (CGrenade): the entity a grenade weapon throws. It bounces, tumbles until its
//! fuse runs out, then explodes. The HE grenade leaves a fireball and a smoke puff, the flashbang
//! blinds and leaves a puff, and the smoke grenade lays a cloud of smoke for a while. Each has its
//! own think; the touch, the sound and the fuse are shared.

use crate::weapons::WeaponId;
use gs_hooks::surface::{EngineApi, EntField, EntVars, EventArgs, MsgDest, TraceResult};

use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::combat::flash;
use crate::consts::{
    ATTN_NORM, CHAN_VOICE, CHAN_WEAPON, CONTENTS_WATER, DAMAGE_NO, DMG_BLAST, DMG_EXPLOSION,
    EF_NODRAW, FEV_RELIABLE, FL_ONGROUND, IGNORE_MONSTERS, MOVETYPE_BOUNCE, PITCH_NORM,
    RENDER_NORMAL, SOLID_BBOX, SOLID_NOT, SVC_TEMPENTITY, TE_EXPLOSION, TE_SMOKE, VOL_NORM,
};
use crate::decal::{coord, decal_trace, Decal};
use crate::entity::GameState;
use crate::explode;
use crate::fire::util_remove;
use crate::gib::in_world;
use crate::kind::Kind;
use crate::pathtrack::unrounded;
use crate::player::anim::{studio_frame_advance, Anim};
use crate::toggle::length_f64;

/// TE_EXPLFLAG_NONE, the flags byte of TE_EXPLOSION (te_flags, the engine's temp entity list):
/// no sprite flags.
const TE_EXPLFLAG_NONE: u8 = 0;
/// The damage of a new grenade, which ShootTimed2 sets after Spawn sets 30.
const HE_DAMAGE: f32 = 100.0;
/// The damage of a flashbang and a smoke grenade.
const FLASH_DAMAGE: f32 = 35.0;
/// The damage of a new grenade, which Spawn sets.
const SPAWN_DAMAGE: f32 = 30.0;
/// The damage a flashbang is given to the RadiusFlash, which Explode passes.
const RADIUS_FLASH_DAMAGE: f32 = 4.0;
/// The fuse, in damage, under which a grenade's tumble detonates rather than explodes.
const DETONATE_MAX_DAMAGE: f32 = 40.0;
/// The gravity and friction of the thrown HE grenade.
const HE_GRAVITY: f32 = 0.55;
const HE_FRICTION: f32 = 0.7;
/// The gravity and friction of a thrown flashbang and smoke grenade.
const FLASH_GRAVITY: f32 = 0.5;
const FLASH_FRICTION: f32 = 0.8;
/// The framerate of a thrown grenade.
const GRENADE_FRAMERATE: f32 = 1.0;
/// The puffs a smoke grenade lays past its first (`m_SGSmoke <= 20`).
const SG_LAST_PUFF: i32 = 20;
/// The count of the smoke grenade's puffs in one cloud (iMaxSmokePuffs).
const SG_MAX_PUFFS: f64 = 100.0;
const TE_BUBBLES: u8 = 113;

/// The think a grenade runs next. Tumble is TumbleThink, Detonate and Detonate3 explode the
/// flashbang and the HE, and Smoke and Smoke3 are the puffs that follow them. SgTumble is the
/// smoke grenade's TumbleThink, SgDetonate lays its cloud and SgSmoke puts out its puffs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GrenadeThink {
    Tumble,
    Detonate,
    Detonate3,
    Smoke,
    Smoke3,
    SgTumble,
    SgDetonate,
    SgSmoke,
    C4Think,
    Detonate2,
    Smoke2,
}

/// The fields of a thrown grenade that its touch and think read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Grenade {
    /// m_iBounceCount: how many times it has bounced in the air.
    pub(crate) bounce_count: i32,
    /// m_usEvent, the event the throw is given. The HE never plays it, and the smoke grenade plays
    /// it for its cloud. The flashbang is thrown with none (0).
    pub(crate) usevent: u16,
    /// The think the grenade runs next.
    pub(crate) think: GrenadeThink,
    /// m_bLightSmoke: set when a grenade is near the cloud's detonation, which makes the cloud
    /// light (SG_Detonate).
    pub(crate) light_smoke: bool,
    /// m_vSmokeDetonate: where the cloud was detonated.
    pub(crate) smoke_detonate: [f32; 3],
    /// m_SGSmoke: the puffs the cloud has put out so far.
    pub(crate) smoke_puffs: i32,
    /// m_angle: the angle the puffs' spread turns through, in degrees.
    pub(crate) smoke_angle: i32,
    /// m_iTeam: the thrower's team index. The blast's friendly-fire check reads it.
    pub(crate) team: u8,
    /// The C4 fields of a planted bomb (bomb.rs); None for a grenade.
    pub(crate) c4: Option<crate::bomb::C4>,
}

/// Replaces the grenade's think, which is `SetThink` on the entity.
pub(crate) fn set_think(state: &mut GameState, ent: u16, think: GrenadeThink) {
    if let Some(g) = state.grenades.get_mut(&ent) {
        g.think = think;
    }
}

/// The entity the grenade is: the bounce movetype, the class name, the box, and the first model
/// (grenade.mdl, which the throw replaces). Its damage is 30 until the throw sets its own.
pub(crate) fn spawn(state: &mut GameState, eng: &mut dyn EngineApi, usevent: u16) -> Option<u16> {
    let e = eng.create_entity()?;
    if let Some(v) = eng.ent_mut(e) {
        v.movetype = MOVETYPE_BOUNCE;
        v.classname = "grenade".to_string();
        v.solid = SOLID_BBOX;
        v.dmg = SPAWN_DAMAGE;
    }
    eng.set_model(e, "models/grenade.mdl");
    eng.set_size(e, [0.0; 3], [0.0; 3]);
    add_row(state, e, usevent, GrenadeThink::Tumble, None);
    Some(e)
}

/// The kind and the fields of a new grenade.
pub(crate) fn add_row(
    state: &mut GameState,
    ent: u16,
    usevent: u16,
    think: GrenadeThink,
    c4: Option<crate::bomb::C4>,
) {
    state.set_kind(ent, Kind::Grenade);
    state.grenades.insert(
        ent,
        Grenade {
            bounce_count: 0,
            usevent,
            think,
            light_smoke: false,
            smoke_detonate: [0.0; 3],
            smoke_puffs: 0,
            smoke_angle: 0,
            team: 0,
            c4,
        },
    );
}

/// The fields in which a thrown grenade's kind differs: its think, its gravity and friction,
/// its damage, its model, and the event it is thrown with.
struct Throw {
    think: GrenadeThink,
    gravity: f32,
    friction: f32,
    damage: f32,
    model: &'static str,
    usevent: u16,
    /// A throw of under a tenth of a second does not fly (ShootTimed and ShootSmokeGrenade).
    stops_without_time: bool,
}

/// The body that ShootTimed, ShootTimed2 and ShootSmokeGrenade share: the grenade leaves `start` at
/// `velocity`, takes the owner's angles and is owned by it, bounces on BounceTouch, and tumbles
/// until its fuse of `time` seconds runs out. The sequence is drawn from RANDOM_LONG(3, 6).
fn launch(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    owner: u16,
    start: [f32; 3],
    velocity: [f32; 3],
    time: f32,
    throw: Throw,
) -> Option<u16> {
    let e = spawn(state, eng, throw.usevent)?;
    let now = eng.time();
    eng.set_origin(e, start);
    let angles = eng.ent(owner).map_or([0.0; 3], |v| v.angles);
    if let Some(v) = eng.ent_mut(e) {
        v.velocity = velocity;
        v.angles = angles;
        v.owner = Some(owner);
    }
    set_think(state, e, throw.think);
    // pev->dmgtime: the time the fuse runs out.
    if let Some(v) = eng.ent_mut(e) {
        v.dmgtime = now + time;
        v.nextthink = now + 0.1;
        // ShootTimed and ShootSmokeGrenade stop a grenade of almost no time where it is.
        if throw.stops_without_time && time < 0.1 {
            v.nextthink = now;
            v.velocity = [0.0; 3];
        }
    }
    let sequence = eng.random_long(3, 6);
    if let Some(v) = eng.ent_mut(e) {
        v.sequence = sequence;
        v.framerate = GRENADE_FRAMERATE;
        v.gravity = throw.gravity;
        v.friction = throw.friction;
        v.dmg = throw.damage;
    }
    eng.set_model(e, throw.model);
    Some(e)
}

/// A thrown HE grenade: the fuse is 100 damage, so it tumbles into Detonate3 (TumbleThink). Only
/// this throw keeps the team (m_iTeam), for the blast's friendly-fire check.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shoot_timed2(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    owner: u16,
    start: [f32; 3],
    velocity: [f32; 3],
    time: f32,
    usevent: u16,
    team: u8,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    hooks.throw_he_grenade.dispatch(
        &mut (),
        eng,
        owner,
        start,
        velocity,
        time,
        i32::from(team),
        usevent,
        |_, eng, owner, start, velocity, time, team, usevent| {
            shoot_timed2_port(
                state,
                eng,
                owner,
                start,
                velocity,
                time,
                usevent,
                team.clamp(0, 255) as u8,
            )
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn shoot_timed2_port(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    owner: u16,
    start: [f32; 3],
    velocity: [f32; 3],
    time: f32,
    usevent: u16,
    team: u8,
) -> Option<u16> {
    let e = launch(
        state,
        eng,
        owner,
        start,
        velocity,
        time,
        Throw {
            think: GrenadeThink::Tumble,
            gravity: HE_GRAVITY,
            friction: HE_FRICTION,
            damage: HE_DAMAGE,
            model: "models/w_hegrenade.mdl",
            usevent,
            stops_without_time: false,
        },
    );
    if let Some(g) = e.and_then(|e| state.grenades.get_mut(&e)) {
        g.team = team;
    }
    e
}

/// A thrown flashbang. Its fuse is 35 damage, so it tumbles into Detonate, and it is thrown with
/// no event.
pub(crate) fn shoot_timed(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    owner: u16,
    start: [f32; 3],
    velocity: [f32; 3],
    time: f32,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    hooks.throw_flashbang.dispatch(
        &mut (),
        eng,
        owner,
        start,
        velocity,
        time,
        |_, eng, owner, start, velocity, time| {
            shoot_timed_port(state, eng, owner, start, velocity, time)
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn shoot_timed_port(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    owner: u16,
    start: [f32; 3],
    velocity: [f32; 3],
    time: f32,
) -> Option<u16> {
    launch(
        state,
        eng,
        owner,
        start,
        velocity,
        time,
        Throw {
            think: GrenadeThink::Tumble,
            gravity: FLASH_GRAVITY,
            friction: FLASH_FRICTION,
            damage: FLASH_DAMAGE,
            model: "models/w_flashbang.mdl",
            usevent: 0,
            stops_without_time: true,
        },
    )
}

/// A thrown smoke grenade: its fuse runs in SG_TumbleThink, and it is thrown with the smoke's
/// event, which its cloud plays.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shoot_smoke(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    owner: u16,
    start: [f32; 3],
    velocity: [f32; 3],
    time: f32,
    usevent: u16,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    hooks.throw_smoke_grenade.dispatch(
        &mut (),
        eng,
        owner,
        start,
        velocity,
        time,
        usevent,
        |_, eng, owner, start, velocity, time, usevent| {
            shoot_smoke_port(state, eng, owner, start, velocity, time, usevent)
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn shoot_smoke_port(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    owner: u16,
    start: [f32; 3],
    velocity: [f32; 3],
    time: f32,
    usevent: u16,
) -> Option<u16> {
    launch(
        state,
        eng,
        owner,
        start,
        velocity,
        time,
        Throw {
            think: GrenadeThink::SgTumble,
            gravity: FLASH_GRAVITY,
            friction: FLASH_FRICTION,
            damage: FLASH_DAMAGE,
            model: "models/w_smokegrenade.mdl",
            usevent,
            stops_without_time: true,
        },
    )
}

/// The throw of the grenade the weapon `item` is, with the player's `team`. An item that is no
/// grenade throws nothing.
#[allow(clippy::too_many_arguments)]
pub(crate) fn throw_grenade(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    player: u16,
    item: u16,
    src: [f32; 3],
    velocity: [f32; 3],
    time: f32,
    usevent: u16,
    team: u8,
) -> Option<u16> {
    hooks.throw_grenade.dispatch(
        &mut (),
        eng,
        player,
        item,
        src,
        velocity,
        time,
        usevent,
        |_, eng, player, item, src, velocity, time, usevent| match state
            .weapons
            .get(item)
            .map(|w| w.id)
        {
            Some(WeaponId::HeGrenade) => shoot_timed2(
                state, eng, player, src, velocity, time, usevent, team, hooks,
            ),
            Some(WeaponId::Flashbang) => {
                shoot_timed(state, eng, player, src, velocity, time, hooks)
            }
            Some(WeaponId::SmokeGrenade) => {
                shoot_smoke(state, eng, player, src, velocity, time, usevent, hooks)
            }
            _ => None,
        },
    )
}

/// The think of a grenade, by the phase it is in (the think field of CGrenade).
pub(crate) fn grenade_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(grenade) = state.grenades.get(&ent).copied() else {
        return;
    };
    match grenade.think {
        GrenadeThink::Tumble => tumble_think(actors.hooks, state, eng, ent),
        GrenadeThink::Detonate => detonate(state, actors, eng, ent),
        GrenadeThink::Detonate3 => detonate3(state, actors, eng, ent),
        GrenadeThink::Smoke => flash_smoke(state, eng, ent),
        GrenadeThink::Smoke3 => smoke3(state, eng, ent),
        GrenadeThink::SgTumble => sg_tumble(actors.hooks, state, eng, ent),
        GrenadeThink::SgDetonate => sg_detonate(state, actors, eng, ent),
        GrenadeThink::SgSmoke => sg_smoke(state, eng, ent),
        GrenadeThink::C4Think => crate::bomb::c4_think(state, actors, eng, ent),
        GrenadeThink::Detonate2 => crate::bomb::detonate2(state, actors, eng, ent),
        GrenadeThink::Smoke2 => crate::bomb::smoke2(state, eng, ent),
    }
}

/// A grenade outside the world is removed. Otherwise it looks again in a tenth of a second, and
/// once its fuse is out it is set to explode: a grenade of 40 damage or less to Detonate (the
/// flashbang), and the rest to Detonate3 (the HE). In water it slows and its framerate drops.
fn tumble_think(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    limit_speed(eng, ent);
    let max_speed = crate::gib::sv_maxvelocity(eng);
    if !in_world(hooks, eng, ent, max_speed) {
        util_remove(state, eng, ent);
        return;
    }
    let now = eng.time();
    // A grenade never runs ResetSequenceInfo, so its m_flFrameRate is 0 and its loop flag false:
    // StudioFrameAdvance moves only the animation clock.
    studio_frame_advance(eng, &mut Anim::default(), ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + 0.1;
    }
    if !state.grenades.contains_key(&ent) {
        return;
    }
    if eng.ent(ent).is_some_and(|v| v.dmgtime <= now) {
        let damage = eng.ent(ent).map_or(0.0, |v| v.dmg);
        let next = if damage <= DETONATE_MAX_DAMAGE {
            GrenadeThink::Detonate
        } else {
            GrenadeThink::Detonate3
        };
        set_think(state, ent, next);
    }
    if let Some(v) = eng.ent_mut(ent) {
        if v.waterlevel != 0 {
            v.velocity = scale(v.velocity, 0.5);
            v.framerate = 0.2;
        }
    }
}

/// The smoke grenade's tumble. A grenade outside the world is removed. On the ground it slides
/// to 95 percent of its speed, and it looks again in a tenth of a second. Once its fuse is out
/// and it is on the ground, it lays its cloud (SG_Detonate). In water it slows as the HE does.
fn sg_tumble(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    limit_speed(eng, ent);
    let max_speed = crate::gib::sv_maxvelocity(eng);
    if !in_world(hooks, eng, ent, max_speed) {
        util_remove(state, eng, ent);
        return;
    }
    let now = eng.time();
    let on_ground = eng.ent(ent).is_some_and(|v| v.flags & FL_ONGROUND != 0);
    if on_ground {
        if let Some(v) = eng.ent_mut(ent) {
            v.velocity = scale(v.velocity, 0.95);
        }
    }
    // StudioFrameAdvance, as in tumble_think.
    studio_frame_advance(eng, &mut Anim::default(), ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + 0.1;
    }
    if !state.grenades.contains_key(&ent) {
        return;
    }
    if eng.ent(ent).is_some_and(|v| v.dmgtime <= now) && on_ground {
        set_think(state, ent, GrenadeThink::SgDetonate);
    }
    if let Some(v) = eng.ent_mut(ent) {
        if v.waterlevel != 0 {
            v.velocity = scale(v.velocity, 0.5);
            v.framerate = 0.2;
        }
    }
}

/// The speed cap of the tumbles: a grenade faster than sv_maxvelocity is slowed to it along its
/// way. The engine registers sv_maxvelocity at 2000. The original game build keeps the squares, the
/// root and `v * (1 / len) * max` in x87 registers and rounds once at each store
/// (CGrenade::TumbleThink and SG_TumbleThink in cs.so).
fn limit_speed(eng: &mut dyn EngineApi, ent: u16) {
    let max = crate::gib::sv_maxvelocity(eng);
    if let Some(v) = eng.ent_mut(ent) {
        cap_speed(v, max);
    }
}

/// `pev->velocity = pev->velocity.Normalize * max` when the speed is over `max`, as the original
/// game build computes it in x87 registers: the squares, the root and `v * (1 / len) * max` are
/// rounded once at the store. C4Think's cap is the same code.
pub(crate) fn cap_speed(v: &mut EntVars, max: f32) {
    let max = f64::from(max);
    let d = v.velocity.map(f64::from);
    let len_sq = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
    if len_sq > max * max {
        let inv = 1.0 / len_sq.sqrt();
        v.velocity = d.map(|c| (c * inv * max) as f32);
    }
}

/// `v * k` for each axis, in float.
fn scale(v: [f32; 3], k: f32) -> [f32; 3] {
    [v[0] * k, v[1] * k, v[2] * k]
}

/// The owner is never hit. A broken-looking breakable sends the grenade back. Otherwise it is
/// damped on the ground, or it bounces with a sound, counted up to ten bounces when it is
/// stopped. On the ground the sequence is 1, with no draw.
pub(crate) fn bounce_touch(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16, other: u16) {
    // C4Touch is empty: a planted bomb does nothing on touch.
    if state.grenades.get(&ent).is_some_and(|g| g.c4.is_some()) {
        return;
    }
    let Some(grenade) = state.grenades.get(&ent).copied() else {
        return;
    };
    if eng.ent(ent).and_then(|v| v.owner) == Some(other) {
        return;
    }
    let breakable = eng
        .ent(other)
        .is_some_and(|v| v.classname == "func_breakable" && v.rendermode != RENDER_NORMAL);
    if breakable {
        if let Some(v) = eng.ent_mut(ent) {
            v.velocity = scale(v.velocity, -2.0);
        }
        return;
    }
    let on_ground = eng.ent(ent).is_some_and(|v| v.flags & FL_ONGROUND != 0);
    // The speed the framerate is taken from. The original game build squares the damped velocity
    // before its store rounds it, and keeps the sum, the root and the division in x87 registers
    // until the framerate store (CGrenade::BounceTouch in cs.so).
    let mut speed_of = None;
    if on_ground {
        if let Some(v) = eng.ent_mut(ent) {
            let damped = v.velocity.map(|c| f64::from(c) * f64::from(0.8_f32));
            v.velocity = damped.map(|c| c as f32);
            v.sequence = 1;
            speed_of = Some(damped);
        }
    } else {
        if grenade.bounce_count < 5 {
            bounce_sound(eng, ent);
        }
        if grenade.bounce_count >= 10 {
            if let Some(v) = eng.ent_mut(ent) {
                v.groundentity = Some(0);
                v.flags |= FL_ONGROUND;
                v.velocity = [0.0; 3];
            }
        }
        if let Some(g) = state.grenades.get_mut(&ent) {
            g.bounce_count += 1;
        }
    }
    if let Some(v) = eng.ent_mut(ent) {
        let d = speed_of.unwrap_or(v.velocity.map(f64::from));
        let framerate = length_f64(d) / 200.0;
        v.framerate = if framerate > 1.0 {
            1.0
        } else if framerate < 0.5 {
            0.0
        } else {
            framerate as f32
        };
    }
}

/// A grenade over 50 damage (the HE's 100) plays he_bounce, which draws nothing. A lesser one
/// (the flashbang's and the smoke's 35) picks one of three hits with RANDOM_LONG(0, 2).
fn bounce_sound(eng: &mut dyn EngineApi, ent: u16) {
    let damage = eng.ent(ent).map_or(0.0, |v| v.dmg);
    if damage > 50.0 {
        eng.emit_sound(
            ent,
            CHAN_VOICE,
            "weapons/he_bounce-1.wav",
            0.25,
            ATTN_NORM,
            0,
            PITCH_NORM,
        );
        return;
    }
    let sample = match eng.random_long(0, 2) {
        0 => "weapons/grenade_hit1.wav",
        1 => "weapons/grenade_hit2.wav",
        _ => "weapons/grenade_hit3.wav",
    };
    eng.emit_sound(ent, CHAN_VOICE, sample, 0.25, ATTN_NORM, 0, PITCH_NORM);
}

/// The trace of a detonation, down from the grenade: from 8 above its origin, 40 down, past the
/// monsters (Detonate for Detonate2 and for Detonate3).
pub(crate) fn fuse_trace(eng: &mut dyn EngineApi, ent: u16) -> Option<TraceResult> {
    let origin = eng.ent(ent)?.origin;
    // The 40 are taken from the height before it is rounded.
    let height = f64::from(origin[2]) + 8.0;
    let spot = [origin[0], origin[1], height as f32];
    let end = [origin[0], origin[1], (height - 40.0) as f32];
    Some(eng.trace_line(spot, end, IGNORE_MONSTERS, Some(ent)))
}

/// The flashbang's explosion, at the fuse's trace.
fn detonate(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    let Some(tr) = fuse_trace(eng, ent) else {
        return;
    };
    explode_flash(state, actors, eng, ent, &tr);
}

/// The HE's explosion, at the fuse's trace.
fn detonate3(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    let Some(tr) = fuse_trace(eng, ent) else {
        return;
    };
    explode3(state, actors, eng, ent, &tr, DMG_EXPLOSION);
}

/// The grenade is moved off the surface it hit, by its damage less 24 times 0.6 along the normal
/// (the same pull in every Explode). Returns the origin it is then at, which is unchanged when the
/// trace hit nothing.
pub(crate) fn pull_out(eng: &mut dyn EngineApi, ent: u16, tr: &TraceResult) -> Option<[f32; 3]> {
    let v = eng.ent_mut(ent)?;
    if tr.fraction != 1.0 {
        v.origin = explode::pull_out(tr.end_pos, tr.plane_normal, f64::from(v.dmg));
    }
    Some(v.origin)
}

/// The flashbang's explosion. The grenade is hidden and intangible, moved off the surface it hit, and no longer owned. Its
/// flash blinds the players it can see (RadiusFlash, with a damage of 4), a scorch decal is
/// traced, and a flashbang sound plays from one of two. Then it puffs in 0.3 seconds (Smoke),
/// and a random count of sparks fly unless it is in water.
pub(crate) fn explode_flash(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    tr: &TraceResult,
) {
    let hooks = actors.hooks;
    hooks.explode_flashbang.dispatch(
        &mut (),
        eng,
        ent,
        tr.fraction,
        tr.end_pos,
        tr.plane_normal,
        DMG_BLAST,
        |_, eng, ent, fraction, end_pos, plane_normal, _| {
            let tr = TraceResult {
                fraction,
                end_pos,
                plane_normal,
                ..*tr
            };
            explode_flash_port(state, actors, eng, ent, &tr)
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn explode_flash_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    tr: &TraceResult,
) {
    if let Some(v) = eng.ent_mut(ent) {
        v.model = String::new();
        v.solid = SOLID_NOT;
        v.takedamage = DAMAGE_NO;
    }
    let Some(origin) = pull_out(eng, ent, tr) else {
        return;
    };
    let contents = eng.point_contents(origin);
    // The owner is not hit by the blast: it is cleared before the flash.
    let owner = eng.ent_mut(ent).and_then(|v| v.owner.take());
    if let Some(owner) = owner {
        state
            .bots
            .on_player_event(actors.hooks, eng, owner, Deed::FlashExploded);
    }
    crate::hostage::flashbang_exploded(state, actors, eng, owner, origin);
    flash::radius_flash(
        &mut state.bots,
        actors,
        eng,
        origin,
        (ent, owner),
        RADIUS_FLASH_DAMAGE,
    );

    let scorch = if eng.random_float(0.0, 1.0) < 0.5 {
        Decal::Scorch1
    } else {
        Decal::Scorch2
    };
    decal_trace(actors.hooks, state, eng, tr, scorch);

    let sample = match eng.random_long(0, 1) {
        0 => "weapons/flashbang-2.wav",
        _ => "weapons/flashbang-1.wav",
    };
    eng.emit_sound(ent, CHAN_VOICE, sample, 0.55, ATTN_NORM, 0, PITCH_NORM);

    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_NODRAW;
    }
    set_think(state, ent, GrenadeThink::Smoke);
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.velocity = [0.0; 3];
        v.nextthink = now + 0.3;
    }
    if contents != CONTENTS_WATER {
        let sparks = eng.random_long(0, 3);
        let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
        for _ in 0..sparks {
            crate::effects::spark_shower_create(state, eng, origin, tr.plane_normal);
        }
    }
}

/// The grenade is hidden and intangible, moved just off the surface it hit, and explodes: two
/// fireballs, the radius damage with the owner as the attacker, a scorch decal, a debris sound
/// and a spark shower for each of a random count. Then it smokes in half a second (Smoke3).
pub(crate) fn explode3(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    tr: &TraceResult,
    bits: i32,
) {
    let hooks = actors.hooks;
    hooks.explode_he_grenade.dispatch(
        &mut (),
        eng,
        ent,
        tr.fraction,
        tr.end_pos,
        tr.plane_normal,
        bits,
        |_, eng, ent, fraction, end_pos, plane_normal, bits| {
            let tr = TraceResult {
                fraction,
                end_pos,
                plane_normal,
                ..*tr
            };
            explode3_port(state, actors, eng, ent, &tr, bits)
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn explode3_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    tr: &TraceResult,
    bits: i32,
) {
    if let Some(v) = eng.ent_mut(ent) {
        v.model = String::new();
        v.solid = SOLID_NOT;
        v.takedamage = DAMAGE_NO;
    }
    let Some(origin) = pull_out(eng, ent, tr) else {
        return;
    };
    let damage = eng.ent(ent).map_or(0.0, |v| v.dmg);
    fireball(state, eng, origin, FireballKind::Fireball3);
    fireball(state, eng, origin, FireballKind::Fireball2);

    // The owner is the attacker, and the grenade no longer has one.
    let owner = eng.ent(ent).and_then(|v| v.owner);
    if let Some(v) = eng.ent_mut(ent) {
        v.owner = None;
    }
    if let Some(owner) = owner {
        state
            .bots
            .on_player_event(actors.hooks, eng, owner, Deed::HeExploded);
        crate::hostage::on_deed(state, actors, eng, owner, Deed::HeExploded);
    }
    explode::radius_damage(
        state,
        actors,
        eng,
        origin,
        ent,
        owner.unwrap_or(0),
        damage,
        bits,
    );

    let scorch = if eng.random_float(0.0, 1.0) < 0.5 {
        Decal::Scorch1
    } else {
        Decal::Scorch2
    };
    decal_trace(actors.hooks, state, eng, tr, scorch);

    let debris = match eng.random_long(0, 2) {
        0 => "weapons/debris1.wav",
        1 => "weapons/debris2.wav",
        _ => "weapons/debris3.wav",
    };
    eng.emit_sound(ent, CHAN_VOICE, debris, 0.55, ATTN_NORM, 0, PITCH_NORM);

    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_NODRAW;
    }
    set_think(state, ent, GrenadeThink::Smoke3);
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.velocity = [0.0; 3];
        v.nextthink = now + 0.55;
    }
    let sparks = eng.random_long(0, 3);
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    for _ in 0..sparks {
        crate::effects::spark_shower_create(state, eng, origin, tr.plane_normal);
    }
}

/// The two fireballs of Explode3: the sprite and the place each is drawn at.
#[derive(Clone, Copy)]
enum FireballKind {
    Fireball3,
    Fireball2,
}

/// One TE_EXPLOSION of Explode3. The first is at the origin, 20 up, and the second is scattered
/// around it: its draws are x, y and z in that order.
fn fireball(state: &GameState, eng: &mut dyn EngineApi, origin: [f32; 3], kind: FireballKind) {
    let (at, model, scale, framerate) = match kind {
        FireballKind::Fireball3 => (
            [origin[0], origin[1], origin[2] + 20.0],
            state.fireball3_model,
            25,
            30,
        ),
        FireballKind::Fireball2 => {
            let at = [
                crate::plus(origin[0], eng.random_float(-64.0, 64.0)),
                crate::plus(origin[1], eng.random_float(-64.0, 64.0)),
                crate::plus(origin[2], eng.random_float(30.0, 35.0)),
            ];
            (at, state.fireball2_model, 30, 30)
        }
    };
    let mut body = vec![TE_EXPLOSION];
    for c in at {
        body.extend(coord(c));
    }
    body.extend(model.to_le_bytes());
    body.push(scale);
    body.push(framerate);
    body.push(TE_EXPLFLAG_NONE);
    eng.message(MsgDest::Pas(origin), SVC_TEMPENTITY, &body);
}

/// One TE_SMOKE at `at`, sent to the players who can see `origin` (MSG_PVS).
pub(crate) fn smoke_puff(
    state: &GameState,
    eng: &mut dyn EngineApi,
    origin: [f32; 3],
    at: [f32; 3],
    scale: u8,
    framerate: u8,
) {
    let mut body = vec![TE_SMOKE];
    for c in at {
        body.extend(coord(c));
    }
    body.extend(state.smoke_model.to_le_bytes());
    body.push(scale);
    body.push(framerate);
    eng.message(MsgDest::Pvs(origin), SVC_TEMPENTITY, &body);
}

/// The bubbles rise from the box to the water's surface over its middle (UTIL_WaterLevel up
/// to 1024 units), to the players who can hear the middle.
pub(crate) fn bubbles(
    state: &GameState,
    eng: &mut dyn EngineApi,
    mins: [f32; 3],
    maxs: [f32; 3],
    count: i32,
) {
    let mid = [0, 1, 2].map(|i| (mins[i] + maxs[i]) * 0.5);
    let height = crate::tank::water_level(eng, mid, mid[2], mid[2] + 1024.0) - mins[2];
    let mut body = vec![TE_BUBBLES];
    for c in mins.iter().chain(maxs.iter()).chain([height].iter()) {
        body.extend(coord(*c));
    }
    body.extend(state.bubbles_model.to_le_bytes());
    body.push(count as u8);
    body.extend(coord(8.0));
    eng.message(MsgDest::Pas(mid), SVC_TEMPENTITY, &body);
}

/// A puff of smoke where the grenade is, 5 under it, for a random scale. Under water the puff is
/// bubbles instead, which UTIL_Bubbles makes, and it draws no random number. The grenade is then
/// removed.
fn smoke3(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
        return;
    };
    if eng.point_contents(origin) != CONTENTS_WATER {
        let scale = (35.0 + eng.random_float(0.0, 10.0)) as u8;
        smoke_puff(
            state,
            eng,
            origin,
            [origin[0], origin[1], origin[2] - 5.0],
            scale,
            5,
        );
    } else {
        bubbles(
            state,
            eng,
            origin.map(|x| x - 64.0),
            origin.map(|x| x + 64.0),
            100,
        );
    }
    util_remove(state, eng, ent);
}

/// The flashbang's puff: a TE_SMOKE where the grenade is, at scale 25 and framerate 6, and the
/// grenade is removed. It draws no random number. Under water it is bubbles, as in smoke3.
fn flash_smoke(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
        return;
    };
    if eng.point_contents(origin) != CONTENTS_WATER {
        smoke_puff(state, eng, origin, origin, 25, 6);
    } else {
        bubbles(
            state,
            eng,
            origin.map(|x| x - 64.0),
            origin.map(|x| x + 64.0),
            100,
        );
    }
    util_remove(state, eng, ent);
}

/// The smoke grenade's cloud starts where it is, and it plays weapons/sg_explode.wav. A grenade
/// within 250 units whose fuse is out makes the cloud light. The cloud's event is then played at
/// its place, and the grenade is flung up and away with a random velocity: x and y each
/// RANDOM_FLOAT(-175, 175), z RANDOM_FLOAT(250, 350). The trace down from the grenade here is never
/// read, so it is not made.
pub(crate) fn sg_detonate(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let hooks = actors.hooks;
    hooks
        .explode_smoke_grenade
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            sg_detonate_port(state, actors, eng, ent)
        });
}

#[allow(clippy::too_many_arguments)]
fn sg_detonate_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some((origin, owner)) = eng.ent(ent).map(|v| (v.origin, v.owner)) else {
        return;
    };
    if let Some(owner) = owner {
        state
            .bots
            .on_player_event(actors.hooks, eng, owner, Deed::SmokeExploded);
        crate::hostage::on_deed(state, actors, eng, owner, Deed::SmokeExploded);
    }
    // The bots do not see through the cloud.
    state.bots.smokes.add(ent, origin);
    eng.emit_sound(
        ent,
        CHAN_WEAPON,
        "weapons/sg_explode.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );

    let now = eng.time();
    let mut light = false;
    let mut last = None;
    while let Some(e) = eng.find_entity_by_string(last, EntField::ClassName, "grenade") {
        last = Some(e);
        let Some((other, dmgtime)) = eng.ent(e).map(|v| (v.origin, v.dmgtime)) else {
            continue;
        };
        let d = length_f64(unrounded(other, origin));
        if d != 0.0 && d <= 250.0 && now > dmgtime {
            light = true;
        }
    }
    let Some(g) = state.grenades.get_mut(&ent) else {
        return;
    };
    g.light_smoke |= light;
    g.smoke_detonate = origin;
    let (usevent, light_smoke) = (g.usevent, g.light_smoke);
    eng.playback_event(
        FEV_RELIABLE,
        None,
        usevent,
        0.0,
        EventArgs {
            origin,
            angles: [0.0; 3],
            fparam1: 0.0,
            fparam2: 0.0,
            iparam1: 0,
            iparam2: 1,
            bparam1: i32::from(light_smoke),
            bparam2: 0,
        },
    );

    let vx = eng.random_float(-175.0, 175.0) as f32;
    let vy = eng.random_float(-175.0, 175.0) as f32;
    let vz = eng.random_float(250.0, 350.0) as f32;
    if let Some(v) = eng.ent_mut(ent) {
        v.velocity = [vx, vy, vz];
        v.nextthink = now + 0.1;
    }
    set_think(state, ent, GrenadeThink::SgSmoke);
}

/// One puff of the cloud. Its place is the grenade's, turned by the cloud's angle and pushed out by
/// a random 3 to 8 units along the grenade's view; the event is played with that offset, the puff's
/// interval (RANDOM_FLOAT(1.5, 3.5) times 100, as an int), and the cloud's light. The angle then
/// turns by 30 degrees. Puffs go on for one second apart, 21 in all, then the grenade is hidden and
/// removed. Under water the puff is bubbles, which draw nothing. The draws are RANDOM_FLOAT(3, 8)
/// then RANDOM_FLOAT(1.5, 3.5), in that order.
fn sg_smoke(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (origin, angles) = (v.origin, v.angles);
    let Some(g) = state.grenades.get(&ent).copied() else {
        return;
    };
    if eng.point_contents(origin) != CONTENTS_WATER {
        let [forward, _, _] = crate::make_vectors(angles);
        let reach = eng.random_float(3.0, 8.0);
        let offset = forward.map(|c| f64::from((f64::from(c) * reach) as f32));
        // The draw is stored in a float, and its product is cut to an int unrounded.
        let interval = f64::from(eng.random_float(1.5, 3.5) as f32) * SG_MAX_PUFFS;
        // R_angle is a float of m_angle over 180.00433335 / pi, and the sine and cosine of it are
        // the C functions of a float, rounded to float.
        let r_angle = (f64::from(g.smoke_angle) / (180.00433335 / std::f64::consts::PI)) as f32;
        let x_old = f64::from(f64::from(r_angle).cos() as f32);
        let y_old = f64::from(f64::from(r_angle).sin() as f32);
        let spread = [
            (offset[0] * x_old - offset[1] * y_old) as f32,
            (offset[0] * y_old + offset[1] * x_old) as f32,
        ];
        if let Some(g) = state.grenades.get_mut(&ent) {
            g.smoke_angle = (g.smoke_angle + 30) % 360;
        }
        eng.playback_event(
            0,
            None,
            g.usevent,
            0.0,
            EventArgs {
                origin,
                angles: g.smoke_detonate,
                fparam1: spread[0],
                fparam2: spread[1],
                iparam1: interval as i32,
                iparam2: 4,
                bparam1: i32::from(g.light_smoke),
                bparam2: 6,
            },
        );
    } else {
        bubbles(
            state,
            eng,
            origin.map(|x| x - 64.0),
            origin.map(|x| x + 64.0),
            100,
        );
    }

    let now = eng.time();
    if g.smoke_puffs <= SG_LAST_PUFF {
        if let Some(g) = state.grenades.get_mut(&ent) {
            g.smoke_puffs += 1;
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = now + 1.0;
        }
        set_think(state, ent, GrenadeThink::SgSmoke);
    } else {
        state.bots.smokes.remove(now, ent);
        if let Some(v) = eng.ent_mut(ent) {
            v.effects |= EF_NODRAW;
        }
        util_remove(state, eng, ent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::Game;
    use gs_hooks::surface::GameDll;

    /// StudioFrameAdvance sets the animation clock to now on every tumble, not only when the last
    /// advance was under a millisecond ago. A grenade's frame rate is 0, so its frame stays.
    #[test]
    fn a_tumble_moves_the_animation_clock_to_now() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        eng.set_time(1.0);
        let g = shoot_timed(
            &mut game.state,
            &mut eng,
            1,
            [0.0; 3],
            [0.0; 3],
            1.5,
            &Default::default(),
        )
        .expect("a slot");
        eng.ent_mut(g).expect("an edict").animtime = 1.0;
        eng.set_time(1.25);
        game.think(&mut eng, g);
        let v = eng.ent(g).expect("an edict");
        assert_eq!((v.animtime, v.frame), (1.25, 0.0));
    }

    /// The speed cap scales by `1 / len * max` in x87 registers and rounds once at the store
    /// (CGrenade::TumbleThink in the original game cs.so); a float normalize first rounds the unit
    /// vector and gives other last bits.
    #[test]
    fn the_speed_cap_rounds_once_at_the_store() {
        let mut eng = Double::new(64);
        eng.cvar_register("sv_maxvelocity", "2000", 0);
        let g = eng.create_entity().expect("an edict");
        eng.ent_mut(g).expect("an edict").velocity = [-1_700.403_6, -467.300_54, -2_825.755_4];
        limit_speed(&mut eng, g);
        assert_eq!(
            eng.ent(g).expect("an edict").velocity,
            [-1_020.999_4, -280.588_44, -1_696.711_7]
        );
    }

    /// The framerate of a bounce is the root of the sum of the squares in x87 registers, divided by
    /// 200 and rounded once (CGrenade::BounceTouch in the original game cs.so). On the ground the
    /// squares are of the damped velocity before its store rounds it.
    #[test]
    fn the_bounce_framerate_keeps_the_register_precision() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        eng.set_time(1.0);
        let g = shoot_timed(
            &mut game.state,
            &mut eng,
            1,
            [0.0; 3],
            [0.0; 3],
            1.5,
            &Default::default(),
        )
        .expect("a slot");
        let other = eng.create_entity().expect("an edict");
        eng.ent_mut(g).expect("an edict").velocity = [12.423_742, 131.744_75, -35.638_73];
        bounce_touch(&mut game.state, &mut eng, g, other);
        assert_eq!(eng.ent(g).expect("an edict").framerate, 0.685_221_6);

        let v = eng.ent_mut(g).expect("an edict");
        v.flags |= FL_ONGROUND;
        v.velocity = [-16.158_613, -84.087_36, -191.404_11];
        bounce_touch(&mut game.state, &mut eng, g, other);
        assert_eq!(eng.ent(g).expect("an edict").framerate, 0.838_735_46);
    }
}
