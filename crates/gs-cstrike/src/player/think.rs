//! CBasePlayer::PreThink, ItemPostFrame and PostThink, with the CLIENT_WEAPONS timers.

use crate::questions;
use gs_hooks::surface::{CvarRef, EngineApi};

use super::anim::{
    check_powerups, push_blend, set_animation, studio_frame_advance, studio_process_gait, walk,
    Anim, Hit, PlayerAnim, ACT_FLY,
};
use super::hint;
use super::impulse::impulse_commands;
use super::{
    client_update, death, hud, join, observer, time_damage, water, Ids, Joining, Player,
    DEAD_RESPAWNABLE, FL_ONGROUND, HIDEHUD_FLASHLIGHT, OBS_NONE,
};
use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::bots::BotManager;
use crate::combat::damage::{self, HITGROUP_GENERIC, MAX_PLAYER_SAFE_FALL_SPEED};
use crate::consts::{
    ATTN_NORM, CHAN_ITEM, CONTENTS_WATER, DMG_FALL, FL_CONVEYOR, FL_DUCKING, FL_ONTRAIN,
    FL_WATERJUMP, IN_ATTACK, IN_ATTACK2, IN_DUCK, IN_JUMP, PITCH_NORM, VOL_NORM,
};
use crate::entity::GameState;
use crate::rules;
use crate::weapons::base;

/// `DEAD_DYING`: a dying player's PreThink is PlayerDeathThink's.
const DEAD_DYING: i32 = 1;

/// PLAYER_FALL_PUNCH_THRESHHOLD: the landing speed that starts the splat and the fall check.
const PLAYER_FALL_PUNCH_THRESHHOLD: f32 = 250.0;

/// a live player is DEAD_NO with health.
#[cfg(test)]
fn is_alive(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent)
        .is_some_and(|v| i32::from(v.deadflag) == super::DEAD_NO && v.health > 0.0)
}

/// drop_idle_player: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn drop_idle_player(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &Player,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks.drop_idle_player.dispatch(
        &mut (),
        eng,
        ent,
        "Player idle",
        |_, eng, a_player, a_reason| drop_idle_player_port(eng, ids, a_player, player, a_reason),
    )
}

/// With mp_autokick on: the log line, the notice to every console, then the kick by the user id
/// through the server command buffer.
fn drop_idle_player_port(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &Player,
    reason: &str,
) {
    if eng.cvar_get_float(CvarRef::Name("mp_autokick")) == 0.0 {
        return;
    }
    let who = crate::log_player(eng, ent, player);
    crate::util_log_printf(
        eng,
        format!("\"{who}\" triggered \"Game_idle_kick\" (auto)\n"),
    );
    let name = player.netname.as_str();
    hud::text_msg_all(eng, ids, hud::HUD_PRINTCONSOLE, "#Game_idle_kick", &[name]);
    let id = eng.player_userid(ent);
    if id != -1 {
        eng.server_command(&format!("kick #{id} \"{reason}\"\n"));
    }
}

