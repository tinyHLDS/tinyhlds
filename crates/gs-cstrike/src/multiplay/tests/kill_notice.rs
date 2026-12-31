//! What a kill sends: the DeathMsg with its place, assister and rarity, the log line, and what
//! a team killer gets. Also what a player that leaves leaves behind.

use super::*;
use crate::combat::bullets::{fire_bullets3, Bullet, Shot};
use crate::combat::{flash, multidamage};
use crate::consts::{
    DMG_BULLET, DMG_EXPLOSION, EF_NODRAW, MOVETYPE_NONE, SOLID_BSP, SOLID_NOT, SOLID_SLIDEBOX,
};
use crate::double::TraceBlock;
use crate::player::{FL_FROZEN, FL_ONGROUND};
use crate::weapons::base::Weapon;
use crate::weapons::WeaponId;
use crate::FL_DORMANT;

/// The edict of every killer's gun.
const GUN: u16 = 40;
/// Where every victim dies, and the three coords of it: eighths of a unit.
const PLACE: [f32; 3] = [10.0, -20.0, 30.5];
const PLACE_SENT: [u8; 6] = [80, 0, 0x60, 0xff, 244, 0];

const POSITION: u8 = 1;
const ASSISTANT: u8 = 2;
const RARITY: u8 = 4;

/// A match with two CTs, 1 and 2, and two terrorists, 4 and 5. The userid is 10 more than the
/// slot.
fn two_on_two(cvars: &[(&str, &str)]) -> (Game, Double) {
    let (mut game, mut eng) = server(&[], cvars, 1.0);
    frame(&mut game, &mut eng, 1.0);
    for (ent, team) in [(1, 2), (2, 2), (4, 1), (5, 1)] {
        eng.user_ids.insert(ent, i32::from(ent) + 10);
        join(&mut game, &mut eng, ent, team);
    }
    frame(&mut game, &mut eng, 4.0);
    for ent in [1, 2, 4, 5] {
        eng.ent_mut(ent).unwrap().flags |= FL_ONGROUND;
    }
    arm(&mut game, WeaponId::Ak47);
    eng.sent.clear();
    eng.alerts.clear();
    (game, eng)
}

/// Puts the same `weapon` in every hand.
fn arm(game: &mut Game, weapon: WeaponId) {
    game.state.weapons.set(GUN, Weapon::new(weapon));
    for player in game.players.values_mut() {
        player.active = Some(GUN);
    }
}

fn hit(game: &mut Game, eng: &mut Double, victim: u16, attacker: u16, damage: f32, bits: i32) {
    let (state, mut actors) = game.split();
    let actors = &mut actors;
    multidamage::take_damage(state, actors, eng, victim, attacker, attacker, damage, bits);
}

/// Stands `victim` up again at `PLACE`, without a spawn.
fn revive(game: &mut Game, eng: &mut Double, victim: u16) {
    crate::actors::living(eng, victim);
    let v = eng.ent_mut(victim).unwrap();
    v.deadflag = DEAD_NO as u8;
    v.origin = PLACE;
    v.flags |= FL_ONGROUND;
    game.players.get_mut(&victim).unwrap().not_killed = true;
}

/// `attacker` kills `victim` with one bullet. Returns the DeathMsg.
fn slay(game: &mut Game, eng: &mut Double, victim: u16, attacker: u16) -> Vec<u8> {
    revive(game, eng, victim);
    eng.sent.clear();
    hit(game, eng, victim, attacker, 1000.0, DMG_BULLET);
    notice(game, eng)
}

/// The one DeathMsg sent. All clients get it.
fn notice(game: &Game, eng: &Double) -> Vec<u8> {
    let kind = game.ids.get(Msg::DeathMsg);
    let mut all = eng.sent.iter().filter(|(_, k, _)| *k == kind);
    let (dest, _, body) = all.next().expect("a DeathMsg");
    assert_eq!(*dest, MsgDest::All);
    assert_eq!(all.next(), None);
    body.clone()
}

/// A DeathMsg body: the killer, the victim and the headshot byte, the weapon, then the extra
/// data.
fn body(start: [u8; 3], weapon: &str, extra: &[&[u8]]) -> Vec<u8> {
    [&start[..], weapon.as_bytes(), &[0], &extra.concat()].concat()
}

