//! Tests of the tactical shield in the weapons through the whole game loop: the raise and the
//! lower, the shield's deploy, the grenade's refusal, and the reload cancel.

use gs_hooks::surface::{EngineApi, GameDll};

use super::base;
use crate::double::Double;
use crate::player::FL_ONGROUND as ON_GROUND;
use crate::Game;

const IN_ATTACK: i32 = 1 << 0;
const IN_ATTACK2: i32 = 1 << 11;
const IN_RELOAD: i32 = 1 << 13;
/// HIDEHUD_CROSSHAIR.
const HIDEHUD_CROSSHAIR: i32 = 1 << 6;
/// The pistols' shield animations (deagle_shield_e).
const PISTOL_SHIELD_DRAW: i32 = 5;
const PISTOL_SHIELD_UP: i32 = 7;
const PISTOL_SHIELD_DOWN: i32 = 8;
/// KNIFE_SHIELD_UP (knife_shield_e).
const KNIFE_SHIELD_UP: i32 = 5;
/// SHIELDGREN_UP.
const SHIELDGREN_UP: i32 = 5;

fn entity(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) {
    for (k, v) in keys {
        game.key_value(eng, ent, k, v);
    }
    game.spawn(eng, ent);
}

/// Client 1 is a CT at the spawn point, as the shotgun tests have it.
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

