//! CFamas: Spawn, Deploy, SecondaryAttack (the burst toggle), PrimaryAttack, FamasFire, Reload and
//! WeaponIdle. The burst's rounds two and three are FireRemaining's, in `fire_remaining`
//! (glock18.rs), which ItemPostFrame drives from `famas_shoot`.

use crate::questions;
use gs_hooks::surface::{EngineApi, EventArgs};

use super::base;
use super::kick::{self, Kick};
use super::WeaponId;
use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::combat::bullets::{self, Bullet, Shot};
use crate::consts::FL_DUCKING;
use crate::entity::GameState;
use crate::factory::Keys;
use crate::player::anim::{self, Hit, PlayerAnim};
use crate::player::hud::{client_print, HUD_PRINTCENTER};
use crate::player::{Player, DEFAULT_FOV, FL_ONGROUND};
use crate::toggle::length_2d_f64;

/// EF_MUZZLEFLASH (BIT(1)).
const EF_MUZZLEFLASH: i32 = 2;
/// NORMAL_GUN_VOLUME and BRIGHT_GUN_FLASH.
const NORMAL_GUN_VOLUME: i32 = 600;
const BRIGHT_GUN_FLASH: i32 = 512;
/// WPNSTATE_FAMAS_BURST_MODE (bit 4).
const WPNSTATE_FAMAS_BURST_MODE: i32 = 1 << 4;
/// FAMAS_DAMAGE, FAMAS_DAMAGE_BURST and FAMAS_RANGE_MODIFER. The damages are ints in FireBullets3.
/// FireRemaining's rounds use FAMAS_DAMAGE, not the burst.
pub(crate) const DAMAGE: i32 = 30;
const DAMAGE_BURST: i32 = 34;
pub(crate) const RANGE_MODIFIER: f32 = 0.96;
/// FAMAS_RELOAD_TIME and FAMAS_RELOAD.
const FAMAS_RELOAD_TIME: f32 = 3.3;
const FAMAS_RELOAD: i32 = 1;
/// The famas animations: FAMAS_IDLE1 and FAMAS_DRAW.
const FAMAS_IDLE1: i32 = 0;
const FAMAS_DRAW: i32 = 2;
/// FAMAS_ACCURACY_DIVISOR: a float, so the shots are divided as a float.
const FAMAS_ACCURACY_DIVISOR: f32 = 215.0;
/// FAMAS_MAX_SPEED, which GetMaxSpeed returns.
pub(crate) const MAX_SPEED: f32 = 240.0;

/// The m_flAccuracy after `shots_fired` shots: the shots over the divisor, in float (x87, so one
/// rounding), plus the base, clamped at 1.0f.
pub(crate) fn fire_accuracy(shots_fired: i32) -> f32 {
    let accuracy = (f64::from(shots_fired * shots_fired * shots_fired)
        / f64::from(FAMAS_ACCURACY_DIVISOR)
        + f64::from(0.3_f32)) as f32;
    if accuracy > 1.0 {
        1.0
    } else {
        accuracy
    }
}

/// The burst toggle. The center text names the mode it switches to, and the next secondary waits
/// 0.3 s.
pub(crate) fn secondary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    if w.weapon_state & WPNSTATE_FAMAS_BURST_MODE != 0 {
        client_print(eng, actors.ids, ent, HUD_PRINTCENTER, "#Switch_To_FullAuto");
        w.weapon_state &= !WPNSTATE_FAMAS_BURST_MODE;
    } else {
        client_print(
            eng,
            actors.ids,
            ent,
            HUD_PRINTCENTER,
            "#Switch_To_BurstFire",
        );
        w.weapon_state |= WPNSTATE_FAMAS_BURST_MODE;
    }
    w.next_secondary_attack = 0.3;
}

