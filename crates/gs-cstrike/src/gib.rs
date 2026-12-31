//! The gib: one piece of a model that a shooter or a gibbed player throws. It lands, lasts its life
//! time, fades out and is removed. Its touch leaves blood decals and plays debris sounds.
//! StickyGibTouch is not ported: only SpawnStickyGibs sets it, and that function is NOXREF, called
//! by nothing.

use gs_hooks::surface::{CvarRef, EngineApi, EntVars};
use gs_hooks::CombatHooks;

use crate::breakable::{material_sound_random, Material};
use crate::combat::blood::{blood_decal_trace, BLOOD_COLOR_RED, DONT_BLEED};
use crate::consts::{
    FL_ONGROUND, IGNORE_MONSTERS, MOVETYPE_BOUNCE, RENDER_FX_NONE, RENDER_NORMAL,
    RENDER_TRANS_TEXTURE,
};
use crate::consts::{SOLID_BBOX, SOLID_NOT, SOLID_SLIDEBOX};
use crate::entity::GameState;
use crate::fire::util_remove;
use crate::kind::Kind;
use crate::pathtrack::{along, direction};

/// The m_lifeTime of a new gib.
const GIB_LIFE: f32 = 25.0;
/// The first think of a new gib, 4 s after its spawn.
const GIB_FIRST_THINK: f32 = 4.0;

/// The think a gib runs next: the one CGib::Spawn sets, then the fade, then the removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GibThink {
    WaitTillLand,
    StartFadeOut,
    FadeOut,
    Remove,
}

/// The fields of a gib that its think reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Gib {
    /// m_lifeTime: how long a landed gib lasts before it fades out.
    pub(crate) life_time: f32,
    /// The think the gib runs next.
    pub(crate) think: GibThink,
    /// m_bloodColor. CGib::Spawn leaves it at the zero of a new entity; each caller sets it.
    pub(crate) blood_color: i32,
    /// m_cBloodDecals: the blood decals the bounces may still leave.
    blood_decals: i32,
    /// m_material: the debris sounds of a bounce. Only env_shooter sets one.
    pub(crate) material: Material,
}

/// The English human gibs.
const HUMAN_GIBS: &str = "models/hgibs.mdl";
/// HUMAN_GIB_COUNT: the bodies of hgibs.mdl, the skull being body 0.
const HUMAN_GIB_COUNT: i32 = 6;

/// The movetype, the friction, the render, the box, the first think and the touch, on an
/// edict the caller gives the model.
pub(crate) fn gib_spawn(
    hooks: &CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    model: &str,
) -> Option<u16> {
    let e = eng.create_entity()?;
    hooks
        .gib_spawn
        .dispatch(&mut (), eng, e, model, |_, eng, e, model| {
            gib_spawn_port(state, eng, e, model)
        });
    Some(e)
}

fn gib_spawn_port(state: &mut GameState, eng: &mut dyn EngineApi, e: u16, model: &str) {
    let now = eng.time();
    if let Some(v) = eng.ent_mut(e) {
        v.movetype = MOVETYPE_BOUNCE;
        v.friction = 0.55;
        v.renderamt = 255.0;
        v.rendermode = RENDER_NORMAL;
        v.renderfx = RENDER_FX_NONE;
        v.solid = SOLID_SLIDEBOX;
        v.classname = "gib".to_string();
        v.nextthink = now + GIB_FIRST_THINK;
    }
    eng.set_model(e, model);
    eng.set_size(e, [0.0; 3], [0.0; 3]);
    state.set_kind(e, Kind::Gib);
    state.gibs.insert(
        e,
        Gib {
            life_time: GIB_LIFE,
            think: GibThink::WaitTillLand,
            blood_color: 0,
            blood_decals: 5,
            material: Material::None,
        },
    );
}

