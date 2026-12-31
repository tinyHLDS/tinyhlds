//! The blindness of a flashbang: RadiusFlash and PlayerBlind, and the Blind that records it on the
//! player.

use crate::questions;
use gs_hooks::surface::{CvarRef, EngineApi, MsgDest, TraceResult};

use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::bots::BotManager;
use crate::combat::damage;
use crate::consts::{CONTENTS_WATER, DAMAGE_NO, DEAD_NO, FL_SPECTATOR};
use crate::maprules::fixed_unsigned16;
use crate::pathtrack::unrounded;
use crate::player::observer::is_observing_player;
use crate::player::usermsg::Msg;
use crate::player::Player;
use crate::rules::FADETOBLACK_STAY;
use crate::toggle::length_f64;
use crate::FL_DORMANT;
use gs_bsp::x87::F80;

/// The radius a flash reaches, RadiusFlash's flRadius.
const FLASH_RADIUS: f32 = 1500.0;
/// The color of the flash's fade, white (Vector(255, 255, 255)).
const FLASH_COLOR: [u8; 3] = [255, 255, 255];

/// The ScreenFade body: the duration and the hold as FixedUnsigned16 in 4096ths, the fade flags,
/// the color and the alpha. The callers send it, and only to a real client.
pub(crate) fn screen_fade_body(
    color: [u8; 3],
    fade_time: f32,
    fade_hold: f32,
    alpha: i32,
    flags: u16,
) -> [u8; 10] {
    let mut body = [0u8; 10];
    body[0..2].copy_from_slice(&fixed_unsigned16(fade_time, 4096.0).to_le_bytes());
    body[2..4].copy_from_slice(&fixed_unsigned16(fade_hold, 4096.0).to_le_bytes());
    body[4..6].copy_from_slice(&flags.to_le_bytes());
    body[6..9].copy_from_slice(&color);
    body[9] = alpha as u8;
    body
}

impl Player {
    /// blind: the function below, under its chain.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn blind(
        &mut self,
        eng: &mut dyn EngineApi,
        hooks: &gs_hooks::CombatHooks,
        ent: u16,
        now: f32,
        duration: f32,
        hold: f32,
        fade: f32,
        alpha: i32,
    ) {
        hooks.blind.dispatch(
            &mut (),
            eng,
            ent,
            duration,
            hold,
            fade,
            alpha,
            |_, _, _, duration, hold, fade, alpha| {
                self.blind_port(now, duration, hold, fade, alpha)
            },
        )
    }

    /// The blindness lasts `duration` from `now`, and its start, hold, fade and alpha are kept for the next flash to read (RadiusFlash).
    fn blind_port(&mut self, now: f32, duration: f32, hold: f32, fade: f32, alpha: i32) {
        self.blind_until_time = now + duration;
        self.blind_start_time = now;
        self.blind_hold_time = hold;
        self.blind_fade_time = fade;
        self.blind_alpha = alpha;
    }

    pub(crate) fn is_fully_blind(&self, now: f32) -> bool {
        // flPeekTime, the argument's default
        let peek = 0.6_f32;
        let ends =
            f64::from(self.blind_start_time) + f64::from(self.blind_hold_time) + f64::from(peek);
        self.blind_alpha >= 255 && self.blind_fade_time > peek * 2.0 && ends > f64::from(now)
    }
}

/// player_blind: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn player_blind(
    bots: &mut BotManager,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    (ent, attacker): (u16, Option<u16>),
    (now, round_time): (f32, f64),
    fade_time: f32,
    fade_hold: f32,
    alpha: i32,
) {
    let hooks = actors.hooks;
    hooks.player_blind.dispatch(
        &mut (),
        eng,
        ent,
        attacker,
        fade_time,
        fade_hold,
        alpha,
        |_, eng, player, attacker, fade_time, fade_hold, alpha| {
            let who = (player, attacker);
            let time = (now, round_time);
            player_blind_port(bots, actors, eng, who, time, fade_time, fade_hold, alpha)
        },
    )
}

