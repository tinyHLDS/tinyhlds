//! What a hit on a player takes, says and shows (CBasePlayer::TakeDamage). The numbers are what the
//! original lines give, built with the compiler of the published release.

use gs_engine::random::EngineRandom;
use gs_hooks::surface::{AlertType, EngineApi, MsgDest};

use super::damage::player_take_damage;
use super::damage::tests::ff_cvars;
use super::damage::HITGROUP_GENERIC;
use super::trace_attack::{
    HITGROUP_CHEST, HITGROUP_HEAD, HITGROUP_LEFTARM, HITGROUP_LEFTLEG, HITGROUP_RIGHTARM,
    HITGROUP_RIGHTLEG, HITGROUP_SHIELD, HITGROUP_STOMACH,
};
use crate::actors::{living, Tables};
use crate::consts::{
    DMG_BLAST, DMG_BULLET, DMG_DROWN, DMG_EXPLOSION, DMG_FALL, DMG_PARALYZE, DMG_SLASH, FL_DUCKING,
};
use crate::double::Double;
use crate::entity::GameState;
use crate::grenade::shoot_timed2;
use crate::player::anim::{ACT_DIESIMPLE, ACT_FLINCH, ACT_LARGE_FLINCH};
use crate::player::hud::{text_msg_body, HUD_PRINTTALK};
use crate::player::usermsg::{link, Msg};
use crate::player::{ArmorType, Team};
use crate::weapons::{base::Weapon, WeaponId};

/// A living T who is hit in the chest.
const VICTIM: u16 = 8;
/// A living CT who hits him.
const ATTACKER: u16 = 9;
/// The item or the grenade of the CT.
const ITEM: u16 = 12;

struct Fight {
    state: GameState,
    eng: Double,
    tables: Tables,
}

impl Fight {
    fn new() -> Fight {
        let mut eng = Double::new(16);
        ff_cvars(&mut eng);
        let mut tables = Tables::with_players(&[VICTIM, ATTACKER]);
        tables.ids = link(&mut eng);
        for (ent, team, name) in [
            (VICTIM, Team::Terrorist, "tess"),
            (ATTACKER, Team::CounterTerrorist, "cato"),
        ] {
            living(&mut eng, ent);
            eng.ent_mut(ent).expect("a player").classname = "player".to_string();
            let player = tables.players.get_mut(&ent).expect("a player");
            (player.team, player.netname) = (Some(team), name.to_string());
        }
        eng.ent_mut(ITEM).expect("the grenade").classname = "grenade".to_string();
        let state = GameState::default();
        let mut fight = Fight { state, eng, tables };
        fight.victim().last_hit_group = HITGROUP_CHEST;
        fight
    }

    fn victim(&mut self) -> &mut crate::player::Player {
        self.tables.players.get_mut(&VICTIM).expect("the victim")
    }

    fn armed(mut self, gun: WeaponId) -> Fight {
        let attacker = self.tables.players.get_mut(&ATTACKER);
        attacker.expect("the attacker").active = Some(ITEM);
        self.state.weapons.set(ITEM, Weapon::new(gun));
        self
    }

    fn armored(mut self, armor: f32) -> Fight {
        self.eng.ent_mut(VICTIM).expect("the victim").armorvalue = armor;
        self.victim().kevlar = ArmorType::Vest;
        self
    }

    fn hit(&mut self, inflictor: u16, attacker: u16, damage: f32, bits: i32) -> bool {
        let (state, actors) = (&mut self.state, &mut self.tables.actors());
        let eng = &mut self.eng;
        player_take_damage(
            state, actors, eng, VICTIM, inflictor, attacker, damage, bits,
        )
    }

    /// The health, the armor and the kevlar that the victim has left.
    fn left(&self) -> (f32, f32, ArmorType) {
        let v = self.eng.ent(VICTIM).expect("the victim");
        (v.health, v.armorvalue, self.tables.players[&VICTIM].kevlar)
    }

