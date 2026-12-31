//! CC4: the C4 bomb a Terrorist carries. It is armed in a bomb target zone, on the ground, for
//! three seconds, and then planted as a grenade entity (grenade.rs).

use std::collections::BTreeMap;

use gs_hooks::surface::{EngineApi, MsgDest};

use super::base::{self, Deployment};
use super::hegrenade::{ammo_in, ammo_index, player_animation};
use super::inventory::destroy_item;
use super::WeaponId;
use crate::actors::Actors;
use crate::bots::News;
use crate::consts::{
    ATTN_NORM, CHAN_WEAPON, HITGROUP_SHIELD_DISABLED, HITGROUP_SHIELD_ENABLED, IGNORE_MONSTERS,
    PITCH_NORM, VOL_NORM,
};
use crate::decal::coord;
use crate::entity::GameState;
use crate::entvars::{alloc_string, atof};
use crate::factory::Keys;
use crate::multiplay::Rules;
use crate::player::anim::PlayerAnim;
use crate::player::hud::{self, HUD_PRINTCENTER};
use crate::player::observer::{is_observing_player, send_to_in_eye_observers};
use crate::player::signals::{self, SIGNAL_BOMB};
use crate::player::{Ids, Msg, Player, FL_CLIENT, FL_ONGROUND};

/// C4_MAX_SPEED.
const MAX_SPEED: f32 = 250.0;
/// C4_ARMING_ON_TIME.
const ARMING_ON_TIME: f32 = 3.0;
/// The c4_e animations.
const C4_IDLE1: i32 = 0;
const C4_DRAW: i32 = 1;
const C4_DROP: i32 = 2;
const C4_ARM: i32 = 3;
/// BOMB_FLAG_DROPPED and BOMB_FLAG_PLANTED: the flag byte of the BombDrop message.
pub(crate) const BOMB_FLAG_DROPPED: u8 = 0;
pub(crate) const BOMB_FLAG_PLANTED: u8 = 1;
/// SVC_DIRECTOR and DRC_CMD_EVENT.
const SVC_DIRECTOR: u8 = 51;
const DRC_CMD_EVENT: u8 = 2;
/// DRC_FLAG_FACEPLAYER.
const DRC_FLAG_FACEPLAYER: i32 = 1 << 7;
/// The event number of the planted bomb's director message.
const DRC_EVENT_BOMB_PLANTED: i32 = 11;

/// m_bStartedArming, m_fArmedTime and m_bBombPlacedAnimation, the arming state a C4 keeps, with
/// m_bHasShield.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Arming {
    /// m_bStartedArming: the plant button is held and the arming runs.
    pub(crate) started: bool,
    /// m_fArmedTime: when the arming completes.
    pub(crate) armed_time: f32,
    /// m_bBombPlacedAnimation: the placement animation has been sent.
    pub(crate) placed_animation: bool,
    /// m_bHasShield: the C4 was deployed by a shield owner, whose shield hitbox it turned off.
    pub(crate) has_shield: bool,
}

/// These keys share their entvars with `speed`, `noise1` and `target`, so their map order matters.
pub(crate) fn key_value(eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) -> bool {
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    match key {
        "detonatedelay" => v.speed = atof(value),
        "detonatetarget" => v.noise1 = alloc_string(value),
        "defusetarget" => v.target = alloc_string(value),
        _ => return false,
    }
    true
}

/// Through the base spawn; its KeyValue fields are already on pev in map order. A C4 with a
/// targetname waits unseen on the floor: nobody can touch it, and nothing is due.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    if let Some(v) = eng.ent_mut(ent) {
        v.body = 3;
    }
    if eng.ent(ent).is_some_and(|v| v.targetname.is_empty()) {
        let spawned = base::spawn(game, eng, ent, WeaponId::C4);
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = base::WEAPON_TIME_BASE + 0.1;
        }
        return spawned;
    }
    base::spawn_unseen(game, eng, ent, WeaponId::C4)
}

/// A holder who arms the bomb stands still.
pub(super) fn max_speed(arming: &Arming) -> f32 {
    if arming.started {
        1.0
    } else {
        MAX_SPEED
    }
}