/// The human branch, the one a player takes (HasHumanGibs): with violence_hgibs on, a head and four
/// random gibs. The caller plays the bodysplat sound first.
pub(crate) fn gib_monster(
    hooks: &CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    victim: u16,
) {
    if !crate::shooter::violence_hgibs(eng) {
        return;
    }
    spawn_head_gib(hooks, state, eng, victim);
    spawn_random_gibs(hooks, state, eng, victim, 4);
    // CallGibMonster's removal. A player's edict is never removed.
    let fades = hooks
        .should_fade_on_death
        .dispatch(&mut (), eng, victim, |_, _, _| false);
    if fades && i32::from(victim) > eng.max_clients() as i32 {
        crate::fire::util_remove(state, eng, victim);
    }
}

/// The scale of a gib's speed by the victim's health.
fn health_scale(health: f32) -> f32 {
    if health > -50.0 {
        0.7
    } else if health > -200.0 {
        2.0
    } else {
        4.0
    }
}

/// The English skull (body 0) at the victim's eyes. RANDOM_LONG(0, 100) is drawn whether or not a
/// client is in the PVS; at 5 or less, the skull flies at that client's face, else it takes the
/// three RANDOM_FLOATs z, y, x. With no client in view the engine answers the world's edict, not
/// null (PF_checkclient_I), so the skull then flies at the origin. A player bleeds red
/// (BloodColor).
pub(crate) fn spawn_head_gib(
    hooks: &CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    victim: u16,
) -> Option<u16> {
    hooks
        .spawn_head_gib
        .dispatch(&mut (), eng, victim, |_, eng, victim| {
            spawn_head_gib_port(hooks, state, eng, victim)
        })
}

fn spawn_head_gib_port(
    hooks: &CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    victim: u16,
) -> Option<u16> {
    let g = gib_spawn(hooks, state, eng, HUMAN_GIBS)?;
    let Some((origin, view_ofs, health)) =
        eng.ent(victim).map(|v| (v.origin, v.view_ofs, v.health))
    else {
        return Some(g);
    };
    let origin = [0, 1, 2].map(|i| origin[i] + view_ofs[i]);
    if let Some(v) = eng.ent_mut(g) {
        v.body = 0;
        v.origin = origin;
    }
    let client = eng.find_client_in_pvs(g).unwrap_or(0);
    let roll = eng.random_long(0, 100);
    let face = (roll <= 5)
        .then(|| eng.ent(client).map(|v| (v.origin, v.view_ofs)))
        .flatten();
    let mut velocity = [0.0; 3];
    if let Some((po, pofs)) = face {
        // The eyes and the direction stay on the x87 stack, and the 100 is added before the z is
        // rounded.
        let way = [0, 1, 2].map(|i| f64::from(po[i]) + f64::from(pofs[i]) - f64::from(origin[i]));
        velocity = along([0.0, 0.0, 100.0], direction(way), 300.0);
    } else {
        velocity[2] = eng.random_float(200.0, 300.0) as f32;
        velocity[1] = eng.random_float(-100.0, 100.0) as f32;
        velocity[0] = eng.random_float(-100.0, 100.0) as f32;
    }
    let avel = [
        eng.random_float(100.0, 200.0) as f32,
        eng.random_float(100.0, 300.0) as f32,
    ];
    let scale = health_scale(health);
    if let Some(v) = eng.ent_mut(g) {
        v.velocity = velocity.map(|c| c * scale);
        v.avelocity[0] = avel[0];
        v.avelocity[1] = avel[1];
    }
    if let Some(row) = state.gibs.get_mut(&g) {
        row.blood_color = BLOOD_COLOR_RED;
    }
    limit_velocity(eng, g);
    Some(g)
}