/// The idle check of PreThink. Every 5 s a living player, or one without a team, that did nothing
/// for longer than the idle period is kicked, but never a bot. Turning the view on both axes counts
/// as doing something. With mp_afk_bomb_drop_time an idle carrier drops the bomb.
fn idle_check(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    time: f32,
) {
    let max_idle = actors.rules.max_idle_period;
    if !actors.players.contains_key(&ent) {
        return;
    }
    // Asked before the time, as the original does.
    let alive = crate::questions::asked_alive(actors.hooks, eng, ent);
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    if player.team.is_some() && !alive {
        return;
    }
    if player.idle_check_time > time && player.idle_check_time != 0.0 {
        return;
    }
    player.idle_check_time = (f64::from(time) + 5.0) as f32;
    if turned_view(player, eng.ent(ent).map_or([0.0; 3], |v| v.v_angle)) {
        player.last_movement = time;
    }
    let last_move = f64::from(time) - f64::from(player.last_movement);
    if !crate::questions::asked_bot(actors.hooks, eng, ent, player)
        && last_move > f64::from(max_idle)
    {
        drop_idle_player(eng, actors.ids, ent, player, actors.hooks);
        player.last_movement = time;
    }
    // IsBombGuy: training never has a bomb carrier for the AFK-drop path, even though its
    // PlayerThink can maintain m_bHasC4 for its scripted C4 exercise.
    if !actors.rules.is_multiplayer() || !player.has_c4 {
        return;
    }
    let afk = eng.cvar_get_float(CvarRef::Name("mp_afk_bomb_drop_time"));
    if afk > 0.0 && last_move > f64::from(afk) && !actors.rules.freeze_period {
        let Actors {
            players,
            rules,
            ids,
            ..
        } = actors;
        crate::weaponbox::drop_player_item(
            game,
            eng,
            ids,
            rules,
            players,
            ent,
            "weapon_c4",
            actors.hooks,
        );
    }
}

/// Whether the view turned on both axes since the last check.
fn turned_view(player: &mut Player, view: [f32; 3]) -> bool {
    let old = std::mem::replace(&mut player.old_view, view);
    let turned = |i: usize| base::since(old[i], view[i]).abs() >= f64::from(0.1_f32);
    turned(0) && turned(1)
}

