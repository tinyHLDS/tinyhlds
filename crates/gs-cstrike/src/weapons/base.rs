//! The weapon edict: CBasePlayerItem and CBasePlayerWeapon. Each weapon edict has one row in
//! `Weapons`, and the row holds the fields the original class keeps on the object (m_pPlayer,
//! m_pNext, m_iClip, the ammo types, the think and touch). The entity's own fields (movetype,
//! solid, aiment, owner, nextthink) stay on the edict.

use super::info::Registry;
use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{AlertType, CvarRef, EngineApi, MsgDest, WeaponData, WeaponDataSet};

use super::ammo::tabulate_ammo;
use super::c4;
use super::info::{item_info, ITEM_FLAG_LIMITINWORLD};
use super::{
    ak47, aug, awp, deagle, elite, famas, fiveseven, flashbang, g3sg1, galil, glock18, hegrenade,
    inventory, knife, m249, m3, m4a1, mac10, mp5navy, p228, p90, scout, sg550, sg552, smokegrenade,
    tmp, ump45, usp, xm1014, WeaponId,
};
use crate::actors::Actors;
use crate::consts::{
    ATTN_NORM, CHAN_ITEM, CHAN_VOICE, CHAN_WEAPON, EF_NODRAW, FL_ONGROUND, IN_ATTACK, IN_ATTACK2,
    IN_RELOAD, MOVETYPE_FOLLOW, MOVETYPE_TOSS, PITCH_NORM, SF_NORESPAWN, SOLID_BBOX, SOLID_NOT,
    SOLID_TRIGGER, SVC_WEAPONANIM, VOL_NORM,
};
use crate::decal::{angle, coord};
use crate::entity::GameState;
use crate::fire::use_targets;
use crate::kind::{Kind, UseType};
use crate::multiplay::Rules;
use crate::pathtrack::unrounded;
use crate::player::spawn::reset_max_speed;
use crate::player::{Ids, Msg, Player, DEFAULT_FOV};
use crate::questions;
use crate::toggle::length_f64;
use gs_bsp::x87::F80;

/// ITEM_FLAG_NOAUTORELOAD and ITEM_FLAG_NOFIREUNDERWATER.
const ITEM_FLAG_NOAUTORELOAD: i32 = 1 << 1;
pub(crate) const ITEM_FLAG_NOFIREUNDERWATER: i32 = 1 << 5;
/// MAX_DIST_RELOAD_SOUND.
const MAX_DIST_RELOAD_SOUND: f32 = 512.0;
/// 0.0 under CLIENT_WEAPONS, which tinyhlds defines.
pub(crate) const WEAPON_TIME_BASE: f32 = 0.0;

/// WEAPON_NOCLIP: the clip of a weapon that takes no clip.
pub(crate) const WEAPON_NOCLIP: i32 = -1;

/// The think a weapon edict runs (its m_pfnThink). `None` is SetThink(nullptr).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Think {
    #[default]
    None,
    /// FallThink, which FallInit sets.
    Fall,
    /// AttemptToMaterialize, which Respawn sets on the copy.
    AttemptToMaterialize,
    /// SUB_Remove, which Drop and Kill set.
    Remove,
    /// CKnife::Smack. Its body is DecalGunshot, which CS leaves empty, so the think does nothing.
    Smack,
}

/// WPNSTATE_USP_SILENCED.
pub(crate) const WPNSTATE_USP_SILENCED: i32 = 1 << 0;
/// WPNSTATE_ELITE_LEFT.
pub(crate) const WPNSTATE_ELITE_LEFT: i32 = 1 << 3;
/// WPNSTATE_SHIELD_DRAWN: set while the shield is raised (ShieldSecondaryFire).
pub(crate) const WPNSTATE_SHIELD_DRAWN: i32 = 1 << 5;
/// CBasePlayerItem::GetMaxSpeed: the speed of an item that is not a weapon.
const ITEM_MAXSPEED: f32 = 260.0;

/// The fields of a weapon edict that are not on the entity. The rest of CBasePlayerWeapon
/// is in the weapon files.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Weapon {
    /// m_iId.
    pub(crate) id: WeaponId,
    /// m_pPlayer: the player the weapon is held by, once it is added.
    pub(crate) owner: Option<u16>,
    /// m_pNext: the next weapon in the owner's slot list.
    pub(crate) next: Option<u16>,
    /// m_iDefaultAmmo: the ammo a new copy gives its owner.
    pub(crate) default_ammo: i32,
    /// m_iClip, or WEAPON_NOCLIP.
    pub(crate) clip: i32,
    /// m_iPrimaryAmmoType and m_iSecondaryAmmoType: the ammo slot of each ammo name.
    pub(crate) primary_ammo: i32,
    pub(crate) secondary_ammo: i32,
    /// m_flStartThrow: when the grenade's pin was pulled, 0 when no throw is under way.
    pub(crate) start_throw: f32,
    /// m_flReleaseThrow: 0 while the attack is held, the time of the release after it, -1 when
    /// no release is due.
    pub(crate) release_throw: f32,
    /// m_bStartedArming, m_fArmedTime and m_bBombPlacedAnimation of a C4 (c4.rs).
    pub(crate) arming: c4::Arming,
    /// Whether the edict has a touch (m_pfnTouch is DefaultTouch).
    pub(crate) touch: bool,
    pub(crate) think: Think,
    /// m_iClientClip and m_iClientWeaponState: the clip and state the client was last sent.
    pub(crate) client_clip: i32,
    pub(crate) client_state: i32,
    /// m_iWeaponState: the WPNSTATE_* bits.
    pub(crate) weapon_state: i32,
    /// m_fMaxSpeed, which the weapon's Deploy sets and GetMaxSpeed returns.
    pub(crate) max_speed: f32,
    /// m_flNextPrimaryAttack, m_flNextSecondaryAttack and m_flTimeWeaponIdle: the frame timers.
    pub(crate) next_primary_attack: f32,
    pub(crate) next_secondary_attack: f32,
    pub(crate) time_weapon_idle: f32,
    /// m_flNextReload, m_flLastFire and m_flLastFireTime.
    pub(crate) next_reload: f32,
    pub(crate) last_fire: f32,
    pub(crate) last_fire_time: f32,
    /// m_flDecreaseShotsFired and m_iShotsFired, and m_bDelayFire.
    pub(crate) decrease_shots_fired: f32,
    pub(crate) shots_fired: i32,
    pub(crate) delay_fire: bool,
    /// m_fInReload and m_fInSpecialReload.
    pub(crate) in_reload: bool,
    /// m_fInSpecialReload: 0, 1 after the start of a shell reload, and 2 while the shell is being
    /// loaded (DefaultShotgunReload).
    pub(crate) in_special_reload: i32,
    /// m_fFireOnEmpty, set by ItemPostFrame and read by the attacks.
    pub(crate) fire_on_empty: bool,
    /// m_iPlayEmptySound: ResetEmptySound sets it, and PlayEmptySound checks it.
    pub(crate) play_empty_sound: bool,
    /// m_flAccuracy, which each pistol's Deploy sets.
    pub(crate) accuracy: f32,
    /// m_flGlock18Shoot and m_iGlock18ShotsFired: the glock burst, which the attacks set.
    pub(crate) glock18_shoot: f32,
    pub(crate) glock18_shots_fired: i32,
    /// m_iSwing: the knife's swing counter, which picks the swing's animation.
    pub(crate) swing: i32,
    /// m_iDirection: the way KickBack moves the yaw, true for +. Never set by a constructor, so it
    /// starts at 0 in the zeroed private data.
    pub(crate) direction: bool,
    /// m_iFamasShotsFired, m_flFamasShoot and m_fBurstSpread: the famas burst, which FamasFire sets
    /// and ItemPostFrame's FireRemaining reads.
    pub(crate) famas_shots_fired: i32,
    pub(crate) famas_shoot: f32,
    pub(crate) burst_spread: f32,
}

impl Weapon {
    /// A weapon as its constructor leaves it: no owner, no clip, no ammo type, no touch.
    pub(crate) fn new(id: WeaponId) -> Self {
        Weapon {
            id,
            owner: None,
            next: None,
            default_ammo: 0,
            clip: 0,
            primary_ammo: 0,
            secondary_ammo: 0,
            start_throw: 0.0,
            release_throw: 0.0,
            arming: c4::Arming::default(),
            touch: false,
            think: Think::None,
            client_clip: 0,
            client_state: 0,
            weapon_state: 0,
            // Each weapon's Deploy sets its own.
            max_speed: ITEM_MAXSPEED,
            next_primary_attack: 0.0,
            next_secondary_attack: 0.0,
            time_weapon_idle: 0.0,
            next_reload: 0.0,
            last_fire: 0.0,
            last_fire_time: 0.0,
            decrease_shots_fired: 0.0,
            shots_fired: 0,
            delay_fire: false,
            in_reload: false,
            in_special_reload: 0,
            fire_on_empty: false,
            play_empty_sound: false,
            accuracy: 0.0,
            glock18_shoot: 0.0,
            glock18_shots_fired: 0,
            swing: 0,
            direction: false,
            famas_shots_fired: 0,
            famas_shoot: 0.0,
            burst_spread: 0.0,
        }
    }
}

/// The weapon rows, by entity number. Rows are created as the edicts are, and a freed edict
/// clears its row. The table grows to the highest entity number it is given, because the
/// engine does not report the edict count.
#[derive(Debug, Default)]
pub(crate) struct Weapons {
    rows: Vec<Option<Weapon>>,
}

impl Weapons {
    pub(crate) fn get(&self, ent: u16) -> Option<&Weapon> {
        self.rows.get(usize::from(ent))?.as_ref()
    }

    pub(crate) fn get_mut(&mut self, ent: u16) -> Option<&mut Weapon> {
        self.rows.get_mut(usize::from(ent))?.as_mut()
    }