/// The place and `rarity` of a kill of 4 by 1.
fn placed(weapon: &str, headshot: u8, rarity: u32) -> Vec<u8> {
    let extra = [
        &[POSITION | RARITY, 0, 0, 0][..],
        &PLACE_SENT,
        &rarity.to_le_bytes(),
    ];
    body([1, 4, headshot], weapon, &extra)
}

/// An enemy kill has the place of the death.
#[test]
fn a_kill_of_an_enemy_tells_the_place() {
    let (mut game, mut eng) = two_on_two(&[]);
    let expected = body([1, 4, 0], "ak47", &[&[POSITION, 0, 0, 0], &PLACE_SENT]);
    assert_eq!(slay(&mut game, &mut eng, 4, 1), expected);
}

/// A team kill, a suicide and any kill of a free for all have no place.
#[test]
fn a_kill_of_a_teammate_tells_no_place() {
    let (mut game, mut eng) = two_on_two(&[("mp_friendlyfire", "1")]);
    let kill = slay(&mut game, &mut eng, 2, 1);
    assert_eq!(kill, body([1, 2, 0], "ak47", &[]));

    eng.sent.clear();
    game.client_kill(&mut eng, 4);
    assert_eq!(notice(&game, &eng), body([4, 4, 0], "world", &[]));

    let (mut game, mut eng) = two_on_two(&[("mp_freeforall", "1")]);
    let kill = slay(&mut game, &mut eng, 2, 1);
    assert_eq!(kill, body([1, 2, 0], "ak47", &[]));
    assert_eq!(eng.ent(1).unwrap().frags, 1.0, "an enemy");
}

/// The player that did the most damage, if more than 40% of the health, is the assister
/// (CheckAssistsToKill).
#[test]
fn the_player_that_did_the_most_damage_assists() {
    for (damage, assists) in [(40.0, false), (41.0, true)] {
        let (mut game, mut eng) = two_on_two(&[]);
        revive(&mut game, &mut eng, 4);
        // A bigger hit by the victim's own teammate counts too, but this one is smaller.
        hit(&mut game, &mut eng, 4, 2, damage, DMG_BULLET);
        eng.sent.clear();
        hit(&mut game, &mut eng, 4, 1, 1000.0, DMG_BULLET);
        let flags = POSITION | if assists { ASSISTANT } else { 0 };
        let assister: &[u8] = if assists { &[2] } else { &[] };
        let expected = body(
            [1, 4, 0],
            "ak47",
            &[&[flags, 0, 0, 0], &PLACE_SENT, assister],
        );
        assert_eq!(notice(&game, &eng), expected, "{damage}");
    }
}

/// The damage is of one life and of one client: a spawn clears it, and a client that takes the slot
/// of the one that did it is another.
#[test]
fn an_old_damage_gives_no_assist() {
    let nobody = body([1, 4, 0], "ak47", &[&[POSITION, 0, 0, 0], &PLACE_SENT]);

    let (mut game, mut eng) = two_on_two(&[]);
    revive(&mut game, &mut eng, 4);
    hit(&mut game, &mut eng, 4, 2, 60.0, DMG_BULLET);
    {
        let ids = game.ids;
        let (state, actors) = game.split();
        crate::player::spawn::spawn(
            &mut eng,
            &ids,
            4,
            actors.players,
            state,
            actors.rules,
            actors.hooks,
        );
    }
    arm(&mut game, WeaponId::Ak47);
    assert_eq!(slay(&mut game, &mut eng, 4, 1), nobody, "a spawn");

    let (mut game, mut eng) = two_on_two(&[]);
    revive(&mut game, &mut eng, 4);
    hit(&mut game, &mut eng, 4, 2, 60.0, DMG_BULLET);
    game.client_disconnect(&mut eng, 2);
    eng.user_ids.insert(2, 77);
    join(&mut game, &mut eng, 2, 2);
    arm(&mut game, WeaponId::Ak47);
    eng.sent.clear();
    hit(&mut game, &mut eng, 4, 1, 1000.0, DMG_BULLET);
    assert_eq!(notice(&game, &eng), nobody, "a new client");
}

