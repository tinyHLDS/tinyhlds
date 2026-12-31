//! Tests of what the fixes and additions of the original game change in the guns, the knife and the
//! weapon selection, through the whole game loop. A change several guns share is one test over all
//! of them.

use gs_hooks::surface::{CvarRef, EngineApi, GameDll};

use super::smg_test::{press_attack, smg_in_hand, IN_ATTACK, IN_RELOAD};
use super::{inventory, select, WeaponId};
use crate::combat::random::shared_random_float;
use crate::double::Double;
use crate::Game;

const IN_ATTACK2: i32 = 1 << 11;

/// Client 1 with `classname` in hand and every timer clear, at time 10.
fn armed(classname: &str) -> (Game, Double, u16) {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    eng.set_time(10.0);
    smg_in_hand(&mut game, &mut eng, "weapon_deagle", &Default::default());
    // The glock and the knife come with the spawn, and a second one would give its ammo only.
    let player = &game.players[&1];
    if select::get_item_by_name(&game.state, &eng, player, classname).is_none() {
        inventory::give_named_item(
            &mut game.state,
            &mut eng,
            &game.ids,
            &game.rules,
            &mut game.players,
            1,
            classname,
            &Default::default(),
        );
    }
    game.client_command(&mut eng, 1, classname);
    let item = game.players[&1].active.expect("the weapon in hand");
    assert_eq!(eng.ent(item).expect("the weapon").classname, classname);
    game.players.get_mut(&1).expect("client 1").next_attack = 0.0;
    let row = game.state.weapons.get_mut(item).expect("the weapon");
    row.next_primary_attack = 0.0;
    row.next_secondary_attack = 0.0;
    (game, eng, item)
}

/// One frame of client 1 with `button` held.
fn frame(game: &mut Game, eng: &mut Double, button: i32) {
    eng.ent_mut(1).expect("client 1").button = button;
    game.player_post_think(eng, 1);
}

/// The reserve of the weapon `item` in client 1's hands.
fn reserve(game: &mut Game, item: u16) -> &mut i32 {
    let slot = game
        .state
        .weapons
        .get(item)
        .expect("the weapon")
        .primary_ammo;
    &mut game.players.get_mut(&1).expect("client 1").ammo[slot as usize]
}

/// ItemPostFrame: once the last counted shot has decayed, the accuracy is the gun's base again
/// (GetBaseAccuracy), so the next burst starts as narrow as the first one. Two counted shots leave
/// it alone.
#[test]
fn the_accuracy_is_the_base_again_when_the_shots_have_decayed() {
    for (name, base) in [
        ("weapon_m4a1", 0.2),
        ("weapon_ak47", 0.2),
        ("weapon_aug", 0.2),
        ("weapon_sg552", 0.2),
        ("weapon_famas", 0.2),
        ("weapon_galil", 0.2),
        ("weapon_m249", 0.2),
        ("weapon_p90", 0.2),
        ("weapon_tmp", 0.2),
        ("weapon_mac10", 0.15),
        ("weapon_ump45", 0.0),
        ("weapon_mp5navy", 0.0),
    ] {
        let (mut game, mut eng, item) = armed(name);
        let row = game.state.weapons.get_mut(item).expect("the gun");
        row.accuracy = 0.7;
        row.shots_fired = 2;
        row.delay_fire = false;
        row.decrease_shots_fired = 0.0;
        frame(&mut game, &mut eng, 0);
        let row = game.state.weapons.get(item).expect("the gun");
        assert_eq!((row.shots_fired, row.accuracy), (1, 0.7), "{name}");
        eng.set_time(10.1);
        frame(&mut game, &mut eng, 0);
        let row = game.state.weapons.get(item).expect("the gun");
        assert_eq!((row.shots_fired, row.accuracy), (0, base), "{name}");
    }
}

/// ItemPostFrame: a player who defuses has no secondary attack, so the scope stays where it is.
#[test]
fn a_defusing_player_does_not_zoom() {
    let (mut game, mut eng, _) = armed("weapon_awp");
    game.players.get_mut(&1).expect("client 1").is_defusing = true;
    frame(&mut game, &mut eng, IN_ATTACK2);
    assert_eq!(eng.ent(1).expect("client 1").fov, 90.0);
}

