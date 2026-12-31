//! CHEGrenade: the HE grenade. Its pin is pulled on the attack, and the throw is made on the
//! release. A shield owner raises the shield on the secondary attack. The shield's toggle, idle and
//! throw extensions are shared by the three grenades here.

use gs_hooks::surface::EngineApi;

use super::base::{self, Deployment};
use super::inventory::destroy_item;
use super::WeaponId;
use crate::actors::Actors;
use crate::entity::GameState;
use crate::factory::Keys;
use crate::grenade;
use crate::multiplay::Rules;
use crate::pathtrack::along;
use crate::player::anim::{set_animation, Hit, PlayerAnim};
use crate::player::radio::{radio, Voice};
use crate::player::Player;
use gs_bsp::x87::F80;

/// The hegrenade_e animations.
const HEGRENADE_IDLE: i32 = 0;
const HEGRENADE_PULLPIN: i32 = 1;
const HEGRENADE_THROW: i32 = 2;
const HEGRENADE_DRAW: i32 = 3;
/// HEGRENADE_MAX_SPEED.
const HEGRENADE_MAX_SPEED: f32 = 250.0;
/// HEGRENADE_MAX_SPEED_SHIELD.
const HEGRENADE_MAX_SPEED_SHIELD: f32 = 180.0;

/// The index of a grenade's primary ammo, from its item info (info.rs ammo1).
pub(super) fn ammo_index(game: &GameState, ammo: &str) -> i32 {
    game.registry.ammo_index(Some(ammo))
}

/// The primary ammo of each grenade, as its item info names it (info.rs ammo1).
pub(super) fn ammo_name(id: WeaponId) -> &'static str {
    match id {
        WeaponId::Flashbang => "Flashbang",
        WeaponId::SmokeGrenade => "SmokeGrenade",
        _ => "HEGrenade",
    }
}

/// The count of ammo `index` that a player holds, 0 when it is not a slot.
pub(super) fn ammo_in(player: &Player, index: i32) -> i32 {
    usize::try_from(index)
        .ok()
        .and_then(|i| player.ammo.get(i))
        .copied()
        .unwrap_or(0)
}

/// CBasePlayer::SetAnimation(PLAYER_ATTACK1), through the player's animation state.
pub(super) fn player_animation(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    actors: &mut Actors,
    ent: u16,
    anim: PlayerAnim,
) {
    if let Some(p) = actors.players.get_mut(&ent) {
        let hit = Hit {
            group: p.last_hit_group,
            ..Hit::default()
        };
        set_animation(
            &mut game.bots,
            eng,
            &mut p.anim,
            ent,
            anim,
            &hit,
            actors.hooks,
        );
    }
}

/// The base spawn gives the grenade its model and its default ammo. The throw state starts with no
/// throw under way and no release due (m_flReleaseThrow -1). The weapon's own damage is 4
/// (pev->dmg): nothing reads it, but the edict carries it.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    if !base::spawn(game, eng, ent, WeaponId::HeGrenade) {
        return false;
    }
    if let Some(w) = game.weapons.get_mut(ent) {
        w.start_throw = 0.0;
        w.release_throw = -1.0;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.dmg = 4.0;
    }
    true
}

/// The release is not due, the max speed is the grenade's, and the shield is put away. A shield
/// owner draws the shield models with the "shieldgren" extension. The default deploy then draws the
/// grenade.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if let Some(w) = game.weapons.get_mut(item) {
        w.release_throw = -1.0;
    }
    base::begin_deploy(game, item, HEGRENADE_MAX_SPEED);
    player.shield_drawn = false;
    let deployment = if player.has_shield() {
        Deployment {
            view: "models/shield/v_shield_hegrenade.mdl",
            world: "models/shield/p_shield_hegrenade.mdl",
            anim: HEGRENADE_DRAW,
            ext: "shieldgren",
            skiplocal: base::use_decrement(WeaponId::HeGrenade),
        }
    } else {
        Deployment {
            view: "models/v_hegrenade.mdl",
            world: "models/p_hegrenade.mdl",
            anim: HEGRENADE_DRAW,
            ext: "grenade",
            skiplocal: base::use_decrement(WeaponId::HeGrenade),
        }
    };
    base::default_deploy(game, eng, ent, player, item, &deployment, hooks)
}

/// The next attack waits half a second. A grenade with no ammo left is destroyed: DestroyItem
/// removes the item from the player, clears the weapons bit and kills its edict. The throw
/// state is reset.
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
    if ammo_in(player, ammo_index(game, "HEGrenade")) == 0 {
        destroy_item(game, eng, rules, ent, player, item, hooks);
    }
    if let Some(w) = game.weapons.get_mut(item) {
        w.start_throw = 0.0;
        w.release_throw = -1.0;
    }
}