/// Throws a flash at the eyes of the terrorist 4, which looks at it.
fn blind(game: &mut Game, eng: &mut Double, thrower: u16) {
    let v = eng.ent_mut(4).unwrap();
    v.v_angle = [0.0; 3];
    let eyes = [0, 1, 2].map(|i| v.origin[i] + v.view_ofs[i]);
    let src = [eyes[0] + 50.0, eyes[1], eyes[2] - 1.0];
    let mut bots = std::mem::take(&mut game.state.bots);
    let (_, mut actors) = game.split();
    let by = (GUN, Some(thrower));
    flash::radius_flash(&mut bots, &mut actors, eng, src, by, 4.0);
    game.state.bots = bots;
}

/// A flash assists while the victim is blind from it.
#[test]
fn a_flash_assists_while_the_victim_is_blind() {
    for (later, assists) in [(0.5, true), (30.0, false)] {
        let (mut game, mut eng) = two_on_two(&[]);
        for away in [1, 2, 5] {
            eng.ent_mut(away).unwrap().origin = [0.0, 0.0, 9000.0];
        }
        revive(&mut game, &mut eng, 4);
        eng.set_time(20.0);
        blind(&mut game, &mut eng, 2);
        eng.set_time(20.0 + later);
        eng.sent.clear();
        hit(&mut game, &mut eng, 4, 1, 1000.0, DMG_BULLET);
        let expected = if assists {
            let flags = [POSITION | ASSISTANT | RARITY, 0, 0, 0];
            let extra = [&flags[..], &PLACE_SENT, &[2], &[0x20, 0, 0, 0]];
            body([1, 4, 0], "ak47", &extra)
        } else {
            body([1, 4, 0], "ak47", &[&[POSITION, 0, 0, 0], &PLACE_SENT])
        };
        assert_eq!(notice(&game, &eng), expected, "{later}");
    }
}

/// The fourth kill without an answer begins a domination, which lasts until the dominated player
/// kills the other: its revenge.
#[test]
fn four_kills_dominate_until_the_revenge() {
    let (mut game, mut eng) = two_on_two(&[]);
    let plain = body([1, 4, 0], "ak47", &[&[POSITION, 0, 0, 0], &PLACE_SENT]);
    for nth in 1..=3 {
        assert_eq!(slay(&mut game, &mut eng, 4, 1), plain, "{nth}");
    }
    assert_eq!(slay(&mut game, &mut eng, 4, 1), placed("ak47", 0, 0xc0));
    assert_eq!(slay(&mut game, &mut eng, 4, 1), placed("ak47", 0, 0x80));

    let mut revenge = placed("ak47", 0, 0x100);
    (revenge[0], revenge[1]) = (4, 1);
    revive(&mut game, &mut eng, 4);
    assert_eq!(slay(&mut game, &mut eng, 1, 4), revenge);
    revive(&mut game, &mut eng, 1);
    assert_eq!(slay(&mut game, &mut eng, 4, 1), plain, "answered");
}

/// The kills and the dominations are gone with a new game (Reset).
#[test]
fn a_restart_of_the_game_forgets_the_kills() {
    let (mut game, mut eng) = two_on_two(&[]);
    for _ in 0..3 {
        slay(&mut game, &mut eng, 4, 1);
    }
    eng.set_time(10.0);
    eng.cvar_set_float(CvarRef::Name("sv_restart"), 1.0);
    for t in [10.1, 11.2, 11.3] {
        frame(&mut game, &mut eng, t);
    }
    arm(&mut game, WeaponId::Ak47);
    let plain = body([1, 4, 0], "ak47", &[&[POSITION, 0, 0, 0], &PLACE_SENT]);
    eng.ent_mut(1).unwrap().flags |= FL_ONGROUND;
    assert_eq!(slay(&mut game, &mut eng, 4, 1), plain);
}

/// A bullet that went through a wall first.
#[test]
fn a_kill_through_a_wall_is_rare() {
    let (mut game, mut eng) = two_on_two(&[]);
    revive(&mut game, &mut eng, 4);
    let block = |hit, fraction| TraceBlock {
        end: None,
        hit,
        fraction,
        hitgroup: 0,
        normal: [-1.0, 0.0, 0.0],
        texture: Some("concrete".to_string()),
    };
    eng.ent_mut(30).unwrap().solid = SOLID_BSP;
    eng.trace_once = vec![block(30, 0.1), block(4, 0.1)];
    let shot = Shot {
        src: [0.0; 3],
        dir: [1.0, 0.0, 0.0],
        spread: 0.0,
        distance: 1600.0,
        penetration: 2,
        bullet: Bullet::Player762mm,
        damage: 5000,
        range_modifier: 0.98,
        pistol: false,
        seed: 0,
        right: [0.0, -1.0, 0.0],
        up: [0.0, 0.0, 1.0],
    };
    let (state, mut actors) = game.split();
    fire_bullets3(state, &mut actors, &mut eng, 1, 1, &shot);
    assert_eq!(notice(&game, &eng), placed("ak47", 0, 0x08));
    // The next bullet came straight.
    let plain = body([1, 4, 0], "ak47", &[&[POSITION, 0, 0, 0], &PLACE_SENT]);
    assert_eq!(slay(&mut game, &mut eng, 4, 1), plain);
}

