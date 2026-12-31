//! WeaponsPrecache: the precache of the item and ammo classes, of the 29 weapons with their models,
//! sounds, shell models and events, the weapon registry, and the sprites and sounds of its tail.
//! Every later model, sound and event index depends on this order, so each call below is made in
//! the original order and the same number of times.
//!
//! Each weapon's Precache is one function that returns what the game keeps of it. The precache
//! calls are the same in the same order as the C source: models, sounds, shell model, event.

use gs_hooks::surface::EngineApi;

use super::WeaponId;
use crate::entity::GameState;

/// The kind argument of every `PRECACHE_EVENT` in the weapons (`PRECACHE_EVENT(1, ...)`).
const EVENT_KIND: i32 = 1;

/// What a weapon's Precache keeps: its shell model (`m_iShell`, 0 for none) and its events
/// (`m_usFire...`). The second event is the elite's right hand (`m_usFireELITE_RIGHT`), and
/// the grenades keep their one event (`m_usCreateExplosion`, `m_usCreateSmoke`) in the first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WeaponPrecache {
    pub(crate) shell: u16,
    pub(crate) events: [u16; 2],
}

/// A Precache that returns what the game keeps of the weapon.
type WeaponPrecacheFn = fn(&mut dyn EngineApi) -> WeaponPrecache;

/// The precache of an entity class that keeps nothing (UTIL_PrecacheOther's Precache).
type ClassPrecacheFn = fn(&mut dyn EngineApi);

fn model(eng: &mut dyn EngineApi, name: &str) -> u16 {
    eng.precache_model(name) as u16
}

fn sounds(eng: &mut dyn EngineApi, names: &[&str]) {
    for name in names {
        eng.precache_sound(name);
    }
}

fn event(eng: &mut dyn EngineApi, name: &str) -> u16 {
    eng.precache_event(EVENT_KIND, name)
}

pub(crate) fn precache_item_suit(eng: &mut dyn EngineApi) {
    model(eng, "models/w_kevlar.mdl");
    sounds(eng, &["items/tr_kevlar.wav"]);
}

pub(crate) fn precache_item_battery(eng: &mut dyn EngineApi) {
    model(eng, "models/w_battery.mdl");
    sounds(eng, &["items/gunpickup2.wav"]);
}

pub(crate) fn precache_item_antidote(eng: &mut dyn EngineApi) {
    model(eng, "models/w_antidote.mdl");
}

/// UTIL_PrecacheOther's entity has no model, so pev->model is empty and only the default
/// model is precached (the custom-model branch needs a map's model key).
pub(crate) fn precache_item_security(eng: &mut dyn EngineApi) {
    model(eng, "models/w_security.mdl");
}

pub(crate) fn precache_item_longjump(eng: &mut dyn EngineApi) {
    model(eng, "models/w_longjump.mdl");
}

pub(crate) fn precache_item_kevlar(eng: &mut dyn EngineApi) {
    model(eng, "models/w_kevlar.mdl");
}

pub(crate) fn precache_item_assaultsuit(eng: &mut dyn EngineApi) {
    model(eng, "models/w_assault.mdl");
}

pub(crate) fn precache_item_thighpack(eng: &mut dyn EngineApi) {
    model(eng, "models/w_thighpack.mdl");
}

/// The clip model and sound that the 9mm, 556, 762, .45, .50, .338, 5.7 and .357 ammo share.
fn clip_ammo(eng: &mut dyn EngineApi) {
    model(eng, "models/w_9mmclip.mdl");
    sounds(eng, &["items/9mmclip1.wav"]);
}

pub(crate) fn precache_ammo_9mm(eng: &mut dyn EngineApi) {
    clip_ammo(eng);
}

pub(crate) fn precache_ammo_buckshot(eng: &mut dyn EngineApi) {
    model(eng, "models/w_shotbox.mdl");
    sounds(eng, &["items/9mmclip1.wav"]);
}

pub(crate) fn precache_ammo_556nato(eng: &mut dyn EngineApi) {
    clip_ammo(eng);
}

pub(crate) fn precache_ammo_556natobox(eng: &mut dyn EngineApi) {
    clip_ammo(eng);
}

pub(crate) fn precache_ammo_762nato(eng: &mut dyn EngineApi) {
    clip_ammo(eng);
}

pub(crate) fn precache_ammo_45acp(eng: &mut dyn EngineApi) {
    clip_ammo(eng);
}

pub(crate) fn precache_ammo_50ae(eng: &mut dyn EngineApi) {
    clip_ammo(eng);
}

pub(crate) fn precache_ammo_338magnum(eng: &mut dyn EngineApi) {
    clip_ammo(eng);
}

pub(crate) fn precache_ammo_57mm(eng: &mut dyn EngineApi) {
    clip_ammo(eng);
}