/// The spreads are `0.03 + 0.3 * acc` in the air, `0.03 + 0.07 * acc` moving, and `0.02 * acc`
/// standing. The burst flag is the weapon's WPNSTATE_FAMAS_BURST_MODE.
pub(crate) fn primary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some((weapon_state, accuracy)) =
        game.weapons.get(item).map(|w| (w.weapon_state, w.accuracy))
    else {
        return;
    };
    let Some((flags, velocity)) = eng.ent(ent).map(|v| (v.flags, v.velocity)) else {
        return;
    };
    let burst = weapon_state & WPNSTATE_FAMAS_BURST_MODE != 0;
    let speed = length_2d_f64(velocity);
    let spread = if flags & FL_ONGROUND == 0 {
        base::spread_plus(0.03, 0.3, accuracy)
    } else if speed > 140.0 {
        base::spread_plus(0.03, 0.07, accuracy)
    } else {
        base::spread_by(0.02, accuracy)
    };
    fire(game, actors, eng, ent, item, spread, burst);
}

/// A burst (`bFireBurst`) starts its count at 0 and fires at the 0.55 cycle, with the burst's
/// damage of 34. A single shot adds 0.01 to the spread, and the 0.0825 cycle. The burst's first
/// round records m_fBurstSpread and schedules the next round 0.05 s on.
fn fire(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    spread: f32,
    burst: bool,
) {
    let mut spread = spread;
    let mut cycle = 0.0825;
    let Some(row) = game.weapons.get_mut(item) else {
        return;
    };
    if burst {
        row.famas_shots_fired = 0;
        cycle = 0.55;
    } else {
        spread += 0.01;
    }
    row.delay_fire = true;
    row.shots_fired += 1;
    row.accuracy = fire_accuracy(row.shots_fired);
    if row.clip <= 0 {
        if row.fire_on_empty {
            base::play_empty_sound(game, eng, actors.hooks, ent, item);
            let next = base::get_next_attack_delay(game, eng, item, 0.2);
            if let Some(row) = game.weapons.get_mut(item) {
                row.next_primary_attack = next;
            }
        }
        game.bots
            .on_player_event(actors.hooks, eng, ent, Deed::FiredOnEmpty);
        return;
    }
    row.clip -= 1;
    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_MUZZLEFLASH;
    }

    let Some((v_angle, punch, origin, view_ofs)) = eng
        .ent(ent)
        .map(|v| (v.v_angle, v.punchangle, v.origin, v.view_ofs))
    else {
        return;
    };
    let angles = [0, 1, 2].map(|k| v_angle[k] + punch[k]);
    let [forward, right, up] = crate::make_vectors(angles);
    let src = [0, 1, 2].map(|k| origin[k] + view_ofs[k]);
    let src = questions::gun_position(actors.hooks, eng, ent, src);
    let seed = match actors.players.get_mut(&ent) {
        Some(p) => {
            let hit = Hit {
                group: p.last_hit_group,
                ..Hit::default()
            };
            anim::set_animation(
                &mut game.bots,
                eng,
                &mut p.anim,
                ent,
                PlayerAnim::Attack1,
                &hit,
                actors.hooks,
            );
            p.weapon_volume = NORMAL_GUN_VOLUME;
            p.weapon_flash = BRIGHT_GUN_FLASH;
            p.random_seed
        }
        None => 0,
    };
    let damage = if burst { DAMAGE_BURST } else { DAMAGE };
    // FireBullets3: 8192 units, penetration 2, the 5.56 bullet, and the spread drawn from the
    // shared seed.
    let vec_ret = bullets::fire_bullets3(
        game,
        actors,
        eng,
        ent,
        ent,
        &Shot {
            src,
            dir: forward,
            spread,
            distance: 8192.0,
            penetration: 2,
            bullet: Bullet::Player556mm,
            damage,
            range_modifier: RANGE_MODIFIER,
            pistol: false,
            seed,
            right,
            up,
        },
    );

    // PLAYBACK_EVENT_FULL: the punch is int(punch * 10000000), and bparam1 is FALSE.
    let index = game.weapon_precache[WeaponId::Famas as usize].events[0];
    let punch = eng.ent(ent).map_or([0.0; 3], |v| v.punchangle);
    let flags = base::fire_event_flags(&game.registry, eng, ent, WeaponId::Famas);
    eng.playback_event(
        flags,
        Some(ent),
        index,
        0.0,
        EventArgs {
            fparam1: vec_ret[0],
            fparam2: vec_ret[1],
            iparam1: base::event_int(punch[0], 10_000_000.0),
            iparam2: base::event_int(punch[1], 10_000_000.0),
            bparam1: 0,
            bparam2: 0,
            ..EventArgs::default()
        },
    );

    let next = base::get_next_attack_delay(game, eng, item, cycle);
    if let Some(row) = game.weapons.get_mut(item) {
        row.next_primary_attack = next;
        row.next_secondary_attack = next;
        row.time_weapon_idle = 1.1;
    }
    let (flags, velocity) = eng
        .ent(ent)
        .map_or((0, [0.0; 3]), |v| (v.flags, v.velocity));
    let kick = if length_2d_f64(velocity) > 0.0 {
        Kick {
            up_base: 1.0,
            lateral_base: 0.45,
            up_modifier: 0.275,
            lateral_modifier: 0.05,
            up_max: 4.0,
            lateral_max: 2.5,
            direction_change: 7,
        }
    } else if flags & FL_ONGROUND == 0 {
        Kick {
            up_base: 1.25,
            lateral_base: 0.45,
            up_modifier: 0.22,
            lateral_modifier: 0.18,
            up_max: 5.5,
            lateral_max: 4.0,
            direction_change: 5,
        }
    } else if flags & FL_DUCKING != 0 {
        Kick {
            up_base: 0.575,
            lateral_base: 0.325,
            up_modifier: 0.2,
            lateral_modifier: 0.011,
            up_max: 3.25,
            lateral_max: 2.0,
            direction_change: 8,
        }
    } else {
        Kick {
            up_base: 0.625,
            lateral_base: 0.375,
            up_modifier: 0.25,
            lateral_modifier: 0.0125,
            up_max: 3.5,
            lateral_max: 2.25,
            direction_change: 8,
        }
    };
    kick::kick_back(game, eng, item, &kick, actors.hooks);

    // The burst's first round schedules the next two. The round is `shotsFired`, not the clip, so
    // an empty clip (which returned above) schedules nothing.
    if burst {
        let now = eng.time();
        if let Some(row) = game.weapons.get_mut(item) {
            row.famas_shots_fired += 1;
            row.burst_spread = spread;
            row.famas_shoot = now + 0.05;
        }
    }
}