/// The arming is cleared and the body is 0. A shield owner's C4 keeps m_bHasShield and turns his
/// shield hitbox off (gamestate HITGROUP_SHIELD_DISABLED). The default deploy then draws the C4.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if let Some(w) = game.weapons.get_mut(item) {
        // has_shield and placed_animation are kept across a deploy.
        w.arming.started = false;
        w.arming.armed_time = 0.0;
    }
    if let Some(v) = eng.ent_mut(item) {
        v.body = 0;
    }
    if player.has_shield() {
        if let Some(w) = game.weapons.get_mut(item) {
            w.arming.has_shield = true;
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.gamestate = HITGROUP_SHIELD_DISABLED;
        }
    }
    base::default_deploy(
        game,
        eng,
        ent,
        player,
        item,
        &Deployment {
            view: "models/v_c4.mdl",
            world: "models/p_c4.mdl",
            anim: C4_DRAW,
            ext: "c4",
            skiplocal: base::use_decrement(WeaponId::C4),
        },
        hooks,
    )
}

/// The arming stops, with its progress bar, and a C4 with no ammo left is destroyed.
/// `m_bHasShield` is read before the destroyed row goes.
pub(crate) fn holster(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    player.next_attack = base::WEAPON_TIME_BASE + 0.5;
    let arming = match game.weapons.get_mut(item) {
        Some(w) => {
            let arming = w.arming;
            w.arming.started = false;
            w.arming.has_shield = false;
            arming
        }
        None => Arming::default(),
    };
    if arming.started {
        end_progress_bar(&game.message_ids, eng, ent, player);
    }
    if ammo_in(player, ammo_index(game, "C4")) == 0 {
        destroy_item(game, eng, rules, ent, player, item, hooks);
    }
    if arming.has_shield {
        if let Some(v) = eng.ent_mut(ent) {
            v.gamestate = HITGROUP_SHIELD_ENABLED;
        }
    }
}

/// The C4 part of DestroyItem: the holder has no bomb any more.
pub(crate) fn forget_bomb(
    ids: &Ids,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    hooks: &gs_hooks::CombatHooks,
) {
    player.has_c4 = false;
    if let Some(v) = eng.ent_mut(ent) {
        v.body = 0;
    }
    hud::status_icon_hide(eng, MsgDest::One(ent), ids, "c4");
    // Without the bomb a Terrorist carries nothing that its enemies may not see.
    let score = crate::rules::score_state(eng, (ent, player), (ent, player.team_index()), hooks);
    for dest in 1..=eng.max_clients() {
        if eng.ent(dest).is_some_and(|v| v.flags & FL_CLIENT != 0) {
            hud::score_attrib(eng, ids, MsgDest::One(dest), ent, score);
        }
    }
    end_progress_bar(ids, eng, ent, player);
}

/// SetProgressBarTime(0) for a player who is taken out of the table, so the observers come
/// from the engine's clients.
fn end_progress_bar(ids: &Ids, eng: &mut dyn EngineApi, ent: u16, player: &mut Player) {
    player.progress_start = 0.0;
    player.progress_end = 0.0;
    let none = 0i16.to_le_bytes();
    eng.message(MsgDest::One(ent), ids.get(Msg::BarTime), &none);
    for observer in 1..=eng.max_clients() {
        if is_observing_player(eng, observer, ent) {
            eng.message(MsgDest::One(observer), ids.get(Msg::BarTime), &none);
        }
    }
}

/// Takes one C4 from the holder's ammo at `index`, and returns what is left.
fn take_ammo(actors: &mut Actors, ent: u16, index: i32) -> i32 {
    let Some(p) = actors.players.get_mut(&ent) else {
        return 0;
    };
    let Some(slot) = usize::try_from(index).ok().and_then(|i| p.ammo.get_mut(i)) else {
        return 0;
    };
    *slot -= 1;
    *slot
}

/// The bar's start and end go to the player (zero when `time` is 0), the time goes to the player as
/// BarTime, and to each observer in-eye on it.
pub(crate) fn set_progress_bar_time(
    eng: &mut dyn EngineApi,
    players: &mut BTreeMap<u16, Player>,
    ids: &Ids,
    ent: u16,
    time: i16,
) {
    let now = eng.time();
    if let Some(p) = players.get_mut(&ent) {
        if time != 0 {
            p.progress_start = now;
            p.progress_end = f32::from(time) + now;
        } else {
            p.progress_start = 0.0;
            p.progress_end = 0.0;
        }
    }
    eng.message(
        MsgDest::One(ent),
        ids.get(Msg::BarTime),
        &time.to_le_bytes(),
    );
    send_to_in_eye_observers(players, eng, ids, ent, Msg::BarTime, &time.to_le_bytes());
}