/// The rarities of the killer: blind, in the air, through smoke, no scope. A knife has none of
/// them.
#[test]
fn what_the_killer_does_can_be_rare() {
    type Case = (&'static str, fn(&mut Game, &mut Double), u32);
    let cases: [Case; 4] = [
        (
            "blind",
            |game, _| {
                let killer = game.players.get_mut(&1).unwrap();
                killer.blind_start_time = 4.0;
                killer.blind_hold_time = 2.0;
                killer.blind_fade_time = 5.0;
                killer.blind_alpha = 255;
            },
            0x02,
        ),
        (
            "in the air",
            |_, eng| eng.ent_mut(1).unwrap().flags &= !FL_ONGROUND,
            0x200,
        ),
        (
            "smoke",
            |game, eng| {
                eng.ent_mut(1).unwrap().origin = [1010.0, -20.0, 30.5];
                let cloud = [500.0, -20.0, 30.5];
                game.state.bots.smokes.add(50, cloud);
            },
            0x10,
        ),
        (
            "no scope",
            |game, _| {
                arm(game, WeaponId::Awp);
                game.players.get_mut(&1).unwrap().hud.client_fov = 90;
            },
            0x04,
        ),
    ];
    for (name, set, rarity) in cases {
        let (mut game, mut eng) = two_on_two(&[]);
        set(&mut game, &mut eng);
        let weapon = if rarity == 4 { "awp" } else { "ak47" };
        let kill = slay(&mut game, &mut eng, 4, 1);
        assert_eq!(kill, placed(weapon, 0, rarity), "{name}");

        arm(&mut game, WeaponId::Knife);
        let kill = slay(&mut game, &mut eng, 4, 1);
        let plain = body([1, 4, 0], "knife", &[&[POSITION, 0, 0, 0], &PLACE_SENT]);
        assert_eq!(kill, plain, "{name} with a knife");
    }
    let (mut game, mut eng) = two_on_two(&[]);
    arm(&mut game, WeaponId::Awp);
    game.players.get_mut(&1).unwrap().hud.client_fov = 40;
    let plain = body([1, 4, 0], "awp", &[&[POSITION, 0, 0, 0], &PLACE_SENT]);
    assert_eq!(slay(&mut game, &mut eng, 4, 1), plain, "a scope");
}

/// mp_deathmsg_flags chooses the extra data.
#[test]
fn mp_deathmsg_flags_limits_the_extra_data() {
    let place: &[u8] = &PLACE_SENT;
    let cases: [(&str, &[&[u8]]); 4] = [
        ("", &[]),
        ("a", &[&[1, 0, 0, 0], place]),
        ("b", &[&[2, 0, 0, 0], &[2]]),
        ("c", &[&[4, 0, 0, 0], &[0, 2, 0, 0]]),
    ];
    for (flags, extra) in cases {
        let (mut game, mut eng) = two_on_two(&[("mp_deathmsg_flags", flags)]);
        eng.ent_mut(1).unwrap().flags &= !FL_ONGROUND;
        revive(&mut game, &mut eng, 4);
        hit(&mut game, &mut eng, 4, 2, 60.0, DMG_BULLET);
        eng.sent.clear();
        hit(&mut game, &mut eng, 4, 1, 1000.0, DMG_BULLET);
        assert_eq!(
            notice(&game, &eng),
            body([1, 4, 0], "ak47", extra),
            "{flags}"
        );
    }
}

/// mp_hegrenade_penetration 1: a grenade does not reach through a wall, and its kill is as one
/// through a wall, which the grenade's own name then hides.
#[test]
fn a_wall_stops_a_grenade_with_mp_hegrenade_penetration() {
    for (cvar, health) in [("0", true), ("1", false)] {
        let (mut game, mut eng) = two_on_two(&[("mp_hegrenade_penetration", cvar)]);
        revive(&mut game, &mut eng, 4);
        for away in [1, 2, 5] {
            eng.ent_mut(away).unwrap().origin = [0.0, 0.0, 9000.0];
        }
        eng.walls = vec![([40.0, -60.0, 20.0], [44.0, 20.0, 38.0])];
        let src = [90.0, PLACE[1], PLACE[2] + 12.0];
        let (state, mut actors) = game.split();
        let bits = DMG_EXPLOSION;
        crate::explode::radius_damage(state, &mut actors, &mut eng, src, GUN, 1, 90.0, bits);
        let hurt = eng.ent(4).unwrap().health < 100.0;
        assert_eq!(hurt, health, "{cvar}");
    }
}

/// mp_max_teamkills team kills kick the killer; 0 never does.
#[test]
fn mp_max_teamkills_kicks_the_team_killer() {
    for (most, kicked_at) in [("2", 2), ("3", 3), ("0", 0)] {
        let cvars = [("mp_friendlyfire", "1"), ("mp_max_teamkills", most)];
        let (mut game, mut eng) = two_on_two(&cvars);
        for nth in 1..=kicked_at.max(5) {
            eng.server_cmds.clear();
            slay(&mut game, &mut eng, 2, 1);
            let kicks = kicked_at != 0 && nth >= kicked_at;
            let banned = text(HUD_PRINTCONSOLE, &["#Banned_For_Killing_Teammates"]);
            let told = of_kind(&game, &eng.sent, Msg::TextMsg).contains(&banned);
            assert_eq!(told, kicks, "{most}: {nth}");
            let line = "kick #11 \"For killing too many teammates\"\n";
            let expected: &[&str] = if kicks { &[line] } else { &[] };
            assert_eq!(eng.server_cmds, expected, "{most}: {nth}");
        }
    }
}

/// A frozen player thaws with its death.
#[test]
fn a_dead_player_is_not_frozen() {
    let (mut game, mut eng) = two_on_two(&[]);
    eng.ent_mut(4).unwrap().flags |= FL_FROZEN;
    slay(&mut game, &mut eng, 4, 1);
    assert_eq!(eng.ent(4).unwrap().flags & FL_FROZEN, 0);
}

/// mp_logkills 0 logs no kill.
#[test]
fn mp_logkills_chooses_if_a_kill_is_logged() {
    for (cvar, lines) in [("1", 1), ("0", 0)] {
        let (mut game, mut eng) = two_on_two(&[("mp_logkills", cvar)]);
        slay(&mut game, &mut eng, 4, 1);
        let kills = logged(&eng);
        let kills = kills.iter().filter(|line| line.contains("\" killed \""));
        assert_eq!(kills.count(), lines, "{cvar}");
    }
}

/// A player that leaves has no items, does nothing and is not seen, and gets no message of its own
/// leaving (MakeDormant). Its score is told as zero.
#[test]
fn a_player_that_leaves_is_empty_and_dormant() {
    let (mut game, mut eng) = two_on_two(&[]);
    let v = eng.ent_mut(4).unwrap();
    v.frags = 7.0;
    v.weapons = 0x2000_0002;
    v.solid = SOLID_SLIDEBOX;
    game.players.get_mut(&4).unwrap().deaths = 3;
    eng.sent.clear();
    game.client_disconnect(&mut eng, 4);

    let v = eng.ent(4).unwrap();
    assert_eq!(v.weapons, 0);
    assert_eq!(v.effects & EF_NODRAW, EF_NODRAW);
    assert_eq!((v.solid, v.movetype), (SOLID_NOT, MOVETYPE_NONE));
    assert_eq!(v.flags & FL_DORMANT, FL_DORMANT);
    assert_eq!(v.nextthink, 0.0);
    let score = of_kind(&game, &eng.sent, Msg::ScoreInfo);
    assert_eq!(score, [[4, 0, 0, 0, 0, 0, 0, 0, 0]]);
    let attrib = game.ids.get(Msg::ScoreAttrib);
    let told = eng.sent.iter().filter(|(_, k, _)| *k == attrib);
    let told: Vec<_> = told.map(|(dest, _, _)| *dest).collect();
    assert_eq!(told, [1, 2, 5].map(MsgDest::One));
}
