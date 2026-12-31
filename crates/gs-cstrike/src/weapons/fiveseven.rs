//! CFiveSeven. Its Spawn, Deploy, PrimaryAttack, FiveSevenFire, Reload and WeaponIdle are ported
//! here.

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
/// BIG_EXPLOSION_VOLUME and DIM_GUN_FLASH.
const BIG_EXPLOSION_VOLUME: i32 = 2048;
const DIM_GUN_FLASH: i32 = 128;
/// FIVESEVEN_DAMAGE and FIVESEVEN_RANGE_MODIFER, and FIVESEVEN_RELOAD_TIME,
const FIVESEVEN_DAMAGE: i32 = 20;
const FIVESEVEN_RANGE_MODIFER: f32 = 0.885;
const FIVESEVEN_RELOAD_TIME: f32 = 2.7;
/// The animations of the Five-seveN, the fiveseven_e enum.
const FIVESEVEN_IDLE: i32 = 0;
const FIVESEVEN_RELOAD: i32 = 4;
const FIVESEVEN_DRAW: i32 = 5;
/// The shield animations of the fiveseven (fiveseven_shield_e).
const SHIELD_IDLE_UP: i32 = 6;
pub(crate) const SHIELD_UP: i32 = 7;
pub(crate) const SHIELD_DOWN: i32 = 8;
/// FIVESEVEN_MAX_SPEED.
const FIVESEVEN_MAX_SPEED: f32 = 250.0;

/// The Precache, the model, the default give and the clip come from the base Spawn. The accuracy is
/// set here.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    let spawned = base::spawn(game, eng, ent, WeaponId::FiveSeven);
    base::set_accuracy(game, ent, 0.92);
    spawned
}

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
        base::scaled(0.255, accuracy)
    } else if flags & FL_DUCKING != 0 {
        base::scaled(0.075, accuracy)
    } else {
        base::scaled(0.15, accuracy)
    };
    fire(game, actors, eng, ent, item, spread, 0.2);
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
    let cycle = cycle - 0.05;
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
        row.accuracy = base::worn(row.accuracy, since, (0.275, 0.25), (0.725, 0.92));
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
    p.weapon_flash = DIM_GUN_FLASH;
    let seed = p.random_seed;
    let src = [0, 1, 2].map(|k| origin[k] + view_ofs[k]);
    let src = questions::gun_position(actors.hooks, eng, ent, src);

    // FireBullets3: a player's spread comes from its shared seed. The Five-seveN is not a pistol,
    // so each hit on the way rolls the penetration.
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
            penetration: 1,
            bullet: Bullet::Player57mm,
            damage: FIVESEVEN_DAMAGE,
            range_modifier: FIVESEVEN_RANGE_MODIFER,
            pistol: false,
            seed,
            right,
            up,
        },
    );

    // PLAYBACK_EVENT_FULL: the spread is the event's floats, the punch its ints.
    let index = game.weapon_precache[WeaponId::FiveSeven as usize].events[0];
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

    // The next attacks wait for the cycle and the idle waits 2 seconds.
    let next = base::get_next_attack_delay(game, eng, item, cycle);
    if let Some(row) = game.weapons.get_mut(item) {
        row.next_primary_attack = next;
        row.next_secondary_attack = next;
        row.time_weapon_idle = 2.0;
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
    let clip_size = game.registry.max_clip(WeaponId::FiveSeven);
    if base::default_reload(
        game,
        actors,
        eng,
        ent,
        item,
        clip_size,
        FIVESEVEN_RELOAD,
        FIVESEVEN_RELOAD_TIME,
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
            row.accuracy = 0.92;
        }
    }
}