/// ReloadWeapons at the start of a life: mp_auto_reload_weapons fills the clip of a survivor's guns
/// out of the reserve, and mp_refill_bpammo_weapons fills the reserve first.
#[test]
fn a_survivor_starts_the_round_with_loaded_guns() {
    for (auto, refill, clip, left) in [
        (0.0, 0.0, 10, 40),
        (1.0, 0.0, 30, 20),
        (0.0, 1.0, 10, 90),
        (1.0, 1.0, 30, 90),
    ] {
        let (mut game, mut eng, item) = armed("weapon_m4a1");
        eng.cvar_set_float(CvarRef::Name("mp_auto_reload_weapons"), auto);
        eng.cvar_set_float(CvarRef::Name("mp_refill_bpammo_weapons"), refill);
        *reserve(&mut game, item) = 40;
        let row = game.state.weapons.get_mut(item).expect("the gun");
        row.clip = 10;
        row.in_reload = true;
        let ids = game.ids;
        let (state, actors) = game.split();
        crate::player::spawn::spawn(
            &mut eng,
            &ids,
            1,
            actors.players,
            state,
            actors.rules,
            actors.hooks,
        );
        let row = game.state.weapons.get(item).expect("the gun");
        assert_eq!((row.clip, row.in_reload), (clip, auto == 0.0));
        assert_eq!(*reserve(&mut game, item), left);
    }
}

/// ItemPostFrame, and DefaultShotgunReload: with mp_refill_bpammo_weapons 3 a reload fills the clip
/// and leaves the reserve alone.
#[test]
fn a_reload_leaves_the_reserve_when_it_refills_itself() {
    for (name, full, taken) in [("weapon_m4a1", 30, 20), ("weapon_m3", 8, 1)] {
        for (mode, left) in [(0.0, 40 - taken), (2.0, 40 - taken), (3.0, 40)] {
            let (mut game, mut eng, item) = armed(name);
            eng.cvar_set_float(CvarRef::Name("mp_refill_bpammo_weapons"), mode);
            *reserve(&mut game, item) = 40;
            let row = game.state.weapons.get_mut(item).expect("the gun");
            row.clip = full - taken;
            if name == "weapon_m3" {
                // The shell is on its way in.
                row.in_special_reload = 2;
                row.next_primary_attack = -0.1;
                frame(&mut game, &mut eng, IN_RELOAD);
            } else {
                row.in_reload = true;
                frame(&mut game, &mut eng, 0);
            }
            assert_eq!(
                game.state.weapons.get(item).expect("the gun").clip,
                full,
                "{name} {mode}"
            );
            assert_eq!(*reserve(&mut game, item), left, "{name} {mode}");
        }
    }
}

/// Holster: a shotgun put away in the middle of a reload starts the next reload from its first
/// step, the start animation.
#[test]
fn a_holstered_shotgun_forgets_its_reload() {
    for name in ["weapon_m3", "weapon_xm1014"] {
        let (mut game, mut eng, item) = armed(name);
        game.state
            .weapons
            .get_mut(item)
            .expect("the gun")
            .in_special_reload = 2;
        assert!(game.client_command(&mut eng, 1, "weapon_knife"));
        let row = game.state.weapons.get(item).expect("the gun");
        assert_eq!(row.in_special_reload, 0, "{name}");
    }
}

/// ExtractClipAmmo: a second gun's clip goes to the reserve with no sound here, and it is the clip
/// of the gun picked up, not of the one in hand.
#[test]
fn a_second_gun_gives_its_own_clip() {
    let (mut game, mut eng, item) = armed("weapon_m4a1");
    *reserve(&mut game, item) = 0;
    game.state.weapons.get_mut(item).expect("the gun").clip = 30;
    let copy = eng.create_entity().expect("a free edict");
    let mut row = super::base::Weapon::new(WeaponId::M4a1);
    row.clip = 7;
    game.state.weapons.set(copy, row);
    let player = game.players.get_mut(&1).expect("client 1");
    let taken = inventory::add_player_item(
        &mut game.state,
        &mut eng,
        &game.ids,
        &game.rules,
        1,
        player,
        copy,
        &Default::default(),
    );
    assert!(!taken);
    assert_eq!(*reserve(&mut game, item), 7);
}