    pub(crate) fn set(&mut self, ent: u16, weapon: Weapon) {
        let i = usize::from(ent);
        if self.rows.len() <= i {
            self.rows.resize(i + 1, None);
        }
        self.rows[i] = Some(weapon);
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (u16, &Weapon)> {
        let rows = self.rows.iter().enumerate();
        rows.filter_map(|(e, w)| Some((e as u16, w.as_ref()?)))
    }

    pub(crate) fn clear(&mut self, ent: u16) {
        if let Some(row) = self.rows.get_mut(usize::from(ent)) {
            *row = None;
        }
    }
}

/// What a weapon's Spawn sets before FallInit: its world model, m_iDefaultAmmo, and m_iClip
/// where the Spawn sets it.
struct SpawnData {
    model: &'static str,
    default_ammo: i32,
    clip: i32,
}

const fn data(model: &'static str, default_ammo: i32) -> SpawnData {
    SpawnData {
        model,
        default_ammo,
        clip: 0,
    }
}

/// The Spawn data of each weapon id, which the Spawn of each weapon's file takes.
fn spawn_data(id: WeaponId) -> SpawnData {
    match id {
        WeaponId::None | WeaponId::Glock => data("", 0),
        WeaponId::Usp => data("models/w_usp.mdl", 12),
        WeaponId::Glock18 => data("models/w_glock18.mdl", 20),
        WeaponId::P228 => data("models/w_p228.mdl", 13),
        WeaponId::Deagle => data("models/w_deagle.mdl", 7),
        WeaponId::Elite => data("models/w_elite.mdl", 30),
        WeaponId::FiveSeven => data("models/w_fiveseven.mdl", 20),
        // CKnife::Spawn sets the clip to WEAPON_NOCLIP and no default give.
        WeaponId::Knife => SpawnData {
            model: "models/w_knife.mdl",
            default_ammo: 0,
            clip: WEAPON_NOCLIP,
        },
        WeaponId::Ak47 => data("models/w_ak47.mdl", 30),
        WeaponId::Aug => data("models/w_aug.mdl", 30),
        WeaponId::Awp => data("models/w_awp.mdl", 10),
        WeaponId::C4 => data("models/w_backpack.mdl", 1),
        WeaponId::Famas => data("models/w_famas.mdl", 25),
        WeaponId::Flashbang => data("models/w_flashbang.mdl", 1),
        WeaponId::G3sg1 => data("models/w_g3sg1.mdl", 20),
        WeaponId::Galil => data("models/w_galil.mdl", 35),
        WeaponId::HeGrenade => data("models/w_hegrenade.mdl", 1),
        WeaponId::M249 => data("models/w_m249.mdl", 100),
        WeaponId::M3 => data("models/w_m3.mdl", 8),
        WeaponId::M4a1 => data("models/w_m4a1.mdl", 30),
        WeaponId::Mac10 => data("models/w_mac10.mdl", 30),
        WeaponId::Mp5n => data("models/w_mp5.mdl", 30),
        WeaponId::P90 => data("models/w_p90.mdl", 50),
        WeaponId::Scout => data("models/w_scout.mdl", 10),
        WeaponId::Sg550 => data("models/w_sg550.mdl", 30),
        WeaponId::Sg552 => data("models/w_sg552.mdl", 30),
        WeaponId::SmokeGrenade => data("models/w_smokegrenade.mdl", 1),
        WeaponId::Tmp => data("models/w_tmp.mdl", 30),
        WeaponId::Ump45 => data("models/w_ump45.mdl", 25),
        WeaponId::Xm1014 => data("models/w_xm1014.mdl", 7),
    }
}

/// The Spawn of a weapon edict `ent` of class `id`: the kind and row, the world model, the default
/// ammo and clip, and FallInit. The Precache call the Spawns make is not repeated here: the
/// registry precached the models and sounds at the map's start.
pub(crate) fn spawn(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, id: WeaponId) -> bool {
    add_row(game, eng, ent, id);
    fall_init(game, eng, ent);
    true
}

/// The kind, the row, the box and the world model of a new weapon.
fn add_row(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, id: WeaponId) {
    let spawn = spawn_data(id);
    game.set_kind(ent, Kind::Weapon);
    game.weapons.set(
        ent,
        Weapon {
            default_ammo: spawn.default_ammo,
            clip: spawn.clip,
            ..Weapon::new(id)
        },
    );
    set_object_collision_box(eng, ent);
    eng.set_model(ent, spawn.model);
}

/// The Spawn of a C4 with a targetname (CC4::Spawn): on the floor, not drawn.
pub(super) fn spawn_unseen(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    id: WeaponId,
) -> bool {
    add_row(game, eng, ent, id);
    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_NODRAW;
    }
    crate::items::drop_to_floor(eng, ent);
    true
}

fn set_object_collision_box(eng: &mut dyn EngineApi, ent: u16) {
    eng.set_object_box(ent, [-24.0, -24.0, 0.0], [24.0, 24.0, 16.0]);
}

/// The edict falls with TOSS and is
/// touchable, with FallThink in a tenth of a second.
fn fall_init(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_TOSS;
        v.solid = SOLID_BBOX;
    }
    eng.set_origin(ent, origin);
    eng.set_size(ent, [0.0; 3], [0.0; 3]);
    let next = eng.time() + 0.1;
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = next;
    }
    if let Some(weapon) = game.weapons.get_mut(ent) {
        weapon.touch = true;
        weapon.think = Think::Fall;
    }
}

/// with `item` touched by `other`. Only a player gets the item (IsPlayer, is a player entry in
/// `players`). A VIP only takes the knife and the pistols. The give sound and the use of the item's
/// targets run after `CanHavePlayerItem`.
pub(crate) fn default_touch(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    item: u16,
    other: u16,
) {
    if !crate::questions::asked_player(actors.hooks, eng, other) {
        return;
    }
    if !take_touched(
        game,
        eng,
        actors.ids,
        actors.rules,
        actors.players,
        item,
        other,
        actors.hooks,
    ) {
        return;
    }
    use_targets(game, actors, eng, item, Some(other), UseType::Toggle);
}

/// DefaultTouch up to its SUB_UseTargets: false when it returned before (not a player, the touch
/// cleared, a refused VIP, or CanHavePlayerItem said no). GiveNamedItem's item has no target, so
/// its SUB_UseTargets returns at once and its touch ends here.
#[allow(clippy::too_many_arguments)]
pub(crate) fn take_touched(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    item: u16,
    other: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(player) = players.get_mut(&other) else {
        return false;
    };
    // DispatchTouch runs m_pfnTouch, which AttachToPlayer, Drop and Kill clear.
    let Some(id) = game.weapons.get(item).filter(|w| w.touch).map(|w| w.id) else {
        return false;
    };
    if player.is_vip && !vip_may_take(id) {
        return false;
    }

    // can I have this?
    if !inventory::can_have_player_item(game, eng, other, player, item, id, hooks) {
        return false;
    }
    if inventory::add_player_item(game, eng, ids, rules, other, player, item, hooks) {
        attach_to_player(game, eng, hooks, item, other);
        eng.emit_sound(
            other,
            CHAN_ITEM,
            "items/gunpickup2.wav",
            VOL_NORM,
            ATTN_NORM,
            0,
            PITCH_NORM,
        );
    }
    true
}

/// What CBasePlayerItem::DefaultTouch lets a VIP take: the knife and every pistol
/// (IsSecondaryWeapon).
fn vip_may_take(id: WeaponId) -> bool {
    id == WeaponId::Knife || is_pistol(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0.9 - (0.4 - 0.03125) * 0.35 in one x87 expression; rounding each step gives 3f455c28.
    #[test]
    fn the_accuracy_after_a_quick_shot_is_rounded_once() {
        let after = worn(0.9, since(10.03125, 10.0), (0.4, 0.35), (0.55, 0.9));
        assert_eq!(after.to_bits(), 0x3f45_5c29);
        assert_eq!(worn(0.9, 0.0, (9.0, 1.0), (0.55, 0.9)), 0.55);
        assert_eq!(worn(0.9, 1.0, (0.4, 0.35), (0.55, 0.9)), 0.9);
        assert_eq!(regained(0.25, 0.3, 0.55), 0.625);
        assert_eq!(regained(5.0, 0.3, 0.55), 0.98);
    }

    /// 1.3 * (1 - accuracy) just above the middle between two floats, which a double rounds down.
    #[test]
    fn the_spread_next_to_a_halfway_case_rounds_like_the_x87() {
        let spread = scaled(1.3, f32::from_bits(0x3f13_4fc3));
        assert_eq!(spread.to_bits(), 0x3f0d_4b83);
    }

    #[test]
    fn a_vip_takes_only_the_knife_and_secondary_weapons() {
        assert!(vip_may_take(WeaponId::Knife));
        assert!(vip_may_take(WeaponId::Usp));
        assert!(vip_may_take(WeaponId::Glock18));
        assert!(vip_may_take(WeaponId::Elite));
        assert!(vip_may_take(WeaponId::FiveSeven));
        assert!(!vip_may_take(WeaponId::Ak47));
    }

    /// A CT who holds the spawn knife touches a map knife with a target. CanHavePlayerItem refuses
    /// a second knife, so DefaultTouch returns before its SUB_UseTargets: the once-only env_message
    /// is not used.
    #[test]
    fn a_refused_weapon_touch_fires_no_targets() {
        use gs_hooks::surface::GameDll;
        let mut game = crate::Game::default();
        let mut eng = crate::double::Double::new(16);
        let spawn = |game: &mut crate::Game,
                     eng: &mut crate::double::Double,
                     ent,
                     keys: &[(&str, &str)]| {
            for (k, v) in keys {
                game.key_value(eng, ent, k, v);
            }
            game.spawn(eng, ent);
        };
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        spawn(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
        spawn(
            &mut game,
            &mut eng,
            4,
            &[
                ("classname", "info_player_deathmatch"),
                ("origin", "1088 -1000 224"),
            ],
        );
        game.client_put_in_server(&mut eng, 1);
        game.player_pre_think(&mut eng, 1);
        game.player_pre_think(&mut eng, 1);
        assert!(game.client_command(&mut eng, 1, "jointeam 2"));
        assert!(game.client_command(&mut eng, 1, "joinclass 1"));
        game.player_pre_think(&mut eng, 1);
        spawn(
            &mut game,
            &mut eng,
            10,
            &[
                ("classname", "env_message"),
                ("targetname", "t"),
                ("message", "One"),
                ("spawnflags", "1"),
            ],
        );
        spawn(
            &mut game,
            &mut eng,
            11,
            &[("classname", "weapon_knife"), ("target", "t")],
        );
        assert!(game.state.weapons.get(11).is_some_and(|w| w.touch));

        game.touch(&mut eng, 11, 1);

        assert!(!eng.marked_for_removal(10));
    }
}

/// The edict follows the player's
/// model, with no solidity and no draw, and its touch and its think are cleared, so
/// it does not come back into the world.
pub(crate) fn attach_to_player(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    ent: u16,
    player: u16,
) {
    hooks
        .item_attach_to_player
        .dispatch(&mut (), eng, ent, player, |_, eng, item, player| {
            attach_to_player_port(game, eng, item, player)
        });
}

fn attach_to_player_port(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, player: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_FOLLOW;
        v.solid = SOLID_NOT;
        v.aiment = Some(player);
        v.effects = EF_NODRAW;
        // The server does not send a model of index 0 to the clients.
        v.modelindex = 0;
        v.model = String::new();
        v.owner = Some(player);
        v.nextthink = 0.0;
    }
    if let Some(weapon) = game.weapons.get_mut(ent) {
        weapon.touch = false;
        weapon.think = Think::None;
    }
    game.removing.remove(&ent);
}

/// Kill is the same, so both are this function. The edict has no touch and removes itself in a tenth of a second.
pub(crate) fn drop_item(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    ent: u16,
) {
    hooks.item_drop.dispatch(&mut (), eng, ent, |_, eng, item| {
        drop_item_port(game, eng, item)
    });
}

fn drop_item_port(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let next = eng.time() + 0.1;
    if let Some(weapon) = game.weapons.get_mut(ent) {
        weapon.touch = false;
        weapon.think = Think::Remove;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = next;
    }
}

/// The think of a weapon edict. Remove is SUB_Remove, which frees the edict.
pub(crate) fn think(game: &mut GameState, rules: &Rules, eng: &mut dyn EngineApi, ent: u16) {
    let Some(weapon) = game.weapons.get(ent) else {
        return;
    };
    match weapon.think {
        Think::None | Think::Smack => {}
        Think::Fall => fall_think(game, rules, eng, ent),
        Think::AttemptToMaterialize => attempt_to_materialize(game, rules, eng, ent),
        Think::Remove => {
            crate::fire::remove_entity(game, eng, ent);
        }
    }
}

/// Every tenth of a second the weapon looks whether it has landed. Then it clatters if somebody
/// dropped it, lies flat and can be taken from a large box around it.
fn fall_think(game: &mut GameState, rules: &Rules, eng: &mut dyn EngineApi, ent: u16) {
    let next = eng.time() + 0.1;
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.nextthink = next;
    if v.flags & FL_ONGROUND == 0 {
        return;
    }
    if v.owner.is_some_and(|owner| owner != 0) {
        let pitch = eng.random_long(0, 29) + 95;
        let sample = "items/weapondrop1.wav";
        eng.emit_sound(ent, CHAN_VOICE, sample, VOL_NORM, ATTN_NORM, 0, pitch);
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = [0.0, v.angles[1], 0.0];
    }
    materialize(game, rules, eng, ent);
}

/// The weapon is visible and can be touched. One that does not respawn goes after a second, and
/// nobody can take it in that time when it is one that a player cannot drop.
fn materialize(game: &mut GameState, rules: &Rules, eng: &mut dyn EngineApi, ent: u16) {
    crate::items::materialize_edict(rules, eng, ent);
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.solid = SOLID_TRIGGER;
    let origin = v.origin;
    eng.set_origin(ent, origin);
    if !rules.is_multiplayer() {
        if let Some(weapon) = game.weapons.get_mut(ent) {
            weapon.touch = true;
            // SetThink(nullptr): the think time of FallThink stays.
            weapon.think = Think::None;
        }
        return;
    }
    let stays = weapon_should_respawn(eng, ent);
    if let Some(weapon) = game.weapons.get_mut(ent) {
        weapon.touch = stays || crate::weaponbox::can_drop(weapon.id);
        weapon.think = if stays { Think::None } else { Think::Remove };
    }
    if !stays {
        let next = eng.time() + 1.0;
        if let Some(v) = eng.ent_mut(ent) {
            v.nextthink = next;
        }
    }
}

fn weapon_should_respawn(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent)
        .is_some_and(|v| v.spawnflags & SF_NORESPAWN == 0)
}

