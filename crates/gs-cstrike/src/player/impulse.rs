//! CBasePlayer::ImpulseCommands, the flashlight it switches, and the spray can it throws
//! (CSprayCan).

use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{AlertType, CvarRef, EngineApi, EntVars, MsgDest};

use super::money::add_account;
use super::use_key::player_use;
use super::{HudState, Ids, Msg, Player};
use crate::actors::Actors;
use crate::combat::blood::{blood_decal_trace, blood_drips, BLOOD_COLOR_RED};
use crate::consts::{
    ATTN_NORM, CHAN_ITEM, CHAN_VOICE, DAMAGE_NO, EF_DIMLIGHT, IGNORE_MONSTERS, MOVETYPE_NOCLIP,
    MOVETYPE_WALK, PITCH_NORM, SVC_TEMPENTITY, VOL_NORM,
};
use crate::decal::{self, coord, Decal};
use crate::entity::GameState;
use crate::fire::{remove_later, util_remove};
use crate::kind::Kind;
use crate::maprules::c_int;
use crate::weapons::ammo::give_ammo;
use crate::weapons::inventory::give_named_item_ex;
use crate::weapons::WeaponId;

/// WEAPON_SUIT: the suit bit of pev->weapons (bit 31).
pub(crate) const WEAPON_SUIT_BIT: i32 = (1u32 << 31) as i32;
/// FLASH_DRAIN_TIME: the seconds per unit of battery a lit flashlight uses.
pub(crate) const FLASH_DRAIN_TIME: f32 = 1.2;
/// SOUND_FLASHLIGHT_ON and SOUND_FLASHLIGHT_OFF.
const SOUND_FLASHLIGHT: &str = "items/flashlight1.wav";
/// The spray can's sample, CSprayCan::Spawn.
const SOUND_SPRAYER: &str = "player/sprayer.wav";
/// TE_PLAYERDECAL: a player's custom decal.
const TE_PLAYERDECAL: u8 = 112;

/// PlayerUse runs first (the use key). The impulse switch is 99 (the logo), 100 (the flashlight)
/// and 201 (the spray can); any other goes to CheatImpulseCommands. The impulse is cleared at the
/// end.
pub(crate) fn impulse_commands(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let hooks = actors.hooks;
    hooks
        .impulse_commands
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            run_impulse(game, actors, eng, ent);
        })
}

fn run_impulse(game: &mut GameState, actors: &mut Actors, eng: &mut dyn EngineApi, ent: u16) {
    // Handle use events: the use key is read before the impulse.
    player_use(game, actors, eng, ent);
    let Some(impulse) = eng.ent(ent).map(|v| v.impulse) else {
        return;
    };
    match impulse {
        // The first press registers the message, so the engine drops it (reg_user_msg). Each
        // second press forgets the id, and the next one gets the same id back.
        99 => {
            let on = game.logo_id == 0;
            if on {
                game.logo_id = eng.reg_user_msg("Logo", 1);
            }
            eng.message(MsgDest::One(ent), game.logo_id, &[on.into()]);
            if !on {
                game.logo_id = 0;
            }
        }
        100 => {
            if let Some(player) = actors.players.get_mut(&ent) {
                if flashlight_is_on(eng, ent) {
                    flashlight_turn_off(eng, actors.ids, ent, &mut player.hud);
                } else {
                    flashlight_turn_on(eng, actors.ids, ent, &mut player.hud);
                }
            }
        }
        201 => spray(game, actors.players, eng, ent),
        _ => cheat_impulse_commands(game, actors, eng, ent, impulse),
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.impulse = 0;
    }
}