/// ExtractClipAmmo: a grenade whose clip goes to the reserve plays the pickup sound on the player.
#[test]
fn a_second_grenade_plays_the_pickup_sound() {
    let (mut game, mut eng, _) = armed("weapon_flashbang");
    let copy = eng.create_entity().expect("a free edict");
    let mut row = super::base::Weapon::new(WeaponId::Flashbang);
    row.clip = 1;
    game.state.weapons.set(copy, row);
    eng.sounds.clear();
    let player = game.players.get_mut(&1).expect("client 1");
    inventory::add_player_item(
        &mut game.state,
        &mut eng,
        &game.ids,
        &game.rules,
        1,
        player,
        copy,
        &Default::default(),
    );
    let clips: Vec<_> = eng
        .sounds
        .iter()
        .filter(|s| s.0 == 1 && s.2 == "items/9mmclip1.wav")
        .collect();
    assert_eq!(clips.len(), 1);
}

/// FireRemaining, and M4A1Fire: a shot costs the clip and never the reserve count the next reload
/// looks at.
#[test]
fn a_shot_costs_no_reserve() {
    for (name, state) in [
        ("weapon_glock18", 1 << 1),
        ("weapon_famas", 1 << 4),
        ("weapon_m4a1", 0),
    ] {
        let (mut game, mut eng, item) = armed(name);
        game.state
            .weapons
            .get_mut(item)
            .expect("the gun")
            .weapon_state |= state;
        *reserve(&mut game, item) = 60;
        let p = game.players.get_mut(&1).expect("client 1");
        super::ammo::tabulate_ammo(&game.state.registry, p);
        let before = game.state.weapons.get(item).expect("the gun").clip;
        press_attack(&mut game, &mut eng);
        for k in 1..4 {
            eng.set_time(10.0 + 0.15 * k as f32);
            frame(&mut game, &mut eng, 0);
        }
        let fired = before - game.state.weapons.get(item).expect("the gun").clip;
        assert_eq!(fired, if state == 0 { 1 } else { 3 }, "{name}");
        let p = &game.players[&1];
        let count = if name == "weapon_glock18" {
            p.ammo_9mm
        } else {
            p.ammo_556nato
        };
        assert_eq!(count, 60, "{name}");
    }
}

/// The Reload of each gun with the tabulated-ammo guard removed: the reserve itself decides. The
/// glock picks its animation before that, so an empty reserve still costs a draw.
#[test]
fn a_reload_looks_at_the_reserve_and_not_at_its_copy() {
    for name in [
        "weapon_glock18",
        "weapon_elite",
        "weapon_usp",
        "weapon_famas",
        "weapon_m4a1",
    ] {
        let (mut game, mut eng, item) = armed(name);
        *reserve(&mut game, item) = 30;
        let p = game.players.get_mut(&1).expect("client 1");
        (p.ammo_9mm, p.ammo_45acp, p.ammo_556nato) = (0, 0, 0);
        let row = game.state.weapons.get_mut(item).expect("the gun");
        row.clip = 5;
        row.next_primary_attack = -0.1;
        frame(&mut game, &mut eng, IN_RELOAD);
        assert!(
            game.state.weapons.get(item).expect("the gun").in_reload,
            "{name}"
        );
    }

    let (mut game, mut eng, item) = armed("weapon_glock18");
    *reserve(&mut game, item) = 0;
    let p = game.players.get_mut(&1).expect("client 1");
    p.ammo_9mm = 0;
    let row = game.state.weapons.get_mut(item).expect("the gun");
    row.clip = 5;
    row.next_primary_attack = -0.1;
    let draws = eng.draws;
    frame(&mut game, &mut eng, IN_RELOAD);
    assert!(!game.state.weapons.get(item).expect("the gun").in_reload);
    assert_eq!(eng.draws, draws + 1, "the glock's animation draw");
}