/// A timer still running is kept. With no shield, a loaded Five-seveN plays its idle and sets the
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
                base::use_decrement(WeaponId::FiveSeven),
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
            FIVESEVEN_IDLE,
            base::use_decrement(WeaponId::FiveSeven),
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
    base::begin_deploy(game, item, FIVESEVEN_MAX_SPEED);
    base::set_accuracy(game, item, 0.92);
    player.shield_drawn = false;
    let deployment = if player.has_shield() {
        base::Deployment {
            view: "models/shield/v_shield_fiveseven.mdl",
            world: "models/shield/p_shield_fiveseven.mdl",
            anim: FIVESEVEN_DRAW,
            ext: "shieldgun",
            skiplocal: base::use_decrement(WeaponId::FiveSeven),
        }
    } else {
        base::Deployment {
            view: "models/v_fiveseven.mdl",
            world: "models/p_fiveseven.mdl",
            anim: FIVESEVEN_DRAW,
            ext: "onehanded",
            skiplocal: base::use_decrement(WeaponId::FiveSeven),
        }
    };
    base::default_deploy(game, eng, ent, player, item, &deployment, hooks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::random::shared_random_float;
    use crate::consts::SOLID_BSP;
    use crate::double::{Double, TraceBlock};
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

    /// A Five-seveN in hand, with the player's next attack cleared and standing on the ground at
    /// the origin, looking down +x. The breakable of the tests is entity 9.
    fn fiveseven_in_hand(game: &mut Game, eng: &mut Double) -> u16 {
        spawn_ct(game, eng);
        let item = crate::weapons::inventory::give_named_item(
            &mut game.state,
            eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            1,
            "weapon_fiveseven",
            &Default::default(),
        )
        .expect("the Five-seveN is given");
        assert!(game.client_command(eng, 1, "weapon_fiveseven"));
        assert_eq!(game.players[&1].active, Some(item));
        {
            let p = game.players.get_mut(&1).expect("client 1");
            p.next_attack = 0.0;
            p.can_shoot = true;
        }
        game.rules.freeze_period = false;
        {
            let v = eng.ent_mut(1).expect("client 1");
            v.origin = [0.0; 3];
            v.view_ofs = [0.0, 0.0, 17.0];
            v.v_angle = [0.0; 3];
            v.punchangle = [0.0; 3];
            v.velocity = [0.0; 3];
            v.flags |= FL_ONGROUND;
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

    /// The breakable half way down the 4096 units of the shot (entity 9), with no wall.
    fn breakable_in_line(eng: &mut Double) {
        eng.trace_blocks = vec![TraceBlock {
            end: Some([4096.0, 0.0, 17.0]),
            hit: 9,
            fraction: 0.5,
            hitgroup: 0,
            normal: [-1.0, 0.0, 0.0],
            texture: None,
        }];
    }

    /// One press and one release of IN_ATTACK, so the shots counter is cleared between shots.
    fn press_attack(game: &mut Game, eng: &mut Double) {
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
        game.player_post_think(eng, 1);
        eng.ent_mut(1).expect("client 1").button = 0;
        game.player_post_think(eng, 1);
    }

    /// CFiveSeven::FiveSevenFire, pinned by a shot at a breakable 2048 units away. The bullet is
    /// 5.7mm, 20 damage with the range modifier 0.885 applied over the distance, so 20 x
    /// 0.885^(2048/500) is about 12.1 and the breakable goes from 100 to 88. The idle waits 2
    /// seconds, the kick is -2, and the next primary attack waits the cycle 0.2 - 0.05 = 0.15.
    #[test]
    fn a_fiveseven_shot_at_a_breakable_takes_the_falloff_damage() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = fiveseven_in_hand(&mut game, &mut eng);
        breakable(&mut game, &mut eng, 9);
        breakable_in_line(&mut eng);
        game.state
            .weapons
            .get_mut(item)
            .expect("the Five-seveN")
            .accuracy = 1.0;

        eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
        game.player_post_think(&mut eng, 1);

        assert_eq!(eng.ent(9).expect("the breakable").health, 88.0);
        assert_eq!(eng.ent(1).expect("client 1").punchangle[0], -2.0);
        let w = game.state.weapons.get(item).expect("the Five-seveN");
        assert!(
            (w.next_primary_attack - 0.15).abs() < 1e-6,
            "{}",
            w.next_primary_attack
        );
        assert!(
            (w.time_weapon_idle - 2.0).abs() < 1e-6,
            "{}",
            w.time_weapon_idle
        );
        assert_eq!(eng.events.len(), 1);
        let (flags, _, index, delay, args) = eng.events[0];
        assert_eq!(flags, FEV_NOTHOST);
        assert_eq!(
            index,
            game.state.weapon_precache[WeaponId::FiveSeven as usize].events[0]
        );
        assert_eq!(delay, 0.0);
        assert_eq!(args.iparam1, 0, "the punch before the kick");
        assert_eq!(args.bparam1, 0, "the clip is not empty");
    }

    /// The penetration roll of FireBullets3: a Five-seveN is not a pistol, so a hit on the way
    /// draws RANDOM_LONG(0, 3) once more than a pistol's shot. The shot here hits a wall and
    /// nothing else, so the stream of the engine's random advances by exactly that one draw from
    /// the state before the shot.
    #[test]
    fn a_fiveseven_shot_into_a_wall_rolls_the_penetration_once() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = fiveseven_in_hand(&mut game, &mut eng);
        eng.trace_blocks = vec![TraceBlock {
            end: Some([4096.0, 0.0, 17.0]),
            hit: 5,
            fraction: 0.5,
            hitgroup: 0,
            normal: [-1.0, 0.0, 0.0],
            texture: Some("concrete".to_string()),
        }];
        eng.ent_mut(5).expect("the wall").solid = SOLID_BSP;

        // Accuracy 1.0 keeps the spread at zero, so the bullet ends exactly on the trace block.
        game.state
            .weapons
            .get_mut(item)
            .expect("the Five-seveN")
            .accuracy = 1.0;
        let before = eng.random.clone();
        eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
        game.player_post_think(&mut eng, 1);

        let mut expected = before;
        expected.random_long(0, 3);
        assert_eq!(format!("{:?}", eng.random), format!("{expected:?}"));
    }

    /// Pins, the accuracy falls by (0.275 - dt) x 0.25 between shots 0.2 seconds apart, so each
    /// falls by 0.01875 from 0.92. Twelve shots take it below 0.725, so the twelfth is clamped to
    /// 0.725.
    #[test]
    fn fiveseven_shots_fall_in_accuracy_and_clamp_at_0_725() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = fiveseven_in_hand(&mut game, &mut eng);
        let mut seen = vec![];
        for k in 0..12 {
            eng.set_time(1.0 + 0.2 * k as f32);
            game.state
                .weapons
                .get_mut(item)
                .expect("the Five-seveN")
                .next_primary_attack = 0.0;
            press_attack(&mut game, &mut eng);
            seen.push(
                game.state
                    .weapons
                    .get(item)
                    .expect("the Five-seveN")
                    .accuracy,
            );
        }
        let want = [0.92, 0.90125, 0.8825, 0.86375, 0.845];
        for (got, want) in seen.iter().zip(want) {
            assert!((got - want).abs() < 1e-4, "{seen:?}");
        }
        assert!((seen[11] - 0.725).abs() < 1e-6, "{seen:?}");
        assert_eq!(eng.events[1].4.iparam1, -200);
    }

    /// Pins the spread of PrimaryAttack: standing, the spread is 0.15 x (1 - 0.92) of the player's
    /// shared seed draws. The event's floats are that vector.
    #[test]
    fn a_standing_fiveseven_spreads_by_the_accuracy_from_the_player_seed() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let _item = fiveseven_in_hand(&mut game, &mut eng);
        game.players.get_mut(&1).expect("client 1").random_seed = 1234;
        press_attack(&mut game, &mut eng);
        let s = 1234;
        let x = shared_random_float(s, -0.5, 0.5) + shared_random_float(s + 1, -0.5, 0.5);
        let y = shared_random_float(s + 2, -0.5, 0.5) + shared_random_float(s + 3, -0.5, 0.5);
        let spread = base::scaled(0.15, 0.92);
        assert!((eng.events[0].4.fparam1 - x * spread).abs() < 1e-7);
        assert!((eng.events[0].4.fparam2 - y * spread).abs() < 1e-7);
    }

    /// Pins and: with a clip of zero, the first press after a release clicks once and waits 0.2
    /// seconds for the next primary attack. No shot is fired.
    #[test]
    fn an_empty_fiveseven_clicks_and_waits_0_2_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = fiveseven_in_hand(&mut game, &mut eng);
        game.state
            .weapons
            .get_mut(item)
            .expect("the Five-seveN")
            .clip = 0;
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
            .expect("the Five-seveN")
            .next_primary_attack;
        assert!((next - 0.2).abs() < 1e-6, "{next}");
    }

    /// Pins CFiveSeven::Reload and DefaultReload: an empty clip with 40 rounds of 5.7mm in reserve
    /// waits the 2.7 seconds of FIVESEVEN_RELOAD_TIME. Then the clip holds 20 and the reserve gives
    /// 20 up, and the accuracy is 0.92 again. The frames are 0.5 seconds each, so six of them.
    #[test]
    fn reload_with_reserve_ammo_fills_the_clip_after_2_7_seconds() {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        let item = fiveseven_in_hand(&mut game, &mut eng);
        let ammo = game.state.registry.ammo_index(Some("57mm")) as usize;
        game.players.get_mut(&1).expect("client 1").ammo[ammo] = 40;
        {
            let w = game.state.weapons.get_mut(item).expect("the Five-seveN");
            w.clip = 0;
            w.accuracy = 0.6;
            w.next_primary_attack = -1.0;
        }
        eng.frametime = 0.5;
        eng.ent_mut(1).expect("client 1").button = IN_RELOAD;
        game.player_post_think(&mut eng, 1);
        assert!(
            game.state
                .weapons
                .get(item)
                .expect("the Five-seveN")
                .in_reload
        );
        let mut frames = 0;
        while game
            .state
            .weapons
            .get(item)
            .expect("the Five-seveN")
            .in_reload
            && frames < 10
        {
            eng.ent_mut(1).expect("client 1").button = 0;
            game.player_post_think(&mut eng, 1);
            frames += 1;
        }
        assert_eq!(frames, 6, "2.7 seconds is 5.4 half-second frames");
        let w = game.state.weapons.get(item).expect("the Five-seveN");
        assert_eq!(w.clip, 20);
        assert_eq!(w.accuracy, 0.92);
        assert_eq!(game.players[&1].ammo[ammo], 20);
    }
}
