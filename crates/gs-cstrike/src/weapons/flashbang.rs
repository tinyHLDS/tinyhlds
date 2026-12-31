//! CFlashbang: the flashbang. Its pin is pulled on the attack, and the throw is made on the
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

/// The flashbang_e animations.
const FLASHBANG_IDLE: i32 = 0;
const FLASHBANG_PULLPIN: i32 = 1;
const FLASHBANG_THROW: i32 = 2;
const FLASHBANG_DRAW: i32 = 3;
/// FLASHBANG_MAX_SPEED.
const FLASHBANG_MAX_SPEED: f32 = 250.0;
/// FLASHBANG_MAX_SPEED_SHIELD.
const FLASHBANG_MAX_SPEED_SHIELD: f32 = 180.0;

/// The base spawn gives the grenade its model and its default ammo. The throw state starts with no
/// throw under way and no release due (m_flReleaseThrow -1). The weapon's own damage is 4
/// (pev->dmg): nothing reads it, but the edict carries it.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, _keys: &Keys) -> bool {
    if !base::spawn(game, eng, ent, WeaponId::Flashbang) {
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

/// The release is not due, the max speed is the flashbang's, and the shield is put away. A shield
/// owner draws the shield models with the "shieldgren" extension. The default deploy then draws the
/// flashbang.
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
    base::begin_deploy(game, item, FLASHBANG_MAX_SPEED);
    player.shield_drawn = false;
    let deployment = if player.has_shield() {
        Deployment {
            view: "models/shield/v_shield_flashbang.mdl",
            world: "models/shield/p_shield_flashbang.mdl",
            anim: FLASHBANG_DRAW,
            ext: "shieldgren",
            skiplocal: base::use_decrement(WeaponId::Flashbang),
        }
    } else {
        Deployment {
            view: "models/v_flashbang.mdl",
            world: "models/p_flashbang.mdl",
            anim: FLASHBANG_DRAW,
            ext: "grenade",
            skiplocal: base::use_decrement(WeaponId::Flashbang),
        }
    };
    base::default_deploy(game, eng, ent, player, item, &deployment, hooks)
}

/// The next attack waits half a second. A flashbang with no ammo left is destroyed:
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
    if ammo_in(player, ammo_index(game, "Flashbang")) == 0 {
        destroy_item(game, eng, rules, ent, player, item, hooks);
    }
    if let Some(w) = game.weapons.get_mut(item) {
        w.start_throw = 0.0;
        w.release_throw = -1.0;
    }
}

/// The pin is pulled once a throw is not under way and there is a flashbang to throw. The pull is
/// the PULLPIN animation, and the idle waits half a second. Nothing happens while the shield is
/// raised.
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
    let index = ammo_index(game, "Flashbang");
    let ammo = base::owner_ammo(actors, ent, index);
    let Some(w) = game.weapons.get_mut(item) else {
        return;
    };
    if w.start_throw != 0.0 || ammo <= 0 {
        return;
    }
    w.release_throw = 0.0;
    w.start_throw = eng.time();
    let skiplocal = base::use_decrement(WeaponId::Flashbang);
    base::send_weapon_anim(eng, ent, item, FLASHBANG_PULLPIN, skiplocal, actors.hooks);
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
        FLASHBANG_MAX_SPEED,
        FLASHBANG_MAX_SPEED_SHIELD,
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

/// A release is noted on the throw. When the idle is due, a throw under way is made. A release that
/// has been made retires the flashbang at once, with no draw again (which differs from the HE). An
/// idle flashbang shows its idle animation, and waits for the next: 10 to 15 seconds, or 2.5 when
/// the roll is over 0.75. A shield owner rolls, then takes the shield's idle.
pub(crate) fn weapon_idle(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let now = eng.time();
    let index = ammo_index(game, "Flashbang");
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
    let skiplocal = base::use_decrement(WeaponId::Flashbang);

    if start_throw != 0.0 {
        throw_grenade(game, actors, eng, ent, item);
    } else if release_throw > 0.0 {
        if let Some(w) = game.weapons.get_mut(item) {
            w.start_throw = 0.0;
        }
        base::retire_held_weapon(game, actors, eng, ent, item);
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
        base::send_weapon_anim(eng, ent, item, FLASHBANG_IDLE, skiplocal, actors.hooks);
        if let Some(w) = game.weapons.get_mut(item) {
            w.time_weapon_idle = idle;
        }
    }
}

/// The throw of WeaponIdle's first branch. The flashbang is thrown with a fuse of 1.5 seconds and
/// no event (ThrowGrenade with no event).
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
    let team = actors.players.get(&ent).map_or(0, |p| p.team_index());
    grenade::throw_grenade(game, eng, actors.hooks, ent, item, src, throw, 1.5, 0, team);
    finish_throw(
        game,
        actors,
        eng,
        ent,
        item,
        WeaponId::Flashbang,
        FLASHBANG_THROW,
    );
}

/// A flashbang with no ammo cannot be drawn.
pub(crate) fn can_deploy(game: &GameState, player: &Player) -> bool {
    ammo_in(player, ammo_index(game, "Flashbang")) != 0
}