/// SecondaryAttack of the scoped rifles: a field of view that is none of the zoom steps goes back
/// to 90.
#[test]
fn an_unknown_field_of_view_zooms_out() {
    for name in ["weapon_scout", "weapon_g3sg1", "weapon_sg550", "weapon_awp"] {
        for (from, to) in [
            (90, 40),
            (40, if name == "weapon_awp" { 10 } else { 15 }),
            (55, 90),
        ] {
            let (mut game, mut eng, _) = armed(name);
            game.players.get_mut(&1).expect("client 1").hud.fov = from;
            eng.ent_mut(1).expect("client 1").fov = from as f32;
            frame(&mut game, &mut eng, IN_ATTACK2);
            assert_eq!(game.players[&1].hud.fov, to, "{name} from {from}");
            assert_eq!(eng.ent(1).expect("client 1").fov, to as f32, "{name}");
        }
    }
}

/// SG550Fire: the view kicks up by 0.75 to 1.75, as the g3sg1's does.
#[test]
fn the_sg550_kicks_as_hard_as_the_g3sg1() {
    for name in ["weapon_sg550", "weapon_g3sg1"] {
        let (mut game, mut eng, _) = armed(name);
        frame(&mut game, &mut eng, IN_ATTACK);
        let seed = game.players[&1].random_seed;
        let punch = eng.ent(1).expect("client 1").punchangle;
        let up = shared_random_float(seed.wrapping_add(4), 0.75, 1.75);
        let side = shared_random_float(seed.wrapping_add(5), -0.75, 0.75);
        assert_eq!([punch[0], punch[1]], [-up, side], "{name}");
    }
}

/// The accuracy of each gun that its Spawn sets or its Deploy does.
#[test]
fn a_new_gun_has_its_first_shot_accuracy() {
    for (name, accuracy) in [
        ("weapon_glock18", 0.9),
        ("weapon_usp", 0.92),
        ("weapon_p228", 0.9),
        ("weapon_deagle", 0.9),
        ("weapon_elite", 0.88),
        ("weapon_fiveseven", 0.92),
        ("weapon_sg550", 0.9),
    ] {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        smg_in_hand(&mut game, &mut eng, "weapon_ak47", &Default::default());
        let item = eng.create_entity().expect("a free edict");
        game.key_value(&mut eng, item, "classname", name);
        game.spawn(&mut eng, item);
        let row = game.state.weapons.get(item).expect("the gun on the ground");
        assert_eq!(row.accuracy, accuracy, "{name} spawned");
    }
    let (mut game, mut eng, item) = armed("weapon_sg550");
    game.state.weapons.get_mut(item).expect("the gun").accuracy = 0.3;
    assert!(game.client_command(&mut eng, 1, "weapon_knife"));
    assert!(game.client_command(&mut eng, 1, "weapon_sg550"));
    assert_eq!(
        game.state.weapons.get(item).expect("the gun").accuracy,
        0.9,
        "drawn"
    );
}

/// CG3SG1::Reload: the idle waits 1.2 s more than DefaultReload's 3.5 + 0.5, for the model's longer
/// reload.
#[test]
fn the_g3sg1s_idle_waits_for_its_long_reload() {
    let (mut game, mut eng, item) = armed("weapon_g3sg1");
    *reserve(&mut game, item) = 90;
    let row = game.state.weapons.get_mut(item).expect("the gun");
    row.clip = 5;
    row.next_primary_attack = -0.1;
    frame(&mut game, &mut eng, IN_RELOAD);
    let row = game.state.weapons.get(item).expect("the gun");
    assert!(row.in_reload);
    assert_eq!(row.time_weapon_idle, 4.0 + 1.2);
}