fn client_print_center(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, msg: &str) {
    hud::client_print(eng, ids, ent, HUD_PRINTCENTER, msg);
}

/// Whether the holder stands in a bomb zone: its signal state has the bomb bit.
fn in_bomb_zone(actors: &Actors, ent: u16) -> bool {
    actors
        .players
        .get(&ent)
        .is_some_and(|p| p.signals.get_state() & SIGNAL_BOMB == SIGNAL_BOMB)
}

/// Whether the holder can plant where he is. One without FL_ONGROUND still stands on
/// something when he does not move up or down and the world has a floor below him.
fn on_ground(eng: &mut dyn EngineApi, ent: u16) -> bool {
    let Some(v) = eng.ent(ent) else {
        return false;
    };
    if v.flags & FL_ONGROUND != 0 {
        return true;
    }
    let (origin, velocity) = (v.origin, v.velocity);
    let below = [origin[0], origin[1], (f64::from(origin[2]) - 8192.0) as f32];
    let tr = eng.trace_line(origin, below, IGNORE_MONSTERS, Some(ent));
    tr.fraction != 1.0 && velocity[2] == 0.0
}

/// ResetMaxSpeed on the holder, at the C4's GetMaxSpeed.
fn reset_max_speed(
    game: &GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    base::reset_max_speed_at(game, actors, eng, ent, item);
}

/// The arming starts when the holder is on the ground in a bomb zone, and runs for three
/// seconds while the holder is frozen. The plant follows the arming's end, and a holder who
/// leaves the zone or the ground cancels it.
pub(crate) fn primary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let index = ammo_index(game, "C4");
    if base::owner_ammo(actors, ent, index) <= 0 {
        return;
    }
    let Some(arming) = game.weapons.get(item).map(|w| w.arming) else {
        return;
    };
    let in_zone = in_bomb_zone(actors, ent);
    let ground = on_ground(eng, ent);
    let place = ground && in_zone;
    let now = eng.time();
    let skiplocal = base::use_decrement(WeaponId::C4);
    let ids = actors.ids;

    if !arming.started {
        if !in_zone {
            client_print_center(eng, ids, ent, "#C4_Plant_At_Bomb_Spot");
            delay_next_primary(game, eng, item, 1.0);
            return;
        }
        if !ground {
            client_print_center(eng, ids, ent, "#C4_Plant_Must_Be_On_Ground");
            delay_next_primary(game, eng, item, 1.0);
            return;
        }
        if let Some(w) = game.weapons.get_mut(item) {
            w.arming = Arming {
                started: true,
                armed_time: now + ARMING_ON_TIME,
                placed_animation: false,
                has_shield: w.arming.has_shield,
            };
        }
        // The player arming animation, then the freeze at a speed of 1.
        base::send_weapon_anim(eng, ent, item, C4_ARM, skiplocal, actors.hooks);
        reset_max_speed(game, actors, eng, ent, item);
        player_animation(game, eng, actors, ent, PlayerAnim::Attack1);
        set_progress_bar_time(eng, actors.players, ids, ent, ARMING_ON_TIME as i16);
    } else if place {
        if arming.armed_time <= now {
            plant(game, actors, eng, ent, item);
            // --m_rgAmmo; the weapon is retired with the last C4.
            if take_ammo(actors, ent, index) <= 0 {
                base::retire_held_weapon(game, actors, eng, ent, item);
                return;
            }
        } else if f64::from(arming.armed_time) - 0.75 <= f64::from(now) && !arming.placed_animation
        {
            // The placement animation starts 0.75 seconds before the end.
            if let Some(w) = game.weapons.get_mut(item) {
                w.arming.placed_animation = true;
            }
            base::send_weapon_anim(eng, ent, item, C4_DROP, skiplocal, actors.hooks);
            player_animation(game, eng, actors, ent, PlayerAnim::HoldBomb);
        }
    } else {
        // Left the zone or the ground: the arming is cancelled.
        if in_zone {
            client_print_center(eng, ids, ent, "#C4_Plant_Must_Be_On_Ground");
        } else {
            client_print_center(eng, ids, ent, "#C4_Arming_Cancelled");
        }
        let placed = game
            .weapons
            .get(item)
            .is_some_and(|w| w.arming.placed_animation);
        if let Some(w) = game.weapons.get_mut(item) {
            w.arming.started = false;
        }
        delay_next_primary(game, eng, item, 1.5);
        reset_max_speed(game, actors, eng, ent, item);
        set_progress_bar_time(eng, actors.players, ids, ent, 0);
        player_animation(game, eng, actors, ent, PlayerAnim::HoldBomb);
        let anim = if placed { C4_DRAW } else { C4_IDLE1 };
        base::send_weapon_anim(eng, ent, item, anim, skiplocal, actors.hooks);
        return;
    }

    delay_next_primary(game, eng, item, 0.3);
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle = crate::plus(base::WEAPON_TIME_BASE, eng.random_float(10.0, 15.0));
    }
}

