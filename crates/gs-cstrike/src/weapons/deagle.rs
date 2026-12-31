//! CDEAGLE. Its Spawn, Deploy, PrimaryAttack, fire, Reload and WeaponIdle are ported here.

use crate::questions;
use gs_hooks::surface::{EngineApi, EventArgs};

use super::base;
use super::WeaponId;
use crate::actors::Actors;
use crate::bots::events::Deed;
use crate::combat::bullets::{self, Bullet, Shot};
use crate::consts::FL_DUCKING;
use crate::entity::GameState;
use crate::factory::Keys;
use crate::player::anim::{self, Hit, PlayerAnim};
use crate::player::{Player, FL_ONGROUND};
use crate::toggle::length_2d_f64;

/// FEV_NOTHOST: the shooter predicts the event, so the server does not send it back.
const FEV_NOTHOST: i32 = 1;
/// EF_MUZZLEFLASH.
const EF_MUZZLEFLASH: i32 = 2;
/// BIG_EXPLOSION_VOLUME and NORMAL_GUN_FLASH.
const BIG_EXPLOSION_VOLUME: i32 = 2048;
const NORMAL_GUN_FLASH: i32 = 256;
/// DEAGLE_DAMAGE, DEAGLE_RANGE_MODIFER and DEAGLE_RELOAD_TIME.
const DEAGLE_DAMAGE: i32 = 54;
const DEAGLE_RANGE_MODIFER: f32 = 0.81;
const DEAGLE_RELOAD_TIME: f32 = 2.2;
/// The animations of the deagle (deagle_e): DEAGLE_IDLE1, DEAGLE_RELOAD and DEAGLE_DRAW.
const DEAGLE_IDLE1: i32 = 0;
const DEAGLE_RELOAD: i32 = 4;
const DEAGLE_DRAW: i32 = 5;
/// The shield animations of the deagle (deagle_shield_e).
const SHIELD_IDLE_UP: i32 = 6;
pub(crate) const SHIELD_UP: i32 = 7;
pub(crate) const SHIELD_DOWN: i32 = 8;
/// The maximum speed of the deagle (DEAGLE_MAX_SPEED).
const DEAGLE_MAX_SPEED: f32 = 250.0;

/// The spread is the player's state: in the air, moving, ducking, else standing. Each is the
/// cone of `(1 - m_flAccuracy)` times the state's factor.
pub(crate) fn primary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some(accuracy) = game.weapons.get(item).map(|w| w.accuracy) else {
        return;
    };
    let Some((flags, velocity)) = eng.ent(ent).map(|v| (v.flags, v.velocity)) else {
        return;
    };
    let spread = if flags & FL_ONGROUND == 0 {
        base::scaled(1.5, accuracy)
    } else if length_2d_f64(velocity) > 0.0 {
        base::scaled(0.25, accuracy)
    } else if flags & FL_DUCKING != 0 {
        base::scaled(0.115, accuracy)
    } else {
        base::scaled(0.13, accuracy)
    };
    fire(game, actors, eng, ent, item, spread, 0.3);
}

/// The raise or the lower of the shield (ShieldSecondaryFire), which does nothing without one.
pub(crate) fn secondary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some(p) = actors.players.get_mut(&ent) else {
        return;
    };
    base::shield_secondary_fire(
        game,
        eng,
        actors.rules,
        ent,
        p,
        item,
        SHIELD_UP,
        SHIELD_DOWN,
        actors.hooks,
    );
}