/// CDEAGLE::WeaponIdle: with a round in the clip it plays DEAGLE_IDLE1 and waits 3.0625 s, and with
/// an empty clip it does nothing. A timer that has run out stays at -0.001 (PostThink).
#[test]
fn the_deagle_idles() {
    for (clip, idle, anim) in [(7, 3.0625, 0), (0, -0.001, 9)] {
        let (mut game, mut eng, item) = armed("weapon_deagle");
        *reserve(&mut game, item) = 0;
        let row = game.state.weapons.get_mut(item).expect("the gun");
        row.clip = clip;
        row.time_weapon_idle = -1.0;
        eng.ent_mut(1).expect("client 1").weaponanim = 9;
        frame(&mut game, &mut eng, 0);
        let row = game.state.weapons.get(item).expect("the gun");
        assert_eq!(row.time_weapon_idle, idle, "clip {clip}");
        assert_eq!(
            eng.ent(1).expect("client 1").weaponanim,
            anim,
            "clip {clip}"
        );
    }
}

/// CBasePlayer::PreThink and the idle of a gun or the knife leave their vectors in gpGlobals, where
/// a gib shooter reads them. The grenades' idle does not.
#[test]
fn the_last_vectors_of_a_players_frame_are_those_of_its_aim() {
    for (classname, aims) in [("weapon_deagle", true), ("weapon_hegrenade", false)] {
        let (mut game, mut eng, _) = armed(classname);
        let v = eng.ent_mut(1).expect("client 1");
        v.v_angle = [10.0, 40.0, 0.0];
        v.punchangle = [-3.0, 1.0, 0.0];
        game.player_pre_think(&mut eng, 1);
        game.player_post_think(&mut eng, 1);
        let v = eng.ent(1).expect("client 1");
        let punch = if aims { v.punchangle } else { [0.0; 3] };
        let angles = [0, 1, 2].map(|i| v.v_angle[i] + punch[i]);
        let got = crate::global_vectors();
        assert_eq!(got, crate::make_vectors(angles), "{classname}");
    }
}

/// CELITE::ELITEFire: the cycle is 0.2 less 0.078, not 0.125.
#[test]
fn the_elites_fire_at_their_fixed_rate() {
    let (mut game, mut eng, item) = armed("weapon_elite");
    frame(&mut game, &mut eng, IN_ATTACK);
    let row = game.state.weapons.get(item).expect("the gun");
    assert_eq!(row.next_primary_attack, 0.2_f32 - 0.078);
}

/// CKnife::Stab: the idle waits two seconds, so the stab's animation is not cut off.
#[test]
fn a_stab_holds_back_the_idle() {
    let (mut game, mut eng, item) = armed("weapon_knife");
    game.state
        .weapons
        .get_mut(item)
        .expect("the knife")
        .time_weapon_idle = 0.0;
    frame(&mut game, &mut eng, IN_ATTACK2);
    let row = game.state.weapons.get(item).expect("the knife");
    assert_eq!(row.time_weapon_idle, 2.0);
}

/// SelectItem, and SelectLastItem: a grenade with nothing left cannot be drawn, so the weapon in
/// hand stays.
#[test]
fn an_empty_grenade_is_not_drawn() {
    let (mut game, mut eng, grenade) = armed("weapon_flashbang");
    *reserve(&mut game, grenade) = 1;
    assert!(game.client_command(&mut eng, 1, "weapon_knife"));
    let knife = game.players[&1].active;
    *reserve(&mut game, grenade) = 0;
    assert_eq!(game.players[&1].last, Some(grenade));

    select::select_item(
        &mut game.state,
        &mut game.players,
        &game.rules,
        &mut eng,
        1,
        "weapon_flashbang",
        &Default::default(),
    );
    assert_eq!(game.players[&1].active, knife);

    select::select_last_item(
        &mut game.state,
        &mut game.players,
        &game.rules,
        &mut eng,
        1,
        &Default::default(),
    );
    assert_eq!(game.players[&1].active, knife);
    assert_eq!(game.players[&1].last, Some(grenade));
}