fn delay_next_primary(game: &mut GameState, eng: &dyn EngineApi, item: u16, delay: f32) {
    let next = base::get_next_attack_delay(game, eng, item, delay);
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_primary_attack = next;
    }
}

/// The plant. The bomb is shot as a grenade at the holder's origin, turned a quarter away from his
/// yaw, and the director, the bomb drop and the plant sound follow. The round's bomb state and the
/// holder's C4 are cleared, and the holder is released from the freeze. The ammo is taken by the
/// caller.
fn plant(game: &mut GameState, actors: &mut Actors, eng: &mut dyn EngineApi, ent: u16, item: u16) {
    let ids = actors.ids;
    if let Some(w) = game.weapons.get_mut(item) {
        w.arming.started = false;
        w.arming.armed_time = 0.0;
    }
    crate::multiplay::end::broadcast(eng, ids, "BOMBPL");
    if let Some(p) = actors.players.get_mut(&ent) {
        p.has_c4 = false;
    }
    // A map detonatedelay overwrites the round's C4 timer, and the overwrite stays.
    let speed = eng.ent(item).map_or(0.0, |v| v.speed);
    if speed != 0.0 {
        actors.rules.c4_timer = speed as i32;
    }
    let timer = actors.rules.c4_timer;
    let target = actors.players.get(&ent).and_then(|p| p.cur_bomb_target);
    let (origin, yaw) = eng
        .ent(ent)
        .map_or(([0.0; 3], 0.0), |v| (v.origin, v.angles[1]));
    let angles = [0.0, (f64::from(yaw) - 90.0) as f32, 0.0];
    let Some(bomb) = crate::bomb::shoot_satchel_charge(
        game,
        eng,
        ent,
        origin,
        angles,
        timer,
        target,
        actors.hooks,
    ) else {
        return;
    };
    actors.rules.look_for_bomb(game);
    let bomb_origin = eng.ent(bomb).map_or([0.0; 3], |v| v.origin);

    let mut director = vec![9, DRC_CMD_EVENT];
    director.extend_from_slice(&(ent as i16).to_le_bytes());
    director.extend_from_slice(&0i16.to_le_bytes());
    director.extend_from_slice(&(DRC_FLAG_FACEPLAYER | DRC_EVENT_BOMB_PLANTED).to_le_bytes());
    eng.message(MsgDest::Spec, SVC_DIRECTOR, &director);

    let mut drop = Vec::with_capacity(7);
    for axis in bomb_origin {
        drop.extend_from_slice(&coord(axis));
    }
    drop.push(BOMB_FLAG_PLANTED);
    eng.message(MsgDest::All, ids.get(Msg::BombDrop), &drop);
    // The client hides the timer on BombDrop, so the countdown follows it.
    crate::bomb::sync_bomb_timer(game, actors, eng);
    // UTIL_ClientPrintAll HUD_PRINTCENTER "#Bomb_Planted".
    hud::text_msg_all(eng, ids, HUD_PRINTCENTER, "#Bomb_Planted", &[]);
    // TheBots->OnEvent(EVENT_BOMB_PLANTED).
    crate::bots::tell(game, actors, eng, News::BombPlanted { player: ent, bomb });
    // The Planted_The_Bomb log line, with the team always TERRORIST.
    let name = actors
        .players
        .get(&ent)
        .map_or(String::new(), |p| p.netname.clone());
    crate::log_triggered(eng, ent, &name, "TERRORIST", "Planted_The_Bomb");

    actors.rules.bomb_dropped = false;
    eng.emit_sound(
        item,
        CHAN_WEAPON,
        "weapons/c4_plant.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
    if let Some(v) = eng.ent_mut(ent) {
        v.body = 0;
    }
    reset_max_speed(game, actors, eng, ent, item);
    signals::set_bomb_icon(eng, &*actors, ent, false);
}

/// A holder who lets go of the plant button cancels the arming. When the idle is due, a holder with
/// no C4 retires the weapon; otherwise the idle animation is sent every 20 seconds.
pub(crate) fn weapon_idle(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let skiplocal = base::use_decrement(WeaponId::C4);
    let Some(arming) = game.weapons.get(item).map(|w| w.arming) else {
        return;
    };
    if arming.started {
        if let Some(w) = game.weapons.get_mut(item) {
            w.arming.started = false;
        }
        reset_max_speed(game, actors, eng, ent, item);
        delay_next_primary(game, eng, item, 1.0);
        set_progress_bar_time(eng, actors.players, actors.ids, ent, 0);
        let anim = if arming.placed_animation {
            C4_DRAW
        } else {
            C4_IDLE1
        };
        base::send_weapon_anim(eng, ent, item, anim, skiplocal, actors.hooks);
    }

    let due = game
        .weapons
        .get(item)
        .is_some_and(|w| w.time_weapon_idle <= base::WEAPON_TIME_BASE);
    if !due {
        return;
    }
    let index = ammo_index(game, "C4");
    if base::owner_ammo(actors, ent, index) <= 0 {
        base::retire_held_weapon(game, actors, eng, ent, item);
        return;
    }
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle = base::WEAPON_TIME_BASE + 20.0;
    }
    base::send_weapon_anim(eng, ent, item, C4_IDLE1, skiplocal, actors.hooks);
}