/// The sum is not rounded: the caller stores it.
fn weapon_respawn_time(eng: &dyn EngineApi) -> f64 {
    let wait = eng.cvar_get_float(CvarRef::Name("mp_weapon_respawn_time"));
    f64::from(eng.time()) + f64::from(wait)
}

/// 0 when the weapon may come back now. A weapon of ITEM_FLAG_LIMITINWORLD waits while the map
/// has no room for 100 more entities (ENTITY_INTOLERANCE).
fn weapon_try_respawn(game: &GameState, eng: &dyn EngineApi, ent: u16) -> f64 {
    let id = game.weapons.get(ent).map(|w| w.id);
    if !id.is_some_and(|id| item_flags(&game.registry, id) & ITEM_FLAG_LIMITINWORLD != 0) {
        return 0.0;
    }
    let (used, most) = eng.entity_count();
    if used + 100 < most {
        return 0.0;
    }
    weapon_respawn_time(eng)
}

/// A wait is the time of FlWeaponRespawnTime, and the original adds the time to it once more.
fn attempt_to_materialize(game: &mut GameState, rules: &Rules, eng: &mut dyn EngineApi, ent: u16) {
    let wait = weapon_try_respawn(game, eng, ent);
    if wait == 0.0 {
        materialize(game, rules, eng, ent);
        return;
    }
    let next = (f64::from(eng.time()) + wait) as f32;
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = next;
    }
}

/// A player takes the weapon `ent`.
pub(crate) fn check_respawn(
    hooks: &gs_hooks::CombatHooks,
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    // The original ends the game with Host_Error on the copy of a cycler_weapon, which has no model
    // to precache: tinyhlds keeps the server and makes no copy.
    let cycler = game
        .weapons
        .get(ent)
        .is_some_and(|w| w.id == WeaponId::None);
    if weapon_should_respawn(eng, ent) && !cycler {
        respawn(hooks, game, eng, ent);
    }
}

/// A copy of the taken weapon waits, invisible and out of reach, where the weapon was. The original
/// drops the taken weapon to the floor, not the copy.
fn respawn(hooks: &gs_hooks::CombatHooks, game: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    hooks
        .item_respawn
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            respawn_port(hooks, game, eng, ent)
        });
}

fn respawn_port(
    hooks: &gs_hooks::CombatHooks,
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some((class, origin, angles, owner)) = eng
        .ent(ent)
        .map(|v| (v.classname.clone(), v.origin, v.angles, v.owner))
    else {
        return;
    };
    let Some(copy) = crate::factory::create_named(eng, &class) else {
        eng.alert_message(AlertType::Console, b"NULL Ent in Create!\n");
        let text = format!("Respawn failed to create {class}!\n");
        eng.alert_message(AlertType::Console, &text.raw());
        return;
    };
    if let Some(v) = eng.ent_mut(copy) {
        v.owner = owner;
        v.origin = origin;
        v.angles = angles;
    }
    crate::factory::spawn(hooks, game, eng, copy, &[("classname".to_string(), class)]);
    if let Some(weapon) = game.weapons.get_mut(copy) {
        weapon.touch = false;
        weapon.think = Think::AttemptToMaterialize;
    }
    crate::items::drop_to_floor(eng, ent);
    let next = weapon_respawn_time(eng) as f32;
    if let Some(v) = eng.ent_mut(copy) {
        v.effects |= EF_NODRAW;
        v.spawnflags &= !SF_NORESPAWN;
        v.nextthink = next;
    }
}

pub(crate) fn item_flags(registry: &Registry, id: WeaponId) -> i32 {
    registry.info(id).map_or(0, |info| info.flags)
}

/// The slot of a weapon's item info, the index of the player's slot list (`iItemSlot`).
pub(crate) fn slot_of(registry: &Registry, id: WeaponId) -> usize {
    // Only a cycler_weapon has no id, and its iItemSlot is the primary one.
    if id == WeaponId::None {
        return 1;
    }
    registry.info(id).map_or(0, |info| info.slot as usize + 1)
}

/// Sends the WeapPickup message of CBasePlayerItem::AddToPlayer to `ent`.
pub(crate) fn send_weapon_pickup(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, id: WeaponId) {
    eng.message(
        MsgDest::One(ent),
        ids.get(crate::player::Msg::WeapPickup),
        &[id as u8],
    );
}

/// Under CLIENT_WEAPONS every weapon with a body of its own overrides it to TRUE, the m3 and the
/// xm1014 too.
pub(crate) fn use_decrement(id: WeaponId) -> bool {
    !matches!(id, WeaponId::None | WeaponId::Glock)
}

/// The models, the animation and the skiplocal flag of one DefaultDeploy call.
pub(crate) struct Deployment<'a> {
    /// The view model and the world model (pev->viewmodel and pev->weaponmodel).
    pub(crate) view: &'a str,
    pub(crate) world: &'a str,
    /// The draw animation, the `*_DRAW` of the weapon's enum.
    pub(crate) anim: i32,
    /// The player's animation extension (m_szAnimExtention), such as "onehanded".
    pub(crate) ext: &'static str,
    /// The skiplocal argument, which the weapons pass as UseDecrement().
    pub(crate) skiplocal: bool,
}

/// The owner's weaponanim is set, then SVC_WEAPONANIM (the animation and the weapon's body)
/// goes to the owner, unless `skiplocal` and the engine may skip the owner (CanSkipPlayer).
pub(crate) fn send_weapon_anim(
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    anim: i32,
    skiplocal: bool,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks.send_weapon_anim.dispatch(
        &mut (),
        eng,
        item,
        anim,
        skiplocal,
        |_, eng, item, anim, skiplocal| send_weapon_anim_port(eng, ent, item, anim, skiplocal),
    );
}

fn send_weapon_anim_port(eng: &mut dyn EngineApi, ent: u16, item: u16, anim: i32, skiplocal: bool) {
    let body = eng.ent(item).map_or(0, |v| v.body);
    if let Some(v) = eng.ent_mut(ent) {
        v.weaponanim = anim;
    }
    if skiplocal && eng.can_skip_player(ent) {
        return;
    }
    eng.message(MsgDest::One(ent), SVC_WEAPONANIM, &[anim as u8, body as u8]);
}

/// An item that cannot deploy (can_deploy) returns FALSE and changes nothing. The viewmodel and the
/// weaponmodel (as the engine's model index) are set, then the draw animation and the timers. The
/// animation extension is m_szAnimExtention.
pub(crate) fn default_deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    deploy: &Deployment,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks.default_deploy.dispatch(
        &mut (),
        eng,
        item,
        deploy.view,
        deploy.world,
        deploy.anim,
        deploy.ext,
        deploy.skiplocal,
        |_, eng, item, view, world, anim, ext, skiplocal| {
            let ext = if ext == deploy.ext {
                deploy.ext
            } else {
                anim_extension(ext)
            };
            let edited = Deployment {
                view,
                world,
                anim,
                ext,
                skiplocal,
            };
            default_deploy_port(game, eng, ent, player, item, &edited, hooks)
        },
    )
}

/// An extension a handler wrote, as a name that lasts. szAnimExtention holds 31 characters. After
/// 64 different names the next ones are "onehanded".
fn anim_extension(name: &str) -> &'static str {
    static NAMES: std::sync::Mutex<Vec<&str>> = std::sync::Mutex::new(Vec::new());
    let name = &*gs_proto::text::cut(name, 31);
    let mut names = NAMES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(known) = names.iter().find(|known| **known == name) {
        return known;
    }
    if names.len() >= 64 {
        return "onehanded";
    }
    let kept: &'static str = Box::leak(name.into());
    names.push(kept);
    kept
}

fn default_deploy_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    deploy: &Deployment<'_>,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if !can_deploy(game, eng, player, item, hooks) {
        return false;
    }
    tabulate_ammo(&game.registry, player);
    let world = eng.model_index(deploy.world);
    if let Some(v) = eng.ent_mut(ent) {
        v.viewmodel = deploy.view.to_string();
        v.weaponmodel = world;
    }
    player.anim.anim_ext = deploy.ext;
    send_weapon_anim(eng, ent, item, deploy.anim, deploy.skiplocal, hooks);

    // m_flNextAttack, m_flTimeWeaponIdle, m_flLastFireTime and m_flDecreaseShotsFired (the timers
    // the Deploy sets).
    player.next_attack = 0.75;
    if let Some(w) = game.weapons.get_mut(item) {
        w.time_weapon_idle = 1.5;
        w.last_fire_time = 0.0;
        w.decrease_shots_fired = eng.time();
    }
    // m_iFOV, pev->fov, m_iLastZoom and m_bResumeZoom.
    player.hud.fov = DEFAULT_FOV;
    if let Some(v) = eng.ent_mut(ent) {
        v.fov = DEFAULT_FOV as f32;
    }
    player.last_zoom = DEFAULT_FOV;
    player.resume_zoom = false;
    true
}

/// The dispatch, which is TRUE for an item with no Deploy of its own. Every weapon has its own,
/// so only WEAPON_NONE and the unused WEAPON_GLOCK take the base TRUE.
pub(crate) fn deploy(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks
        .item_deploy
        .dispatch(&mut (), eng, item, |_, eng, item| {
            deploy_port(game, eng, ent, player, item, hooks)
        })
}

fn deploy_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let Some(id) = game.weapons.get(item).map(|w| w.id) else {
        return false;
    };
    match id {
        WeaponId::Usp => usp::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Glock18 => glock18::deploy(game, eng, ent, player, item, hooks),
        WeaponId::P228 => p228::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Deagle => deagle::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Elite => elite::deploy(game, eng, ent, player, item, hooks),
        WeaponId::FiveSeven => fiveseven::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Knife => knife::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Mp5n => mp5navy::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Tmp => tmp::deploy(game, eng, ent, player, item, hooks),
        WeaponId::P90 => p90::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Mac10 => mac10::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Ump45 => ump45::deploy(game, eng, ent, player, item, hooks),
        WeaponId::M3 => m3::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Xm1014 => xm1014::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Aug => aug::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Sg552 => sg552::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Scout => scout::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Awp => awp::deploy(game, eng, ent, player, item, hooks),
        WeaponId::G3sg1 => g3sg1::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Sg550 => sg550::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Ak47 => ak47::deploy(game, eng, ent, player, item, hooks),
        WeaponId::M4a1 => m4a1::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Famas => famas::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Galil => galil::deploy(game, eng, ent, player, item, hooks),
        WeaponId::M249 => m249::deploy(game, eng, ent, player, item, hooks),
        WeaponId::HeGrenade => hegrenade::deploy(game, eng, ent, player, item, hooks),
        WeaponId::C4 => c4::deploy(game, eng, ent, player, item, hooks),
        WeaponId::Flashbang => flashbang::deploy(game, eng, ent, player, item, hooks),
        WeaponId::SmokeGrenade => smokegrenade::deploy(game, eng, ent, player, item, hooks),
        // A cycler_weapon is the one item with no id.
        WeaponId::None => crate::cycler::weapon_deploy(game, eng, ent, player, item, hooks),
        WeaponId::Glock => true,
    }
}

/// It cancels the held weapon's reload, then clears the owner's viewmodel and weaponmodel. The knife,
/// the grenades and the C4 replace it with their own Holster (holster_active).
pub(crate) fn holster(game: &mut GameState, eng: &mut dyn EngineApi, ent: u16, item: u16) {
    if let Some(w) = game.weapons.get_mut(item) {
        w.in_reload = false;
        w.in_special_reload = 0;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.viewmodel = String::new();
        v.weaponmodel = 0;
    }
}