/// DefaultReload alone looks at the reserve. The SecondaryAttack toggle runs when the player's FOV
/// is not the default, and the accuracy is cleared to 0, not 0.2.
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let clip_size = game.registry.max_clip(WeaponId::Famas);
    if base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        FAMAS_RELOAD,
        FAMAS_RELOAD_TIME,
    ) {
        if let Some(p) = actors.players.get_mut(&ent) {
            anim::set_animation(
                &mut game.bots,
                eng,
                &mut p.anim,
                ent,
                PlayerAnim::Reload,
                &Hit::default(),
                actors.hooks,
            );
        }
        let fov = actors.players.get(&ent).map_or(DEFAULT_FOV, |p| p.hud.fov);
        if fov != DEFAULT_FOV {
            base::secondary_attack(game, actors, eng, ent, item);
        }
        if let Some(row) = game.weapons.get_mut(item) {
            row.accuracy = 0.0;
            row.shots_fired = 0;
            row.delay_fire = false;
        }
    }
}

/// The idle proceeds when the timer has run out (`<=`). `base::weapon_idle` makes the
/// GetAutoaimVector call.
pub(crate) fn weapon_idle(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    base::reset_empty_sound(game, eng, actors.hooks, item);
    let Some(timer) = game.weapons.get(item).map(|w| w.time_weapon_idle) else {
        return;
    };
    if timer > 0.0 {
        return;
    }
    if let Some(row) = game.weapons.get_mut(item) {
        row.time_weapon_idle = 20.0;
    }
    base::send_weapon_anim(
        eng,
        ent,
        item,
        FAMAS_IDLE1,
        base::use_decrement(WeaponId::Famas),
        actors.hooks,
    );
}

/// The shots, the burst state and the accuracy (0.2) are cleared, then DefaultDeploy runs with
/// "carbine" as the extension.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if let Some(row) = game.weapons.get_mut(item) {
        row.shots_fired = 0;
        row.famas_shots_fired = 0;
        row.famas_shoot = 0.0;
    }
    base::set_accuracy(game, item, 0.2);
    base::default_deploy(
        game,
        eng,
        ent,
        player,
        item,
        &base::Deployment {
            view: "models/v_famas.mdl",
            world: "models/p_famas.mdl",
            anim: FAMAS_DRAW,
            ext: "carbine",
            skiplocal: base::use_decrement(WeaponId::Famas),
        },
        hooks,
    )
}

