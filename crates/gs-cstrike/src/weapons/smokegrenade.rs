//! CSmokeGrenade: the smoke grenade. Its pin is pulled on the attack, and the throw is made on the
//! release. A shield owner raises the shield on the secondary attack.

use gs_hooks::surface::EngineApi;

use super::base::{self, Deployment};
use super::hegrenade::{ammo_in, ammo_index, finish_throw, throw_from_view};
use super::inventory::destroy_item;
use super::WeaponId;
use crate::actors::Actors;
use crate::entity::GameState;
use crate::factory::Keys;
use crate::grenade;
use crate::multiplay::Rules;
use crate::player::Player;

/// The smokegrenade_e animations.
const SMOKEGRENADE_IDLE: i32 = 0;
const SMOKEGRENADE_PINPULL: i32 = 1;
const SMOKEGRENADE_THROW: i32 = 2;
const SMOKEGRENADE_DRAW: i32 = 3;
/// SMOKEGRENADE_MAX_SPEED.
const SMOKEGRENADE_MAX_SPEED: f32 = 250.0;
/// SMOKEGRENADE_MAX_SPEED_SHIELD.
const SMOKEGRENADE_MAX_SPEED_SHIELD: f32 = 180.0;

/// The base spawn gives the grenade its model and its default ammo. The throw state starts with no
/// throw under way and no release due. The weapon's own damage is 4 (pev->dmg): nothing reads it,
/// but the edict carries it.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    if !base::spawn(game, eng, ent, WeaponId::SmokeGrenade) {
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

/// The release is not due, the max speed is the smoke grenade's, and the shield is put away. A
/// shield owner draws the shield models with the "shieldgren" extension. The default deploy then
/// draws the grenade.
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
    base::begin_deploy(game, item, SMOKEGRENADE_MAX_SPEED);
    player.shield_drawn = false;
    let deployment = if player.has_shield() {
        Deployment {
            view: "models/shield/v_shield_smokegrenade.mdl",
            world: "models/shield/p_shield_smokegrenade.mdl",
            anim: SMOKEGRENADE_DRAW,
            ext: "shieldgren",
            skiplocal: base::use_decrement(WeaponId::SmokeGrenade),
        }
    } else {
        Deployment {
            view: "models/v_smokegrenade.mdl",
            world: "models/p_smokegrenade.mdl",
            anim: SMOKEGRENADE_DRAW,
            ext: "grenade",
            skiplocal: base::use_decrement(WeaponId::SmokeGrenade),
        }
    };
    base::default_deploy(game, eng, ent, player, item, &deployment, hooks)
}

/// The next attack waits half a second. A smoke grenade with no ammo left is destroyed:
/// DestroyItem removes the item from the player, clears the weapons bit and kills its edict.
/// The throw state is reset.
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
    if ammo_in(player, ammo_index(game, "SmokeGrenade")) == 0 {
        destroy_item(game, eng, rules, ent, player, item, hooks);
    }
    if let Some(w) = game.weapons.get_mut(item) {
        w.start_throw = 0.0;
        w.release_throw = -1.0;
    }
}

/// The pin is pulled once a throw is not under way and there is a grenade to throw. The pull is the
/// PINPULL animation, and the idle waits half a second. Nothing happens while the shield is raised.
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
    let index = ammo_index(game, "SmokeGrenade");
    let ammo = base::owner_ammo(actors, ent, index);
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    if w.start_throw != 0.0 || ammo <= 0 {
        return;
    }
    w.release_throw = 0.0;
    w.start_throw = eng.time();
    let skiplocal = base::use_decrement(WeaponId::SmokeGrenade);
    base::send_weapon_anim(
        eng,
        ent,
        item,
        SMOKEGRENADE_PINPULL,
        skiplocal,
        actors.hooks,
    );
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
    super::hegrenade::grenade_shield_secondary_fire(
        game,
        eng,
        rules,
        ent,
        player,
        item,
        SMOKEGRENADE_MAX_SPEED,
        SMOKEGRENADE_MAX_SPEED_SHIELD,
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

/// A release is noted on any idle that finds none yet (unlike the HE's, which also wants a throw
/// under way). When the idle is due, a throw under way is made. A release that has been made
/// redraws the grenade, or retires it with none left, and then waits 10 to 15 seconds. An idle
/// grenade shows its idle animation: for a roll of 0.75 or under it waits 10 to 15 seconds, and
/// above it waits 2.5 seconds with no draw. A shield owner rolls, then takes the shield's idle.
pub(crate) fn weapon_idle(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let now = eng.time();
    let index = ammo_index(game, "SmokeGrenade");
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    if w.release_throw == 0.0 {
        w.release_throw = now;
    }
    if w.time_weapon_idle > base::WEAPON_TIME_BASE {
        return;
    }
    let (start_throw, release_throw) = (w.start_throw, w.release_throw);
    let ammo = base::owner_ammo(actors, ent, index);
    let skiplocal = base::use_decrement(WeaponId::SmokeGrenade);

    if start_throw != 0.0 {
        throw_grenade(game, actors, eng, ent, item);
    } else if release_throw > 0.0 {
        if let Some(w) = game.weapons.get_mut(item) {
            w.start_throw = 0.0;
        }
        if ammo > 0 {
            base::send_weapon_anim(eng, ent, item, SMOKEGRENADE_DRAW, skiplocal, actors.hooks);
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
        let roll = eng.random_float(0.0, 1.0) as f32;
        if super::hegrenade::shield_idle(game, actors, eng, ent, item) {
            return;
        }
        let idle = if roll <= 0.75 {
            crate::plus(base::WEAPON_TIME_BASE, eng.random_float(10.0, 15.0))
        } else {
            base::WEAPON_TIME_BASE + 75.0 / 30.0
        };
        base::send_weapon_anim(eng, ent, item, SMOKEGRENADE_IDLE, skiplocal, actors.hooks);
        if let Some(w) = game.weapons.get_mut(item) {
            w.time_weapon_idle = idle;
        }
    }
}

/// The throw of WeaponIdle's first branch. The smoke grenade is thrown with a fuse of 1.5 seconds,
/// and with the smoke's event (m_usCreateSmoke, the first of its precached events), which its cloud
/// plays.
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
    let usevent = game.weapon_precache[WeaponId::SmokeGrenade as usize].events[0];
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
        WeaponId::SmokeGrenade,
        SMOKEGRENADE_THROW,
    );
}

/// A smoke grenade with no ammo cannot be drawn.
pub(crate) fn can_deploy(game: &GameState, player: &Player) -> bool {
    ammo_in(player, ammo_index(game, "SmokeGrenade")) != 0
}