/// The train controls are in player/train.rs, the think of an observer is in player/observer.rs
/// and PlayerDeathThink is in player/death.rs.
pub(crate) fn pre_think(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    name: &str,
) {
    // The button bits: the buttons that changed since PostThink stored m_afButtonLast; the ones
    // down now are pressed, the ones up now are released.
    let button = eng.ent(ent).map_or(0, |v| v.button);
    let time = eng.time();
    let mut pick = None;
    if let Some(player) = actors.players.get_mut(&ent) {
        let changed = player.button_last ^ button;
        if changed != 0 {
            player.last_movement = time;
        }
        player.button_pressed = changed & button;
        player.button_released = changed & !button;
        // The hint queue: the next hint goes out before PlayerThink.
        hint::update_queue(actors.hooks, eng, actors.ids, ent, player);
    }
    // PlayerThink: CHalfLifeTraining replaces the multiplayer body.
    if actors.rules.is_multiplayer() {
        if let Some(player) = actors.players.get_mut(&ent) {
            actors.rules.player_think_game_over(player, eng, ent);
            let freeze = actors.rules.freeze_period;
            pick = rules::player_think(actors.hooks, player, game, freeze, eng, actors.ids, ent);
        }
    } else {
        actors.rules.training_player_think(
            game,
            eng,
            actors.ids,
            actors.players,
            ent,
            actors.hooks,
        );
    }
    if let Some(slot) = pick {
        join::auto_join(game, actors, eng, ent, name, slot);
    }
    // The game-over return: during the intermission PreThink ends here, so JoiningThink and
    // everything after it wait for the level change.
    if actors.rules.is_game_over() {
        return;
    }
    // JoiningThink.
    if let Some(player) = actors.players.get_mut(&ent) {
        if player.joining != Joining::Joined {
            join::joining_think(player, eng, actors.ids, ent, actors.hooks);
        }
    }
    // The GETINTOGAME state of JoiningThink, which needs the rules and the other players as well as
    // this one.
    if actors
        .players
        .get(&ent)
        .is_some_and(|p| p.joining == Joining::GetIntoGame)
    {
        join::get_into_game(
            actors.players,
            actors.rules,
            eng,
            actors.ids,
            ent,
            game,
            actors.hooks,
        );
    }
    // The mission briefing's button check.
    if let Some(player) = actors.players.get_mut(&ent).filter(|p| p.mission_briefing) {
        if player.button_pressed & (IN_ATTACK | IN_ATTACK2) != 0 {
            player.button_pressed &= !(IN_ATTACK | IN_ATTACK2);
            hud::reset_menu(eng, actors.ids, ent, player);
            player.mission_briefing = false;
        }
    }
    // UTIL_MakeVectors: a gib shooter spreads its gibs along these.
    let v_angle = eng.ent(ent).map_or([0.0; 3], |v| v.v_angle);
    crate::make_vectors(v_angle);
    // ItemPreFrame: empty for every weapon, so the step is only its chain.
    if let Some(item) = actors.players.get(&ent).and_then(|p| p.active) {
        let hooks = actors.hooks;
        hooks
            .item_pre_frame
            .dispatch(&mut (), eng, item, |_, _, _| {});
    }
    // WaterMove: the drowning, bubbles, lava and slime.
    water::water_move(game, actors, eng, ent);

    // The velocity modifier recovers on the ground: a slowed player gains 0.01 a frame, its
    // velocity scales by the new value, and the modifier is capped at 1.0.
    if eng.ent(ent).is_some_and(|v| v.flags & FL_ONGROUND != 0) {
        if let Some(player) = actors.players.get_mut(&ent) {
            if player.velocity_modifier < 1.0 {
                let modvel = (f64::from(player.velocity_modifier) + 0.01) as f32;
                player.velocity_modifier = modvel;
                if let Some(v) = eng.ent_mut(ent) {
                    v.velocity = v.velocity.map(|c| c * modvel);
                }
            }
            if player.velocity_modifier > 1.0 {
                player.velocity_modifier = 1.0;
            }
        }
    }
    idle_check(game, actors, eng, ent, time);

    // The flashlight HUD bit: it follows FAllowFlashlight, which is mp_flashlight != 0.
    if let Some(player) = actors.players.get_mut(&ent) {
        if eng.cvar_get_float(CvarRef::Name("mp_flashlight")) != 0.0 {
            player.hud.hide_hud &= !HIDEHUD_FLASHLIGHT;
        } else {
            player.hud.hide_hud |= HIDEHUD_FLASHLIGHT;
        }
    }
    // UpdateClientData: the m_fInitHUD block, then the client data.
    client_update::update_client_data(game, actors, eng, ent);
    // CheckTimeBasedDamage.
    time_damage::check_time_based_damage(game, actors, eng, ent);
    client_update::check_suit_update(eng, actors.ids, ent, actors.players);
    // So the correct flags get sent to client asap.
    let on_train = actors.players.get(&ent).is_some_and(|p| p.on_train);
    if let Some(v) = eng.ent_mut(ent) {
        if on_train {
            v.flags |= FL_ONTRAIN;
        } else {
            v.flags &= !FL_ONTRAIN;
        }
    }
    death::player_respawn_think(game, actors, eng, ent);
    // Observer Button Handling: an observer's PreThink is only the observer think.
    let observer_mode = eng.ent(ent).map_or(OBS_NONE, |v| v.iuser1);
    let observer_locked = actors.players.get(&ent).is_some_and(|p| p.observer_locked);
    if observer_mode != OBS_NONE && observer_locked {
        observer::think(
            actors.players,
            eng,
            actors.ids,
            &game.weapons,
            ent,
            actors.hooks,
        );
        return;
    }

    // PlayerDeathThink: a dying player's PreThink ends here.
    let deadflag = eng.ent(ent).map_or(0, |v| i32::from(v.deadflag));
    if deadflag >= DEAD_DYING && deadflag != DEAD_RESPAWNABLE {
        death::player_death_think(game, actors, eng, ent);
        return;
    }

    // The edict of the vehicle that the player stands on (CLASS_VEHICLE, which only
    // func_vehicle is), else 0.
    let vehicle = eng.ent(ent).and_then(|v| v.groundentity).filter(|&g| {
        questions::ground_class(actors.hooks, game, eng, g) == questions::CLASS_VEHICLE
    });
    if let Some(v) = eng.ent_mut(ent) {
        v.iuser4 = i32::from(vehicle.unwrap_or(0));
    }

    // Train speed control.
    if !super::train::speed_control(game, actors, eng, ent) {
        return;
    }

    // A respawn above has cleared the buttons.
    let button = eng.ent(ent).map_or(0, |v| v.button);
    if button & IN_JUMP != 0 {
        // The ladder jump has no ladders in CS.
        let (pressed, long_jump) = actors
            .players
            .get(&ent)
            .map_or((0, false), |p| (p.button_pressed, p.long_jump));
        let hooks = actors.hooks;
        hooks
            .player_jump
            .dispatch(&mut (), eng, ent, |_, eng, ent| {
                jump(
                    &mut game.bots,
                    eng,
                    ent,
                    pressed,
                    long_jump,
                    actors.players.get_mut(&ent).map(|p| &mut p.anim),
                    hooks,
                )
            });
    }
    // Duck. No gamedll code sets PFLAG_DUCKING, so its test is always false.
    let flags = eng.ent(ent).map_or(0, |v| v.flags);
    if button & IN_DUCK != 0 || flags & FL_DUCKING != 0 {
        let hooks = actors.hooks;
        hooks
            .player_duck
            .dispatch(&mut (), eng, ent, |_, eng, ent| {
                duck(game, actors, eng, ent, button)
            });
    }
    // m_flFallVelocity: the fall speed while the player is off the ground.
    let fall = eng
        .ent(ent)
        .filter(|v| v.flags & FL_ONGROUND == 0)
        .map(|v| -v.velocity[2]);
    if let (Some(fall), Some(player)) = (fall, actors.players.get_mut(&ent)) {
        player.fall_velocity = fall;
    }
    // CanPlayerBuy(FALSE): on the first frame in which buying is allowed, mark the bit and queue
    // the ordinary (not dead, not override) hint. The bit is tested first, so CanPlayerBuy (which
    // can reset mp_buytime) runs only until it is set.
    let buying = game.map_buying();
    let can_buy = actors.players.get(&ent).is_some_and(|player| {
        player.display_history & hint::DHF_ROUND_STARTED == 0
            && crate::buy::can_player_buy(actors.rules, eng, actors.ids, ent, player, buying, false)
    });
    if can_buy {
        if let Some(player) = actors.players.get_mut(&ent) {
            hint::hint_message(
                actors.hooks,
                eng,
                ent,
                player,
                "#Hint_press_buy_to_purchase",
            );
            player.display_history |= hint::DHF_ROUND_STARTED;
        }
    }
    // The barnacle's velocity zeroing, is skipped: there are no barnacles.
    super::location::update(eng, actors.ids, &game.bots, actors.players, ent, false);
    if let Some(player) = actors.players.get_mut(&ent) {
        super::protection::pre_think(eng, actors.ids, ent, player, actors.hooks);
    }
}