/// The player's screen fades to white for `fade_time`, held for `fade_hold`, and the player is
/// blinded for a third of the fade (0.33 as a double). A bot is no net client, so it gets no fade
/// (UTIL_ScreenFadeWrite), and its Blind draws how it reacts (CCSBot::Blind). Unless mp_fadetoblack
/// is FADETOBLACK_STAY the players that watch it in-eye get the same fade, in slot order. The flash
/// then counts as damage of `attacker` for the assist of a later kill.
#[allow(clippy::too_many_arguments)]
fn player_blind_port(
    bots: &mut BotManager,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    (ent, attacker): (u16, Option<u16>),
    (now, round_time): (f32, f64),
    fade_time: f32,
    fade_hold: f32,
    alpha: i32,
) {
    let (ids, players) = (actors.ids, &mut *actors.players);
    let body = screen_fade_body(FLASH_COLOR, fade_time, fade_hold, alpha, 0);
    let fade_to = |eng: &mut dyn EngineApi, p: &Player, to: u16| {
        // UTIL_ScreenFadeWrite: a valid player that is a net client.
        let dormant = eng.ent(to).is_none_or(|v| v.flags & FL_DORMANT != 0);
        if !dormant && crate::questions::is_net_player(actors.hooks, eng, to, p.bot.is_none()) {
            eng.message(MsgDest::One(to), ids.get(Msg::ScreenFade), &body);
        }
    };
    if let Some(player) = players.get(&ent) {
        fade_to(eng, player, ent);
    }
    if eng.cvar_get_float(CvarRef::Name("mp_fadetoblack")) != FADETOBLACK_STAY {
        for (&idx, observer) in players.iter() {
            if is_observing_player(eng, idx, ent) {
                fade_to(eng, observer, idx);
            }
        }
    }
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    let duration = (F80::from(fade_time) * 0.33).to_f32();
    player.blind(
        eng,
        actors.hooks,
        ent,
        now,
        duration,
        fade_hold,
        fade_time,
        alpha,
    );
    crate::bots::body::blinded(bots, eng, (ent, player), round_time);
    bots.on_player_event(
        actors.hooks,
        eng,
        ent,
        Deed::Silent {
            event: crate::bots::events::event::PLAYER_BLINDED,
            other: None,
        },
    );
    if let Some(attacker) = attacker {
        let adjusted = if alpha > 200 {
            fade_time / 3.0
        } else {
            (f64::from(fade_time) / 1.75) as f32
        };
        let flash = Some((now, duration));
        damage::record_damage(actors, eng, ent, attacker, adjusted * 16.0, flash);
    }
}

/// The fields of a player that RadiusFlash reads, copied out so its trace and random draw can
/// run on the engine.
struct Target {
    takedamage: u8,
    deadflag: u8,
    waterlevel: i32,
    flags: u32,
    origin: [f32; 3],
    view_ofs: [f32; 3],
    v_angle: [f32; 3],
}

fn target(eng: &dyn EngineApi, e: u16) -> Option<Target> {
    let v = eng.ent(e)?;
    Some(Target {
        takedamage: v.takedamage,
        deadflag: v.deadflag,
        waterlevel: v.waterlevel,
        flags: v.flags,
        origin: v.origin,
        view_ofs: v.view_ofs,
        v_angle: v.v_angle,
    })
}

/// One sight line between a flash and `player`, with `inflictor` ignored. The attacker is only
/// for the handlers.
fn sight_line(
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    (player, inflictor, attacker): (u16, u16, Option<u16>),
    start: [f32; 3],
    end: [f32; 3],
) -> TraceResult {
    hooks.radius_flash_trace_line.dispatch(
        &mut (),
        eng,
        player,
        inflictor,
        attacker,
        start,
        end,
        |_, eng, _, inflictor, _, start, end| eng.trace_line(start, end, 0, Some(inflictor)),
    )
}