pub(crate) fn precache_ammo_357sig(eng: &mut dyn EngineApi) {
    clip_ammo(eng);
}

pub(crate) fn precache_weaponbox(eng: &mut dyn EngineApi) {
    model(eng, "models/w_weaponbox.mdl");
}

fn precache_awp(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_awp.mdl");
    model(eng, "models/w_awp.mdl");
    sounds(
        eng,
        &[
            "weapons/awp1.wav",
            "weapons/boltpull1.wav",
            "weapons/boltup.wav",
            "weapons/boltdown.wav",
            "weapons/zoom.wav",
            "weapons/awp_deploy.wav",
            "weapons/awp_clipin.wav",
            "weapons/awp_clipout.wav",
        ],
    );
    let shell = model(eng, "models/rshell_big.mdl");
    let fire = event(eng, "events/awp.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_ak47(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_ak47.mdl");
    model(eng, "models/w_ak47.mdl");
    sounds(
        eng,
        &[
            "weapons/ak47-1.wav",
            "weapons/ak47-2.wav",
            "weapons/ak47_clipout.wav",
            "weapons/ak47_clipin.wav",
            "weapons/ak47_boltpull.wav",
        ],
    );
    let shell = model(eng, "models/rshell.mdl");
    let fire = event(eng, "events/ak47.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_aug(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_aug.mdl");
    model(eng, "models/w_aug.mdl");
    sounds(
        eng,
        &[
            "weapons/aug-1.wav",
            "weapons/aug_clipout.wav",
            "weapons/aug_clipin.wav",
            "weapons/aug_boltpull.wav",
            "weapons/aug_boltslap.wav",
            "weapons/aug_forearm.wav",
        ],
    );
    let shell = model(eng, "models/rshell.mdl");
    let fire = event(eng, "events/aug.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_c4(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_c4.mdl");
    model(eng, "models/w_backpack.mdl");
    sounds(eng, &["weapons/c4_click.wav"]);
    WeaponPrecache::default()
}

fn precache_deagle(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_deagle.mdl");
    model(eng, "models/shield/v_shield_deagle.mdl");
    model(eng, "models/w_deagle.mdl");
    sounds(
        eng,
        &[
            "weapons/deagle-1.wav",
            "weapons/deagle-2.wav",
            "weapons/de_clipout.wav",
            "weapons/de_clipin.wav",
            "weapons/de_deploy.wav",
        ],
    );
    let shell = model(eng, "models/pshell.mdl");
    let fire = event(eng, "events/deagle.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_elite(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_elite.mdl");
    model(eng, "models/w_elite.mdl");
    sounds(
        eng,
        &[
            "weapons/elite_fire.wav",
            "weapons/elite_reloadstart.wav",
            "weapons/elite_leftclipin.wav",
            "weapons/elite_clipout.wav",
            "weapons/elite_sliderelease.wav",
            "weapons/elite_rightclipin.wav",
            "weapons/elite_deploy.wav",
        ],
    );
    let shell = model(eng, "models/pshell.mdl");
    let left = event(eng, "events/elite_left.sc");
    let right = event(eng, "events/elite_right.sc");
    WeaponPrecache {
        shell,
        events: [left, right],
    }
}

fn precache_famas(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_famas.mdl");
    model(eng, "models/w_famas.mdl");
    sounds(
        eng,
        &[
            "weapons/famas-1.wav",
            "weapons/famas-2.wav",
            "weapons/famas_clipout.wav",
            "weapons/famas_clipin.wav",
            "weapons/famas_boltpull.wav",
            "weapons/famas_boltslap.wav",
            "weapons/famas_forearm.wav",
            "weapons/famas-burst.wav",
        ],
    );
    let shell = model(eng, "models/rshell.mdl");
    let fire = event(eng, "events/famas.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_fiveseven(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_fiveseven.mdl");
    model(eng, "models/w_fiveseven.mdl");
    model(eng, "models/shield/v_shield_fiveseven.mdl");
    sounds(
        eng,
        &[
            "weapons/fiveseven-1.wav",
            "weapons/fiveseven_clipout.wav",
            "weapons/fiveseven_clipin.wav",
            "weapons/fiveseven_sliderelease.wav",
            "weapons/fiveseven_slidepull.wav",
        ],
    );
    let shell = model(eng, "models/pshell.mdl");
    let fire = event(eng, "events/fiveseven.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_flashbang(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_flashbang.mdl");
    model(eng, "models/shield/v_shield_flashbang.mdl");
    sounds(
        eng,
        &[
            "weapons/flashbang-1.wav",
            "weapons/flashbang-2.wav",
            "weapons/pinpull.wav",
        ],
    );
    WeaponPrecache::default()
}