/// The fire bookkeeping runs once per frame (`++m_iShotsFired > 1` returns), the accuracy falls
/// with the time since the last shot and is clamped, and an empty clip only clicks.
fn fire(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    spread: f32,
    cycle: f32,
) {
    let cycle = cycle - 0.075;
    let now = eng.time();
    let Some(row) = game.weapons.get_mut(item) else {
        return;
    };
    row.shots_fired += 1;
    if row.shots_fired > 1 {
        return;
    }
    // The accuracy falls with the time since the last shot, and is clamped.
    if row.last_fire != 0.0 {
        let since = base::since(now, row.last_fire);
        row.accuracy = base::worn(row.accuracy, since, (0.4, 0.35), (0.55, 0.9));
    }
    row.last_fire = now;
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
    let clip_empty = row.clip == 0;

    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_MUZZLEFLASH;
    }
    // UTIL_MakeVectors(v_angle + punchangle) and GetGunPosition, origin + view_ofs.
    let Some((v_angle, punch, origin, view_ofs)) = eng
        .ent(ent)
        .map(|v| (v.v_angle, v.punchangle, v.origin, v.view_ofs))
    else {
        return;
    };
    let aim = [0, 1, 2].map(|k| v_angle[k] + punch[k]);
    let [forward, right, up] = crate::make_vectors(aim);
    let Some(p) = actors.players.get_mut(&ent) else {
        return;
    };
    // SetPlayerShieldAnim before the attack animation.
    base::set_player_shield_anim(game, p, item, "shieldgun");
    anim::set_animation(
        &mut game.bots,
        eng,
        &mut p.anim,
        ent,
        PlayerAnim::Attack1,
        &Hit::default(),
        actors.hooks,
    );
    p.weapon_volume = BIG_EXPLOSION_VOLUME;
    p.weapon_flash = NORMAL_GUN_FLASH;
    let seed = p.random_seed;
    let src = [0, 1, 2].map(|k| origin[k] + view_ofs[k]);
    let src = questions::gun_position(actors.hooks, eng, ent, src);

    // FireBullets3: a player's spread comes from its shared seed.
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
            distance: 4096.0,
            penetration: 2,
            bullet: Bullet::Player50ae,
            damage: DEAGLE_DAMAGE,
            range_modifier: DEAGLE_RANGE_MODIFER,
            pistol: true,
            seed,
            right,
            up,
        },
    );

    // PLAYBACK_EVENT_FULL: the spread is the event's floats, the punch its ints.
    let index = game.weapon_precache[WeaponId::Deagle as usize].events[0];
    let punch = eng.ent(ent).map_or([0.0; 3], |v| v.punchangle);
    eng.playback_event(
        FEV_NOTHOST,
        Some(ent),
        index,
        0.0,
        EventArgs {
            origin: [0.0; 3],
            angles: [0.0; 3],
            fparam1: vec_ret[0],
            fparam2: vec_ret[1],
            iparam1: base::event_int(punch[0], 100.0),
            iparam2: base::event_int(punch[1], 100.0),
            bparam1: i32::from(clip_empty),
            bparam2: 0,
        },
    );

    // The next attacks wait for the cycle, the idle waits 1.8 seconds.
    let next = base::get_next_attack_delay(game, eng, item, cycle);
    if let Some(row) = game.weapons.get_mut(item) {
        row.next_primary_attack = next;
        row.next_secondary_attack = next;
        row.time_weapon_idle = 1.8;
    }
    // KickBack(2.0, 0.0, ...): the punch's x drops by 2 and nothing else moves.
    if let Some(v) = eng.ent_mut(ent) {
        v.punchangle[0] -= 2.0;
    }
    // ResetPlayerShieldAnim.
    if let Some(p) = actors.players.get_mut(&ent) {
        base::reset_player_shield_anim(game, p, item, "shieldgun");
    }
}

/// DefaultReload alone looks at the reserve.
pub(crate) fn reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let clip_size = game.registry.max_clip(WeaponId::Deagle);
    if base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        DEAGLE_RELOAD,
        DEAGLE_RELOAD_TIME,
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
        if let Some(row) = game.weapons.get_mut(item) {
            row.accuracy = 0.9;
        }
    }
}

/// A timer still running is kept. With no shield, a loaded deagle plays its idle and sets the
/// timer to 3.0625 seconds, and an empty one sends nothing.
/// `base::weapon_idle` makes the GetAutoaimVector call.
/// A shield owner waits 20 seconds instead, and sends the raised shield's idle when it is up.
pub(crate) fn weapon_idle(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    base::reset_empty_sound(game, eng, actors.hooks, item);
    let Some((timer, clip)) = game.weapons.get(item).map(|w| (w.time_weapon_idle, w.clip)) else {
        return;
    };
    if timer > 0.0 {
        return;
    }
    let has_shield = actors.players.get(&ent).is_some_and(Player::has_shield);
    if has_shield {
        if let Some(row) = game.weapons.get_mut(item) {
            row.time_weapon_idle = 20.0;
        }
        if base::shield_drawn(game, item) {
            base::send_weapon_anim(
                eng,
                ent,
                item,
                SHIELD_IDLE_UP,
                base::use_decrement(WeaponId::Deagle),
                actors.hooks,
            );
        }
    } else if clip != 0 {
        if let Some(row) = game.weapons.get_mut(item) {
            row.time_weapon_idle = 3.0625;
        }
        base::send_weapon_anim(
            eng,
            ent,
            item,
            DEAGLE_IDLE1,
            base::use_decrement(WeaponId::Deagle),
            actors.hooks,
        );
    }
}