/// Every living player within 1500 units of the flash that the flash can see is blinded, by an
/// amount that falls off with distance: a player looking away from it is blinded less. The player
/// is aimed at the eyes (EyePosition, the game fixes form, with no draw). The sight line is traced
/// twice, from the flash and back, with the inflictor (the grenade) ignored. mp_team_flash (the
/// game additions) spares the attacker's teammates at 0, and them and the attacker at -1. Explode
/// calls it with a damage of 4.
pub(crate) fn radius_flash(
    bots: &mut BotManager,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    src: [f32; 3],
    (inflictor, attacker): (u16, Option<u16>),
    damage: f32,
) {
    let falloff = damage / FLASH_RADIUS;
    let in_water = eng.point_contents(src) == CONTENTS_WATER;
    let src = [src[0], src[1], src[2] + 1.0];
    let now = eng.time();
    let round_time = bots.elapsed_round_time(now);
    let team_flash = eng.cvar_get_float(CvarRef::Name("mp_team_flash")) as i32;
    let mut last = None;
    while let Some(e) = eng.find_entity_in_sphere(last, src, FLASH_RADIUS) {
        last = Some(e);
        let Some(t) = target(eng, e) else {
            continue;
        };
        // IsPlayer: a player entity that is not a spectator.
        let own = actors.players.contains_key(&e) && t.flags & FL_SPECTATOR == 0;
        if !questions::is_player(actors.hooks, eng, e, own) || !actors.players.contains_key(&e) {
            continue;
        }
        if t.takedamage == DAMAGE_NO || t.deadflag != DEAD_NO {
            continue;
        }
        if (in_water && t.waterlevel == 0) || (!in_water && t.waterlevel == 3) {
            continue;
        }
        let spot = [0, 1, 2].map(|i| t.origin[i] + t.view_ofs[i]);
        let spot = questions::eye_position(actors.hooks, eng, e, spot);

        let mut tr = sight_line(eng, actors.hooks, (e, inflictor, attacker), src, spot);
        if tr.fraction != 1.0 && tr.hit != e {
            continue;
        }
        let back = sight_line(eng, actors.hooks, (e, tr.hit, attacker), spot, src);
        if back.fraction < 1.0 {
            continue;
        }
        let mut teammate = || attacker.is_some_and(|a| damage::is_teammate(eng, actors, e, a));
        let is_attacker = attacker == Some(e);
        match team_flash {
            0 if !is_attacker && teammate() => continue,
            -1 if is_attacker || teammate() => continue,
            _ => {}
        }
        if tr.start_solid {
            tr.end_pos = src;
            tr.fraction = 0.0;
        }
        let distance = length_f64(unrounded(src, tr.end_pos));
        let adjusted = (f64::from(damage) - distance * f64::from(falloff)).max(0.0) as f32;

        // The player looks at the flash when its view runs against the line to the flash.
        let forward = crate::make_vectors(t.v_angle)[0];
        let ear = actors
            .hooks
            .ear_position
            .dispatch(&mut (), eng, e, |_, _, _| {
                [0, 1, 2].map(|i| t.origin[i] + t.view_ofs[i])
            });
        let [x, y, z] = unrounded(src, ear);
        let [fx, fy, fz] = forward.map(f64::from);
        let dot = x * fx + y * fy + z * fz;
        let (mut alpha, mut fade, mut hold) = if dot < 0.0 {
            (
                200,
                (f64::from(adjusted) * 1.75) as f32,
                f64::from(adjusted) / 3.5,
            )
        } else {
            (255, adjusted * 3.0, f64::from(adjusted) / 1.5)
        };

        let Some(player) = actors.players.get_mut(&e) else {
            continue;
        };
        // A blindness still holding at full keeps its hold on top of this one's. The sum is
        // rounded once, where the hold is passed on.
        let [start, holding] = [player.blind_start_time, player.blind_hold_time].map(f64::from);
        let current_hold = start + holding - f64::from(now);
        if current_hold > 0.0 && alpha == 255 {
            hold += current_hold;
        }
        // A blindness still fading keeps its fade and its alpha when they are stronger.
        let end = start + f64::from(player.blind_fade_time) + holding;
        if player.blind_start_time != 0.0 && player.blind_fade_time != 0.0 && end > f64::from(now) {
            if player.blind_fade_time > fade {
                fade = player.blind_fade_time;
            }
            if player.blind_alpha >= alpha {
                alpha = player.blind_alpha;
            }
        }
        player_blind(
            bots,
            actors,
            eng,
            (e, attacker),
            (now, round_time),
            fade,
            hold as f32,
            alpha,
        );
    }
}