/// The English human branch: each gib draws its body 1 to 5 (never the skull), then a point of
/// the victim's box, the noise on the reversed attack direction, the speed, and the spin, in
/// that order. It is a bounding box of no size, and a player bleeds red.
pub(crate) fn spawn_random_gibs(
    hooks: &CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    victim: u16,
    count: i32,
) {
    hooks.spawn_random_gibs.dispatch(
        &mut (),
        eng,
        victim,
        count,
        true,
        |_, eng, victim, count, _| spawn_random_gibs_port(hooks, state, eng, victim, count),
    );
}

/// The most gibs one call makes, however a handler edits the count.
const MOST_GIBS: i32 = 64;

fn spawn_random_gibs_port(
    hooks: &CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    victim: u16,
    count: i32,
) {
    for _ in 0..count.min(MOST_GIBS) {
        let Some(g) = gib_spawn(hooks, state, eng, HUMAN_GIBS) else {
            continue;
        };
        let body = eng.random_long(1, HUMAN_GIB_COUNT - 1);
        if let Some(v) = eng.ent_mut(g) {
            v.body = body;
        }
        let Some((absmin, size, health)) = eng.ent(victim).map(|v| (v.absmin, v.size, v.health))
        else {
            limit_velocity(eng, g);
            continue;
        };
        let [x, y, z] = [0, 1, 2].map(|i| {
            let above_floor = if i == 2 { 1.0 } else { 0.0 };
            let along = f64::from(size[i]) * eng.random_float(0.0, 1.0);
            (f64::from(absmin[i]) + along + above_floor) as f32
        });
        // g_vecAttackDir * -1, which is the exact negation.
        let mut velocity = state.attack_dir.map(|c| -c);
        for c in &mut velocity {
            *c = crate::plus(*c, eng.random_float(-0.25, 0.25));
        }
        let speed = eng.random_float(300.0, 400.0);
        let avel = [
            eng.random_float(100.0, 200.0) as f32,
            eng.random_float(100.0, 300.0) as f32,
        ];
        let scale = health_scale(health);
        if let Some(v) = eng.ent_mut(g) {
            v.origin = [x, y, z];
            v.velocity = velocity
                .map(|c| (f64::from(c) * speed) as f32)
                .map(|c| c * scale);
            v.avelocity[0] = avel[0];
            v.avelocity[1] = avel[1];
            v.solid = SOLID_BBOX;
        }
        eng.set_size(g, [0.0; 3], [0.0; 3]);
        if let Some(row) = state.gibs.get_mut(&g) {
            row.blood_color = BLOOD_COLOR_RED;
        }
        limit_velocity(eng, g);
    }
}

/// `g_psv_maxvelocity->value`. The engine registers sv_maxvelocity at 2000, so an
/// unregistered cvar reads as 2000.
pub(crate) fn sv_maxvelocity(eng: &dyn EngineApi) -> f32 {
    if eng
        .cvar_get_string(CvarRef::Name("sv_maxvelocity"))
        .is_empty()
    {
        2000.0
    } else {
        eng.cvar_get_float(CvarRef::Name("sv_maxvelocity"))
    }
}

/// A gib faster than three quarters of sv_maxvelocity is slowed to it.
fn limit_velocity(eng: &mut dyn EngineApi, g: u16) {
    let max = sv_maxvelocity(eng);
    // The same x87 code as the grenades' cap (CGib::LimitVelocity in the original game cs.so).
    if let Some(v) = eng.ent_mut(g) {
        crate::grenade::cap_speed(v, max * 0.75);
    }
}

/// On the ground the gib slows and stops tumbling. In the air it leaves one of its blood decals
/// on what is under it, and a gib with a material plays one of its debris sounds one time in
/// three, louder the faster it falls.
pub(crate) fn bounce_gib_touch(
    hooks: &CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    hooks
        .gib_bounce_touch
        .dispatch(&mut (), eng, ent, other, |_, eng, ent, _| {
            bounce_gib_touch_port(hooks, state, eng, ent)
        });
}