/// Only with sv_cheats on. The fixes took 103 and 105 out: no monster has an AI state to
/// report or ears to hide from.
fn cheat_impulse_commands(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    impulse: i32,
) {
    /// MAX_PLAYER_RUN_MODIFIER_SPEED: how many times the air acceleration grows.
    const RUN_MODIFIER: f32 = 10.0;
    if eng.cvar_get_float(CvarRef::Name("sv_cheats")) == 0.0 {
        return;
    }
    let Some(v) = eng.ent(ent) else {
        return;
    };
    match impulse {
        101 => {
            let name = v.netname.clone();
            let money = c_int(eng.cvar_get_float(CvarRef::Name("mp_maxmoney")));
            if let Some(player) = actors.players.get_mut(&ent) {
                add_account(
                    player,
                    eng,
                    actors.ids,
                    ent,
                    money,
                    crate::player::money::RewardType::None,
                    true,
                    actors.hooks,
                );
            }
            console(eng, &format!("Crediting {name} with ${money}\n"));
        }
        102 => crate::gib::spawn_random_gibs(actors.hooks, game, eng, ent, 1),
        104 => {
            for line in game.global_state.dump_globals().split_inclusive('\n') {
                console(eng, line);
            }
        }
        106 => {
            let Some(hit) = find_entity_forward(eng, ent).and_then(|e| eng.ent(e)) else {
                return;
            };
            let mut text = format!("Classname: {}", hit.classname);
            if hit.targetname.is_empty() {
                text += " - TargetName: No Targetname\n";
            } else {
                text += &format!(" - Targetname: {}\n", hit.targetname);
            }
            text += &format!("Model: {}\n", hit.model);
            if !hit.globalname.is_empty() {
                text += &format!("Globalname: {}\n", hit.globalname);
            }
            console(eng, &text);
        }
        107 => {
            // v_forward is still that of PreThink, which is v_angle's.
            let (start, end) = in_view(v, 1024.0);
            let tr = eng.trace_line(start, end, IGNORE_MONSTERS, Some(ent));
            let texture = eng.trace_texture(tr.hit, start, end);
            if let Some(texture) = texture {
                console(eng, &format!("Texture: {texture}\n"));
            }
        }
        // Noclip, with more air acceleration.
        200 => {
            let on = v.movetype == MOVETYPE_WALK;
            if let Some(v) = eng.ent_mut(ent) {
                v.movetype = if on { MOVETYPE_NOCLIP } else { MOVETYPE_WALK };
                v.fuser3 = if on { RUN_MODIFIER } else { 0.0 };
            }
            console(eng, if on { "noclip ON\n" } else { "noclip OFF\n" });
        }
        202 => {
            let (start, end) = in_view(v, 128.0);
            let tr = eng.trace_line(start, end, IGNORE_MONSTERS, Some(ent));
            if tr.fraction != 1.0 {
                blood_splat_spawn(game, eng, ent);
            }
        }
        203 => {
            let hit = find_entity_forward(eng, ent)
                .filter(|&e| eng.ent(e).is_some_and(|v| v.takedamage != DAMAGE_NO));
            // SetThink(SUB_Remove), and the time of the next think stays. A player that lives
            // has no next think, and its death or spawn sets another one.
            if let Some(hit) = hit.filter(|e| !actors.players.contains_key(e)) {
                game.removing.insert(hit);
            }
        }
        204 => blood_around(actors.hooks, game, actors.rules.is_multiplayer(), eng, ent),
        255 => give_everything(game, actors, eng, ent),
        _ => {}
    }
}

fn console(eng: &mut dyn EngineApi, text: &str) {
    eng.alert_message(AlertType::Console, &text.raw());
}

/// The eyes of the player `v` and the point `distance` ahead in its view. The end is made from the
/// start as it is before it is rounded.
fn in_view(v: &EntVars, distance: f64) -> ([f32; 3], [f32; 3]) {
    let eyes = [0, 1, 2].map(|i| f64::from(v.origin[i]) + f64::from(v.view_ofs[i]));
    let [forward, _, _] = crate::make_vectors(v.v_angle);
    let end = [0, 1, 2].map(|i| (eyes[i] + f64::from(forward[i]) * distance) as f32);
    (eyes.map(|c| c as f32), end)
}

/// The entity in the view of `ent`, players and monsters included, but not the world.
fn find_entity_forward(eng: &mut dyn EngineApi, ent: u16) -> Option<u16> {
    let v = eng.ent(ent)?;
    let start = [0, 1, 2].map(|i| v.origin[i] + v.view_ofs[i]);
    let [forward, _, _] = crate::make_vectors(v.v_angle);
    let end = [0, 1, 2].map(|i| start[i] + forward[i] * 8192.0);
    let tr = eng.trace_line(start, end, 0, Some(ent));
    (tr.fraction != 1.0 && tr.hit != 0).then_some(tr.hit)
}

/// Impulse 204: blood drips from the player, and 50 traces each to 50, 100 and 150 units in random
/// directions leave blood where they hit.
fn blood_around(
    hooks: &gs_hooks::CombatHooks,
    game: &GameState,
    multiplayer: bool,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let origin = v.origin;
    let own = [0, 1, 2].map(|i| origin[i] + v.view_ofs[i]);
    blood_drips(game, eng, multiplayer, origin, BLOOD_COLOR_RED, 2000);
    for range in [50.0, 100.0, 150.0] {
        for _ in 0..50 {
            let dir = [(); 3].map(|()| f64::from(eng.random_float(-1.0, 1.0) as f32));
            let length = dir.iter().map(|c| c * c).sum::<f64>().sqrt();
            let unit = if length > 0.0 {
                dir.map(|c| c / length)
            } else {
                [0.0, 0.0, -1.0]
            };
            // EyePosition is asked twice for a trace, the end's before the start's.
            let from = crate::questions::eye_position(hooks, eng, ent, own);
            let end = [0, 1, 2].map(|i| from[i] + (unit[i] * range) as f32);
            let eyes = crate::questions::eye_position(hooks, eng, ent, own);
            let tr = eng.trace_line(eyes, end, IGNORE_MONSTERS, Some(ent));
            if tr.fraction < 1.0 {
                blood_decal_trace(hooks, game, eng, &tr, BLOOD_COLOR_RED);
            }
        }
    }
}