/// The jump's upward speed is set by player movement, not here. So what Jump changes in tinyhlds is
/// the base velocity it adds: the conveyor's and a train's. Its SetAnimation(PLAYER_JUMP) is the
/// jump animation, and SetAnimation(PLAYER_SUPERJUMP) the long jump's.
fn jump(
    bots: &mut BotManager,
    eng: &mut dyn EngineApi,
    ent: u16,
    pressed: i32,
    long_jump: bool,
    anim: Option<&mut Anim>,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    // No jump out of the water, from waist-deep water, or without a new press this frame: the held
    // button does not pogo.
    if v.flags & FL_WATERJUMP != 0 || v.waterlevel >= 2 || pressed & IN_JUMP == 0 {
        return;
    }
    // The player must stand on something.
    let Some(ground) = v.groundentity.filter(|_| v.flags & FL_ONGROUND != 0) else {
        return;
    };
    let (flags, button, velocity) = (v.flags, v.button, v.velocity);
    crate::make_vectors(v.angles);
    if let Some(anim) = anim {
        set_animation(
            bots,
            eng,
            anim,
            ent,
            PlayerAnim::Jump,
            &Hit::default(),
            hooks,
        );
        // The superjump. PFLAG_DUCKING is never set (see PreThink), and no gamedll code writes
        // m_flDuckTime, so it keeps the 0 of the zeroed private data: `gpGlobals->time -
        // m_flDuckTime < 1.0f` holds only in the map's first second.
        let duck_time = 0.0f32;
        if flags & FL_DUCKING != 0
            && long_jump
            && button & IN_DUCK != 0
            && eng.time() - duck_time < 1.0
            && crate::toggle::length_f64(velocity) > 50.0
        {
            set_animation(
                bots,
                eng,
                anim,
                ent,
                PlayerAnim::Superjump,
                &Hit::default(),
                hooks,
            );
        }
    }
    let (conveyor, train, ground_velocity) = match eng.ent(ground) {
        Some(g) => (
            g.flags & FL_CONVEYOR != 0,
            matches!(
                g.classname.as_str(),
                "func_tracktrain" | "func_train" | "func_vehicle"
            ),
            g.velocity,
        ),
        None => (false, false, [0.0; 3]),
    };
    if let Some(v) = eng.ent_mut(ent) {
        let own = v.velocity;
        let base = v.basevelocity;
        if conveyor {
            v.velocity = std::array::from_fn(|i| own[i] + base[i]);
        }
        if train {
            let own = v.velocity;
            v.velocity = std::array::from_fn(|i| ground_velocity[i] + own[i]);
        }
    }
}