/// The pin is pulled once a throw is not under way and there is a grenade to throw. The pull is the
/// PULLPIN animation, and the idle waits half a second. Nothing happens while the shield is raised.
pub(crate) fn primary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    if base::shield_drawn(game, item) {
        return;
    }
    let index = ammo_index(game, "HEGrenade");
    let ammo = base::owner_ammo(actors, ent, index);
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    if w.start_throw != 0.0 || ammo <= 0 {
        return;
    }
    w.release_throw = 0.0;
    w.start_throw = eng.time();
    let skiplocal = base::use_decrement(WeaponId::HeGrenade);
    base::send_weapon_anim(eng, ent, item, HEGRENADE_PULLPIN, skiplocal, actors.hooks);
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle = base::WEAPON_TIME_BASE + 0.5;
    }
}

pub(crate) fn shield_secondary_fire(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    grenade_shield_secondary_fire(
        game,
        eng,
        rules,
        ent,
        player,
        item,
        HEGRENADE_MAX_SPEED,
        HEGRENADE_MAX_SPEED_SHIELD,
        hooks,
    )
}

pub(crate) fn secondary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    if let Some(p) = actors.players.get_mut(&ent) {
        shield_secondary_fire(game, eng, actors.rules, ent, p, item, actors.hooks);
    }
}

/// A release is noted on the throw. When the idle is due, a throw under way is made; a release that
/// has been made restarts the grenade, or retires it with no grenade left; and an idle grenade
/// shows its idle animation, and waits 10 to 15 seconds for the next; a shield owner's waits 20
/// seconds.
pub(crate) fn weapon_idle(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let now = eng.time();
    let index = ammo_index(game, "HEGrenade");
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    if w.release_throw == 0.0 && w.start_throw != 0.0 {
        w.release_throw = now;
    }
    if w.time_weapon_idle > base::WEAPON_TIME_BASE {
        return;
    }
    let (start_throw, release_throw) = (w.start_throw, w.release_throw);
    let ammo = base::owner_ammo(actors, ent, index);
    let skiplocal = base::use_decrement(WeaponId::HeGrenade);

    if start_throw != 0.0 {
        throw_grenade(game, actors, eng, ent, item);
    } else if release_throw > 0.0 {
        // The throw is over: the grenade is drawn again, or retired when none is left.
        if let Some(w) = game.weapons.get_mut(item) {
            w.start_throw = 0.0;
        }
        if ammo > 0 {
            base::send_weapon_anim(eng, ent, item, HEGRENADE_DRAW, skiplocal, actors.hooks);
        } else {
            base::retire_held_weapon(game, actors, eng, ent, item);
            return;
        }
        let idle = crate::plus(base::WEAPON_TIME_BASE, eng.random_float(10.0, 15.0));
        if let Some(w) = game.weapons.get_mut(item) {
            w.time_weapon_idle = idle;
            w.release_throw = -1.0;
        }
    } else if ammo > 0 {
        if shield_idle(game, actors, eng, ent, item) {
            return;
        }
        base::send_weapon_anim(eng, ent, item, HEGRENADE_IDLE, skiplocal, actors.hooks);
        let idle = crate::plus(base::WEAPON_TIME_BASE, eng.random_float(10.0, 15.0));
        if let Some(w) = game.weapons.get_mut(item) {
            w.time_weapon_idle = idle;
        }
    }
}

/// The shieldgren_e animations.
const SHIELDGREN_IDLE: i32 = 4;
const SHIELDGREN_UP: i32 = 5;
const SHIELDGREN_DOWN: i32 = 6;

/// The ShieldSecondaryFire of the three grenades (and the same). No toggle while a throw is under
/// way; the lowered extension is "shieldgren", and the next secondary attack is set before the
/// primary's GetNextAttackDelay(0.4).
#[allow(clippy::too_many_arguments)]
pub(super) fn grenade_shield_secondary_fire(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    lowered_speed: f32,
    raised_speed: f32,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let throwing = game.weapons.get(item).is_some_and(|w| w.start_throw > 0.0);
    if !player.has_shield() || throwing {
        return false;
    }
    let toggle = base::ShieldToggle {
        up: SHIELDGREN_UP,
        down: SHIELDGREN_DOWN,
        lowered_ext: "shieldgren",
        lowered_speed,
        raised_speed,
    };
    base::toggle_shield(game, eng, rules, ent, player, item, &toggle, hooks);
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_secondary_attack = base::WEAPON_TIME_BASE + 0.4;
    }
    let primary = base::get_next_attack_delay(game, eng, item, 0.4);
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_primary_attack = primary;
        w.time_weapon_idle = base::WEAPON_TIME_BASE + 0.6;
    }
    true
}

/// The shield's branch of the idle with a grenade left (and the same): a shield owner waits 20
/// seconds, and shows SHIELDGREN_IDLE when the shield is raised. Returns false, with nothing done,
/// for a player with no shield.
pub(super) fn shield_idle(
    game: &mut GameState,
    actors: &Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) -> bool {
    if !actors.players.get(&ent).is_some_and(Player::has_shield) {
        return false;
    }
    let Some(id) = base::item_id(game, item) else {
        return true;
    };
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle = base::WEAPON_TIME_BASE + 20.0;
    }
    if base::shield_drawn(game, item) {
        base::send_weapon_anim(
            eng,
            ent,
            item,
            SHIELDGREN_IDLE,
            base::use_decrement(id),
            actors.hooks,
        );
    }
    true
}