/// CanHolster of `item`, TRUE for every item of the game: the chain decides.
pub(crate) fn can_holster(
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    item: u16,
) -> bool {
    hooks
        .item_can_holster
        .dispatch(&mut (), eng, item, |_, _, _| true)
}

/// The dispatch, which is TRUE except for the three grenades, which need ammo. The C4 and the knife
/// do not override it.
pub(crate) fn can_deploy(
    game: &GameState,
    eng: &mut dyn EngineApi,
    player: &Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks.can_deploy.dispatch(&mut (), eng, item, |_, _, item| {
        match game.weapons.get(item).map(|w| w.id) {
            Some(WeaponId::HeGrenade) => hegrenade::can_deploy(game, player),
            Some(WeaponId::Flashbang) => flashbang::can_deploy(game, player),
            Some(WeaponId::SmokeGrenade) => smokegrenade::can_deploy(game, player),
            _ => true,
        }
    })
}

/// The holster of the active item of `player`, which is the item's own Holster where the item has
/// one. The grenades' destroy them when none is left, and the knife's only delays the next attack:
/// it does not call the base Holster, so the models stay.
pub(crate) fn holster_active(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(item) = player.active else {
        return;
    };
    hooks
        .item_holster
        .dispatch(&mut (), eng, item, |_, eng, item| {
            holster_port(game, eng, rules, ent, player, item, hooks)
        });
}

fn holster_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    match game.weapons.get(item).map(|w| w.id) {
        Some(WeaponId::HeGrenade) => hegrenade::holster(game, eng, rules, ent, player, item, hooks),
        Some(WeaponId::C4) => c4::holster(game, eng, rules, ent, player, item, hooks),
        Some(WeaponId::Flashbang) => flashbang::holster(game, eng, rules, ent, player, item, hooks),
        Some(WeaponId::SmokeGrenade) => {
            smokegrenade::holster(game, eng, rules, ent, player, item, hooks)
        }
        Some(WeaponId::Knife) => knife::holster(player),
        Some(WeaponId::None) => crate::cycler::weapon_holster(player),
        _ => holster(game, eng, ent, item),
    }
}

/// The GetMaxSpeed of an item, which ResetMaxSpeed reads. The elite returns a constant, and the
/// other weapons return m_fMaxSpeed, which their Deploy sets.
#[cfg(test)]
pub(crate) fn max_speed(game: &GameState, item: u16) -> f32 {
    max_speed_at(game, item, DEFAULT_FOV)
}

/// What GetMaxSpeed of `item` answers at the field of view `fov`, through its chain.
pub(crate) fn hooked_max_speed(
    game: &GameState,
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    item: u16,
    fov: i32,
) -> f32 {
    hooks
        .item_max_speed
        .dispatch(&mut (), eng, item, |_, _, item| {
            max_speed_at(game, item, fov)
        })
}

/// The GetMaxSpeed of an item at the field of view `fov` (m_iFOV). Only the scoped weapons
/// change with it; the others ignore `fov`.
pub(crate) fn max_speed_at(game: &GameState, item: u16, fov: i32) -> f32 {
    match game.weapons.get(item) {
        Some(w) if w.id == WeaponId::Elite => elite::MAX_SPEED,
        Some(w) if w.id == WeaponId::Mp5n => mp5navy::MAX_SPEED,
        Some(w) if w.id == WeaponId::Tmp => tmp::MAX_SPEED,
        Some(w) if w.id == WeaponId::P90 => p90::MAX_SPEED,
        Some(w) if w.id == WeaponId::Mac10 => mac10::MAX_SPEED,
        Some(w) if w.id == WeaponId::Ump45 => ump45::MAX_SPEED,
        Some(w) if w.id == WeaponId::M3 => m3::MAX_SPEED,
        Some(w) if w.id == WeaponId::Xm1014 => xm1014::MAX_SPEED,
        Some(w) if w.id == WeaponId::Aug => aug::MAX_SPEED,
        Some(w) if w.id == WeaponId::Sg552 => sg552::max_speed_at(fov),
        Some(w) if w.id == WeaponId::Awp => awp::max_speed_at(fov),
        Some(w) if w.id == WeaponId::Scout => scout::max_speed_at(fov),
        Some(w) if w.id == WeaponId::G3sg1 => g3sg1::max_speed_at(fov),
        Some(w) if w.id == WeaponId::Sg550 => sg550::max_speed_at(fov),
        Some(w) if w.id == WeaponId::Ak47 => ak47::MAX_SPEED,
        Some(w) if w.id == WeaponId::M4a1 => m4a1::MAX_SPEED,
        Some(w) if w.id == WeaponId::Famas => famas::MAX_SPEED,
        Some(w) if w.id == WeaponId::Galil => galil::MAX_SPEED,
        Some(w) if w.id == WeaponId::M249 => m249::MAX_SPEED,
        Some(w) if w.id == WeaponId::C4 => c4::max_speed(&w.arming),
        Some(w) => w.max_speed,
        None => ITEM_MAXSPEED,
    }
}

/// The ResetMaxSpeed of a zoom step. The player's active max speed becomes the item's GetMaxSpeed
/// at the field of view the zoom has just set, and the engine's max speed is recomputed from it.
pub(crate) fn reset_max_speed_at(
    game: &GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some(p) = actors.players.get_mut(&ent) else {
        return;
    };
    p.active_max_speed = Some(hooked_max_speed(game, eng, actors.hooks, item, p.hud.fov));
    reset_max_speed(eng, ent, p, &*actors.rules, actors.hooks);
}

/// The active item of a client's weapon block: its id, and the slot of its primary ammo (-1 for
/// none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ClientWeapon {
    pub(crate) id: WeaponId,
    pub(crate) primary_ammo: i32,
}

/// The weapon block's view of the item `item`, for an item whose UseDecrement is TRUE.
pub(crate) fn client_weapon(weapons: &Weapons, item: Option<u16>) -> Option<ClientWeapon> {
    let w = weapons.get(item?)?;
    use_decrement(w.id).then_some(ClientWeapon {
        id: w.id,
        primary_ammo: w.primary_ammo,
    })
}

/// It sends CurWeapon (the state, the id and the clip) when the client's copy differs, then
/// does the same for the next item of the slot list. The state is 1 for the active item;
/// WEAPON_IS_ONTARGET needs the autoaim, which CS does not have, so it is never set.
pub(crate) fn update_client_data(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    weapons: &mut Weapons,
    item: u16,
) {
    let mut cur = Some(item);
    while let Some(i) = cur {
        let Some(w) = weapons.get(i).copied() else {
            return;
        };
        hooks
            .item_update_client_data
            .dispatch(&mut (), eng, i, ent, |_, eng, i, ent| {
                item_update_client_data(eng, ids, ent, player, weapons, i)
            });
        cur = w.next;
    }
}

/// UpdateClientData of the one item `i`: CurWeapon when what the client has is old.
fn item_update_client_data(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
    weapons: &mut Weapons,
    i: u16,
) {
    let Some(w) = weapons.get(i).copied() else {
        return;
    };
    let state = i32::from(player.active == Some(i));
    let mut send = !player.fweapon;
    if (player.active == Some(i) || player.client_active == Some(i))
        && player.active != player.client_active
    {
        send = true;
    }
    if w.clip != w.client_clip || state != w.client_state || player.hud.fov != player.hud.client_fov
    {
        send = true;
    }
    if send {
        eng.message(
            MsgDest::One(ent),
            ids.get(Msg::CurWeapon),
            &[state as u8, w.id as u8, w.clip as u8],
        );
        if let Some(row) = weapons.get_mut(i) {
            row.client_clip = w.clip;
            row.client_state = state;
        }
        player.fweapon = true;
    }
}

/// The state a Deploy sets before its DefaultDeploy: the shield bit is cleared, and the weapon's
/// m_fMaxSpeed is set. The owner's m_bShieldDrawn is cleared by the caller's Deploy.
pub(crate) fn begin_deploy(game: &mut GameState, item: u16, max_speed: f32) {
    if let Some(w) = game.weapons.get_mut(item) {
        w.weapon_state &= !WPNSTATE_SHIELD_DRAWN;
        w.max_speed = max_speed;
    }
}

/// Whether the weapon's WPNSTATE_SHIELD_DRAWN bit is set.
pub(crate) fn shield_drawn(game: &GameState, item: u16) -> bool {
    game.weapons
        .get(item)
        .is_some_and(|w| w.weapon_state & WPNSTATE_SHIELD_DRAWN != 0)
}

/// A shield owner's animation extension becomes "shield" while the shield is raised, else `lowered`
/// ("shieldgun" here; the knife and the grenades pass their own).
pub(crate) fn set_player_shield_anim(
    game: &GameState,
    player: &mut Player,
    item: u16,
    lowered: &'static str,
) {
    if !player.has_shield() {
        return;
    }
    player.anim.anim_ext = if shield_drawn(game, item) {
        "shield"
    } else {
        lowered
    };
}

/// A raised shield's extension goes back to `lowered` ("shieldgun" here; the knife and the grenades
/// pass their own). The shield stays raised.
pub(crate) fn reset_player_shield_anim(
    game: &GameState,
    player: &mut Player,
    item: u16,
    lowered: &'static str,
) {
    if player.has_shield() && shield_drawn(game, item) {
        player.anim.anim_ext = lowered;
    }
}

/// The raise and the lower that every ShieldSecondaryFire shares: the up or down animation, the
/// extension, m_fMaxSpeed and m_bShieldDrawn, then UpdateShieldCrosshair and ResetMaxSpeed.
/// The timers differ between the versions, so each caller sets them.
pub(crate) struct ShieldToggle {
    pub(crate) up: i32,
    pub(crate) down: i32,
    /// The extension and the m_fMaxSpeed of the lowered shield; the raised one is "shielded".
    pub(crate) lowered_ext: &'static str,
    pub(crate) lowered_speed: f32,
    pub(crate) raised_speed: f32,
}

/// The toggle of ShieldSecondaryFire.
#[allow(clippy::too_many_arguments)]
pub(crate) fn toggle_shield(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    toggle: &ShieldToggle,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(id) = item_id(game, item) else {
        return;
    };
    let skiplocal = use_decrement(id);
    if shield_drawn(game, item) {
        if let Some(w) = game.weapons.get_mut(item) {
            w.weapon_state &= !WPNSTATE_SHIELD_DRAWN;
        }
        send_weapon_anim(eng, ent, item, toggle.down, skiplocal, hooks);
        player.anim.anim_ext = toggle.lowered_ext;
        if let Some(w) = game.weapons.get_mut(item) {
            w.max_speed = toggle.lowered_speed;
        }
        player.shield_drawn = false;
    } else {
        if let Some(w) = game.weapons.get_mut(item) {
            w.weapon_state |= WPNSTATE_SHIELD_DRAWN;
        }
        send_weapon_anim(eng, ent, item, toggle.up, skiplocal, hooks);
        player.anim.anim_ext = "shielded";
        if let Some(w) = game.weapons.get_mut(item) {
            w.max_speed = toggle.raised_speed;
        }
        player.shield_drawn = true;
    }
    player.update_shield_crosshair(!shield_drawn(game, item));
    // ResetMaxSpeed: the active item's GetMaxSpeed, which is m_fMaxSpeed for these weapons.
    player.active_max_speed = Some(hooked_max_speed(game, eng, hooks, item, player.hud.fov));
    reset_max_speed(eng, ent, player, rules, hooks);
}

/// The pistols' raise and lower of the shield: false when the player has no shield. The lowered
/// shield runs at 250, the raised one at 180, and the timers are set without GetNextAttackDelay.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shield_secondary_fire(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    up: i32,
    down: i32,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if !player.has_shield() {
        return false;
    }
    let toggle = ShieldToggle {
        up,
        down,
        lowered_ext: "shieldgun",
        lowered_speed: 250.0,
        raised_speed: 180.0,
    };
    toggle_shield(game, eng, rules, ent, player, item, &toggle, hooks);
    if let Some(w) = game.weapons.get_mut(item) {
        w.next_secondary_attack = WEAPON_TIME_BASE + 0.4;
        w.next_primary_attack = WEAPON_TIME_BASE + 0.4;
        w.time_weapon_idle = WEAPON_TIME_BASE + 0.6;
    }
    true
}