#[cfg(test)]
mod tests {
    use super::*;
    use gs_hooks::surface::{CvarRef, GameDll};

    use crate::double::Double;
    use crate::weapons::smg_test::{smg_in_hand, IN_ATTACK};
    use crate::Game;

    /// A T with one C4 in hand, on the ground at the origin. The holder stands in a bomb zone when
    /// `in_zone` is set (the zone's signal through SIGNAL_BOMB).
    fn c4_in_hand(game: &mut Game, eng: &mut Double, in_zone: bool) -> u16 {
        let item = smg_in_hand(game, eng, "weapon_c4", &Default::default());
        let index = game.state.registry.ammo_index(Some("C4")) as usize;
        let player = game.players.get_mut(&1).expect("client 1");
        player.ammo[index] = 1;
        crate::weapons::ammo::tabulate_ammo(&game.state.registry, player);
        player.has_c4 = true;
        if in_zone {
            player.signals.signal(SIGNAL_BOMB);
            player.signals.update();
        }
        eng.set_time(10.0);
        item
    }

    /// Advances the clock in 0.1 second steps to `to`, with the plant button held or released. A
    /// holder in a zone is touched again every frame (the trigger's Touch sets the signal each
    /// time), so the bomb signal is set before each pre think, which counts the weapon delays down
    /// and runs HandleSignals. Then the post think runs the item's post frame.
    fn step_to(game: &mut Game, eng: &mut Double, to: f32, held: bool) {
        while eng.time() < to - 1e-3 {
            let t = eng.time() + 0.1;
            eng.set_time(t);
            eng.frametime = 0.1;
            let player = game.players.get_mut(&1).expect("client 1");
            if player.signals.get_state() & SIGNAL_BOMB != 0 {
                player.signals.signal(SIGNAL_BOMB);
            }
            game.player_pre_think(eng, 1);
            eng.ent_mut(1).expect("client 1").button = if held { IN_ATTACK } else { 0 };
            game.player_post_think(eng, 1);
        }
    }

    /// Whether a message of `kind` was sent whose body contains `needle`.
    fn sent_with(eng: &Double, kind: u8, needle: &[u8]) -> bool {
        eng.sent
            .iter()
            .any(|(_, k, body)| *k == kind && body.windows(needle.len()).any(|w| w == needle))
    }