fn bounce_gib_touch_port(
    hooks: &CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (flags, origin, zvel) = (v.flags, v.origin, v.velocity[2]);
    if flags & FL_ONGROUND != 0 {
        if let Some(v) = eng.ent_mut(ent) {
            v.velocity = v.velocity.map(|x| x * 0.9);
            v.angles[0] = 0.0;
            v.angles[2] = 0.0;
            v.avelocity[0] = 0.0;
            v.avelocity[2] = 0.0;
        }
        return;
    }
    let Some(gib) = state.gibs.get(&ent).copied() else {
        return;
    };
    if gib.blood_decals > 0 && gib.blood_color != DONT_BLEED {
        let spot = [origin[0], origin[1], origin[2] + 8.0];
        let tr = eng.trace_line(
            spot,
            [spot[0], spot[1], spot[2] - 24.0],
            IGNORE_MONSTERS,
            Some(ent),
        );
        blood_decal_trace(hooks, state, eng, &tr, gib.blood_color);
        if let Some(row) = state.gibs.get_mut(&ent) {
            row.blood_decals -= 1;
        }
    }
    if gib.material != Material::None && eng.random_long(0, 2) == 0 {
        // 0.8 is a double: the whole product is rounded to float once, in volume.
        let volume = (0.8 * (f64::from(zvel.abs()) / 450.0).min(1.0)) as f32;
        material_sound_random(eng, ent, gib.material, volume);
    }
}

/// The think of a gib, by the phase it is in. Each phase is one function below.
pub(crate) fn gib_think(
    hooks: &CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(gib) = state.gibs.get(&ent).copied() else {
        return;
    };
    match gib.think {
        GibThink::WaitTillLand => {
            hooks
                .gib_wait_till_land
                .dispatch(&mut (), eng, ent, |_, eng, ent| {
                    wait_till_land(hooks, state, eng, ent)
                })
        }
        GibThink::StartFadeOut => start_fade_out(state, eng, ent),
        GibThink::FadeOut => fade_out(state, eng, ent),
        GibThink::Remove => util_remove(state, eng, ent),
    }
}

fn set_think(state: &mut GameState, ent: u16, think: GibThink) {
    if let Some(gib) = state.gibs.get_mut(&ent) {
        gib.think = think;
    }
}

/// A gib outside the world is removed. A gib at rest fades out after its life time, and one still
/// moving looks again in half a second. The meat sound at rest is left out under the game fixes.
fn wait_till_land(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(gib) = state.gibs.get(&ent).copied() else {
        return;
    };
    let now = eng.time();
    let max_speed = sv_maxvelocity(eng);
    let inside = in_world(hooks, eng, ent, max_speed);
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let at_rest = v.velocity == [0.0; 3];
    if !inside {
        util_remove(state, eng, ent);
        return;
    }
    if at_rest {
        set_think(state, ent, GibThink::StartFadeOut);
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = now + gib.life_time;
        }
    } else if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + 0.5;
    }
}

/// An origin at 4096 or past it on any axis is out. With the game fixes so is a speed past
/// sv_maxvelocity (`maxvel`) on any axis; at it is still in.
pub(crate) fn in_world(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    maxvel: f32,
) -> bool {
    hooks
        .is_in_world
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            eng.ent(ent).is_some_and(|v| is_in_world(v, maxvel))
        })
}

fn is_in_world(v: &EntVars, maxvel: f32) -> bool {
    let outside = |c: f32, bound: f32| c >= bound || c <= -bound;
    let too_fast = |c: f32| c > maxvel || c < -maxvel;
    !(v.origin.iter().any(|&c| outside(c, 4096.0)) || v.velocity.iter().any(|&c| too_fast(c)))
}

/// A gib in normal rendering becomes translucent at full strength, stops
/// spinning and stops being solid.
fn start_fade_out(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        if v.rendermode == RENDER_NORMAL {
            v.renderamt = 255.0;
            v.rendermode = RENDER_TRANS_TEXTURE;
        }
        v.solid = SOLID_NOT;
        v.avelocity = [0.0; 3];
        v.nextthink = now + 0.1;
    }
    set_think(state, ent, GibThink::FadeOut);
}