/// The SecondaryAttack of the active item of a player whose shield is raised (DropShield and
/// DropSecondary). The shield is raised only by the ShieldSecondaryFire of these items, and each
/// one's SecondaryAttack is then only that.
pub(crate) fn shield_secondary_attack(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    match item_id(game, item) {
        Some(WeaponId::Usp) => {
            shield_secondary_fire(
                game,
                eng,
                rules,
                ent,
                player,
                item,
                usp::SHIELD_UP,
                usp::SHIELD_DOWN,
                hooks,
            );
        }
        Some(WeaponId::Glock18) => {
            shield_secondary_fire(
                game,
                eng,
                rules,
                ent,
                player,
                item,
                glock18::SHIELD_UP,
                glock18::SHIELD_DOWN,
                hooks,
            );
        }
        Some(WeaponId::P228) => {
            shield_secondary_fire(
                game,
                eng,
                rules,
                ent,
                player,
                item,
                p228::SHIELD_UP,
                p228::SHIELD_DOWN,
                hooks,
            );
        }
        Some(WeaponId::Deagle) => {
            shield_secondary_fire(
                game,
                eng,
                rules,
                ent,
                player,
                item,
                deagle::SHIELD_UP,
                deagle::SHIELD_DOWN,
                hooks,
            );
        }
        Some(WeaponId::FiveSeven) => {
            shield_secondary_fire(
                game,
                eng,
                rules,
                ent,
                player,
                item,
                fiveseven::SHIELD_UP,
                fiveseven::SHIELD_DOWN,
                hooks,
            );
        }
        Some(WeaponId::Knife) => {
            knife::shield_secondary_fire(game, eng, rules, ent, player, item, hooks);
        }
        Some(WeaponId::HeGrenade) => {
            hegrenade::shield_secondary_fire(game, eng, rules, ent, player, item, hooks);
        }
        Some(WeaponId::Flashbang) => {
            flashbang::shield_secondary_fire(game, eng, rules, ent, player, item, hooks);
        }
        Some(WeaponId::SmokeGrenade) => {
            smokegrenade::shield_secondary_fire(game, eng, rules, ent, player, item, hooks);
        }
        _ => {}
    }
}

/// The spread of `k * (1 - accuracy)`. The original constant is a double and the product stays in
/// an x87 register until it is rounded to the float spread parameter. A double cannot stand in for
/// the register: one in ten products with 1.3 lies next to a halfway case between two floats, and a
/// double rounds it onto it.
pub(crate) fn scaled(k: f64, accuracy: f32) -> f32 {
    spread_by(k, 1.0 - accuracy)
}

/// The spread of `k * accuracy`, for the SMGs, which grow their cone with the accuracy and not with
/// `1 - accuracy`. Rounded like [`scaled`].
pub(crate) fn spread_by(k: f64, accuracy: f32) -> f32 {
    (F80::from(accuracy) * k).to_f32()
}

/// The spread of `base + k * accuracy`, for the rifles. Both literals are doubles, and the sum is
/// rounded once like [`scaled`].
pub(crate) fn spread_plus(base: f64, k: f64, accuracy: f32) -> f32 {
    (F80::from(accuracy) * k + base).to_f32()
}

/// The accuracy of a pistol after a shot `since` seconds after the last one: what it was, less
/// `rate` for each second short of `gap`, kept in `range`. The whole expression is rounded once,
/// when it is stored.
pub(crate) fn worn(accuracy: f32, since: f64, (gap, rate): (f32, f32), range: (f32, f32)) -> f32 {
    let worn = f64::from(accuracy) - (f64::from(gap) - since) * f64::from(rate);
    (worn as f32).clamp(range.0, range.1)
}

/// The accuracy of an automatic sniper rifle `since` seconds after its last shot, which grows by
/// `rate` a second from `least` up to 0.98. Rounded once.
pub(crate) fn regained(since: f64, rate: f32, least: f32) -> f32 {
    ((since * f64::from(rate) + f64::from(least)) as f32).min(0.98)
}

/// The seconds from `then` to `now`, unrounded as the x87 stack keeps them.
pub(crate) fn since(now: f32, then: f32) -> f64 {
    f64::from(now) - f64::from(then)
}

/// The accuracy a pistol's Deploy sets (m_flAccuracy, for example).
pub(crate) fn set_accuracy(game: &mut GameState, item: u16, accuracy: f32) {
    if let Some(w) = game.weapons.get_mut(item) {
        w.accuracy = accuracy;
    }
}

/// The player's count of an ammo index, which a weapon keeps as `primary_ammo` and
/// `secondary_ammo`. The index of no ammo is -1, which counts 0.
fn ammo_of(player: &Player, index: i32) -> i32 {
    usize::try_from(index)
        .ok()
        .and_then(|i| player.ammo.get(i))
        .copied()
        .unwrap_or(0)
}

/// The owner's count of the ammo slot `index`, 0 when the owner is gone.
pub(crate) fn owner_ammo(actors: &Actors, ent: u16, index: i32) -> i32 {
    actors.players.get(&ent).map_or(0, |p| ammo_of(p, index))
}

/// Whether the item has a primary ammo name.
fn has_primary_ammo(id: WeaponId) -> bool {
    item_info(id).is_some_and(|info| info.ammo1.is_some())
}

/// Whether the item has a secondary ammo name.
fn has_secondary_ammo(id: WeaponId) -> bool {
    item_info(id).is_some_and(|info| info.ammo2.is_some())
}

pub(crate) fn max_clip(registry: &Registry, id: WeaponId) -> i32 {
    registry.max_clip(id)
}

pub(crate) fn max_ammo1(registry: &Registry, id: WeaponId) -> i32 {
    registry.info(id).map_or(0, |info| info.max_ammo1)
}

fn max_ammo2(id: WeaponId) -> i32 {
    item_info(id).map_or(0, |info| info.max_ammo2)
}

pub(crate) fn is_grenade(id: WeaponId) -> bool {
    matches!(
        id,
        WeaponId::HeGrenade | WeaponId::Flashbang | WeaponId::SmokeGrenade
    )
}

/// IsPistol: TRUE for the six pistols.
pub(super) fn is_pistol(id: WeaponId) -> bool {
    matches!(
        id,
        WeaponId::P228
            | WeaponId::Elite
            | WeaponId::FiveSeven
            | WeaponId::Usp
            | WeaponId::Glock18
            | WeaponId::Deagle
    )
}

/// Every weapon of a shield owner has one, else the switch of the non-secondary weapons decides.
pub(crate) fn has_secondary_attack(id: WeaponId, has_shield: bool) -> bool {
    has_shield
        || !matches!(
            id,
            WeaponId::Ak47
                | WeaponId::Xm1014
                | WeaponId::Mac10
                | WeaponId::Elite
                | WeaponId::FiveSeven
                | WeaponId::Mp5n
                | WeaponId::M249
                | WeaponId::M3
                | WeaponId::Tmp
                | WeaponId::Deagle
                | WeaponId::P228
                | WeaponId::P90
                | WeaponId::C4
                | WeaponId::Galil
        )
}

/// under CLIENT_WEAPONS: a predicted timer (UseDecrement)
/// is compared with 0, and an unpredicted one with the time.
fn can_attack(attack_time: f32, curtime: f32, predicted: bool) -> bool {
    if predicted {
        attack_time <= 0.0
    } else {
        attack_time <= curtime
    }
}

/// An empty clip with no reserve, for an item with a reserve, is not useable.
pub(crate) fn is_useable(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    game: &GameState,
    player: &Player,
    item: u16,
) -> bool {
    let Some(w) = game.weapons.get(item) else {
        return false;
    };
    let reserve_is_unlimited = item_info(w.id).is_some_and(|info| info.max_ammo1 == -1);
    !(w.clip <= 0
        && ammo_of(
            player,
            questions::primary_ammo_index(hooks, eng, game, item),
        ) <= 0
        && !reserve_is_unlimited)
}

/// Runs one step of the weapon a player holds, for a script's call. `hooked` runs it through
/// its chain, else the call runs alone.
pub(crate) fn call_item(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    item: u16,
    step: &str,
    hooked: bool,
) -> Result<(), String> {
    let holder = actors.players.iter().find(|(_, p)| p.active == Some(item));
    let Some(ent) = holder.map(|(&ent, _)| ent) else {
        return Err("no player holds this weapon".to_string());
    };
    let hooks = actors.hooks;
    match (step, hooked) {
        ("primary_attack", true) => primary_attack(game, actors, eng, ent, item),
        ("primary_attack", false) => primary_attack_port(game, actors, eng, ent, item),
        ("secondary_attack", true) => secondary_attack(game, actors, eng, ent, item),
        ("secondary_attack", false) => secondary_attack_port(game, actors, eng, ent, item),
        ("reload", true) => reload(game, actors, eng, ent, item),
        ("reload", false) => reload_port(game, actors, eng, ent, item),
        ("idle", true) => weapon_idle(game, actors, eng, ent, item),
        ("idle", false) => weapon_idle_port(game, actors, eng, ent, item),
        ("play_empty_sound", true) => play_empty_sound(game, eng, hooks, ent, item),
        ("play_empty_sound", false) => play_empty_sound_port(game, eng, ent, item),
        ("reset_empty_sound", true) => reset_empty_sound(game, eng, hooks, item),
        ("reset_empty_sound", false) => {
            if let Some(w) = game.weapons.get_mut(item) {
                w.play_empty_sound = true;
            }
        }
        _ => {
            let rules = &*actors.rules;
            let Some(player) = actors.players.get_mut(&ent) else {
                return Ok(());
            };
            match (step, hooked) {
                ("deploy", true) => {
                    deploy(game, eng, ent, player, item, hooks);
                }
                ("deploy", false) => {
                    deploy_port(game, eng, ent, player, item, hooks);
                }
                ("holster", true) => holster_active(game, eng, rules, ent, player, hooks),
                ("holster", false) => holster_port(game, eng, rules, ent, player, item, hooks),
                ("retire", true) => retire_weapon(game, eng, rules, ent, player, item, hooks),
                _ => retire_weapon_port(game, eng, rules, ent, player, item, hooks),
            }
        }
    }
    Ok(())
}

/// The dry-fire sound plays only once ResetEmptySound has set the flag. The pistols have their
/// own dry fire; the rest use the rifle's.
pub(crate) fn play_empty_sound(
    game: &GameState,
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    ent: u16,
    item: u16,
) {
    hooks
        .weapon_play_empty_sound
        .dispatch(&mut (), eng, item, |_, eng, item| {
            play_empty_sound_port(game, eng, ent, item)
        });
}

fn play_empty_sound_port(game: &GameState, eng: &mut dyn EngineApi, ent: u16, item: u16) {
    let Some(w) = game.weapons.get(item) else {
        return;
    };
    if !w.play_empty_sound {
        return;
    }
    let sound = if matches!(
        w.id,
        WeaponId::Usp
            | WeaponId::Glock18
            | WeaponId::P228
            | WeaponId::Deagle
            | WeaponId::Elite
            | WeaponId::FiveSeven
    ) {
        "weapons/dryfire_pistol.wav"
    } else {
        "weapons/dryfire_rifle.wav"
    };
    eng.emit_sound(ent, CHAN_WEAPON, sound, 0.8, ATTN_NORM, 0, PITCH_NORM);
}

pub(crate) fn reset_empty_sound(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    hooks: &gs_hooks::CombatHooks,
    item: u16,
) {
    hooks
        .weapon_reset_empty_sound
        .dispatch(&mut (), eng, item, |_, _, item| {
            if let Some(w) = game.weapons.get_mut(item) {
                w.play_empty_sound = true;
            }
        });
}