/// GiveDefaultItems: the cvars of the team name the knife, the pistols, the guns and the grenades
/// by alias or classname. Each gun comes with two clips in reserve.
#[test]
fn the_default_items_are_those_of_the_cvars() {
    let spawn = |cvars: &[(&str, &str)]| {
        let (mut game, mut eng, _) = armed("weapon_m4a1");
        for (name, value) in cvars {
            eng.cvar_set_string(CvarRef::Name(name), value);
        }
        let (state, mut actors) = game.split();
        let team = Some(crate::player::Team::Terrorist);
        inventory::give_default_items(state, &mut actors, &mut eng, 1, team);
        let player = &game.players[&1];
        let held = |id: &WeaponId| inventory::has_player_item(&game.state, player, *id);
        let ids: Vec<_> = WeaponId::ALL.into_iter().filter(held).collect();
        let reserve = |name| player.ammo[game.state.registry.ammo_index(Some(name)) as usize];
        (ids, [reserve("9mm"), reserve("762Nato")])
    };
    use WeaponId::{Ak47, Deagle, Flashbang, Glock18, HeGrenade, Knife, Scout};
    const PRIMARY: &str = "mp_t_default_weapons_primary";
    const SECONDARY: &str = "mp_t_default_weapons_secondary";
    const GRENADES: &str = "mp_t_default_grenades";
    assert_eq!(spawn(&[]), (vec![Glock18, Knife], [40, 0]));
    assert_eq!(
        spawn(&[
            ("mp_t_give_player_knife", "0"),
            (SECONDARY, "ak47 deagle"),
            (PRIMARY, "shield none glock WEAPON_AK47"),
            (GRENADES, "hegren, flash ak47"),
        ]),
        (vec![HeGrenade, Flashbang, Deagle, Ak47], [0, 60])
    );
    let refill = ("mp_refill_bpammo_weapons", "1");
    assert_eq!(
        spawn(&[(PRIMARY, "ak47"), refill]).1,
        [120, 90],
        "a full reserve"
    );
    let random = ("mp_default_weapons_random", "1");
    let (ids, _) = spawn(&[(SECONDARY, ""), (PRIMARY, "ak47 scout"), random]);
    assert!(ids == [Ak47, Knife] || ids == [Scout, Knife], "{ids:?}");
}

/// GiveDefaultItems: the VIP's USP comes with one clip in reserve, not two.
#[test]
fn a_vip_gets_half_the_default_ammo() {
    for (is_vip, ammo) in [(true, 12), (false, 24)] {
        let (mut game, mut eng, _) = armed("weapon_m4a1");
        game.players.get_mut(&1).expect("client 1").is_vip = is_vip;
        let (state, mut actors) = game.split();
        let team = Some(crate::player::Team::CounterTerrorist);
        inventory::give_default_items(state, &mut actors, &mut eng, 1, team);
        let slot = game.state.registry.ammo_index(Some("45acp"));
        assert_eq!(game.players[&1].ammo[slot as usize], ammo, "{is_vip}");
    }
}

/// The guns ask `velocity.Length2D() > 0` for their spread or their kick, and the squares of a
/// tiny speed do not vanish before the root: a shot at the smallest speed is a shot on the move.
#[test]
fn the_smallest_speed_counts_as_moving() {
    for name in [
        "weapon_usp",
        "weapon_glock18",
        "weapon_p228",
        "weapon_deagle",
        "weapon_fiveseven",
        "weapon_elite",
        "weapon_g3sg1",
        "weapon_sg550",
        "weapon_ak47",
        "weapon_aug",
        "weapon_famas",
        "weapon_galil",
        "weapon_m249",
        "weapon_m4a1",
        "weapon_mac10",
        "weapon_mp5navy",
        "weapon_p90",
        "weapon_sg552",
        "weapon_tmp",
        "weapon_ump45",
    ] {
        // Where the shot went and how it kicked.
        let shot = |speed: f32| {
            let (mut game, mut eng, _) = armed(name);
            eng.ent_mut(1).expect("client 1").velocity = [speed, 0.0, 0.0];
            eng.events.clear();
            frame(&mut game, &mut eng, IN_ATTACK);
            let args = eng.events.first().expect("the shot's event").4;
            let punch = eng.ent(1).expect("client 1").punchangle;
            (args.fparam1, args.fparam2, punch)
        };
        assert_ne!(shot(1.0), shot(0.0), "{name}");
        assert_eq!(shot(1.0), shot(4.9e-24), "{name}");
    }
}