    /// The numbers of each "attacked" line: damage, damage_armor, health and armor.
    fn logged(&self) -> Vec<[i32; 4]> {
        let lines =
            self.eng.alerts.iter().filter(|(kind, text)| {
                *kind == AlertType::Logged && text.contains("\" attacked \"")
            });
        lines
            .map(|(_, text)| {
                // ... (damage "18") (damage_armor "9") (health "81") (armor "90")
                let (_, said) = text.split_once("(damage ").expect("the numbers");
                let quoted = said.split('"').skip(1).step_by(2);
                let numbers: Vec<i32> = quoted.map(|n| n.parse().expect("a number")).collect();
                numbers.try_into().expect("four numbers")
            })
            .collect()
    }
}

/// Each gun goes through armor in its own way: 36.3 in the chest behind 100 armor. The log line has
/// the ints, and the armor points that the hit took.
#[test]
fn each_gun_has_its_own_way_through_armor() {
    use WeaponId as W;
    for (gun, health, armor, logged) in [
        (W::Usp, 82.0, 0x42b5_d99a, [18, 9, 81, 90]),
        (W::P228, 78.0, 0x42ba_6333, [22, 6, 77, 93]),
        (W::Scout, 70.0, 0x42c2_8e15, [30, 2, 69, 97]),
        (W::Mac10, 83.0, 0x42b4_f148, [17, 9, 82, 90]),
        (W::Aug, 75.0, 0x42bd_1c29, [25, 5, 74, 94]),
        (W::Elite, 81.0, 0x42b6_c1eb, [19, 8, 80, 91]),
        (W::FiveSeven, 73.0, 0x42be_eccd, [27, 4, 72, 95]),
        (W::Sg550, 74.0, 0x42be_047b, [26, 4, 73, 95]),
        (W::Galil, 72.0, 0x42bf_d51f, [28, 4, 71, 95]),
        (W::Famas, 75.0, 0x42bd_1c29, [25, 5, 74, 94]),
        (W::Glock18, 81.0, 0x42b6_c1eb, [19, 8, 80, 91]),
        (W::Awp, 65.0, 0x42c7_17ae, [35, 0, 64, 99]),
        (W::M249, 73.0, 0x42be_eccd, [27, 4, 72, 95]),
        (W::M4a1, 75.0, 0x42bd_1c29, [25, 5, 74, 94]),
        (W::G3sg1, 71.0, 0x42c1_a5c3, [29, 3, 70, 96]),
        (W::Deagle, 73.0, 0x42be_eccd, [27, 4, 72, 95]),
        (W::Sg552, 75.0, 0x42bd_1c29, [25, 5, 74, 94]),
        (W::Ak47, 72.0, 0x42bf_d51f, [28, 4, 71, 95]),
        (W::Knife, 70.0, 0x42c2_8e15, [30, 2, 69, 97]),
        (W::P90, 73.0, 0x42be_eccd, [27, 4, 72, 95]),
    ] {
        let mut fight = Fight::new().armed(gun).armored(100.0);
        fight.eng.cvar_register("mp_logdetail", "1", 0);
        assert!(fight.hit(ATTACKER, ATTACKER, 36.3, DMG_BULLET));
        let (left, remaining, _) = fight.left();
        assert_eq!((left, remaining.to_bits()), (health, armor), "{gun:?}");
        assert_eq!(fight.logged(), [logged], "{gun:?}");
    }
}

/// Armor that a hit uses up, exactly or by more, is gone, and what it did not take goes to the
/// health.
#[test]
fn a_hit_may_use_the_armor_up() {
    for (damage, armor, health, logged) in [
        (90.0, 3.3, 17.0, [83, 22, 16, 0]),
        (55.5, 13.875, 73.0, [27, 13, 72, 0]),
    ] {
        let mut fight = Fight::new().armored(armor);
        fight.eng.cvar_register("mp_logdetail", "1", 0);
        assert!(fight.hit(ATTACKER, ATTACKER, damage, DMG_BULLET));
        assert_eq!(fight.left(), (health, 0.0, ArmorType::None), "{damage}");
        assert_eq!(fight.logged(), [logged], "{damage}");
    }
}