/// `weapon` in hand, then the shield given with a redeploy (GiveShield with deploy, as the buy
/// does). The timers run on no frame time, and the player stands at the origin.
fn shielded(game: &mut Game, eng: &mut Double, weapon: &str) -> u16 {
    spawn_ct(game, eng);
    // The spawn's knife is held already; any other weapon is given.
    let given = (weapon != "weapon_knife").then(|| {
        crate::weapons::inventory::give_named_item(
            &mut game.state,
            eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            1,
            weapon,
            &Default::default(),
        )
        .expect("the weapon is given")
    });
    assert!(game.client_command(eng, 1, weapon));
    let item = game.players[&1].active.expect("an active item");
    assert_eq!(eng.ent(item).expect("the item").classname, weapon);
    if let Some(given) = given {
        assert_eq!(item, given);
    }
    let p = game.players.get_mut(&1).expect("client 1");
    crate::player::shield::give_shield(
        &mut game.state,
        eng,
        &game.ids,
        &game.rules,
        1,
        p,
        true,
        &Default::default(),
    );
    game.rules.freeze_period = false;
    eng.frametime = 0.0;
    let p = game.players.get_mut(&1).expect("client 1");
    p.next_attack = 0.0;
    p.can_shoot = true;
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

/// One frame with `button` held, then the button let go.
fn press(game: &mut Game, eng: &mut Double, button: i32) {
    eng.ent_mut(1).expect("client 1").button = button;
    game.player_post_think(eng, 1);
    eng.ent_mut(1).expect("client 1").button = 0;
}

fn clear_timers(game: &mut Game, item: u16) {
    let w = game.state.weapons.get_mut(item).expect("the weapon");
    // The reload wants the primary timer below the time base.
    w.next_primary_attack = -0.001;
    w.next_secondary_attack = 0.0;
    w.time_weapon_idle = 0.0;
}

#[test]
fn a_shielded_deagle_deploys_the_shield_models_and_draw() {
    let mut game = Game::default();
    let mut eng = Double::new(16);
    shielded(&mut game, &mut eng, "weapon_deagle");
    let v = eng.ent(1).expect("client 1");
    assert_eq!(v.viewmodel, "models/shield/v_shield_deagle.mdl");
    assert_eq!(v.weaponanim, PISTOL_SHIELD_DRAW);
    assert_eq!(game.players[&1].anim.anim_ext, "shieldgun");
    assert!(!game.players[&1].shield_drawn);
}

#[test]
fn a_shielded_p228_deploys_its_shield_draw_not_its_own() {
    let mut game = Game::default();
    let mut eng = Double::new(16);
    shielded(&mut game, &mut eng, "weapon_p228");
    let v = eng.ent(1).expect("client 1");
    assert_eq!(v.viewmodel, "models/shield/v_shield_p228.mdl");
    // P228_DRAW is 6; the shield's draw is 5.
    assert_eq!(v.weaponanim, PISTOL_SHIELD_DRAW);
}

#[test]
fn attack2_raises_the_shield_and_again_lowers_it() {
    let mut game = Game::default();
    let mut eng = Double::new(16);
    let item = shielded(&mut game, &mut eng, "weapon_deagle");
    clear_timers(&mut game, item);

    press(&mut game, &mut eng, IN_ATTACK2);
    let w = *game.state.weapons.get(item).expect("the deagle");
    assert!(w.weapon_state & base::WPNSTATE_SHIELD_DRAWN != 0);
    assert_eq!(w.max_speed, 180.0);
    assert_eq!(w.next_primary_attack, 0.4);
    assert_eq!(w.next_secondary_attack, 0.4);
    assert_eq!(w.time_weapon_idle, 0.6);
    let p = &game.players[&1];
    assert!(p.shield_drawn);
    assert_eq!(p.anim.anim_ext, "shielded");
    assert!(p.hud.hide_hud & HIDEHUD_CROSSHAIR != 0);
    let v = eng.ent(1).expect("client 1");
    assert_eq!(v.weaponanim, PISTOL_SHIELD_UP);
    assert_eq!(v.maxspeed, 180.0);

    clear_timers(&mut game, item);
    press(&mut game, &mut eng, IN_ATTACK2);
    let w = *game.state.weapons.get(item).expect("the deagle");
    assert!(w.weapon_state & base::WPNSTATE_SHIELD_DRAWN == 0);
    assert_eq!(w.max_speed, 250.0);
    let p = &game.players[&1];
    assert!(!p.shield_drawn);
    assert_eq!(p.anim.anim_ext, "shieldgun");
    assert!(p.hud.hide_hud & HIDEHUD_CROSSHAIR == 0);
    let v = eng.ent(1).expect("client 1");
    assert_eq!(v.weaponanim, PISTOL_SHIELD_DOWN);
    assert_eq!(v.maxspeed, 250.0);
}

/// The PlayerThink after the raise turns m_bCanShoot off, so ItemPostFrame refuses the pistol's
/// shot: the clip, the raised shield and the "shielded" extension stay.
#[test]
fn the_raised_shield_refuses_a_pistols_shot() {
    let mut game = Game::default();
    let mut eng = Double::new(16);
    let item = shielded(&mut game, &mut eng, "weapon_deagle");
    clear_timers(&mut game, item);
    press(&mut game, &mut eng, IN_ATTACK2);
    game.player_pre_think(&mut eng, 1);
    assert!(!game.players[&1].can_shoot);
    clear_timers(&mut game, item);
    let clip = game.state.weapons.get(item).expect("the deagle").clip;
    press(&mut game, &mut eng, IN_ATTACK);
    let w = game.state.weapons.get(item).expect("the deagle");
    assert_eq!(w.clip, clip);
    assert!(w.weapon_state & base::WPNSTATE_SHIELD_DRAWN != 0);
    assert!(game.players[&1].shield_drawn);
    assert_eq!(game.players[&1].anim.anim_ext, "shielded");
    assert_eq!(eng.ent(1).expect("client 1").weaponanim, PISTOL_SHIELD_UP);
}

/// The shield lowered, the next PlayerThink turns m_bCanShoot back on outside the freeze and the
/// pistol fires.
#[test]
fn the_lowered_shield_lets_the_pistol_fire_again() {
    let mut game = Game::default();
    let mut eng = Double::new(16);
    let item = shielded(&mut game, &mut eng, "weapon_deagle");
    clear_timers(&mut game, item);
    press(&mut game, &mut eng, IN_ATTACK2);
    game.player_pre_think(&mut eng, 1);
    clear_timers(&mut game, item);
    press(&mut game, &mut eng, IN_ATTACK2);
    game.player_pre_think(&mut eng, 1);
    assert!(game.players[&1].can_shoot);
    clear_timers(&mut game, item);
    let clip = game.state.weapons.get(item).expect("the deagle").clip;
    press(&mut game, &mut eng, IN_ATTACK);
    assert_eq!(
        game.state.weapons.get(item).expect("the deagle").clip,
        clip - 1
    );
}

/// The knife behind the raised shield: the PlayerThink gate refuses the swing, so the timers and
/// the KNIFE_SHIELD_UP animation stay.
#[test]
fn the_raised_shield_refuses_the_knifes_swing() {
    let mut game = Game::default();
    let mut eng = Double::new(16);
    let item = shielded(&mut game, &mut eng, "weapon_knife");
    clear_timers(&mut game, item);
    press(&mut game, &mut eng, IN_ATTACK2);
    assert_eq!(eng.ent(1).expect("client 1").weaponanim, KNIFE_SHIELD_UP);
    game.player_pre_think(&mut eng, 1);
    assert!(!game.players[&1].can_shoot);
    clear_timers(&mut game, item);
    press(&mut game, &mut eng, IN_ATTACK);
    let w = game.state.weapons.get(item).expect("the knife");
    assert_eq!(w.next_primary_attack, -0.001);
    assert!(w.weapon_state & base::WPNSTATE_SHIELD_DRAWN != 0);
    assert!(game.players[&1].shield_drawn);
    assert_eq!(game.players[&1].anim.anim_ext, "shielded");
    assert_eq!(eng.ent(1).expect("client 1").weaponanim, KNIFE_SHIELD_UP);
}

#[test]
fn attack2_mid_reload_cancels_it_and_raises_the_shield() {
    let mut game = Game::default();
    let mut eng = Double::new(16);
    let item = shielded(&mut game, &mut eng, "weapon_deagle");
    clear_timers(&mut game, item);
    game.state.weapons.get_mut(item).expect("the deagle").clip = 3;
    let ammo = usize::try_from(
        game.state
            .weapons
            .get(item)
            .expect("the deagle")
            .primary_ammo,
    )
    .expect("an ammo slot");
    game.players.get_mut(&1).expect("client 1").ammo[ammo] = 35;
    press(&mut game, &mut eng, IN_RELOAD);
    assert!(game.state.weapons.get(item).expect("the deagle").in_reload);
    assert!(game.players[&1].next_attack > 0.0);

    // The player's ItemPostFrame cuts next_attack to 0 for a shield owner's attack2 (on the combat
    // branch): the weapon frame sees it already cut, so a reload not cancelled would complete in
    // this frame.
    game.players.get_mut(&1).expect("client 1").next_attack = 0.0;
    eng.ent_mut(1).expect("client 1").button = IN_ATTACK2;
    game.player_post_think(&mut eng, 1);
    let w = game.state.weapons.get(item).expect("the deagle");
    assert!(!w.in_reload);
    assert_eq!(w.clip, 3);
    assert_eq!(game.players[&1].ammo[ammo], 35);
    assert!(w.weapon_state & base::WPNSTATE_SHIELD_DRAWN != 0);
    assert!(game.players[&1].shield_drawn);
    assert_eq!(game.players[&1].next_attack, 0.0);
    let v = eng.ent(1).expect("client 1");
    assert_eq!(v.weaponanim, PISTOL_SHIELD_UP);
    assert_eq!(v.button & IN_ATTACK2, 0);
}

#[test]
fn a_shielded_he_grenade_raises_the_shield_and_refuses_the_pin() {
    let mut game = Game::default();
    let mut eng = Double::new(16);
    let item = shielded(&mut game, &mut eng, "weapon_hegrenade");
    let v = eng.ent(1).expect("client 1");
    assert_eq!(v.viewmodel, "models/shield/v_shield_hegrenade.mdl");
    assert_eq!(game.players[&1].anim.anim_ext, "shieldgren");
    clear_timers(&mut game, item);

    press(&mut game, &mut eng, IN_ATTACK2);
    assert_eq!(eng.ent(1).expect("client 1").weaponanim, SHIELDGREN_UP);
    assert!(game.players[&1].shield_drawn);
    assert_eq!(game.players[&1].anim.anim_ext, "shielded");
    assert_eq!(eng.ent(1).expect("client 1").maxspeed, 180.0);

    // With the shield raised the pin is not pulled.
    clear_timers(&mut game, item);
    press(&mut game, &mut eng, IN_ATTACK);
    let w = game.state.weapons.get(item).expect("the grenade");
    assert_eq!(w.start_throw, 0.0);
    assert_eq!(eng.ent(1).expect("client 1").weaponanim, SHIELDGREN_UP);
}