/// The throw's geometry, shared by the three grenades (and the same). The player says the
/// fire-in-the- hole line, then the grenade leaves the gun along the view, pitched by the throw's
/// curve, and at a speed of (90 - pitch) * 6 up to 750. Returns the source and the velocity of the
/// throw.
pub(super) fn throw_from_view(
    game: &GameState,
    actors: &Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> Option<([f32; 3], [f32; 3])> {
    let line = ("%!MRAD_FIREINHOLE", Some("#Fire_in_the_hole"));
    radio(
        actors.hooks,
        game,
        actors.players,
        actors.ids,
        eng,
        ent,
        line,
        Voice::default(),
    );
    let v = eng.ent(ent)?;
    let (origin, view_ofs, velocity) = (v.origin, v.view_ofs, v.velocity);
    let [_, yaw, roll] = [0, 1, 2].map(|i| v.v_angle[i] + v.punchangle[i]);

    // angThrow.x: rounded to float when it is stored, not before (the sum of the angles stays on
    // the x87 stack, the 90 and 10 are ints and the 90.0 is a double). Some angles land
    // next to a halfway case that a double would round onto, hence the F80.
    let x = F80::from(v.v_angle[0]) + v.punchangle[0];
    let curve = if x < F80::from(0.0) { 90 - 10 } else { 90 + 10 };
    let pitch = (x * (f64::from(curve) / 90.0) - 10.0).to_f32();
    let speed = ((90.0 - f64::from(pitch)) * 6.0).min(750.0) as f32;
    let [forward, _, _] = crate::make_vectors([pitch, yaw, roll]);
    // The source and the throw are rounded once each.
    let forward = forward.map(f64::from);
    let src = [0, 1, 2]
        .map(|i| (f64::from(origin[i]) + f64::from(view_ofs[i]) + forward[i] * 16.0) as f32);
    let throw = along(velocity, forward, speed.into());
    Some((src, throw))
}

/// What a throw does after the grenade has left: the throw animation, the player's attack
/// animation, the attack delays, and the ammo. The last grenade's delays wait out its throw
/// animation, and WeaponIdle then retires the weapon (and the same in the flashbang and the smoke
/// grenade). A shield owner's extension is set for the throw (SetPlayerShieldAnim) and put back
/// after it (ResetPlayerShieldAnim).
pub(super) fn finish_throw(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    id: WeaponId,
    anim: i32,
) {
    let skiplocal = base::use_decrement(id);
    base::send_weapon_anim(eng, ent, item, anim, skiplocal, actors.hooks);
    if let Some(p) = actors.players.get_mut(&ent) {
        base::set_player_shield_anim(game, p, item, "shieldgren");
    }
    player_animation(game, eng, actors, ent, PlayerAnim::Attack1);
    if let Some(w) = game.weapons.get_mut(item) {
        w.start_throw = 0.0;
    }
    let next = base::get_next_attack_delay(game, eng, item, 0.5);
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_primary_attack = next;
        w.time_weapon_idle = base::WEAPON_TIME_BASE + 0.75;
    }
    let index = ammo_index(game, ammo_name(id));
    if let Some(p) = actors.players.get_mut(&ent) {
        if let Some(a) = p.ammo.get_mut(usize::try_from(index).unwrap_or(0)) {
            *a -= 1;
        }
    }
    if base::owner_ammo(actors, ent, index) <= 0 {
        let delay = base::get_next_attack_delay(game, eng, item, 0.5);
        if let Some(w) = game.weapons.get_mut(item) {
            w.time_weapon_idle = delay;
            w.next_secondary_attack = delay;
            w.next_primary_attack = delay;
        }
    }
    if let Some(p) = actors.players.get_mut(&ent) {
        base::reset_player_shield_anim(game, p, item, "shieldgren");
    }
}

/// The throw of WeaponIdle's first branch. The grenade is thrown with a fuse of 1.5 seconds
/// (through ShootTimed2).
fn throw_grenade(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some((src, throw)) = throw_from_view(game, actors, eng, ent) else {
        return;
    };
    let usevent = game.weapon_precache[WeaponId::HeGrenade as usize].events[0];
    let team = actors.players.get(&ent).map_or(0, |p| p.team_index());
    grenade::throw_grenade(
        game,
        eng,
        actors.hooks,
        ent,
        item,
        src,
        throw,
        1.5,
        usevent,
        team,
    );
    finish_throw(
        game,
        actors,
        eng,
        ent,
        item,
        WeaponId::HeGrenade,
        HEGRENADE_THROW,
    );
}

/// A grenade with no ammo cannot be drawn.
pub(crate) fn can_deploy(game: &GameState, player: &Player) -> bool {
    ammo_in(player, ammo_index(game, "HEGrenade")) != 0
}