    /// A shield owner's C4 deploy turns his shield hitbox off and keeps m_bHasShield; the holster
    /// turns it back on and clears the flag.
    #[test]
    fn a_shield_owner_deploying_the_c4_disables_the_shield_hitbox() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = c4_in_hand(&mut game, &mut eng, false);
        let player = game.players.get_mut(&1).expect("client 1");
        player.owns_shield = true;
        eng.ent_mut(1).expect("client 1").gamestate = HITGROUP_SHIELD_ENABLED;
        deploy(
            &mut game.state,
            &mut eng,
            1,
            player,
            item,
            &Default::default(),
        );
        assert_eq!(
            eng.ent(1).expect("client 1").gamestate,
            HITGROUP_SHIELD_DISABLED
        );
        assert!(
            game.state
                .weapons
                .get(item)
                .expect("the c4")
                .arming
                .has_shield
        );
        holster(
            &mut game.state,
            &mut eng,
            &game.rules,
            1,
            player,
            item,
            &Default::default(),
        );
        assert_eq!(
            eng.ent(1).expect("client 1").gamestate,
            HITGROUP_SHIELD_ENABLED
        );
        assert!(
            !game
                .state
                .weapons
                .get(item)
                .expect("the c4")
                .arming
                .has_shield
        );
    }

    /// Test (b): holding attack for three seconds on the ground in a bomb zone plants the C4. The
    /// arming starts with BarTime 3 (SetProgressBarTime) and the plant runs once the armed time has
    /// come, which places a grenade entity at the feet, takes the C4 from the holder, and sends the
    /// plant messages BOMBPL, BombDrop and "#Bomb_Planted".
    #[test]
    fn holding_attack_for_three_seconds_in_a_bomb_zone_plants_the_c4() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = c4_in_hand(&mut game, &mut eng, true);
        let bar_time = game.ids.get(Msg::BarTime);
        let text = game.ids.get(Msg::TextMsg);

        step_to(&mut game, &mut eng, 10.1, true);
        assert!(
            sent_with(&eng, bar_time, &[3, 0]),
            "the arming starts the three second bar"
        );
        assert!(game
            .state
            .weapons
            .get(item)
            .is_some_and(|w| w.arming.started));

        step_to(&mut game, &mut eng, 12.5, true);
        assert!(
            game.state.grenades.is_empty(),
            "nothing is planted before the arming ends"
        );

        step_to(&mut game, &mut eng, 13.5, true);
        assert_eq!(
            game.state.grenades.len(),
            1,
            "the C4 is planted as a grenade entity"
        );
        assert!(!game.players[&1].has_c4, "the C4 leaves the holder");
        assert!(sent_with(
            &eng,
            game.ids.get(Msg::BombDrop),
            &[BOMB_FLAG_PLANTED]
        ));
        assert!(sent_with(&eng, text, b"#Bomb_Planted"));
        assert!(sent_with(
            &eng,
            game.ids.get(Msg::SendAudio),
            b"%!MRAD_BOMBPL"
        ));
    }

    /// The plant logs Planted_The_Bomb with the team always TERRORIST.
    #[test]
    fn the_plant_logs_planted_the_bomb() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        c4_in_hand(&mut game, &mut eng, true);
        game.players.get_mut(&1).expect("client 1").netname = "Bob".to_string();
        eng.user_ids.insert(1, 3);
        eng.alerts.clear();
        step_to(&mut game, &mut eng, 13.5, true);
        let logged: Vec<&str> = eng
            .alerts
            .iter()
            .filter(|(kind, _)| *kind == gs_hooks::surface::AlertType::Logged)
            .map(|(_, line)| line.as_str())
            .collect();
        assert_eq!(
            logged,
            ["\"Bob<3><STEAM_ID_LAN><TERRORIST>\" triggered \"Planted_The_Bomb\"\n"]
        );
    }

    /// Test (c): letting go of attack early cancels the arming (in WeaponIdle, the progress bar
    /// goes back to 0), and no bomb is planted. The holder keeps the C4. Pressing the plant button
    /// out of a zone prints "#C4_Plant_At_Bomb_Spot" and does not arm.
    #[test]
    fn releasing_attack_early_cancels_the_arming_and_plants_nothing() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = c4_in_hand(&mut game, &mut eng, true);
        let bar_time = game.ids.get(Msg::BarTime);

        step_to(&mut game, &mut eng, 11.0, true);
        step_to(&mut game, &mut eng, 14.0, false);

        assert!(
            game.state.grenades.is_empty(),
            "a released arming plants nothing"
        );
        assert!(game.players[&1].has_c4, "the holder keeps the C4");
        assert!(game
            .state
            .weapons
            .get(item)
            .is_some_and(|w| !w.arming.started));
        assert!(
            sent_with(&eng, bar_time, &[0, 0]),
            "the progress bar is reset"
        );
    }

    /// Test (c), second half: the plant button outside a bomb zone prints the spot message and
    /// nothing is armed.
    #[test]
    fn pressing_the_plant_button_out_of_a_zone_prints_and_plants_nothing() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = c4_in_hand(&mut game, &mut eng, false);

        step_to(&mut game, &mut eng, 10.1, true);
        step_to(&mut game, &mut eng, 13.5, true);

        assert!(sent_with(
            &eng,
            game.ids.get(Msg::TextMsg),
            b"#C4_Plant_At_Bomb_Spot"
        ));
        assert!(game.state.grenades.is_empty());
        assert!(game.players[&1].has_c4);
        assert!(game
            .state
            .weapons
            .get(item)
            .is_some_and(|w| !w.arming.started));
    }

    /// The holder stands still while he arms the bomb, and walks again after.
    #[test]
    fn the_holder_stands_still_while_he_arms_the_c4() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        c4_in_hand(&mut game, &mut eng, true);
        step_to(&mut game, &mut eng, 11.0, true);
        assert_eq!(eng.ent(1).expect("client 1").maxspeed, 1.0);
        step_to(&mut game, &mut eng, 11.5, false);
        assert_eq!(eng.ent(1).expect("client 1").maxspeed, MAX_SPEED);
    }

    /// A holder without FL_ONGROUND may plant when he has no vertical speed and a floor is below
    /// him.
    #[test]
    fn a_holder_at_rest_above_a_floor_can_plant() {
        let arms = |speed: f32| {
            let mut game = Game::default();
            let mut eng = Double::new(32);
            let item = c4_in_hand(&mut game, &mut eng, true);
            eng.walls
                .push(([-4096.0, -4096.0, -200.0], [4096.0, 4096.0, -100.0]));
            let v = eng.ent_mut(1).expect("client 1");
            v.flags &= !FL_ONGROUND;
            v.velocity[2] = speed;
            step_to(&mut game, &mut eng, 10.1, true);
            game.state.weapons.get(item).expect("the c4").arming.started
        };
        assert!(arms(0.0));
        assert!(!arms(-50.0));
    }

    /// With mp_show_bomb_timer the plant shows the time of the bomb to every player, and
    /// mp_show_scenarioicon makes the icon of the bomb flash.
    #[test]
    fn a_planted_bomb_shows_its_timer_and_flashes_its_icon() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        c4_in_hand(&mut game, &mut eng, true);
        for (name, value) in [
            ("mp_show_bomb_timer", "1"),
            ("mp_show_scenarioicon", "1"),
            ("mp_c4timer", "40"),
        ] {
            eng.cvar_set_string(CvarRef::Name(name), value);
        }
        eng.sent.clear();
        step_to(&mut game, &mut eng, 13.5, true);
        let ids = game.ids;
        let bodies = |eng: &Double, msg| -> Vec<Vec<u8>> {
            let kind = ids.get(msg);
            let of_kind = eng.sent.iter().filter(|(_, k, _)| *k == kind);
            of_kind.map(|(_, _, body)| body.clone()).collect()
        };
        assert_eq!(bodies(&eng, Msg::ShowTimer), [b""]);
        let seconds = game.rules.c4_timer as i16;
        assert_eq!(bodies(&eng, Msg::RoundTime), [seconds.to_le_bytes()]);

        let bomb = *game.state.grenades.keys().next().expect("the bomb");
        eng.sent.clear();
        game.think(&mut eng, bomb);
        let mut icon = b"\x01bombticking\0\xff".to_vec();
        icon.extend([139, 0, 0, 0]);
        assert_eq!(bodies(&eng, Msg::Scenario), [icon]);
    }

    /// A C4 with a targetname waits unseen, and no one can touch it.
    #[test]
    fn a_c4_with_a_targetname_is_not_seen() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        game.key_value(&mut eng, 9, "classname", "weapon_c4");
        game.key_value(&mut eng, 9, "targetname", "bomb");
        game.spawn(&mut eng, 9);
        let v = eng.ent(9).expect("the c4");
        assert_ne!(v.effects & crate::consts::EF_NODRAW, 0);
        assert_eq!(v.solid, crate::consts::SOLID_NOT);
    }
}