fn precache_g3sg1(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_g3sg1.mdl");
    model(eng, "models/w_g3sg1.mdl");
    sounds(
        eng,
        &[
            "weapons/g3sg1-1.wav",
            "weapons/g3sg1_slide.wav",
            "weapons/g3sg1_clipin.wav",
            "weapons/g3sg1_clipout.wav",
            "weapons/zoom.wav",
        ],
    );
    let shell = model(eng, "models/rshell.mdl");
    let fire = event(eng, "events/g3sg1.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_galil(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_galil.mdl");
    model(eng, "models/w_galil.mdl");
    sounds(
        eng,
        &[
            "weapons/galil-1.wav",
            "weapons/galil-2.wav",
            "weapons/galil_clipout.wav",
            "weapons/galil_clipin.wav",
            "weapons/galil_boltpull.wav",
        ],
    );
    let shell = model(eng, "models/rshell.mdl");
    let fire = event(eng, "events/galil.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_glock18(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_glock18.mdl");
    model(eng, "models/w_glock18.mdl");
    model(eng, "models/shield/v_shield_glock18.mdl");
    sounds(
        eng,
        &[
            "weapons/glock18-1.wav",
            "weapons/glock18-2.wav",
            "weapons/clipout1.wav",
            "weapons/clipin1.wav",
            "weapons/sliderelease1.wav",
            "weapons/slideback1.wav",
            "weapons/357_cock1.wav",
            "weapons/de_clipin.wav",
            "weapons/de_clipout.wav",
        ],
    );
    let shell = model(eng, "models/pshell.mdl");
    let fire = event(eng, "events/glock18.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_hegrenade(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_hegrenade.mdl");
    model(eng, "models/shield/v_shield_hegrenade.mdl");
    sounds(
        eng,
        &[
            "weapons/hegrenade-1.wav",
            "weapons/hegrenade-2.wav",
            "weapons/he_bounce-1.wav",
            "weapons/pinpull.wav",
        ],
    );
    let fire = event(eng, "events/createexplo.sc");
    WeaponPrecache {
        shell: 0,
        events: [fire, 0],
    }
}

/// The game API damage constants at the end are not the original.
fn precache_knife(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_knife.mdl");
    model(eng, "models/shield/v_shield_knife.mdl");
    model(eng, "models/w_knife.mdl");
    sounds(
        eng,
        &[
            "weapons/knife_deploy1.wav",
            "weapons/knife_hit1.wav",
            "weapons/knife_hit2.wav",
            "weapons/knife_hit3.wav",
            "weapons/knife_hit4.wav",
            "weapons/knife_slash1.wav",
            "weapons/knife_slash2.wav",
            "weapons/knife_stab.wav",
            "weapons/knife_hitwall1.wav",
        ],
    );
    let fire = event(eng, "events/knife.sc");
    WeaponPrecache {
        shell: 0,
        events: [fire, 0],
    }
}