/// Its only work is SetAnimation(PLAYER_WALK) while IN_DUCK is held.
fn duck(game: &mut GameState, actors: &mut Actors, eng: &mut dyn EngineApi, ent: u16, button: i32) {
    if button & IN_DUCK != 0 {
        walk(game, actors, eng, ent);
    }
}

/// A player who controls a tank does nothing here. A shield owner whose active item is reloading
/// (IsReloading) and who holds IN_ATTACK2 has m_flNextAttack set to 0, so the reload can be cut by
/// raising the shield. The held weapon's frame runs once m_flNextAttack has passed, after the
/// impulse commands.
fn item_post_frame(game: &mut GameState, actors: &mut Actors, eng: &mut dyn EngineApi, ent: u16) {
    if actors
        .players
        .get(&ent)
        .is_some_and(|p| crate::tank::has_tank(game, &*eng, p))
    {
        return;
    }
    let attack2 = eng.ent(ent).is_some_and(|v| v.button & IN_ATTACK2 != 0);
    if let Some(p) = actors.players.get_mut(&ent) {
        let reloading = p
            .active
            .and_then(|item| game.weapons.get(item))
            .is_some_and(|w| w.in_reload);
        if p.has_shield() && reloading && attack2 {
            p.next_attack = 0.0;
        }
    }
    let next_attack = actors.players.get(&ent).map_or(0.0, |p| p.next_attack);
    if next_attack > 0.0 {
        return;
    }
    impulse_commands(game, actors, eng, ent);
    let Some(item) = actors.players.get(&ent).and_then(|p| p.active) else {
        return;
    };
    base::item_post_frame(game, actors, eng, ent, item);
}

/// Unless the game is over, a live player's tank block (tank.rs post_think) and ItemPostFrame run,
/// then the landing check (`fall`), then its animation (the walk or idle choice, the frame advance
/// and the powerups). The timers of pt_end decay even during game over.
pub(crate) fn post_think(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if let Some(player) = actors.players.get(&ent) {
        let weapon = player.active.and_then(|item| game.weapons.get(item));
        game.bots.meet(ent, player, weapon);
    }
    if !actors.rules.is_game_over() && crate::questions::asked_alive(actors.hooks, eng, ent) {
        crate::tank::post_think(game, actors, eng, ent);
        item_post_frame(game, actors, eng, ent);
        fall(game, actors, eng, ent);
        animate(game, actors, eng, ent);
    }
    pt_end(game, actors, eng, ent);
    crate::bots::events::rush(game, actors, eng);
}