/// The accuracy an automatic weapon goes back to when its shots have decayed.
fn base_accuracy(id: WeaponId) -> f32 {
    match id {
        WeaponId::M4a1
        | WeaponId::Ak47
        | WeaponId::Aug
        | WeaponId::Sg552
        | WeaponId::Famas
        | WeaponId::Galil
        | WeaponId::M249
        | WeaponId::P90
        | WeaponId::Tmp => 0.2,
        WeaponId::Mac10 => 0.15,
        _ => 0.0,
    }
}

/// The int of a fire event's argument, `int(value * scale)`. The product is not stored (x87), so it
/// is cut off without the rounding of a float.
pub(crate) fn event_int(value: f32, scale: f64) -> i32 {
    (f64::from(value) * scale) as i32
}

/// The flags of a fire event: FEV_NOTHOST, as the shooter predicts the event. A gun that fires
/// under water would send it to a shooter there too, but the famas, the galil, the m3 and the
/// xm1014 that ask all have ITEM_FLAG_NOFIREUNDERWATER.
pub(crate) fn fire_event_flags(
    registry: &Registry,
    eng: &dyn EngineApi,
    ent: u16,
    id: WeaponId,
) -> i32 {
    const FEV_NOTHOST: i32 = 1;
    let flags = item_flags(registry, id);
    let under_water = eng.ent(ent).is_some_and(|v| v.waterlevel == 3);
    if flags & ITEM_FLAG_NOFIREUNDERWATER == 0 && under_water {
        0
    } else {
        FEV_NOTHOST
    }
}

/// m_flPrevPrimaryAttack is read only by the BUILD_6153 creep, which no build defines, so it is
/// not kept. The delay is UTIL_WeaponTimeBase() + delay, and under CLIENT_WEAPONS that base is 0.
pub(crate) fn get_next_attack_delay(
    game: &mut GameState,
    eng: &dyn EngineApi,
    item: u16,
    delay: f32,
) -> f32 {
    let now = eng.time();
    let next = WEAPON_TIME_BASE + delay;
    if let Some(w) = game.weapons.get_mut(item) {
        w.last_fire_time = now;
    }
    next
}

/// The view and world models are cleared, then the game rules switch the player to the next best
/// weapon (GetNextBestWeapon), `item` being the one retired.
pub(crate) fn retire_weapon(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks
        .weapon_retire
        .dispatch(&mut (), eng, item, |_, eng, item| {
            retire_weapon_port(game, eng, rules, ent, player, item, hooks)
        });
}

#[allow(clippy::too_many_arguments)]
fn retire_weapon_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    rules: &Rules,
    ent: u16,
    player: &mut Player,
    item: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    if let Some(v) = eng.ent_mut(ent) {
        v.viewmodel = String::new();
        v.weaponmodel = 0;
    }
    crate::weaponbox::get_next_best_weapon(game, eng, rules, ent, player, item, hooks);
}

/// RetireWeapon for an `item` held by the player `ent` of the actor table.
pub(crate) fn retire_held_weapon(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    if let Some(player) = actors.players.get_mut(&ent) {
        retire_weapon(game, eng, actors.rules, ent, player, item, actors.hooks);
    }
}

/// The body is empty: the HEV suit is Half-Life's, so the "!HEV_AMO0" a weapon queues when its
/// last round and its reserve are gone sends and stores nothing, in multiplayer or not.
pub(crate) fn set_suit_update(_name: &str) {}

/// SET_CROSSHAIRANGLE is sent only when m_vecAutoAim is not zero, and m_fOnTarget is cleared.
/// Neither ever changes in CS: AutoaimDeflection clears m_fOnTarget and returns zero, so
/// GetAutoaimVector stores zero. Nothing is sent.
pub(crate) fn reset_autoaim(_player: &mut Player) {}

/// There is no autoaim in CS (see [`reset_autoaim`]), and no weapon uses the result. What stays
/// is that the global vectors are those of the aim, along which a gib shooter spreads its gibs.
fn get_autoaim_vector(eng: &dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent(ent) {
        crate::make_vectors([0, 1, 2].map(|i| v.v_angle[i] + v.punchangle[i]));
    }
}

/// TE_MODEL: the first byte of the Brass message.
const TE_MODEL: u8 = 106;
/// TE_BOUNCE_SHELL and TE_BOUNCE_SHOTSHELL: the shell's bounce sound.
const TE_BOUNCE_SHELL: u8 = 1;
const TE_BOUNCE_SHOTSHELL: u8 = 2;

/// The `m_iShellId` of a weapon, which only the Precache of these seven sets. The others keep the
/// zeroed field.
fn shell_id(game: &GameState, id: WeaponId) -> u16 {
    match id {
        WeaponId::Awp
        | WeaponId::Glock18
        | WeaponId::M3
        | WeaponId::Scout
        | WeaponId::Sg550
        | WeaponId::G3sg1
        | WeaponId::Xm1014 => game.weapon_precache[id as usize].shell,
        _ => 0,
    }
}

/// The active `item` of the player `ent` throws its shell: two engine draws (up 100-150, then
/// right 50-70), the velocity from the player's, and EjectBrass from the weapon entity's origin
/// and yaw, which follow the player (MOVETYPE_FOLLOW).
fn eject_brass_late(
    game: &GameState,
    actors: &Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some(id) = game.weapons.get(item).map(|w| w.id) else {
        return;
    };
    let Some((v_angle, punch, velocity, view_ofs)) = eng
        .ent(ent)
        .map(|v| (v.v_angle, v.punchangle, v.velocity, v.view_ofs))
    else {
        return;
    };
    let (origin, yaw) = eng
        .ent(item)
        .map_or(([0.0; 3], 0.0), |v| (v.origin, v.angles[1]));
    let [forward, right, up] = crate::make_vectors([0, 1, 2].map(|k| v_angle[k] + punch[k]));
    let up_scale = eng.random_float(100.0, 150.0);
    let right_scale = eng.random_float(50.0, 70.0);
    // vecUp is stored over the second call. The sum stays on the x87 stack.
    let vec_up = up.map(|c| (up_scale * f64::from(c)) as f32);
    let shell_velocity = [0, 1, 2].map(|k| {
        let vec_right = right_scale * f64::from(right[k]);
        let sum = vec_right + f64::from(velocity[k]) + f64::from(vec_up[k]);
        (sum + f64::from(forward[k]) * 25.0) as f32
    });
    let sound = if matches!(id, WeaponId::Xm1014 | WeaponId::M3) {
        TE_BOUNCE_SHOTSHELL
    } else {
        TE_BOUNCE_SHELL
    };
    let src = [0, 1, 2].map(|k| {
        let eyes = f64::from(origin[k]) + f64::from(view_ofs[k]);
        (eyes + f64::from(up[k]) * -9.0 + f64::from(forward[k]) * 16.0) as f32
    });
    let left = right.map(|c| c * -9.0);
    eject_brass(
        eng,
        actors.ids,
        &Brass {
            origin: src,
            left,
            velocity: shell_velocity,
            rotation: yaw,
            model: shell_id(game, id),
            sound,
            entity: ent,
        },
    );
}

/// The arguments of EjectBrass.
struct Brass {
    origin: [f32; 3],
    left: [f32; 3],
    velocity: [f32; 3],
    rotation: f32,
    model: u16,
    sound: u8,
    entity: u16,
}

/// The Brass message to the PVS of the origin, the CS layout (AreRunningCZero is false): TE_MODEL,
/// the origin, the left vector the client parses and drops, the velocity, the rotation, the
/// model, the bounce sound, a life of 25 (2.5 seconds), and the owner's entity index.
fn eject_brass(eng: &mut dyn EngineApi, ids: &Ids, b: &Brass) {
    let mut body = vec![TE_MODEL];
    for c in b.origin.iter().chain(&b.left).chain(&b.velocity) {
        body.extend_from_slice(&coord(*c));
    }
    body.push(angle(b.rotation));
    body.extend_from_slice(&b.model.to_le_bytes());
    body.push(b.sound);
    body.push(25);
    body.push(b.entity as u8);
    eng.message(MsgDest::Pvs(b.origin), ids.get(Msg::Brass), &body);
}

/// Every other player within MAX_DIST_RELOAD_SOUND is sent the reload: the first byte is how
/// close the listener is, and the second is 0 for the shotguns (weapon_m3, weapon_xm1014) and
/// 1 for the rest. The players are the table's, which has no dormant ones.
fn reload_sound(
    game: &GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
        return;
    };
    let Some(id) = game.weapons.get(item).map(|w| w.id) else {
        return;
    };
    let second = if matches!(id, WeaponId::M3 | WeaponId::Xm1014) {
        0
    } else {
        1
    };
    let kind = actors.ids.get(Msg::ReloadSound);
    for &other in actors.players.keys().filter(|&&o| o != ent) {
        let Some(at) = eng.ent(other).map(|v| v.origin) else {
            continue;
        };
        let distance = length_f64(unrounded(origin, at));
        if distance <= f64::from(MAX_DIST_RELOAD_SOUND) {
            // The distance is a float here, the rest is cut to the byte unrounded.
            let near = 1.0 - f64::from(distance as f32) / f64::from(MAX_DIST_RELOAD_SOUND);
            let byte = (near * 255.0) as u8;
            eng.message(MsgDest::One(other), kind, &[byte, second]);
        }
    }
}