/// An AWP does more than its damage to a shield owner: the armor share is under zero, and then the
/// armor loses one point.
#[test]
fn an_awp_at_a_shield_owner_takes_one_point_of_armor() {
    let mut fight = Fight::new().armed(WeaponId::Awp).armored(50.6);
    fight.victim().owns_shield = true;
    fight.eng.cvar_register("mp_logdetail", "1", 0);
    assert!(fight.hit(ATTACKER, ATTACKER, 40.1, DMG_BULLET));
    let armor = f32::from_bits(0x4246_6666);
    assert_eq!(fight.left(), (46.0, armor, ArmorType::Vest));
    assert_eq!(fight.logged(), [[54, 0, 45, 49]]);
}

/// A blast splits the damage in its own way: armor that it uses up saves one point of health a
/// point. A VIP's armor takes more.
#[test]
fn a_blast_splits_the_damage_in_its_own_way() {
    for (vip, damage, armor, left, logged) in [
        (false, 71.43, 100.0, (65.0, 0x42a4_48f6), [35, 17, 64, 82]),
        (true, 71.43, 100.0, (83.0, 0x4292_6d71), [17, 26, 82, 73]),
        (false, 90.7, 10.2, (20.0, 0), [80, 22, 19, 0]),
        (false, 40.0, 10.0, (80.0, 0), [20, 10, 80, 0]),
        (true, 40.0, 10.9, (71.0, 0), [29, 15, 70, 0]),
        // ff_damage_reduction_grenade_self 0 leaves nothing, and that costs no armor.
        (false, 0.0, 100.0, (100.0, 0x42c8_0000), [0, 0, 100, 100]),
    ] {
        let mut fight = Fight::new().armored(armor);
        fight.victim().is_vip = vip;
        fight.eng.cvar_register("mp_logdetail", "1", 0);
        assert!(fight.hit(ITEM, ATTACKER, damage, DMG_EXPLOSION));
        let (health, armor, kevlar) = fight.left();
        assert_eq!((health, armor.to_bits()), left, "{vip} {damage}");
        assert_eq!(kevlar == ArmorType::None, armor == 0.0, "{vip} {damage}");
        assert_eq!(fight.logged(), [logged], "{vip} {damage}");
    }
}

/// A body flies away from the blast.
#[test]
fn a_blast_pushes_away_from_its_place() {
    let mut fight = Fight::new();
    for (ent, origin) in [(VICTIM, [10.0, 20.0, 30.0]), (ITEM, [1.0, 32.0, 3.0])] {
        fight.eng.ent_mut(ent).expect("there").origin = origin;
    }
    assert!(fight.hit(ITEM, ATTACKER, 10.0, DMG_EXPLOSION));
    assert_eq!(fight.victim().anim.blast_vector, [9.0, -12.0, 27.0]);
}