/// The landing check of PostThink. A player who lands at or over the punch threshold splats (a
/// sound). Past the safe speed and outside water they take fall damage (DMG_FALL), and the landing
/// resets their fall velocity.
fn fall(game: &mut GameState, actors: &mut Actors, eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let on_ground = v.flags & FL_ONGROUND != 0;
    let (health, watertype) = (v.health, v.watertype);
    let Some(fall_velocity) = actors.players.get(&ent).map(|p| p.fall_velocity) else {
        return;
    };
    if on_ground && health > 0.0 && fall_velocity >= PLAYER_FALL_PUNCH_THRESHHOLD {
        if watertype != CONTENTS_WATER && fall_velocity > MAX_PLAYER_SAFE_FALL_SPEED {
            let damage = damage::player_fall_damage(eng, actors.hooks, ent, fall_velocity);
            if damage > health {
                eng.emit_sound(
                    ent,
                    CHAN_ITEM,
                    "common/bodysplat.wav",
                    VOL_NORM,
                    ATTN_NORM,
                    0,
                    PITCH_NORM,
                );
            }
            // The player itself is the attacker, and not the world.
            if damage >= 1.0 {
                if let Some(p) = actors.players.get_mut(&ent) {
                    p.last_hit_group = HITGROUP_GENERIC;
                }
                damage::player_take_damage(game, actors, eng, ent, ent, ent, damage, DMG_FALL);
                if let Some(v) = eng.ent_mut(ent) {
                    v.punchangle[0] = 0.0;
                }
                game.bots
                    .on_player_event(actors.hooks, eng, ent, Deed::LandedFromHeight);
            }
        }
        if crate::questions::asked_alive(actors.hooks, eng, ent) {
            walk(game, actors, eng, ent);
        }
    }
    if on_ground {
        if let Some(p) = actors.players.get_mut(&ent) {
            p.fall_velocity = 0.0;
        }
    }
}

/// The walk or idle animation of a living player, then the frame advance and CheckPowerups, which a
/// player that the fall has just killed gets too.
fn animate(game: &mut GameState, actors: &mut Actors, eng: &mut dyn EngineApi, ent: u16) {
    if eng.ent(ent).is_none() {
        return;
    }
    let alive = crate::questions::asked_alive(actors.hooks, eng, ent);
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let moving = v.velocity[0] != 0.0 || v.velocity[1] != 0.0;
    let walking = moving && (v.flags & FL_ONGROUND != 0 || v.waterlevel > 1);
    let standing_gait = v.gaitsequence != ACT_FLY;
    if alive && walking {
        walk(game, actors, eng, ent);
    }
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    let anim = &mut player.anim;
    if alive && !moving && standing_gait {
        let idle = PlayerAnim::Idle;
        set_animation(
            &mut game.bots,
            eng,
            anim,
            ent,
            idle,
            &Hit::default(),
            actors.hooks,
        );
    }
    studio_frame_advance(eng, anim, ent);
    check_powerups(eng, anim, ent);
}