/// The Precache, the model and the default give come from the base Spawn. The burst counters are
/// cleared after it.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    let spawned = base::spawn(game, eng, ent, WeaponId::Famas);
    if let Some(row) = game.weapons.get_mut(ent) {
        row.famas_shots_fired = 0;
        row.famas_shoot = 0.0;
    }
    spawned
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::weapons::info::item_info;
    use crate::weapons::smg_test::{
        press_attack, set_556_reserve, smg_in_hand, IN_ATTACK, IN_RELOAD,
    };
    use crate::Game;
    use gs_hooks::surface::GameDll;

    /// IN_ATTACK2: the secondary attack, which toggles the burst.
    const IN_ATTACK2: i32 = 1 << 11;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    fn sent_text(eng: &Double, needle: &str) -> bool {
        let needle = needle.as_bytes();
        eng.sent
            .iter()
            .any(|(_, _, b)| b.windows(needle.len()).any(|w| w == needle))
    }

    /// The game divides the shots' cube by the float 215.0f, so the accuracy grows
    /// from the first shot, in one x87 expression rounded once, and clamps at 1.0f.
    #[test]
    fn the_accuracy_is_the_float_quotient_plus_the_base_then_clamps() {
        assert_eq!(fire_accuracy(1), 0.30465117_f32);
        assert_eq!(fire_accuracy(2), 0.3372093_f32);
        assert_eq!(fire_accuracy(5), 0.88139534_f32);
        assert_eq!(fire_accuracy(6), 1.0_f32);
    }

    /// The standing spread of a burst is `0.02 * acc`, with the accuracy 0.2 from Deploy, and the
    /// airborne and moving ones are `0.03 + 0.3 * acc` and `0.03 + 0.07 * acc`.
    #[test]
    fn the_spreads_are_the_double_literals_times_the_accuracy() {
        assert!(near(base::spread_by(0.02, 0.2), 0.004));
        assert!(near(base::spread_plus(0.03, 0.3, 0.2), 0.09));
        assert!(near(base::spread_plus(0.03, 0.07, 0.2), 0.044));
    }

    /// A single shot adds 0.01 to the spread, waits the 0.0825 cycle, spends a clip round, and
    /// leaves the reserve alone (FamasFire has no ammo_556nato--).
    #[test]
    fn a_single_shot_spends_a_clip_round_and_no_reserve() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_famas", &Default::default());
        set_556_reserve(&mut game, 60);
        let before = game.state.weapons.get(item).expect("the famas").clip;
        press_attack(&mut game, &mut eng);
        let w = game.state.weapons.get(item).expect("the famas");
        assert_eq!(w.clip, before - 1);
        assert!(
            near(w.next_primary_attack, 0.0825),
            "{}",
            w.next_primary_attack
        );
        assert!(near(w.accuracy, fire_accuracy(1)));
        assert_eq!(w.famas_shoot, 0.0, "a single shot is not a burst");
        assert_eq!(game.players[&1].ammo_556nato, 60);
        assert_eq!(eng.events.len(), 1);
        assert_eq!(eng.events[0].4.bparam1, 0);
    }

    /// The burst toggle switches the mode and prints the name of the new one at the centre, and its
    /// next secondary waits 0.3 s.
    #[test]
    fn the_secondary_attack_toggles_burst_and_prints_the_mode() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_famas", &Default::default());
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK2;
        game.player_post_think(&mut eng, 1);
        let w = game.state.weapons.get(item).expect("the famas");
        assert_eq!(
            w.weapon_state & WPNSTATE_FAMAS_BURST_MODE,
            WPNSTATE_FAMAS_BURST_MODE
        );
        assert!(
            near(w.next_secondary_attack, 0.3),
            "{}",
            w.next_secondary_attack
        );
        assert!(sent_text(&eng, "#Switch_To_BurstFire"));
    }

    /// A burst is three rounds: the first from the trigger at t, the second from ItemPostFrame 0.05
    /// s on, and the third 0.1 s after the second. It costs three clip rounds and none of the
    /// reserve, and the next primary waits the 0.55 burst cycle.
    #[test]
    fn a_burst_fires_three_rounds_and_costs_no_reserve() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        eng.set_time(10.0);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_famas", &Default::default());
        set_556_reserve(&mut game, 60);
        {
            let w = game.state.weapons.get_mut(item).expect("the famas");
            w.weapon_state |= WPNSTATE_FAMAS_BURST_MODE;
            w.clip = 20;
        }
        press_attack(&mut game, &mut eng);
        {
            let w = game.state.weapons.get(item).expect("the famas");
            assert!(near(w.famas_shoot, 10.05), "{}", w.famas_shoot);
            assert!(
                near(w.next_primary_attack, 0.55),
                "{}",
                w.next_primary_attack
            );
            assert!(near(w.burst_spread, 0.004), "{}", w.burst_spread);
        }
        eng.set_time(10.1);
        game.player_post_think(&mut eng, 1);
        eng.set_time(10.25);
        game.player_post_think(&mut eng, 1);

        assert_eq!(eng.events.len(), 3);
        let w = game.state.weapons.get(item).expect("the famas");
        assert_eq!(w.clip, 17);
        assert_eq!(w.famas_shoot, 0.0, "the burst is over");
        assert_eq!(game.players[&1].ammo_556nato, 60);
    }

    /// The reload does nothing with no 5.56 in reserve.
    #[test]
    fn reload_with_no_reserve_does_nothing() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_famas", &Default::default());
        set_556_reserve(&mut game, 0);
        game.state.weapons.get_mut(item).expect("the famas").clip = 5;
        eng.ent_mut(1).expect("client 1").button = IN_RELOAD;
        game.player_post_think(&mut eng, 1);
        assert_eq!(game.state.weapons.get(item).expect("the famas").clip, 5);
    }

    /// The reload fills the clip from the reserve, and clears the accuracy to 0, not 0.2.
    #[test]
    fn reload_with_reserve_fills_the_clip_and_clears_the_accuracy_to_zero() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_famas", &Default::default());
        let max = item_info(WeaponId::Famas).expect("the famas info").max_clip;
        set_556_reserve(&mut game, 60);
        {
            let w = game.state.weapons.get_mut(item).expect("the famas");
            w.clip = 0;
            w.accuracy = 0.6;
            w.shots_fired = 5;
            w.next_primary_attack = -1.0;
        }
        eng.frametime = 0.5;
        eng.ent_mut(1).expect("client 1").button = IN_RELOAD;
        game.player_post_think(&mut eng, 1);
        let mut frames = 0;
        while game.state.weapons.get(item).expect("the famas").in_reload && frames < 20 {
            eng.ent_mut(1).expect("client 1").button = 0;
            game.player_post_think(&mut eng, 1);
            frames += 1;
        }
        assert!(frames >= 6, "3.3 seconds is six half-second frames");
        let w = game.state.weapons.get(item).expect("the famas");
        assert_eq!(w.clip, max);
        assert_eq!(w.accuracy, 0.0);
        assert_eq!(w.shots_fired, 0);
    }

    /// An empty clip clicks with the rifle's dry fire and waits 0.2 seconds.
    #[test]
    fn an_empty_famas_clicks_and_waits_0_2_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_famas", &Default::default());
        game.state.weapons.get_mut(item).expect("the famas").clip = 0;
        eng.set_time(2.0);
        game.player_post_think(&mut eng, 1);
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
        game.player_post_think(&mut eng, 1);
        let dry = eng
            .sounds
            .iter()
            .filter(|s| s.2 == "weapons/dryfire_rifle.wav")
            .count();
        assert_eq!(dry, 1);
        assert!(eng.events.is_empty());
        let next = game
            .state
            .weapons
            .get(item)
            .expect("the famas")
            .next_primary_attack;
        assert!(near(next, 0.2), "{next}");
    }

    /// GetMaxSpeed is FAMAS_MAX_SPEED, 240.
    #[test]
    fn the_famas_max_speed_is_240() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = smg_in_hand(&mut game, &mut eng, "weapon_famas", &Default::default());
        assert_eq!(base::max_speed(&game.state, item), 240.0);
    }
}