/// The clip is filled from the owner's reserve when the reserve has ammo and the clip has room.
/// The owner waits `delay`, and the weapon's reload and idle timers are set.
#[allow(clippy::too_many_arguments)] // The original arguments, plus the state the port keeps apart.
pub(crate) fn default_reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    clip_size: i32,
    anim: i32,
    delay: f32,
) -> bool {
    let hooks = actors.hooks;
    hooks.default_reload.dispatch(
        &mut (),
        eng,
        item,
        clip_size,
        anim,
        delay,
        |_, eng, item, clip_size, anim, delay| {
            default_reload_port(game, actors, eng, ent, item, clip_size, anim, delay)
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn default_reload_port(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    clip_size: i32,
    anim: i32,
    delay: f32,
) -> bool {
    let Some(w) = game.weapons.get(item).copied() else {
        return false;
    };
    let ammo = owner_ammo(actors, ent, w.primary_ammo);
    if ammo <= 0 {
        return false;
    }
    let j = clip_size.saturating_sub(w.clip).min(ammo);
    if j == 0 {
        return false;
    }
    if let Some(p) = actors.players.get_mut(&ent) {
        p.next_attack = delay;
    }
    reload_sound(game, actors, eng, ent, item);
    send_weapon_anim(eng, ent, item, anim, use_decrement(w.id), actors.hooks);
    if let Some(w) = game.weapons.get_mut(item) {
        w.in_reload = true;
        w.time_weapon_idle = delay + 0.5;
    }
    true
}

/// `refill_bpammo_weapons.value < 3.0f`: a reload takes its rounds out of the reserve.
fn reload_costs_reserve(eng: &dyn EngineApi, rules: &Rules) -> bool {
    eng.cvar_get_float(CvarRef::Handle(rules.cvars.refill_bpammo_weapons)) < 3.0
}

/// A shotgun loads one shell per call. The first call starts the reload (in_special_reload 1). A
/// call that finds the timer up plays the shell's sound (one of `sounds`, chosen by
/// RANDOM_LONG(0,1) when there are two), and sets in_special_reload 2. The next call loads the
/// round: the clip gains one and the reserve gives one up, unless mp_refill_bpammo_weapons is 3 or
/// more. The `m_flTimeWeaponIdle` test before the load is BUILD_LATEST_FIXES, which the build does
/// not define.
#[allow(clippy::too_many_arguments)] // The original arguments, plus the state the port keeps apart.
pub(crate) fn default_shotgun_reload(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    anim: i32,
    start_anim: i32,
    delay: f32,
    start_delay: f32,
    sounds: &[&str],
) -> bool {
    let hooks = actors.hooks;
    hooks.default_shotgun_reload.dispatch(
        &mut (),
        eng,
        item,
        anim,
        start_anim,
        delay,
        start_delay,
        sounds.first().copied().unwrap_or(""),
        sounds.get(1).copied().unwrap_or(""),
        |_, eng, item, anim, start_anim, delay, start_delay, first, second| {
            let both = [first, second];
            let sounds = if second.is_empty() {
                &both[..1]
            } else {
                &both[..]
            };
            default_shotgun_reload_port(
                game,
                actors,
                eng,
                ent,
                item,
                anim,
                start_anim,
                delay,
                start_delay,
                sounds,
            )
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn default_shotgun_reload_port(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
    anim: i32,
    start_anim: i32,
    delay: f32,
    start_delay: f32,
    sounds: &[&str],
) -> bool {
    let Some(w) = game.weapons.get(item).copied() else {
        return false;
    };
    if owner_ammo(actors, ent, w.primary_ammo) <= 0 || w.clip == max_clip(&game.registry, w.id) {
        return false;
    }
    // Do not reload until the recoil is done.
    if w.next_primary_attack > WEAPON_TIME_BASE {
        return false;
    }
    let skiplocal = use_decrement(w.id);
    if w.in_special_reload == 0 {
        if let Some(p) = actors.players.get_mut(&ent) {
            crate::player::anim::set_animation(
                &mut game.bots,
                eng,
                &mut p.anim,
                ent,
                crate::player::anim::PlayerAnim::Reload,
                &crate::player::anim::Hit::default(),
                actors.hooks,
            );
        }
        send_weapon_anim(eng, ent, item, start_anim, skiplocal, actors.hooks);
        let start = WEAPON_TIME_BASE + start_delay;
        if let Some(p) = actors.players.get_mut(&ent) {
            p.next_attack = start;
        }
        let next = get_next_attack_delay(game, eng, item, start_delay);
        if let Some(row) = game.weapons.get_mut(item) {
            row.in_special_reload = 1;
            row.next_secondary_attack = start;
            row.time_weapon_idle = start;
            row.next_primary_attack = next;
        }
    } else if w.in_special_reload == 1 {
        if w.time_weapon_idle > WEAPON_TIME_BASE {
            return false;
        }
        // The gun is waiting to move to the side: the shell goes in.
        if let Some(row) = game.weapons.get_mut(item) {
            row.in_special_reload = 2;
        }
        let sound = match sounds {
            [] => None,
            [only] => Some(*only),
            [first, second] => Some(if eng.random_long(0, 1) != 0 {
                *first
            } else {
                *second
            }),
            _ => None,
        };
        if let Some(sample) = sound.filter(|s| !s.is_empty()) {
            let pitch = 85 + eng.random_long(0, 31);
            eng.emit_sound(ent, CHAN_ITEM, sample, VOL_NORM, ATTN_NORM, 0, pitch);
        }
        send_weapon_anim(eng, ent, item, anim, skiplocal, actors.hooks);
        if let Some(row) = game.weapons.get_mut(item) {
            row.time_weapon_idle = WEAPON_TIME_BASE + delay;
            row.next_reload = WEAPON_TIME_BASE + delay;
        }
    } else {
        if let Some(row) = game.weapons.get_mut(item) {
            row.clip += 1;
            row.in_special_reload = 1;
        }
        if let Some(p) = actors.players.get_mut(&ent) {
            let slot = usize::try_from(w.primary_ammo)
                .ok()
                .and_then(|i| p.ammo.get_mut(i));
            if let Some(slot) = slot.filter(|_| reload_costs_reserve(&*eng, actors.rules)) {
                *slot -= 1;
            }
            tabulate_ammo(&game.registry, p);
        }
    }
    true
}

/// The mp_infinite_ammo mode is WPNMODE_INFINITE_CLIP (1) or WPNMODE_INFINITE_BPAMMO (2). The
/// grenades follow mp_infinite_grenades instead, unless the player has the infinite reserve of
/// impulse 255, which comes before the cvar.
fn handle_infinite_ammo(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    const WPNMODE_INFINITE_CLIP: i32 = 1;
    const WPNMODE_INFINITE_BPAMMO: i32 = 2;
    let Some(w) = game.weapons.get(item).copied() else {
        return;
    };
    let cvars = &actors.rules.cvars;
    let own = actors.players.get(&ent).is_some_and(|p| p.infinite_reserve);
    let mode = if own {
        WPNMODE_INFINITE_BPAMMO
    } else {
        eng.cvar_get_float(CvarRef::Handle(cvars.infinite_ammo)) as i32
    };
    let infinite_grenades = eng.cvar_get_float(CvarRef::Handle(cvars.infinite_grenades)) == 1.0;
    if mode == WPNMODE_INFINITE_CLIP && !is_grenade(w.id) {
        if let Some(row) = game.weapons.get_mut(item) {
            row.clip = max_clip(&game.registry, w.id);
        }
    } else if mode == WPNMODE_INFINITE_BPAMMO && (own || !is_grenade(w.id))
        || is_grenade(w.id) && infinite_grenades
    {
        let hooks = actors.hooks;
        let primary = if has_primary_ammo(w.id) {
            questions::primary_ammo_index(hooks, eng, game, item)
        } else {
            -1
        };
        let secondary = if has_secondary_ammo(w.id) {
            questions::secondary_ammo_index(hooks, eng, game, item)
        } else {
            -1
        };
        let Some(p) = actors.players.get_mut(&ent) else {
            return;
        };
        if has_primary_ammo(w.id) {
            if let Some(slot) = usize::try_from(primary)
                .ok()
                .and_then(|i| p.ammo.get_mut(i))
            {
                *slot = max_ammo1(&game.registry, w.id);
            }
        }
        if has_secondary_ammo(w.id) {
            if let Some(slot) = usize::try_from(secondary)
                .ok()
                .and_then(|i| p.ammo.get_mut(i))
            {
                *slot = max_ammo2(w.id);
            }
        }
    }
}

/// The item's id, for the dispatch below.
pub(crate) fn item_id(game: &GameState, item: u16) -> Option<WeaponId> {
    game.weapons.get(item).map(|w| w.id)
}

/// The PrimaryAttack of the item.
fn primary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let hooks = actors.hooks;
    hooks
        .weapon_primary_attack
        .dispatch(&mut (), eng, item, |_, eng, item| {
            primary_attack_port(game, actors, eng, ent, item)
        });
}

fn primary_attack_port(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    match item_id(game, item) {
        Some(WeaponId::None) => {
            crate::cycler::weapon_primary_attack(game, eng, ent, item, actors.hooks)
        }
        Some(WeaponId::Usp) => usp::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Glock18) => glock18::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::P228) => p228::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Deagle) => deagle::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Mp5n) => mp5navy::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Tmp) => tmp::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::P90) => p90::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Mac10) => mac10::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Ump45) => ump45::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Elite) => elite::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::FiveSeven) => fiveseven::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Knife) => knife::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::M3) => m3::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Xm1014) => xm1014::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Aug) => aug::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Sg552) => sg552::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Scout) => scout::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Awp) => awp::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::G3sg1) => g3sg1::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Sg550) => sg550::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Ak47) => ak47::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::M4a1) => m4a1::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Famas) => famas::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Galil) => galil::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::M249) => m249::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::HeGrenade) => hegrenade::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::C4) => c4::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Flashbang) => flashbang::primary_attack(game, actors, eng, ent, item),
        Some(WeaponId::SmokeGrenade) => smokegrenade::primary_attack(game, actors, eng, ent, item),
        _ => {}
    }
}

/// The SecondaryAttack of the item, dispatched as `primary_attack` is.
pub(crate) fn secondary_attack(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let hooks = actors.hooks;
    hooks
        .weapon_secondary_attack
        .dispatch(&mut (), eng, item, |_, eng, item| {
            secondary_attack_port(game, actors, eng, ent, item)
        });
}

fn secondary_attack_port(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    match item_id(game, item) {
        Some(WeaponId::None) => {
            crate::cycler::weapon_secondary_attack(game, eng, ent, item, actors.hooks)
        }
        Some(WeaponId::Usp) => usp::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Glock18) => glock18::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::P228) => p228::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Deagle) => deagle::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::FiveSeven) => fiveseven::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Knife) => knife::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::HeGrenade) => hegrenade::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Flashbang) => flashbang::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::SmokeGrenade) => {
            smokegrenade::secondary_attack(game, actors, eng, ent, item)
        }
        Some(WeaponId::Aug) => aug::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Sg552) => sg552::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Scout) => scout::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Awp) => awp::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::G3sg1) => g3sg1::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Sg550) => sg550::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::M4a1) => m4a1::secondary_attack(game, actors, eng, ent, item),
        Some(WeaponId::Famas) => famas::secondary_attack(game, actors, eng, ent, item),
        _ => {}
    }
}

/// The Reload of the item. The knife has none, and the base Reload is empty.
fn reload(game: &mut GameState, actors: &mut Actors, eng: &mut dyn EngineApi, ent: u16, item: u16) {
    let hooks = actors.hooks;
    hooks
        .weapon_reload
        .dispatch(&mut (), eng, item, |_, eng, item| {
            reload_port(game, actors, eng, ent, item)
        });
}

fn reload_port(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    match item_id(game, item) {
        Some(WeaponId::Usp) => usp::reload(game, actors, eng, ent, item),
        Some(WeaponId::Glock18) => glock18::reload(game, actors, eng, ent, item),
        Some(WeaponId::P228) => p228::reload(game, actors, eng, ent, item),
        Some(WeaponId::Deagle) => deagle::reload(game, actors, eng, ent, item),
        Some(WeaponId::Elite) => elite::reload(game, actors, eng, ent, item),
        Some(WeaponId::FiveSeven) => fiveseven::reload(game, actors, eng, ent, item),
        Some(WeaponId::Mp5n) => mp5navy::reload(game, actors, eng, ent, item),
        Some(WeaponId::Tmp) => tmp::reload(game, actors, eng, ent, item),
        Some(WeaponId::P90) => p90::reload(game, actors, eng, ent, item),
        Some(WeaponId::Mac10) => mac10::reload(game, actors, eng, ent, item),
        Some(WeaponId::Ump45) => ump45::reload(game, actors, eng, ent, item),
        Some(WeaponId::M3) => m3::reload(game, actors, eng, ent, item),
        Some(WeaponId::Xm1014) => xm1014::reload(game, actors, eng, ent, item),
        Some(WeaponId::Aug) => aug::reload(game, actors, eng, ent, item),
        Some(WeaponId::Sg552) => sg552::reload(game, actors, eng, ent, item),
        Some(WeaponId::Scout) => scout::reload(game, actors, eng, ent, item),
        Some(WeaponId::Awp) => awp::reload(game, actors, eng, ent, item),
        Some(WeaponId::G3sg1) => g3sg1::reload(game, actors, eng, ent, item),
        Some(WeaponId::Sg550) => sg550::reload(game, actors, eng, ent, item),
        Some(WeaponId::Ak47) => ak47::reload(game, actors, eng, ent, item),
        Some(WeaponId::M4a1) => m4a1::reload(game, actors, eng, ent, item),
        Some(WeaponId::Famas) => famas::reload(game, actors, eng, ent, item),
        Some(WeaponId::Galil) => galil::reload(game, actors, eng, ent, item),
        Some(WeaponId::M249) => m249::reload(game, actors, eng, ent, item),
        _ => {}
    }
}

/// The WeaponIdle of the item.
fn weapon_idle(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let hooks = actors.hooks;
    hooks
        .weapon_idle
        .dispatch(&mut (), eng, item, |_, eng, item| {
            weapon_idle_port(game, actors, eng, ent, item)
        });
}

fn weapon_idle_port(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    // Every gun and the knife start with `m_pPlayer->GetAutoaimVector`, the bomb and the grenades
    // do not.
    if !matches!(
        game.weapons.get(item).map(|w| w.id),
        None | Some(
            WeaponId::None
                | WeaponId::C4
                | WeaponId::HeGrenade
                | WeaponId::Flashbang
                | WeaponId::SmokeGrenade
        )
    ) {
        get_autoaim_vector(eng, ent);
    }
    match item_id(game, item) {
        Some(WeaponId::Usp) => usp::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Glock18) => glock18::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::P228) => p228::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Deagle) => deagle::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Elite) => elite::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::FiveSeven) => fiveseven::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Knife) => knife::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Mp5n) => mp5navy::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Tmp) => tmp::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::P90) => p90::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Mac10) => mac10::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Ump45) => ump45::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::M3) => m3::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Xm1014) => xm1014::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Aug) => aug::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Sg552) => sg552::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Scout) => scout::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Awp) => awp::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::G3sg1) => g3sg1::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Sg550) => sg550::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Ak47) => ak47::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::M4a1) => m4a1::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Famas) => famas::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Galil) => galil::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::M249) => m249::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::HeGrenade) => hegrenade::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::C4) => c4::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::Flashbang) => flashbang::weapon_idle(game, actors, eng, ent, item),
        Some(WeaponId::SmokeGrenade) => smokegrenade::weapon_idle(game, actors, eng, ent, item),
        _ => {}
    }
}