/// The pt_end block of PostThink. Under CLIENT_WEAPONS every held weapon with a predicted timer
/// counts it down by the frame time (its next primary and secondary attacks, and its idle timer
/// unless it is the 1000 sentinel), then the owner's m_flNextAttack.
fn pt_end(game: &mut GameState, actors: &mut Actors, eng: &mut dyn EngineApi, ent: u16) {
    let frametime = eng.frametime();
    let items = actors
        .players
        .get(&ent)
        .map(|p| p.items)
        .unwrap_or_default();
    for head in items.into_iter().flatten() {
        let mut cur = Some(head);
        while let Some(i) = cur {
            let Some(w) = game.weapons.get_mut(i) else {
                break;
            };
            if base::use_decrement(w.id) {
                w.next_primary_attack = (w.next_primary_attack - frametime).max(-1.0);
                w.next_secondary_attack = (w.next_secondary_attack - frametime).max(-0.001);
                if w.time_weapon_idle != 1000.0 {
                    w.time_weapon_idle = (w.time_weapon_idle - frametime).max(-0.001);
                }
            }
            cur = w.next;
        }
    }
    if let Some(p) = actors.players.get_mut(&ent) {
        p.next_attack -= frametime;
        if p.next_attack < -0.001 {
            p.next_attack = -0.001;
        }
    }
    // Track button info so PreThink detects pressed and released buttons, and the gait the
    // animation keeps.
    let (button, gaitsequence) = eng.ent(ent).map_or((0, 0), |v| (v.button, v.gaitsequence));
    if let Some(p) = actors.players.get_mut(&ent) {
        p.button_last = button;
        p.anim.gaitsequence = gaitsequence;
    }
    if let Some(p) = actors.players.get_mut(&ent) {
        studio_process_gait(eng, &mut p.anim, ent);
        push_blend(eng, &p.anim, ent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::{living, Tables};
    use crate::double::Double;

    /// A living player on the ground at 100 health, with a punch and a fall of `fall` speed.
    fn landed(fall: f32) -> (Double, Tables) {
        let mut eng = Double::new(16);
        living(&mut eng, 8);
        eng.cvar_register("mp_falldamage", "1", 0);
        let v = eng.ent_mut(8).expect("a player");
        v.flags = FL_ONGROUND;
        v.punchangle = [5.0, 0.0, 0.0];
        let mut tables = Tables::with_players(&[8]);
        tables.players.get_mut(&8).expect("a player").fall_velocity = fall;
        (eng, tables)
    }

    /// A fall at 700 is 41 of damage (DMG_FALL), the punch is cleared and the landing resets the
    /// fall.
    #[test]
    fn a_fall_at_700_takes_41_and_clears_the_punch_and_the_fall() {
        let (mut eng, mut tables) = landed(700.0);
        let mut game = GameState::default();
        post_think(&mut game, &mut tables.actors(), &mut eng, 8);
        assert_eq!(eng.ent(8).expect("a player").health, 59.0);
        assert_eq!(eng.ent(8).expect("a player").punchangle[0], 0.0);
        assert_eq!(tables.players[&8].fall_velocity, 0.0);
        assert_ne!(tables.players[&8].hud.damage_type & DMG_FALL, 0);
        assert_eq!(
            eng.ent(8).expect("a player").dmg_inflictor,
            Some(8),
            "the one who fell"
        );
    }

    /// A player that the fall kills keeps the death animation: it gets no idle one after it.
    #[test]
    fn a_deadly_fall_ends_in_the_death_animation() {
        let (mut eng, mut tables) = landed(1500.0);
        eng.ent_mut(8).expect("a player").modelindex = 1;
        let player = tables.players.get_mut(&8).expect("a player");
        player.anim.model_index_player = 1;
        let mut game = GameState::default();
        post_think(&mut game, &mut tables.actors(), &mut eng, 8);
        assert!(!is_alive(&eng, 8));
        let dying = crate::player::anim::ACT_DIESIMPLE;
        assert_eq!(tables.players[&8].anim.ideal_activity, dying);
    }

    /// With mp_falldamage 0 a fall hurts nobody.
    #[test]
    fn a_fall_without_fall_damage_does_nothing() {
        let (mut eng, mut tables) = landed(1500.0);
        eng.cvar_set_float(CvarRef::Name("mp_falldamage"), 0.0);
        let mut game = GameState::default();
        post_think(&mut game, &mut tables.actors(), &mut eng, 8);
        assert_eq!(eng.ent(8).expect("a player").health, 100.0);
        assert!(eng.sounds.iter().all(|s| s.2 != "common/bodysplat.wav"));
        assert_eq!(tables.players[&8].fall_velocity, 0.0);
    }

    /// A landing at 400 is under the safe speed: no damage and no punch change, but the
    /// landing still resets the fall.
    #[test]
    fn a_fall_at_400_does_no_damage() {
        let (mut eng, mut tables) = landed(400.0);
        let mut game = GameState::default();
        post_think(&mut game, &mut tables.actors(), &mut eng, 8);
        assert_eq!(eng.ent(8).expect("a player").health, 100.0);
        assert_eq!(eng.ent(8).expect("a player").punchangle[0], 5.0);
        assert_eq!(tables.players[&8].fall_velocity, 0.0);
    }

    /// A fall that does more damage than the player has health splats on the item channel.
    #[test]
    fn a_fall_that_outdoes_the_health_plays_the_splat() {
        let (mut eng, mut tables) = landed(700.0);
        eng.ent_mut(8).expect("a player").health = 30.0;
        let mut game = GameState::default();
        post_think(&mut game, &mut tables.actors(), &mut eng, 8);
        assert!(eng
            .sounds
            .iter()
            .any(|s| s.0 == 8 && s.2 == "common/bodysplat.wav"));
    }

    /// The ideal activity after a ducked jump press at `time`, moving at 100, standing on the
    /// world, with or without the long jump module.
    fn ducked_jump(long_jump: bool, time: f32) -> i32 {
        let mut eng = Double::new(16);
        living(&mut eng, 8);
        eng.set_time(time);
        let v = eng.ent_mut(8).expect("a player");
        v.modelindex = 1;
        v.flags = FL_ONGROUND | FL_DUCKING;
        v.groundentity = Some(0);
        v.button = IN_DUCK | IN_JUMP;
        v.velocity = [100.0, 0.0, 0.0];
        let mut anim = Anim::default();
        jump(
            &mut BotManager::default(),
            &mut eng,
            8,
            IN_JUMP,
            long_jump,
            Some(&mut anim),
            &Default::default(),
        );
        anim.ideal_activity
    }

    /// With the module, a ducked jump at speed while m_flDuckTime (never written, so 0) is under a
    /// second old is PLAYER_SUPERJUMP, ACT_LEAP; without the module, or a second later, it stays
    /// PLAYER_JUMP, ACT_HOP.
    #[test]
    fn a_ducked_long_jump_in_the_first_second_is_a_superjump() {
        const ACT_HOP: i32 = 7;
        const ACT_LEAP: i32 = 8;
        assert_eq!(ducked_jump(true, 0.5), ACT_LEAP);
        assert_eq!(ducked_jump(false, 0.5), ACT_HOP);
        assert_eq!(ducked_jump(true, 1.5), ACT_HOP);
    }

    /// Player 8 holds a usp (edict 20) halfway through its reload, with IN_ATTACK2 down and
    /// 1.5 seconds of m_flNextAttack left; `shield` gives him a shield.
    fn reloading(shield: bool) -> (Double, Tables, GameState) {
        let mut eng = Double::new(32);
        living(&mut eng, 8);
        eng.ent_mut(8).expect("a player").button = IN_ATTACK2;
        let mut game = GameState::default();
        let mut usp = crate::weapons::base::Weapon::new(crate::weapons::WeaponId::Usp);
        usp.owner = Some(8);
        usp.in_reload = true;
        game.weapons.set(20, usp);
        let mut tables = Tables::with_players(&[8]);
        let p = tables.players.get_mut(&8).expect("a player");
        p.active = Some(20);
        p.next_attack = 1.5;
        p.owns_shield = shield;
        (eng, tables, game)
    }

    /// A shield owner reloading with IN_ATTACK2 has m_flNextAttack set to 0, so the held weapon's
    /// frame runs this frame; without the shield it waits out the reload.
    #[test]
    fn attack2_with_a_shield_cuts_the_reload_wait() {
        let (mut eng, mut tables, mut game) = reloading(true);
        item_post_frame(&mut game, &mut tables.actors(), &mut eng, 8);
        assert!(tables.players[&8].next_attack <= 0.0);
        let (mut eng, mut tables, mut game) = reloading(false);
        item_post_frame(&mut game, &mut tables.actors(), &mut eng, 8);
        assert_eq!(tables.players[&8].next_attack, 1.5);
        assert!(game.weapons.get(20).expect("the usp").in_reload);
    }
}