/// Armor covers the head only with a helmet, never the legs, and it does not help against a fall or
/// water.
#[test]
fn armor_covers_the_body_and_not_a_fall_or_water() {
    use ArmorType::{Vest, VestHelm};
    for (kevlar, group, bits, covered) in [
        (Vest, HITGROUP_GENERIC, DMG_BULLET, true),
        (Vest, HITGROUP_STOMACH, DMG_BULLET, true),
        (Vest, HITGROUP_LEFTARM, DMG_BULLET, true),
        (Vest, HITGROUP_RIGHTARM, DMG_BULLET, true),
        (Vest, HITGROUP_LEFTLEG, DMG_BULLET, false),
        (Vest, HITGROUP_RIGHTLEG, DMG_BULLET, false),
        (Vest, HITGROUP_SHIELD, DMG_SLASH, false),
        (Vest, HITGROUP_HEAD, DMG_BULLET, false),
        (VestHelm, HITGROUP_HEAD, DMG_BULLET, true),
        (VestHelm, HITGROUP_HEAD, DMG_BLAST, true),
        // A blast names no hit group, so the last one does not count.
        (Vest, HITGROUP_LEFTLEG, DMG_BLAST, true),
        (Vest, HITGROUP_LEFTLEG, DMG_EXPLOSION, true),
        (Vest, HITGROUP_CHEST, DMG_DROWN, false),
        (Vest, HITGROUP_CHEST, DMG_FALL, false),
    ] {
        let mut fight = Fight::new().armored(100.0);
        let victim = fight.victim();
        (victim.kevlar, victim.last_hit_group) = (kevlar, group);
        assert!(fight.hit(ATTACKER, ATTACKER, 40.0, bits));
        let want = if covered { (80.0, 90.0) } else { (60.0, 100.0) };
        let (health, armor, _) = fight.left();
        assert_eq!((health, armor), want, "{kevlar:?} {group} {bits}");
    }
}

/// mp_logdetail writes the hits on enemies with bit 1 and those on teammates with bit 2.
#[test]
fn logdetail_has_a_bit_for_enemies_and_one_for_teammates() {
    for detail in 0..4 {
        for teammate in [false, true] {
            for bits in [DMG_BULLET, DMG_EXPLOSION] {
                let mut fight = Fight::new();
                fight
                    .eng
                    .cvar_register("mp_logdetail", &detail.to_string(), 0);
                fight.eng.cvar_register("mp_friendlyfire", "1", 0);
                if teammate {
                    fight.victim().team = Some(Team::CounterTerrorist);
                }
                let (state, eng) = (&mut fight.state, &mut fight.eng);
                let thrown = shoot_timed2(
                    state,
                    eng,
                    ATTACKER,
                    [0.0; 3],
                    [0.0; 3],
                    1.5,
                    0,
                    2,
                    &Default::default(),
                );
                let inflictor = match bits {
                    DMG_EXPLOSION => thrown.expect("a grenade"),
                    _ => ATTACKER,
                };
                assert!(fight.hit(inflictor, ATTACKER, 20.0, bits));
                let wanted = detail & if teammate { 2 } else { 1 } != 0;
                assert_eq!(
                    fight.logged().len(),
                    usize::from(wanted),
                    "{detail} {teammate}"
                );
            }
        }
    }
}

/// CBasePlayer::Pain draws one number for each hit, also where the sound does not need it. Only a
/// helmet changes the sound of the head, and no armor that of the legs.
#[test]
fn the_sound_of_a_hit_is_the_armor_or_one_of_three() {
    use ArmorType::{Vest, VestHelm};
    let armor = ["player/bhit_kevlar-1.wav"; 3];
    let helmet = ["player/bhit_helmet-1.wav"; 3];
    let head = [1, 2, 3].map(|n| format!("player/headshot{n}.wav"));
    let flesh = [1, 2, 3].map(|n| format!("player/bhit_flesh-{n}.wav"));
    let (head, flesh) = (
        head.each_ref().map(|s| &**s),
        flesh.each_ref().map(|s| &**s),
    );
    for (kevlar, group, samples) in [
        (Vest, HITGROUP_HEAD, head),
        (VestHelm, HITGROUP_HEAD, helmet),
        (Vest, HITGROUP_CHEST, armor),
        (ArmorType::None, HITGROUP_CHEST, flesh),
        (Vest, HITGROUP_LEFTLEG, flesh),
        (Vest, HITGROUP_RIGHTLEG, flesh),
    ] {
        let mut fight = Fight::new().armored(100.0);
        (fight.victim().kevlar, fight.victim().last_hit_group) = (kevlar, group);
        fight.eng.random = EngineRandom::from_idum(-7);
        let mut dice = Double::new(1);
        dice.random = EngineRandom::from_idum(-7);
        for _ in 0..20 {
            fight.hit(0, 0, 1.0, DMG_BULLET);
            let roll = dice.random_long(0, 2) as usize;
            let sound = &fight.eng.sounds.last().expect("a sound").2;
            assert_eq!(sound, samples[roll], "{kevlar:?} {group}");
        }
    }
}