/// `ent` is the owner and `item` its active weapon.
pub(crate) fn item_post_frame(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let hooks = actors.hooks;
    hooks
        .item_post_frame
        .dispatch(&mut (), eng, item, |_, eng, item| {
            item_post_frame_port(game, actors, eng, ent, item)
        });
}

fn item_post_frame_port(
    game: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    item: u16,
) {
    let Some(w) = game.weapons.get(item).copied() else {
        return;
    };
    let Some(button) = eng.ent(ent).map(|v| v.button) else {
        return;
    };
    // The usable buttons drop IN_ATTACK2 for a weapon with no secondary attack.
    let mut usable = button;
    let has_shield = actors.players.get(&ent).is_some_and(Player::has_shield);
    if !has_secondary_attack(w.id, has_shield) {
        usable &= !IN_ATTACK2;
    }

    // The glock burst, and else the famas burst once its time has come.
    if w.glock18_shoot != 0.0 {
        glock18::fire_remaining(game, actors, eng, ent, item, true);
    } else if eng.time() > w.famas_shoot && w.famas_shoot != 0.0 {
        glock18::fire_remaining(game, actors, eng, ent, item, false);
    }

    // Zoom back to the level before the shot, the AWP and the scout.
    if w.next_primary_attack <= WEAPON_TIME_BASE {
        if let Some(p) = actors.players.get_mut(&ent) {
            if p.resume_zoom {
                p.hud.fov = p.last_zoom;
                let fov = p.hud.fov;
                if let Some(v) = eng.ent_mut(ent) {
                    v.fov = fov as f32;
                }
                if p.hud.fov == p.last_zoom {
                    p.resume_zoom = false;
                }
            }
        }
    }

    // The shell is thrown once m_flEjectBrass comes due.
    let now = eng.time();
    if let Some(p) = actors.players.get_mut(&ent) {
        if p.eject_brass != 0.0 && p.eject_brass <= now {
            p.eject_brass = 0.0;
            eject_brass_late(game, actors, eng, ent, item);
        }
    }
    // The last fire time is forgotten when the attack button is up.
    if button & IN_ATTACK == 0 {
        if let Some(row) = game.weapons.get_mut(item) {
            row.last_fire_time = 0.0;
        }
    }
    // A shield owner's attack2 cancels the reload: the shield toggles, the clip is not filled, and
    // the next attack is free. The usable buttons keep IN_ATTACK2; only the entity's button loses
    // it.
    if has_shield && button & IN_ATTACK2 != 0 && game.weapons.get(item).is_some_and(|w| w.in_reload)
    {
        secondary_attack(game, actors, eng, ent, item);
        if let Some(v) = eng.ent_mut(ent) {
            v.button &= !IN_ATTACK2;
        }
        if let Some(row) = game.weapons.get_mut(item) {
            row.in_reload = false;
        }
        if let Some(p) = actors.players.get_mut(&ent) {
            p.next_attack = WEAPON_TIME_BASE;
        }
    }

    // Finish the reload: the clip takes what the reserve gives.
    let in_reload = game.weapons.get(item).is_some_and(|w| w.in_reload);
    let next_attack = actors.players.get(&ent).map_or(0.0, |p| p.next_attack);
    if in_reload && next_attack <= WEAPON_TIME_BASE {
        if let Some(w) = game.weapons.get(item).copied() {
            let max = max_clip(&game.registry, w.id);
            let fill = (max - w.clip).min(owner_ammo(actors, ent, w.primary_ammo));
            if let Some(row) = game.weapons.get_mut(item) {
                row.clip += fill;
            }
            if let Some(p) = actors.players.get_mut(&ent) {
                let slot = usize::try_from(w.primary_ammo)
                    .ok()
                    .and_then(|i| p.ammo.get_mut(i));
                if let Some(slot) = slot.filter(|_| reload_costs_reserve(&*eng, actors.rules)) {
                    *slot -= fill;
                }
                tabulate_ammo(&game.registry, p);
            }
        }
        if let Some(row) = game.weapons.get_mut(item) {
            row.in_reload = false;
        }
    }

    // The clip and the state can have changed with the reload, so the weapon is read again.
    let Some(w) = game.weapons.get(item).copied() else {
        return;
    };

    if usable & IN_ATTACK2 != 0
        && can_attack(
            w.next_secondary_attack,
            WEAPON_TIME_BASE,
            use_decrement(w.id),
        )
        && !actors.players.get(&ent).is_some_and(|p| p.is_defusing)
    {
        // The secondary attack, which a player who defuses cannot make.
        let secondary = questions::secondary_ammo_index(actors.hooks, eng, game, item);
        if has_secondary_ammo(w.id) && owner_ammo(actors, ent, secondary) == 0 {
            if let Some(row) = game.weapons.get_mut(item) {
                row.fire_on_empty = true;
            }
        }
        secondary_attack(game, actors, eng, ent, item);
        if let Some(v) = eng.ent_mut(ent) {
            v.button &= !IN_ATTACK2;
        }
    } else if button & IN_ATTACK != 0
        && can_attack(w.next_primary_attack, WEAPON_TIME_BASE, use_decrement(w.id))
    {
        // The primary attack.
        let empty_clip = w.clip == 0 && has_primary_ammo(w.id);
        if empty_clip
            || (max_clip(&game.registry, w.id) == WEAPON_NOCLIP && {
                let primary = questions::primary_ammo_index(actors.hooks, eng, game, item);
                owner_ammo(actors, ent, primary) == 0
            })
        {
            if let Some(row) = game.weapons.get_mut(item) {
                row.fire_on_empty = true;
            }
        }
        if let Some(p) = actors.players.get_mut(&ent) {
            tabulate_ammo(&game.registry, p);
        }
        // CanShoot in multiplayer, with `!m_bIsDefusing`.
        let can_shoot = !actors.rules.is_multiplayer()
            || actors
                .players
                .get(&ent)
                .is_some_and(|p| p.can_shoot && !actors.rules.freeze_period && !p.is_defusing);
        if can_shoot {
            let waterlevel = eng.ent(ent).map_or(0, |v| v.waterlevel);
            let flags = item_flags(&game.registry, w.id);
            if waterlevel == 3 && flags & ITEM_FLAG_NOFIREUNDERWATER != 0 {
                play_empty_sound(game, eng, actors.hooks, ent, item);
                let next = get_next_attack_delay(game, eng, item, 0.15);
                if let Some(row) = game.weapons.get_mut(item) {
                    row.next_primary_attack = next;
                }
            } else {
                primary_attack(game, actors, eng, ent, item);
            }
        }
    } else if button & IN_RELOAD != 0
        && max_clip(&game.registry, w.id) != WEAPON_NOCLIP
        && !w.in_reload
        && w.next_primary_attack < WEAPON_TIME_BASE
    {
        // Reload when the key is pressed, not while either burst is still firing.
        if w.glock18_shoot == 0.0
            && w.famas_shoot == 0.0
            && w.weapon_state & WPNSTATE_SHIELD_DRAWN == 0
        {
            reload(game, actors, eng, ent, item);
        }
    } else if (usable & (IN_ATTACK | IN_ATTACK2)) == 0 {
        // No fire button is down.
        let now = eng.time();
        if let Some(row) = game.weapons.get_mut(item) {
            // The burst of tapped fire keeps the accuracy of single fire.
            if row.delay_fire {
                row.delay_fire = false;
                if row.shots_fired > 15 {
                    row.shots_fired = 15;
                }
                row.decrease_shots_fired = now + 0.4;
            }
            row.fire_on_empty = false;
            // A pistol's shots are reset when the button is let go, another weapon's decay, and
            // with the last of them its accuracy.
            if is_pistol(row.id) {
                row.shots_fired = 0;
            } else if row.shots_fired > 0 && row.decrease_shots_fired < now {
                row.decrease_shots_fired = now + 0.0225;
                row.shots_fired -= 1;
                if row.shots_fired == 0 {
                    row.accuracy = base_accuracy(row.id);
                }
            }
        }
        let w = game.weapons.get(item).copied().unwrap_or(w);
        let useable = actors.players.get(&ent).is_some_and(|p| {
            let hooks = actors.hooks;
            hooks
                .is_useable
                .dispatch(&mut (), eng, item, |_, eng, item| {
                    is_useable(hooks, eng, game, p, item)
                })
        });
        // The `#if 0` switch to the next best weapon is not compiled, so the branch that tests it
        // has nothing to do. The auto reload waits for both bursts, the famas arm included.
        let may_auto_reload = w.weapon_state & WPNSTATE_SHIELD_DRAWN == 0
            && w.clip == 0
            && game
                .registry
                .info(w.id)
                .is_some_and(|info| info.flags & ITEM_FLAG_NOAUTORELOAD == 0)
            && w.next_primary_attack < WEAPON_TIME_BASE
            && w.glock18_shoot == 0.0
            && w.famas_shoot == 0.0;
        if (useable || w.next_primary_attack >= WEAPON_TIME_BASE) && may_auto_reload {
            reload(game, actors, eng, ent, item);
            return;
        }
        handle_infinite_ammo(game, actors, eng, ent, item);
        weapon_idle(game, actors, eng, ent, item);
        return;
    }

    handle_infinite_ammo(game, actors, eng, ent, item);
    // ShouldWeaponIdle is false for every weapon, so the catch-all WeaponIdle runs only for a
    // listener's yes.
    let idles = actors
        .hooks
        .should_weapon_idle
        .dispatch(&mut (), eng, item, |_, _, _| false);
    if idles {
        weapon_idle(game, actors, eng, ent, item);
    }
}

/// (CLIENT_WEAPONS) Every item in the player's slots whose UseDecrement is TRUE writes its row,
/// keyed by its id. The timers are clamped at -0.001, and the fields tinyhlds keeps (clip, reloads,
/// the zoom as the shots fired, m_fAimedDamage as m_flLastFire, the weapon state) are copied.
/// fuser2 and fuser3 are the grenade throw times, which are 0 until their bodies come. iuser1 is
/// the knife's swing counter.
pub(crate) fn weapon_data(game: &GameState, player: Option<&Player>) -> WeaponDataSet {
    let mut info = [WeaponData::default(); 32];
    let Some(player) = player else {
        return info;
    };
    for head in player.items.iter().flatten() {
        let mut cur = Some(*head);
        while let Some(i) = cur {
            let Some(w) = game.weapons.get(i).copied() else {
                break;
            };
            if use_decrement(w.id) {
                let index = w.id as usize;
                if index < info.len() {
                    let row = &mut info[index];
                    row.m_i_id = index as i32;
                    row.m_i_clip = w.clip;
                    row.m_fl_time_weapon_idle = w.time_weapon_idle.max(-0.001);
                    row.m_fl_next_primary_attack = w.next_primary_attack.max(-0.001);
                    row.m_fl_next_secondary_attack = w.next_secondary_attack.max(-0.001);
                    row.m_fl_next_reload = w.next_reload.max(-0.001);
                    row.m_f_in_reload = i32::from(w.in_reload);
                    row.m_f_in_special_reload = w.in_special_reload;
                    row.m_f_in_zoom = w.shots_fired;
                    row.m_f_aimed_damage = w.last_fire;
                    row.m_i_weapon_state = w.weapon_state;
                    row.fuser2 = w.start_throw;
                    row.fuser3 = w.release_throw;
                    row.iuser1 = w.swing;
                }
            }
            cur = w.next;
        }
    }
    info
}