/// A shield owner draws the shield models with the "shieldgun" extension.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    base::begin_deploy(game, item, DEAGLE_MAX_SPEED);
    base::set_accuracy(game, item, 0.9);
    player.shield_drawn = false;
    let deployment = if player.has_shield() {
        base::Deployment {
            view: "models/shield/v_shield_deagle.mdl",
            world: "models/shield/p_shield_deagle.mdl",
            anim: DEAGLE_DRAW,
            ext: "shieldgun",
            skiplocal: base::use_decrement(WeaponId::Deagle),
        }
    } else {
        base::Deployment {
            view: "models/v_deagle.mdl",
            world: "models/p_deagle.mdl",
            anim: DEAGLE_DRAW,
            ext: "onehanded",
            skiplocal: base::use_decrement(WeaponId::Deagle),
        }
    };
    base::default_deploy(game, eng, ent, player, item, &deployment, hooks)
}

/// The Precache, the model, the default give and the clip come from the base Spawn. The maximum
/// speed and the accuracy are set here.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    let spawned = base::spawn(game, eng, ent, WeaponId::Deagle);
    if let Some(row) = game.weapons.get_mut(ent) {
        row.max_speed = DEAGLE_MAX_SPEED;
    }
    base::set_accuracy(game, ent, 0.9);
    spawned
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::random::shared_random_float;
    use crate::consts::SOLID_BSP;
    use crate::double::{Double, TraceBlock};
    use crate::player::FL_ONGROUND as ON_GROUND;
    use crate::Game;
    use gs_hooks::surface::GameDll;

    const IN_ATTACK: i32 = 1 << 0;
    const IN_RELOAD: i32 = 1 << 13;

    fn entity(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent);
    }

    /// Client 1 is a CT standing at the spawn point, with no weapon in hand. The helper is the
    /// one lib.rs's tests use, which is private to that module.
    fn spawn_ct(game: &mut Game, eng: &mut Double) {
        game.game_init(eng);
        game.server_activate(eng, 8);
        entity(game, eng, 0, &[("classname", "worldspawn")]);
        entity(
            game,
            eng,
            4,
            &[
                ("classname", "info_player_deathmatch"),
                ("origin", "1088 -1000 224"),
                ("angles", "0 90 0"),
            ],
        );
        game.client_put_in_server(eng, 1);
        game.player_pre_think(eng, 1);
        game.player_pre_think(eng, 1);
        assert!(game.client_command(eng, 1, "jointeam 5"));
        assert!(game.client_command(eng, 1, "joinclass 1"));
        game.player_pre_think(eng, 1);
        eng.sent.clear();
        eng.removed.clear();
    }

    /// A deagle in hand, with the player's next attack cleared and standing on the ground at
    /// the origin, looking down +x. The breakable of the tests is entity 9.
    fn deagle_in_hand(game: &mut Game, eng: &mut Double) -> u16 {
        spawn_ct(game, eng);
        let item = crate::weapons::inventory::give_named_item(
            &mut game.state,
            eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            1,
            "weapon_deagle",
            &Default::default(),
        )
        .expect("the deagle is given");
        assert!(game.client_command(eng, 1, "weapon_deagle"));
        assert_eq!(game.players[&1].active, Some(item));
        game.players.get_mut(&1).expect("client 1").next_attack = 0.0;
        game.players.get_mut(&1).expect("client 1").can_shoot = true;
        game.rules.freeze_period = false;
        {
            let v = eng.ent_mut(1).expect("client 1");
            v.origin = [0.0; 3];
            v.view_ofs = [0.0, 0.0, 17.0];
            v.v_angle = [0.0; 3];
            v.punchangle = [0.0; 3];
            v.velocity = [0.0; 3];
            v.flags |= ON_GROUND;
        }
        item
    }

    fn breakable(game: &mut Game, eng: &mut Double, ent: u16) {
        entity(
            game,
            eng,
            ent,
            &[("classname", "func_breakable"), ("material", "1")],
        );
        eng.ent_mut(ent).expect("the breakable").health = 100.0;
    }

    /// A thin concrete wall 100 units in (fraction 25/1024 of 4096), then the breakable at
    /// half of the 1998 units the bullet flies on (entity 9).
    fn thin_wall_then_breakable(eng: &mut Double) {
        eng.trace_blocks = vec![
            TraceBlock {
                end: Some([4096.0, 0.0, 17.0]),
                hit: 5,
                fraction: 25.0 / 1024.0,
                hitgroup: 0,
                normal: [-1.0, 0.0, 0.0],
                texture: Some("concrete".to_string()),
            },
            TraceBlock {
                end: Some([6101.0, 0.0, 17.0]),
                hit: 9,
                fraction: 0.5,
                hitgroup: 0,
                normal: [-1.0, 0.0, 0.0],
                texture: None,
            },
        ];
        eng.ent_mut(5).expect("the wall").solid = SOLID_BSP;
    }

    /// One press and one release of IN_ATTACK, so the shots counter is cleared between shots.
    fn press_attack(game: &mut Game, eng: &mut Double) {
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
        game.player_post_think(eng, 1);
        eng.ent_mut(1).expect("client 1").button = 0;
        game.player_post_think(eng, 1);
    }

    /// CDEAGLE::DEAGLEFire, pinned by a shot through a wall. The bullet is.50 AE (penetration 2).
    /// The concrete wall 100 units in takes 54 x 0.81^0.2 = 51, and the damage then halves to 25.
    /// The breakable 999 units in takes 25 x 0.81^1.998 = 16, so it goes from 100 to 84. The
    /// accuracy is 1.0 so the spread is zero. The punch is -2, and the next primary attack waits
    /// the cycle 0.3 - 0.075 = 0.225.
    #[test]
    fn a_deagle_shot_through_a_thin_wall_damages_the_breakable_behind() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = deagle_in_hand(&mut game, &mut eng);
        breakable(&mut game, &mut eng, 9);
        thin_wall_then_breakable(&mut eng);
        game.state
            .weapons
            .get_mut(item)
            .expect("the deagle")
            .accuracy = 1.0;

        eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
        game.player_post_think(&mut eng, 1);

        assert_eq!(eng.ent(9).expect("the breakable").health, 84.0);
        assert_eq!(eng.ent(1).expect("client 1").punchangle[0], -2.0);
        let next = game
            .state
            .weapons
            .get(item)
            .expect("the deagle")
            .next_primary_attack;
        assert!((next - 0.225).abs() < 1e-6, "{next}");
        assert_eq!(eng.events.len(), 1);
        let (flags, _, index, delay, args) = eng.events[0];
        assert_eq!(flags, FEV_NOTHOST);
        assert_eq!(
            index,
            game.state.weapon_precache[WeaponId::Deagle as usize].events[0]
        );
        assert_eq!(delay, 0.0);
        assert_eq!(args.iparam1, 0, "the punch before the kick");
        assert_eq!(args.bparam1, 0, "six rounds are left");
    }

    /// Pins, the accuracy falls by (0.4 - dt) x 0.35 between shots and is clamped at 0.9 and 0.55.
    /// Shots come 0.2 seconds apart from 0.9, so each falls by 0.07 from 0.83. The seventh shot
    /// would go to 0.48 and is clamped to 0.55. The second shot's event carries the punch of the
    /// first (-200).
    #[test]
    fn two_deagle_shots_fall_in_accuracy_and_clamp_at_0_55() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = deagle_in_hand(&mut game, &mut eng);
        let mut seen = vec![];
        for k in 0..7 {
            eng.set_time(1.0 + 0.2 * k as f32);
            game.state
                .weapons
                .get_mut(item)
                .expect("the deagle")
                .next_primary_attack = 0.0;
            press_attack(&mut game, &mut eng);
            seen.push(game.state.weapons.get(item).expect("the deagle").accuracy);
        }
        let want = [0.9, 0.83, 0.76, 0.69, 0.62, 0.55, 0.55];
        for (got, want) in seen.iter().zip(want) {
            assert!((got - want).abs() < 1e-4, "{seen:?}");
        }
        assert_eq!(eng.events[1].4.iparam1, -200);
        assert_eq!(eng.events.len(), 7);
    }

    /// Pins the spread of PrimaryAttack: standing, the spread is 0.13 x (1 - 0.9) of the player's
    /// shared seed draws. The event's floats are that spread's vector.
    #[test]
    fn a_standing_deagle_spreads_by_the_accuracy_from_the_player_seed() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let _item = deagle_in_hand(&mut game, &mut eng);
        game.players.get_mut(&1).expect("client 1").random_seed = 1234;
        press_attack(&mut game, &mut eng);
        let s = 1234;
        let x = shared_random_float(s, -0.5, 0.5) + shared_random_float(s + 1, -0.5, 0.5);
        let y = shared_random_float(s + 2, -0.5, 0.5) + shared_random_float(s + 3, -0.5, 0.5);
        let spread = base::scaled(0.13, 0.9);
        let (x, y) = (x * spread, y * spread);
        assert!((eng.events[0].4.fparam1 - x).abs() < 1e-7);
        assert!((eng.events[0].4.fparam2 - y).abs() < 1e-7);
    }

    /// Pins, the empty clip: with the button newly pressed, a clip of zero clicks once and waits
    /// 0.2 seconds for the next primary attack. No shot is fired.
    #[test]
    fn an_empty_deagle_clicks_and_waits_0_2_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = deagle_in_hand(&mut game, &mut eng);
        game.state.weapons.get_mut(item).expect("the deagle").clip = 0;
        eng.set_time(2.0);
        // The release frame runs WeaponIdle, which resets the empty sound.
        game.player_post_think(&mut eng, 1);
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
        game.player_post_think(&mut eng, 1);
        let dry = eng
            .sounds
            .iter()
            .filter(|s| s.2 == "weapons/dryfire_pistol.wav")
            .count();
        assert_eq!(dry, 1);
        assert!(eng.events.is_empty());
        let next = game
            .state
            .weapons
            .get(item)
            .expect("the deagle")
            .next_primary_attack;
        assert!((next - 0.2).abs() < 1e-6, "{next}");
    }

    /// Pins CDEAGLE::Reload and DefaultReload: an empty clip with 14 rounds in reserve takes
    /// IN_RELOAD and waits the 2.2 seconds of DEAGLE_RELOAD_TIME. Then the clip holds 7 and the
    /// reserve gives 7 up, and the accuracy is 0.9 again. The frames are 0.5 seconds each.
    #[test]
    fn reload_with_reserve_ammo_fills_the_clip_after_2_2_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = deagle_in_hand(&mut game, &mut eng);
        let ammo = game.state.registry.ammo_index(Some("50ae")) as usize;
        game.players.get_mut(&1).expect("client 1").ammo[ammo] = 14;
        {
            let w = game.state.weapons.get_mut(item).expect("the deagle");
            w.clip = 0;
            w.accuracy = 0.6;
            w.next_primary_attack = -1.0;
        }
        eng.frametime = 0.5;
        eng.ent_mut(1).expect("client 1").button = IN_RELOAD;
        game.player_post_think(&mut eng, 1);
        assert!(game.state.weapons.get(item).expect("the deagle").in_reload);
        let mut frames = 0;
        while game.state.weapons.get(item).expect("the deagle").in_reload && frames < 10 {
            eng.ent_mut(1).expect("client 1").button = 0;
            game.player_post_think(&mut eng, 1);
            frames += 1;
        }
        assert_eq!(frames, 5, "2.2 seconds is 4.4 half-second frames");
        let w = game.state.weapons.get(item).expect("the deagle");
        assert_eq!(w.clip, 7);
        assert_eq!(w.accuracy, 0.9);
        assert_eq!(game.players[&1].ammo[ammo], 7);
    }
}