fn precache_m249(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_m249.mdl");
    model(eng, "models/w_m249.mdl");
    sounds(
        eng,
        &[
            "weapons/m249-1.wav",
            "weapons/m249-2.wav",
            "weapons/m249_boxout.wav",
            "weapons/m249_boxin.wav",
            "weapons/m249_chain.wav",
            "weapons/m249_coverup.wav",
            "weapons/m249_coverdown.wav",
        ],
    );
    let shell = model(eng, "models/rshell.mdl");
    let fire = event(eng, "events/m249.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_m3(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_m3.mdl");
    model(eng, "models/w_m3.mdl");
    let shell = model(eng, "models/shotgunshell.mdl");
    sounds(
        eng,
        &[
            "weapons/m3-1.wav",
            "weapons/m3_insertshell.wav",
            "weapons/m3_pump.wav",
            "weapons/reload1.wav",
            "weapons/reload3.wav",
        ],
    );
    let fire = event(eng, "events/m3.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_m4a1(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_m4a1.mdl");
    model(eng, "models/w_m4a1.mdl");
    sounds(
        eng,
        &[
            "weapons/m4a1-1.wav",
            "weapons/m4a1_unsil-1.wav",
            "weapons/m4a1_unsil-2.wav",
            "weapons/m4a1_clipin.wav",
            "weapons/m4a1_clipout.wav",
            "weapons/m4a1_boltpull.wav",
            "weapons/m4a1_deploy.wav",
            "weapons/m4a1_silencer_on.wav",
            "weapons/m4a1_silencer_off.wav",
        ],
    );
    let shell = model(eng, "models/rshell.mdl");
    let fire = event(eng, "events/m4a1.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_mac10(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_mac10.mdl");
    model(eng, "models/w_mac10.mdl");
    sounds(
        eng,
        &[
            "weapons/mac10-1.wav",
            "weapons/mac10_clipout.wav",
            "weapons/mac10_clipin.wav",
            "weapons/mac10_boltpull.wav",
        ],
    );
    let shell = model(eng, "models/pshell.mdl");
    let fire = event(eng, "events/mac10.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_mp5navy(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_mp5.mdl");
    model(eng, "models/w_mp5.mdl");
    sounds(
        eng,
        &[
            "weapons/mp5-1.wav",
            "weapons/mp5-2.wav",
            "weapons/mp5_clipout.wav",
            "weapons/mp5_clipin.wav",
            "weapons/mp5_slideback.wav",
        ],
    );
    let shell = model(eng, "models/pshell.mdl");
    let fire = event(eng, "events/mp5n.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_p228(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_p228.mdl");
    model(eng, "models/w_p228.mdl");
    model(eng, "models/shield/v_shield_p228.mdl");
    sounds(
        eng,
        &[
            "weapons/p228-1.wav",
            "weapons/p228_clipout.wav",
            "weapons/p228_clipin.wav",
            "weapons/p228_sliderelease.wav",
            "weapons/p228_slidepull.wav",
        ],
    );
    let shell = model(eng, "models/pshell.mdl");
    let fire = event(eng, "events/p228.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_p90(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_p90.mdl");
    model(eng, "models/w_p90.mdl");
    sounds(
        eng,
        &[
            "weapons/p90-1.wav",
            "weapons/p90_clipout.wav",
            "weapons/p90_clipin.wav",
            "weapons/p90_boltpull.wav",
            "weapons/p90_cliprelease.wav",
        ],
    );
    let shell = model(eng, "models/rshell.mdl");
    let fire = event(eng, "events/p90.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_scout(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_scout.mdl");
    model(eng, "models/w_scout.mdl");
    sounds(
        eng,
        &[
            "weapons/scout_fire-1.wav",
            "weapons/scout_bolt.wav",
            "weapons/scout_clipin.wav",
            "weapons/scout_clipout.wav",
            "weapons/zoom.wav",
        ],
    );
    let shell = model(eng, "models/rshell_big.mdl");
    let fire = event(eng, "events/scout.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_sg550(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_sg550.mdl");
    model(eng, "models/w_sg550.mdl");
    sounds(
        eng,
        &[
            "weapons/sg550-1.wav",
            "weapons/sg550_boltpull.wav",
            "weapons/sg550_clipin.wav",
            "weapons/sg550_clipout.wav",
            "weapons/zoom.wav",
        ],
    );
    let shell = model(eng, "models/rshell.mdl");
    let fire = event(eng, "events/sg550.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_sg552(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_sg552.mdl");
    model(eng, "models/w_sg552.mdl");
    sounds(
        eng,
        &[
            "weapons/sg552-1.wav",
            "weapons/sg552-2.wav",
            "weapons/sg552_clipout.wav",
            "weapons/sg552_clipin.wav",
            "weapons/sg552_boltpull.wav",
        ],
    );
    let shell = model(eng, "models/rshell.mdl");
    let fire = event(eng, "events/sg552.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_smokegrenade(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_smokegrenade.mdl");
    model(eng, "models/shield/v_shield_smokegrenade.mdl");
    sounds(eng, &["weapons/pinpull.wav", "weapons/sg_explode.wav"]);
    let fire = event(eng, "events/createsmoke.sc");
    WeaponPrecache {
        shell: 0,
        events: [fire, 0],
    }
}