/// Each tick takes 7 off the render amount, and the gib is removed once it is at
/// 7 or less.
fn fade_out(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    let mut next = GibThink::FadeOut;
    if let Some(v) = eng.ent_mut(ent) {
        if v.renderamt > 7.0 {
            v.renderamt -= 7.0;
            v.nextthink = now + 0.1;
        } else {
            v.renderamt = 0.0;
            v.nextthink = now + 0.2;
            next = GibThink::Remove;
        }
    }
    set_think(state, ent, next);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::breakable::material_sounds;
    use crate::consts::{CHAN_BODY, PITCH_NORM};
    use crate::double::Double;
    use crate::Game;
    use gs_engine::random::EngineRandom;
    use gs_hooks::surface::GameDll;

    /// The one gib in the game's table.
    fn only_gib(game: &Game) -> u16 {
        let gibs: Vec<u16> = game.state.gibs.keys().copied().collect();
        assert_eq!(gibs.len(), 1);
        gibs[0]
    }

    /// Pins CGib::SpawnHeadGib: the skull is at the victim's eyes, the face roll RANDOM_LONG(0,
    /// 100) is drawn even with no client in the PVS, then the velocity's z, y and x, then the spin;
    /// the speed is scaled by 0.7 for a victim above -50 health. It keeps the slide box of
    /// CGib::Spawn and bleeds red.
    #[test]
    fn a_head_gib_draws_the_face_roll_then_z_y_x() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let victim = eng.create_entity().expect("a slot");
        if let Some(v) = eng.ent_mut(victim) {
            v.origin = [10.0, 20.0, 30.0];
            v.view_ofs = [0.0, 0.0, 17.0];
            v.health = 10.0;
        }
        spawn_head_gib(&Default::default(), &mut game.state, &mut eng, victim);
        let g = only_gib(&game);
        let mut want = EngineRandom::from_idum(-1);
        want.random_long(0, 100);
        let z = want.random_float(200.0, 300.0) as f32;
        let y = want.random_float(-100.0, 100.0) as f32;
        let x = want.random_float(-100.0, 100.0) as f32;
        let spin = [
            want.random_float(100.0, 200.0) as f32,
            want.random_float(100.0, 300.0) as f32,
        ];
        let v = eng.ent(g).expect("the gib");
        assert_eq!(
            (v.origin, v.body, v.solid),
            ([10.0, 20.0, 47.0], 0, SOLID_SLIDEBOX)
        );
        assert_eq!(v.velocity, [x * 0.7, y * 0.7, z * 0.7]);
        assert_eq!(v.avelocity, [spin[0], spin[1], 0.0]);
        assert_eq!(game.state.gibs[&g].blood_color, BLOOD_COLOR_RED);
    }

    /// FIND_CLIENT_IN_PVS answers the world with no client in view, not null, so a roll of 5 or
    /// less still sends the skull off, at the world's origin, without the three draws.
    #[test]
    fn a_head_gib_flies_at_the_origin_with_no_client_in_view() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        while EngineRandom::clone(&eng.random).random_long(0, 100) > 5 {
            eng.random_long(0, 100);
        }
        let victim = eng.create_entity().expect("a slot");
        let v = eng.ent_mut(victim).expect("the victim");
        v.origin = [100.0, 0.0, 0.0];
        v.health = -50.0;
        let before = eng.draws;
        spawn_head_gib(&Default::default(), &mut game.state, &mut eng, victim);
        assert_eq!(eng.draws - before, 3, "the roll and the two of the spin");
        let v = eng.ent(only_gib(&game)).expect("the gib");
        assert_eq!(v.velocity, [-600.0, 0.0, 200.0]);
    }

    /// A skull that flies at a client: `vecDir * 300` and the 100 up are rounded once, and the 0.7
    /// of a healthy victim scales the stored velocity.
    #[test]
    fn a_head_gib_flies_at_a_client_with_one_rounding() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        while EngineRandom::clone(&eng.random).random_long(0, 100) > 5 {
            eng.random_long(0, 100);
        }
        let victim = eng.create_entity().expect("a slot");
        let v = eng.ent_mut(victim).expect("the victim");
        v.origin = [-140.74, 3.79, 49.63];
        v.health = 10.0;
        let v = eng.ent_mut(2).expect("the client");
        v.origin = [8.8, -145.2, -72.8];
        v.view_ofs = [0.0, 0.0, 26.44];
        eng.pvs_client = Some(2);
        spawn_head_gib(&Default::default(), &mut game.state, &mut eng, victim);
        assert_eq!(
            eng.ent(only_gib(&game))
                .expect("the gib")
                .velocity
                .map(f32::to_bits),
            [0x4307_6c08, 0xc306_ec86, 0xc187_6bcc]
        );
    }

    /// Pins CGib::SpawnRandomGibs and LimitVelocity: the body is drawn first, then a point of the
    /// victim's box, the noise on the reversed attack direction, the speed and the spin. A victim
    /// at -300 health throws it four times as fast (900 or more), which LimitVelocity cuts to 0.75
    /// of an sv_maxvelocity of 1000.
    #[test]
    fn a_random_gib_flies_off_the_attack_direction_within_the_speed_limit() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let victim = eng.create_entity().expect("a slot");
        if let Some(v) = eng.ent_mut(victim) {
            v.absmin = [-16.0, -16.0, -36.0];
            v.size = [32.0, 32.0, 72.0];
            v.health = -300.0;
        }
        game.state.attack_dir = [1.0, 0.0, 0.0];
        eng.cvar_register("sv_maxvelocity", "1000", 0);
        spawn_random_gibs(&Default::default(), &mut game.state, &mut eng, victim, 1);
        let g = only_gib(&game);
        let mut want = EngineRandom::from_idum(-1);
        let body = want.random_long(1, 5);
        let at = [
            (-16.0 + 32.0 * want.random_float(0.0, 1.0)) as f32,
            (-16.0 + 32.0 * want.random_float(0.0, 1.0)) as f32,
            (-36.0 + 72.0 * want.random_float(0.0, 1.0) + 1.0) as f32,
        ];
        let mut vel = [-1.0_f32, 0.0, 0.0];
        for c in &mut vel {
            *c = crate::plus(*c, want.random_float(-0.25, 0.25));
        }
        let speed = want.random_float(300.0, 400.0);
        let spin = [
            want.random_float(100.0, 200.0) as f32,
            want.random_float(100.0, 300.0) as f32,
        ];
        let vel = vel.map(|c| (f64::from(c) * speed) as f32 * 4.0);
        assert!(vel.iter().map(|c| c * c).sum::<f32>() > 750.0 * 750.0);
        let v = eng.ent(g).expect("the gib");
        assert_eq!((v.body, v.origin, v.solid), (body, at, SOLID_BBOX));
        // In x87 registers to the store (CGib::LimitVelocity in the original game cs.so).
        let d = vel.map(f64::from);
        let inv = 1.0 / (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        assert_eq!(v.velocity, d.map(|c| (c * inv * 750.0) as f32));
        assert_eq!(v.avelocity, [spin[0], spin[1], 0.0]);
    }

    /// Pins CGib::BounceGibTouch for an env_shooter gib: it does not bleed, so no blood decal, and
    /// one bounce in three (RANDOM_LONG(0, 2) == 0) plays a debris sound of its material, at 0.8
    /// for a fall of 450 or more.
    #[test]
    fn an_env_shooter_gib_bounce_plays_its_material_and_bleeds_nothing() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        let g = gib_spawn(
            &Default::default(),
            &mut game.state,
            &mut eng,
            "models/woodgibs.mdl",
        )
        .expect("a slot");
        if let Some(row) = game.state.gibs.get_mut(&g) {
            row.blood_color = DONT_BLEED;
            row.material = Material::Wood;
        }
        eng.ent_mut(g).expect("the gib").velocity = [0.0, 0.0, -900.0];
        let mut want = EngineRandom::from_idum(-1);
        let mut played = 0;
        for _ in 0..8 {
            eng.sounds.clear();
            bounce_gib_touch(&Default::default(), &mut game.state, &mut eng, g, 0);
            if want.random_long(0, 2) == 0 {
                let sample = material_sounds(Material::Wood)[want.random_long(0, 2) as usize];
                let sound = (g, CHAN_BODY, sample.to_string(), 0.8, 1.0, 0, PITCH_NORM);
                assert_eq!(eng.sounds, vec![sound]);
                played += 1;
            } else {
                assert!(eng.sounds.is_empty());
            }
        }
        assert!(played > 0);
        assert!(eng.sent.is_empty(), "no blood decal");

        // A slower fall: |z| / 450 * 0.8 is rounded once.
        eng.ent_mut(g).expect("the gib").velocity = [0.0, 0.0, -125.0];
        eng.sounds.clear();
        while eng.sounds.is_empty() {
            bounce_gib_touch(&Default::default(), &mut game.state, &mut eng, g, 0);
        }
        assert_eq!(eng.sounds[0].3.to_bits(), 0x3e63_8e39);
    }

    /// A gib that is at rest waits its life time, then fades out and is removed.
    #[test]
    fn a_gib_at_rest_fades_out_and_is_removed_after_its_life() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.set_time(1.0);
        let gib = gib_spawn(
            &Default::default(),
            &mut game.state,
            &mut eng,
            "models/hgibs.mdl",
        )
        .expect("a slot");
        assert_eq!(eng.ent(gib).expect("an edict").classname, "gib");
        // Still falling at its first think: it looks again in half a second.
        eng.set_time(5.0);
        eng.ent_mut(gib).expect("an edict").velocity = [0.0, 0.0, -50.0];
        game.think(&mut eng, gib);
        assert!((eng.ent(gib).expect("an edict").nextthink - 5.5).abs() < 1e-4);
        assert!(eng.removed.is_empty());

        // At rest: it waits its life time, then starts to fade.
        eng.ent_mut(gib).expect("an edict").velocity = [0.0; 3];
        eng.set_time(5.5);
        game.think(&mut eng, gib);
        let fade_at = eng.ent(gib).expect("an edict").nextthink;
        assert!((fade_at - (5.5 + GIB_LIFE)).abs() < 1e-3);
        eng.set_time(fade_at);
        game.think(&mut eng, gib);
        assert_eq!(
            eng.ent(gib).expect("an edict").rendermode,
            RENDER_TRANS_TEXTURE
        );

        // Then it fades and is removed.
        for _ in 0..300 {
            if eng.marked_for_removal(gib) {
                break;
            }
            let t = eng.ent(gib).expect("an edict").nextthink;
            eng.set_time(t);
            game.think(&mut eng, gib);
        }
        assert!(eng.marked_for_removal(gib), "marked after it fades");
    }

    /// A gib that leaves the world is removed at once.
    #[test]
    fn a_gib_that_leaves_the_world_is_removed() {
        let mut game = Game::default();
        let mut eng = Double::new(16);
        eng.set_time(1.0);
        let gib = gib_spawn(
            &Default::default(),
            &mut game.state,
            &mut eng,
            "models/hgibs.mdl",
        )
        .expect("a slot");
        eng.ent_mut(gib).expect("an edict").origin = [5000.0, 0.0, 0.0];
        game.think(&mut eng, gib);
        assert!(eng.marked_for_removal(gib));
    }
}