/// Only these guns stop a standing player and push him, and only when he is slower than 300.
#[test]
fn a_heavy_gun_pushes_a_player_who_is_slower_than_300() {
    let heavy = [
        WeaponId::Scout,
        WeaponId::Aug,
        WeaponId::Sg550,
        WeaponId::Galil,
        WeaponId::Famas,
        WeaponId::Awp,
        WeaponId::M3,
        WeaponId::M4a1,
        WeaponId::G3sg1,
        WeaponId::Deagle,
        WeaponId::Sg552,
        WeaponId::Ak47,
    ];
    let after = |gun, speed: f32, group, flags| {
        let mut fight = Fight::new().armed(gun);
        fight.eng.cvar_register("mp_knockback", "170", 0);
        fight.victim().last_hit_group = group;
        let v = fight.eng.ent_mut(VICTIM).expect("the victim");
        (v.origin, v.velocity) = ([10.0, 0.0, 0.0], [0.0, speed, 0.0]);
        v.flags |= flags;
        fight.hit(ATTACKER, ATTACKER, 10.0, DMG_BULLET);
        let velocity = fight.eng.ent(VICTIM).expect("the victim").velocity;
        (velocity[0], fight.victim().velocity_modifier)
    };
    for gun in WeaponId::ALL {
        if gun == WeaponId::None {
            continue;
        }
        let is_heavy = heavy.contains(&gun);
        let want = if is_heavy { (170.0, 0.65) } else { (0.0, 0.5) };
        assert_eq!(after(gun, 299.0, HITGROUP_CHEST, 0), want, "{gun:?}");
    }
    let awp = WeaponId::Awp;
    assert_eq!(after(awp, 300.0, HITGROUP_CHEST, 0), (0.0, 1.0));
    assert_eq!(after(awp, 0.0, HITGROUP_RIGHTLEG, 0), (0.0, 0.5));
    assert_eq!(after(awp, 0.0, HITGROUP_CHEST, FL_DUCKING), (0.0, 0.5));
}

/// A hit shows: a heavy gun with the large flinch, any other hit with the small one. A blast that
/// kills shows the death.
#[test]
fn a_hit_makes_the_player_flinch() {
    for (gun, damage, bits, activity) in [
        (WeaponId::Usp, 10.0, DMG_BULLET, ACT_FLINCH),
        (WeaponId::Awp, 10.0, DMG_BULLET, ACT_LARGE_FLINCH),
        (WeaponId::Usp, 10.0, DMG_EXPLOSION, ACT_FLINCH),
        (WeaponId::Usp, 100.0, DMG_EXPLOSION, ACT_DIESIMPLE),
    ] {
        let mut fight = Fight::new().armed(gun);
        fight.eng.precache_model("models/player.mdl");
        fight.eng.set_model(VICTIM, "models/player.mdl");
        fight.victim().anim.activity = 0;
        fight.hit(ITEM, ATTACKER, damage, bits);
        assert_eq!(fight.victim().anim.activity, activity, "{gun:?} {damage}");
    }
}

/// Alive is more than 0 health and no deadflag; another player is not hit.
#[test]
fn a_dead_player_takes_no_hit() {
    for bits in [DMG_BULLET, DMG_EXPLOSION] {
        for (health, deadflag, left) in [(0.0, 0, 0.0), (0.5, 0, -0.5), (50.0, 1, 50.0)] {
            let mut fight = Fight::new();
            let v = fight.eng.ent_mut(VICTIM).expect("the victim");
            (v.health, v.deadflag) = (health, deadflag);
            fight.hit(ITEM, ATTACKER, 1.0, bits);
            assert_eq!(fight.left().0, left, "{health}");
        }
    }
}