/// Impulse 255: each weapon but the old glock, the bomb and the knife, all with full and endless
/// reserves, then the long jump, the defuse kit and the armor.
fn give_everything(game: &mut GameState, actors: &mut Actors, eng: &mut dyn EngineApi, ent: u16) {
    let give = |game: &mut GameState, actors: &mut Actors, eng: &mut dyn EngineApi, name| {
        let (players, rules, ids) = (&mut *actors.players, &*actors.rules, actors.ids);
        give_named_item_ex(game, eng, ids, rules, players, ent, name, actors.hooks);
    };
    for id in WeaponId::ALL {
        if matches!(id, WeaponId::C4 | WeaponId::Knife) {
            continue;
        }
        // None is the old glock, which has no info.
        let Some(info) = game.registry.info(id) else {
            continue;
        };
        give(game, actors, eng, info.name);
        if let Some(player) = actors.players.get_mut(&ent) {
            let rounds = info.max_ammo1;
            give_ammo(
                &game.registry,
                eng,
                actors.ids,
                ent,
                player,
                rounds,
                info.ammo1,
                -1,
                actors.hooks,
            );
        }
    }
    if let Some(player) = actors.players.get_mut(&ent) {
        player.infinite_reserve = true;
    }
    for item in ["item_longjump", "item_thighpack", "item_kevlar"] {
        give(game, actors, eng, item);
    }
}

/// The origin is only assigned: the entity is not linked into the world.
fn blood_splat_spawn(game: &mut GameState, eng: &mut dyn EngineApi, owner: u16) {
    let now = eng.time();
    let Some((origin, angles)) = eng.ent(owner).map(|o| (o.origin, o.v_angle)) else {
        return;
    };
    let Some(e) = eng.create_entity() else {
        return;
    };
    game.set_kind(e, Kind::BloodSplat);
    if let Some(v) = eng.ent_mut(e) {
        v.origin = [origin[0], origin[1], origin[2] + 32.0];
        v.angles = angles;
        v.owner = Some(owner);
        v.nextthink = now + 0.1;
    }
}

/// One blood decal, and the entity goes a tenth of a second later.
pub(crate) fn blood_splat_spray(
    hooks: &gs_hooks::CombatHooks,
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (start, owner) = (v.origin, v.owner);
    let [forward, _, _] = crate::make_vectors(v.angles);
    let end = [0, 1, 2].map(|i| start[i] + forward[i] * 128.0);
    let tr = eng.trace_line(start, end, IGNORE_MONSTERS, owner);
    blood_decal_trace(hooks, game, eng, &tr, BLOOD_COLOR_RED);
    let next = eng.time() + 0.1;
    remove_later(game, eng, ent, next);
}

/// The glow is set on the entity.
pub(crate) fn flashlight_is_on(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent).is_some_and(|v| v.effects & EF_DIMLIGHT != 0)
}

/// Needs mp_flashlight on (FAllowFlashlight) and the suit. The flash timer starts the drain.
fn flashlight_turn_on(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, hud: &mut HudState) {
    if eng.cvar_get_float(CvarRef::Name("mp_flashlight")) == 0.0 {
        return;
    }
    let suit = eng
        .ent(ent)
        .is_some_and(|v| v.weapons & WEAPON_SUIT_BIT != 0);
    if !suit {
        return;
    }
    eng.emit_sound(
        ent,
        CHAN_ITEM,
        SOUND_FLASHLIGHT,
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_DIMLIGHT;
    }
    eng.message(
        MsgDest::One(ent),
        ids.get(Msg::Flashlight),
        &[1, hud.flash_battery as u8],
    );
    hud.flash_light_time = eng.time() + FLASH_DRAIN_TIME;
}