fn precache_tmp(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_tmp.mdl");
    model(eng, "models/w_tmp.mdl");
    sounds(eng, &["weapons/tmp-1.wav", "weapons/tmp-2.wav"]);
    let shell = model(eng, "models/pshell.mdl");
    let fire = event(eng, "events/tmp.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_ump45(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_ump45.mdl");
    model(eng, "models/w_ump45.mdl");
    sounds(
        eng,
        &[
            "weapons/ump45-1.wav",
            "weapons/ump45_clipout.wav",
            "weapons/ump45_clipin.wav",
            "weapons/ump45_boltslap.wav",
        ],
    );
    let shell = model(eng, "models/pshell.mdl");
    let fire = event(eng, "events/ump45.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_usp(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_usp.mdl");
    model(eng, "models/w_usp.mdl");
    model(eng, "models/shield/v_shield_usp.mdl");
    sounds(
        eng,
        &[
            "weapons/usp1.wav",
            "weapons/usp2.wav",
            "weapons/usp_unsil-1.wav",
            "weapons/usp_clipout.wav",
            "weapons/usp_clipin.wav",
            "weapons/usp_silencer_on.wav",
            "weapons/usp_silencer_off.wav",
            "weapons/usp_sliderelease.wav",
            "weapons/usp_slideback.wav",
        ],
    );
    let shell = model(eng, "models/pshell.mdl");
    let fire = event(eng, "events/usp.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

fn precache_xm1014(eng: &mut dyn EngineApi) -> WeaponPrecache {
    model(eng, "models/v_xm1014.mdl");
    model(eng, "models/w_xm1014.mdl");
    let shell = model(eng, "models/shotgunshell.mdl");
    sounds(
        eng,
        &[
            "weapons/xm1014-1.wav",
            "weapons/reload1.wav",
            "weapons/reload3.wav",
        ],
    );
    let fire = event(eng, "events/xm1014.sc");
    WeaponPrecache {
        shell,
        events: [fire, 0],
    }
}

/// The entity is made with its classname, its class's Precache runs, and the entity is removed. The
/// edict numbers it takes and frees are the ones the original takes.
fn precache_other(eng: &mut dyn EngineApi, classname: &str, precache: ClassPrecacheFn) {
    let Some(e) = crate::factory::create_named(eng, classname) else {
        return;
    };
    precache(eng);
    eng.remove_entity(e);
}

/// The entity is made, the weapon's Precache runs and keeps its shell and events by id, the
/// item is registered (its ItemInfo, then its ammo names), and the entity is removed.
fn precache_other_weapon(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    classname: &str,
    id: WeaponId,
    precache: WeaponPrecacheFn,
) {
    let Some(e) = crate::factory::create_named(eng, classname) else {
        return;
    };
    game.weapon_precache[id as usize] = precache(eng);
    game.registry.register(id);
    eng.remove_entity(e);
}

/// The registry and the weapon table are built from nothing on every map, as `Q_memset` and
/// `giAmmoIndex = 0` do. The tail is the last part of the call.
pub(crate) fn weapons_precache(game: &mut GameState, eng: &mut dyn EngineApi) {
    game.registry.clear();

    // The common world objects.
    precache_other(eng, "item_suit", precache_item_suit);
    precache_other(eng, "item_battery", precache_item_battery);
    precache_other(eng, "item_antidote", precache_item_antidote);
    precache_other(eng, "item_security", precache_item_security);
    precache_other(eng, "item_longjump", precache_item_longjump);
    precache_other(eng, "item_kevlar", precache_item_kevlar);
    precache_other(eng, "item_assaultsuit", precache_item_assaultsuit);
    precache_other(eng, "item_thighpack", precache_item_thighpack);

    // awp magnum.
    precache_other_weapon(game, eng, "weapon_awp", WeaponId::Awp, precache_awp);
    precache_other(eng, "ammo_338magnum", precache_ammo_338magnum);

    precache_other_weapon(game, eng, "weapon_g3sg1", WeaponId::G3sg1, precache_g3sg1);
    precache_other_weapon(game, eng, "weapon_ak47", WeaponId::Ak47, precache_ak47);
    precache_other_weapon(game, eng, "weapon_scout", WeaponId::Scout, precache_scout);
    precache_other(eng, "ammo_762nato", precache_ammo_762nato);

    // m249.
    precache_other_weapon(game, eng, "weapon_m249", WeaponId::M249, precache_m249);
    precache_other(eng, "ammo_556natobox", precache_ammo_556natobox);

    precache_other_weapon(game, eng, "weapon_m4a1", WeaponId::M4a1, precache_m4a1);
    precache_other_weapon(game, eng, "weapon_sg552", WeaponId::Sg552, precache_sg552);
    precache_other_weapon(game, eng, "weapon_aug", WeaponId::Aug, precache_aug);
    precache_other_weapon(game, eng, "weapon_sg550", WeaponId::Sg550, precache_sg550);
    precache_other(eng, "ammo_556nato", precache_ammo_556nato);

    // shotgun.
    precache_other_weapon(game, eng, "weapon_m3", WeaponId::M3, precache_m3);
    precache_other_weapon(
        game,
        eng,
        "weapon_xm1014",
        WeaponId::Xm1014,
        precache_xm1014,
    );
    precache_other(eng, "ammo_buckshot", precache_ammo_buckshot);

    precache_other_weapon(game, eng, "weapon_usp", WeaponId::Usp, precache_usp);
    precache_other_weapon(game, eng, "weapon_mac10", WeaponId::Mac10, precache_mac10);
    precache_other_weapon(game, eng, "weapon_ump45", WeaponId::Ump45, precache_ump45);
    precache_other(eng, "ammo_45acp", precache_ammo_45acp);

    precache_other_weapon(
        game,
        eng,
        "weapon_fiveseven",
        WeaponId::FiveSeven,
        precache_fiveseven,
    );
    precache_other_weapon(game, eng, "weapon_p90", WeaponId::P90, precache_p90);
    precache_other(eng, "ammo_57mm", precache_ammo_57mm);

    // deagle.
    precache_other_weapon(
        game,
        eng,
        "weapon_deagle",
        WeaponId::Deagle,
        precache_deagle,
    );
    precache_other(eng, "ammo_50ae", precache_ammo_50ae);

    // p228.
    precache_other_weapon(game, eng, "weapon_p228", WeaponId::P228, precache_p228);
    precache_other(eng, "ammo_357sig", precache_ammo_357sig);

    // knife.
    precache_other_weapon(game, eng, "weapon_knife", WeaponId::Knife, precache_knife);

    precache_other_weapon(
        game,
        eng,
        "weapon_glock18",
        WeaponId::Glock18,
        precache_glock18,
    );
    precache_other_weapon(
        game,
        eng,
        "weapon_mp5navy",
        WeaponId::Mp5n,
        precache_mp5navy,
    );
    precache_other_weapon(game, eng, "weapon_tmp", WeaponId::Tmp, precache_tmp);
    precache_other_weapon(game, eng, "weapon_elite", WeaponId::Elite, precache_elite);
    precache_other(eng, "ammo_9mm", precache_ammo_9mm);

    precache_other_weapon(
        game,
        eng,
        "weapon_flashbang",
        WeaponId::Flashbang,
        precache_flashbang,
    );
    precache_other_weapon(
        game,
        eng,
        "weapon_hegrenade",
        WeaponId::HeGrenade,
        precache_hegrenade,
    );
    precache_other_weapon(
        game,
        eng,
        "weapon_smokegrenade",
        WeaponId::SmokeGrenade,
        precache_smokegrenade,
    );
    precache_other_weapon(game, eng, "weapon_c4", WeaponId::C4, precache_c4);
    precache_other_weapon(game, eng, "weapon_galil", WeaponId::Galil, precache_galil);
    precache_other_weapon(game, eng, "weapon_famas", WeaponId::Famas, precache_famas);

    // The container for dropped weapons is only from WeaponsPrecache in deathmatch. Training
    // already precached its model in its constructor.
    if game.is_multiplayer() {
        precache_other(eng, "weaponbox", precache_weaponbox);
    }

    // The sprites, models and sounds of the tail.
    game.fireball_model = model(eng, "sprites/zerogxplode.spr");
    game.wexplosion_model = model(eng, "sprites/WXplo1.spr");
    game.smoke_model = model(eng, "sprites/steam1.spr");
    game.bubbles_model = model(eng, "sprites/bubble.spr");
    game.blood_spray_model = model(eng, "sprites/bloodspray.spr");
    game.blood_drop_model = model(eng, "sprites/blood.spr");

    game.smoke_puff_model = model(eng, "sprites/smokepuff.spr");
    game.fireball2_model = model(eng, "sprites/eexplo.spr");
    game.fireball3_model = model(eng, "sprites/fexplo.spr");
    game.fireball4_model = model(eng, "sprites/fexplo1.spr");
    game.radio_model = model(eng, "sprites/radio.spr");

    game.ct_ghost_model = model(eng, "sprites/b-tele1.spr");
    game.t_ghost_model = model(eng, "sprites/c-tele1.spr");
    game.c4_glow_model = model(eng, "sprites/ledglow.spr");

    game.laser_model = model(eng, "sprites/laserbeam.spr");
    game.laser_dot_model = model(eng, "sprites/laserdot.spr");

    // Used by explosions.
    model(eng, "models/grenade.mdl");
    model(eng, "sprites/explode1.spr");

    sounds(
        eng,
        &[
            "weapons/debris1.wav",
            "weapons/debris2.wav",
            "weapons/debris3.wav",
            "weapons/grenade_hit1.wav",
            "weapons/grenade_hit2.wav",
            "weapons/grenade_hit3.wav",
            "weapons/bullet_hit1.wav",
            "weapons/bullet_hit2.wav",
            "items/weapondrop1.wav",
            "weapons/generic_reload.wav",
        ],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::Game;
    use gs_hooks::surface::{EngineApi, ForceType, GameDll};

    /// The ammo names of the registry, in slot order, as the original has them (info.rs,
    /// the_ammo_table_follows_the_precache_order).
    const AMMO: [&str; 14] = [
        "338Magnum",
        "762Nato",
        "556NatoBox",
        "556Nato",
        "buckshot",
        "45ACP",
        "57mm",
        "50AE",
        "357SIG",
        "9mm",
        "Flashbang",
        "HEGrenade",
        "SmokeGrenade",
        "C4",
    ];

    /// Spawns a worldspawn on edict 1 with the given keys, through the GameDll methods.
    fn spawn_worldspawn(game: &mut Game, eng: &mut Double) {
        game.key_value(eng, 1, "classname", "worldspawn");
        assert!(game.spawn(eng, 1));
    }

    /// The fixture's resources of one kind, in list order (resources[].kind, .name).
    fn fixture_names(kind: i64) -> Vec<String> {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../gs-engine/tests/fixtures/de_dust2_signon.json"
        );
        let text = std::fs::read_to_string(path).expect("the fixture");
        let fixture: serde_json::Value = serde_json::from_str(&text).expect("valid JSON");
        fixture["resources"]
            .as_array()
            .expect("a resources array")
            .iter()
            .filter(|r| r["kind"].as_i64() == Some(kind))
            .map(|r| r["name"].as_str().expect("a name").to_string())
            .collect()
    }

    /// The original order of the precache: the models from index 1 are the fixture's model
    /// resources after the map and its 42 submodels, up to and including explode1.spr
    /// (WeaponsPrecache's tail), and the sounds are the fixture's sound resources up to
    /// generic_reload.wav. The events are the fixture's events up to and including decal_reset.sc,
    /// which ClientPrecache precaches after WeaponsPrecache. The fixture is read at test time, so
    /// its names are not pasted here.
    #[test]
    fn the_world_precache_is_the_original_order_of_the_fixture() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        spawn_worldspawn(&mut game, &mut eng);

        let models = fixture_names(2);
        let explode = models
            .iter()
            .position(|m| m == "sprites/explode1.spr")
            .expect("explode1 in the fixture");
        let expected_models = &models[43..=explode];
        assert_eq!(&eng.models[1..=expected_models.len()], expected_models);

        let sounds = fixture_names(0);
        let generic = sounds
            .iter()
            .position(|s| s == "weapons/generic_reload.wav")
            .expect("generic_reload in the fixture");
        // The rest of the world precache follows (see the tail test), so this is a prefix.
        assert_eq!(&eng.precached_sounds[..=generic], &sounds[..=generic]);

        let events = fixture_names(5);
        let reset = events
            .iter()
            .position(|e| e == "events/decal_reset.sc")
            .expect("decal_reset in the fixture");
        assert_eq!(eng.event_names, events[..=reset]);
    }

    /// ClientPrecache, and the tail of CWorld::Precache, precache every fixture resource of the
    /// kinds tinyhlds makes: the models after the 42 submodels run to agibs.mdl, the sounds run to
    /// ric_conc-2.wav, the generics are the fixture's, and each event is the fixture's.
    #[test]
    fn the_world_precache_tail_matches_the_fixture() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        eng.map = "de_dust2".into();
        eng.files
            .insert("maps/de_dust2.txt".into(), b"briefing".to_vec());
        spawn_worldspawn(&mut game, &mut eng);

        let models = fixture_names(2);
        let agibs = models
            .iter()
            .position(|m| m == "models/agibs.mdl")
            .expect("agibs in the fixture");
        // The fixture is Valve's server. The original game adds the gas puff and leaves out what
        // only bots need when they are off.
        let mut expected = models[43..=agibs].to_vec();
        expected.retain(|m| m != "sprites/smoke.spr");
        let puffs = expected
            .iter()
            .position(|m| m == "sprites/fast_wallpuff1.spr")
            .expect("fast_wallpuff1 in the fixture");
        expected.insert(puffs, "sprites/gas_puff_01.spr".into());
        assert_eq!(&eng.models[1..=expected.len()], expected);

        let sounds = fixture_names(0);
        let ric = sounds
            .iter()
            .position(|s| s == "weapons/ric_conc-2.wav")
            .expect("ric_conc-2 in the fixture");
        // The sounds bots make are loaded only when bots are allowed.
        let bots_only = [
            "buttons/bell1.wav",
            "buttons/blip1.wav",
            "buttons/blip2.wav",
            "buttons/button11.wav",
            "buttons/latchunlocked2.wav",
            "buttons/lightswitch2.wav",
            "ambience/quail1.wav",
            "events/tutor_msg.wav",
            "events/enemy_died.wav",
            "events/friend_died.wav",
            "events/task_complete.wav",
        ];
        let mut without_bots = sounds[..=ric].to_vec();
        without_bots.retain(|s| !bots_only.contains(&s.as_str()));
        assert_eq!(eng.precached_sounds, without_bots);

        // maps/de_dust2.txt is the map's briefing, which CWorld::Spawn precaches after
        // CWorld::Precache, so it follows the scope arcs.
        assert_eq!(eng.generics, fixture_names(4));
        assert_eq!(eng.event_names, fixture_names(5));

        let mut game = Game::default();
        let mut eng = Double::new(64);
        crate::bots::tests::allow_bots(&mut game, &mut eng);
        eng.map = "de_dust2".into();
        spawn_worldspawn(&mut game, &mut eng);
        // the original game makes the quail a generic resource.
        let mut with_bots = sounds[..=ric].to_vec();
        with_bots.retain(|s| s != "ambience/quail1.wav");
        assert_eq!(eng.precached_sounds, with_bots);
        assert!(eng
            .generics
            .contains(&"sound/ambience/quail1.wav".to_string()));
        assert!(eng.models.contains(&"sprites/smoke.spr".to_string()));

        // CWorld::Precache sets the engine's light styles.
        assert_eq!(eng.light_styles.len(), 14);
        assert_eq!(eng.light_styles[4], (4, "mamamamamama".to_string()));
        assert_eq!(eng.light_styles[13], (63, "a".to_string()));
    }

    /// ClientPrecache forces 63 resources unmodified, in original order: the 10 player models first
    /// (the specify bounds of the player), the last the USP shield model.
    #[test]
    fn client_precache_forces_63_resources_from_the_player_model_to_the_shield() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        spawn_worldspawn(&mut game, &mut eng);

        assert_eq!(eng.forced.len(), 63);
        assert_eq!(
            eng.forced[0],
            (
                ForceType::ModelSpecifyBounds,
                [-38.0, -24.0, -41.0],
                [38.0, 24.0, 41.0],
                "models/player.mdl".to_string(),
            )
        );
        assert_eq!(
            eng.forced[62],
            (
                ForceType::ModelSpecifyBounds,
                [-16.0, -8.0, -54.0],
                [16.0, 6.0, 24.0],
                "models/shield/p_shield_usp.mdl".to_string(),
            )
        );
    }

    /// m_usResetDecals is the index of events/decal_reset.sc, the 1-based event index.
    #[test]
    fn decal_reset_is_the_event_index_of_the_fixture() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        spawn_worldspawn(&mut game, &mut eng);

        let events = fixture_names(5);
        let reset = events
            .iter()
            .position(|e| e == "events/decal_reset.sc")
            .expect("decal_reset in the fixture");
        assert_eq!(usize::from(game.state.decal_reset), reset + 1);
    }

    /// Each gDecals entry holds the index the engine gives its name.
    #[test]
    fn the_decal_table_holds_the_engine_index_of_each_name() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        for name in crate::decal::DECALS {
            eng.add_decal(name);
        }
        spawn_worldspawn(&mut game, &mut eng);

        for (i, name) in crate::decal::DECALS.iter().enumerate() {
            assert_eq!(game.state.decals.0[i], eng.decal_index(name), "{name}");
        }
    }

    /// The registry after worldspawn holds the ammo table of the original, the registration order
    /// of the original (45ACP is slot 6, found by any case), and a second worldspawn (a map change)
    /// gives the same table and the same indices.
    #[test]
    fn the_registry_and_the_indices_are_the_same_after_a_second_worldspawn() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        spawn_worldspawn(&mut game, &mut eng);

        for (i, &name) in AMMO.iter().enumerate() {
            assert_eq!(
                game.state.registry.ammo_index(Some(name)),
                i as i32 + 1,
                "{name}"
            );
        }
        assert_eq!(game.state.registry.ammo_index(Some("45acp")), 6);
        assert_eq!(game.state.registry.ammo_index(Some("nothing")), -1);

        let weapons = game.state.weapon_precache;
        let fire = game.state.weapon_precache[WeaponId::Glock18 as usize];
        assert_ne!(fire.events[0], 0, "the glock18 event is precached");
        let models_before = eng.models.clone();
        let sounds_before = eng.precached_sounds.clone();
        let events_before = eng.event_names.clone();

        spawn_worldspawn(&mut game, &mut eng);

        for (i, &name) in AMMO.iter().enumerate() {
            assert_eq!(game.state.registry.ammo_index(Some(name)), i as i32 + 1);
        }
        assert_eq!(game.state.weapon_precache, weapons);
        assert_eq!(eng.models, models_before);
        assert_eq!(eng.precached_sounds, sounds_before);
        assert_eq!(eng.event_names, events_before);
    }

    /// TEXTURETYPE_Init runs once per process (fTextureTypeInit): a second worldspawn does not read
    /// sound/materials.txt again.
    #[test]
    fn the_texture_types_are_read_once() {
        let mut game = Game::default();
        let mut eng = Double::new(64);
        eng.files
            .insert("sound/materials.txt".to_string(), b"M metal\n".to_vec());
        spawn_worldspawn(&mut game, &mut eng);
        let table = game.state.texture_types.as_ref().expect("the table");
        assert_eq!(table.find("metal"), b'M');

        eng.files
            .insert("sound/materials.txt".to_string(), b"C metal\n".to_vec());
        spawn_worldspawn(&mut game, &mut eng);
        let table = game.state.texture_types.as_ref().expect("the table");
        assert_eq!(
            table.find("metal"),
            b'M',
            "the second worldspawn kept the table"
        );
    }
}