/// Every hit of a player slows the victim, also his own, but not his own fall.
#[test]
fn only_the_own_fall_of_a_player_is_not_an_attack() {
    for (attacker, bits, modifier) in [
        (ATTACKER, DMG_SLASH, 0.5),
        (ATTACKER, DMG_FALL, 0.5),
        (VICTIM, DMG_SLASH, 0.5),
        (VICTIM, DMG_FALL, 1.0),
        (0, DMG_FALL, 1.0),
    ] {
        let mut fight = Fight::new();
        assert!(fight.hit(attacker, attacker, 10.0, bits));
        let got = fight.victim().velocity_modifier;
        assert_eq!(got, modifier, "{attacker} {bits}");
    }
}

/// Damage of a time-based type starts the count of that type again.
#[test]
fn a_time_based_damage_restarts_its_own_count() {
    for other in [DMG_BULLET, DMG_BLAST] {
        let mut fight = Fight::new();
        fight.victim().time_based_damage = [9; 8];
        fight.hit(
            ATTACKER,
            ATTACKER,
            1.0,
            other | DMG_PARALYZE | DMG_PARALYZE << 3,
        );
        assert_eq!(fight.victim().time_based_damage, [0, 9, 9, 0, 9, 9, 9, 9]);
    }
}

/// A blast kills a player who has no more health than it does, and which flag the death throw reads
/// is decided by the kind of the blast.
#[test]
fn a_blast_of_the_whole_health_kills_by_bomb_or_by_grenade() {
    for (health, bits, bomb, grenade) in [
        (50.0, DMG_BLAST, true, false),
        (50.0, DMG_BLAST | DMG_EXPLOSION, true, false),
        (50.0, DMG_EXPLOSION, false, true),
        (51.0, DMG_BLAST, false, false),
        (51.0, DMG_EXPLOSION, false, false),
    ] {
        let mut fight = Fight::new();
        fight.eng.ent_mut(VICTIM).expect("the victim").health = health;
        let took = fight.hit(ITEM, ATTACKER, 50.0, bits);
        assert_eq!(took, health > 50.0);
        let anim = &fight.victim().anim;
        assert_eq!(
            (anim.killed_by_bomb, anim.killed_by_grenade),
            (bomb, grenade)
        );
    }
}

/// A teammate is told once to be careful, and his team hears of it again only after more than 0.6
/// s.
#[test]
fn a_team_attack_is_told_once_in_more_than_0_6_seconds() {
    let mut fight = Fight::new();
    fight.eng.cvar_register("mp_friendlyfire", "1", 0);
    fight.victim().team = Some(Team::CounterTerrorist);
    let attacker = fight.tables.players.get_mut(&ATTACKER);
    let attacker = attacker.expect("the attacker");
    (attacker.show_hints, attacker.last_attacked_teammate) = (true, 1.0);
    let kind = fight.tables.ids.get(Msg::TextMsg);
    let mut told = Vec::new();
    for now in [1.6, 1.625, 2.2, 2.25] {
        fight.eng.now = now;
        fight.eng.sent.clear();
        fight.hit(ATTACKER, ATTACKER, 4.0, DMG_BULLET);
        let texts = fight.eng.sent.iter().filter(|(_, k, _)| *k == kind);
        told.push(texts.cloned().collect::<Vec<_>>());
    }
    let body = text_msg_body(HUD_PRINTTALK, "#Game_teammate_attack", &["cato"]);
    let warning = [VICTIM, ATTACKER].map(|ent| (MsgDest::One(ent), kind, body.clone()));
    assert_eq!(told, [vec![], warning.to_vec(), vec![], warning.to_vec()]);
    let hints = &fight.tables.players[&ATTACKER].hint_queue;
    assert_eq!(hints.texts(), ["#Hint_try_not_to_injure_teammates"]);
}