/// The glow clears and the charge timer starts.
pub(crate) fn flashlight_turn_off(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    hud: &mut HudState,
) {
    eng.emit_sound(
        ent,
        CHAN_ITEM,
        SOUND_FLASHLIGHT,
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
    if let Some(v) = eng.ent_mut(ent) {
        v.effects &= !EF_DIMLIGHT;
    }
    eng.message(
        MsgDest::One(ent),
        ids.get(Msg::Flashlight),
        &[0, hud.flash_battery as u8],
    );
    hud.flash_light_time = eng.time() + super::FLASH_CHARGE_TIME;
}

/// The spray of impulse 201, the case inside ImpulseCommands. A spray can starts only when the
/// decal frequency has passed, and only when the trace from the eyes hits something; then the next
/// spray waits decalfrequency seconds.
fn spray(
    game: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let now = eng.time();
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    if now < player.next_decal_time {
        return;
    }
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (start, end) = in_view(v, 128.0);
    let tr = eng.trace_line(start, end, IGNORE_MONSTERS, Some(ent));
    if tr.fraction == 1.0 {
        return;
    }
    let frequency = eng.cvar_get_float(CvarRef::Name("decalfrequency"));
    player.next_decal_time = now + frequency;
    spray_can_spawn(game, eng, ent);
}

/// The can starts at the owner's eyes, with the owner's view angles, and plays its sound on the
/// voice channel. The origin is only a field here: the can is never linked into the world.
fn spray_can_spawn(game: &mut GameState, eng: &mut dyn EngineApi, owner: u16) {
    let Some(o) = eng.ent(owner) else {
        return;
    };
    let origin = [0, 1, 2].map(|i| o.origin[i] + o.view_ofs[i]);
    let angles = o.v_angle;
    let now = eng.time();
    let Some(e) = eng.create_entity() else {
        return;
    };
    game.set_kind(e, Kind::SprayCan);
    if let Some(v) = eng.ent_mut(e) {
        v.origin = origin;
        v.angles = angles;
        v.owner = Some(owner);
        v.frame = 0.0;
        v.nextthink = now + 0.1;
    }
    eng.emit_sound(
        e,
        CHAN_VOICE,
        SOUND_SPRAYER,
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
}

/// The can of a player without a logo paints its one decal, Lambda6, and is removed. The can of a
/// player with one paints picture `pev->frame` of it (UTIL_PlayerDecalTrace) each tenth of a
/// second, and is removed after the last one.
pub(crate) fn spray_can_think(
    hooks: &gs_hooks::CombatHooks,
    game: &mut GameState,
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let owner = v.owner;
    let origin = v.origin;
    let frame = v.frame;
    let [forward, _, _] = crate::make_vectors(v.angles);
    let end = [
        origin[0] + forward[0] * 128.0,
        origin[1] + forward[1] * 128.0,
        origin[2] + forward[2] * 128.0,
    ];
    let frames = owner
        .and_then(|o| players.get(&o))
        .map_or(-1, |p| p.custom_spray_frames);
    let tr = eng.trace_line(origin, end, IGNORE_MONSTERS, owner);
    if frames == -1 {
        decal::decal_trace(hooks, game, eng, &tr, Decal::Lambda6);
        util_remove(game, eng, ent);
        return;
    }
    // UTIL_PlayerDecalTrace with bIsCustom: the frame (an int parameter) is the index itself,
    // not looked up in gDecals.
    if tr.fraction != 1.0 {
        let mut body = vec![TE_PLAYERDECAL, owner.unwrap_or(0) as u8];
        for c in tr.end_pos {
            body.extend(coord(c));
        }
        body.extend(tr.hit.to_le_bytes());
        body.push(frame as i32 as u8);
        eng.message(MsgDest::Broadcast, SVC_TEMPENTITY, &body);
    }
    // pev->frame++ >= nFrames - 1: the old frame is compared.
    if frame >= (frames - 1) as f32 {
        util_remove(game, eng, ent);
        return;
    }
    let next = eng.time() + 0.1;
    if let Some(v) = eng.ent_mut(ent) {
        v.frame += 1.0;
        v.nextthink = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;

    /// A can of a player with two custom frames sends TE_PLAYERDECAL with the player's number, the
    /// hit point, the hit entity and frame 0, then frame 1, and is removed after the last.
    #[test]
    fn a_custom_spray_paints_each_frame_then_is_removed() {
        let mut game = GameState::default();
        let mut eng = Double::new(8);
        eng.walls
            .push(([100.0, -500.0, -500.0], [110.0, 500.0, 500.0]));
        let mut players = BTreeMap::new();
        players.insert(
            1,
            Player {
                custom_spray_frames: 2,
                ..Player::default()
            },
        );
        let can = 3;
        if let Some(v) = eng.ent_mut(can) {
            v.owner = Some(1);
        }
        let mut want = vec![TE_PLAYERDECAL, 1];
        for c in [100.0, 0.0, 0.0] {
            want.extend(coord(c));
        }
        want.extend(0u16.to_le_bytes());
        for frame in 0..2u8 {
            eng.sent.clear();
            spray_can_think(&Default::default(), &mut game, &players, &mut eng, can);
            let mut body = want.clone();
            body.push(frame);
            assert_eq!(eng.sent, vec![(MsgDest::Broadcast, SVC_TEMPENTITY, body)]);
            assert_eq!(eng.marked_for_removal(can), frame == 1, "frame {frame}");
        }
    }
}
