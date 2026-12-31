//! The static weapon data of the original: the weapon ids, each weapon's ItemInfo, and the item and
//! ammo registry that WeaponsPrecache builds for a map. The weapons' behaviour is in the files
//! beside this one.

pub(crate) mod ammo;
pub(crate) mod base;
pub(crate) mod info;
pub(crate) mod inventory;
pub(crate) mod kick;
pub(crate) mod precache;
pub(crate) mod select;

pub(crate) mod ak47;
pub(crate) mod alias;
pub(crate) mod aug;
pub(crate) mod awp;
pub(crate) mod c4;
pub(crate) mod deagle;
pub(crate) mod elite;
pub(crate) mod famas;
pub(crate) mod fiveseven;
#[cfg(test)]
mod flash_smoke_tests;
pub(crate) mod flashbang;
pub(crate) mod g3sg1;
pub(crate) mod galil;
pub(crate) mod glock18;
pub(crate) mod hegrenade;
#[cfg(test)]
mod hegrenade_tests;
pub(crate) mod knife;
pub(crate) mod m249;
pub(crate) mod m3;
pub(crate) mod m4a1;
pub(crate) mod mac10;
pub(crate) mod mp5navy;
pub(crate) mod p228;
pub(crate) mod p90;
pub(crate) mod scout;
pub(crate) mod sg550;
pub(crate) mod sg552;
#[cfg(test)]
mod shield_tests;
pub(crate) mod smokegrenade;
pub(crate) mod tmp;
pub(crate) mod ump45;
pub(crate) mod usp;
pub(crate) mod xm1014;

#[cfg(test)]
mod ground_tests;

#[cfg(test)]
mod guns_tests;

#[cfg(test)]
mod shotgun_tests;

#[cfg(test)]
pub(crate) mod smg_test;

pub(crate) use ak47::spawn as spawn_ak47;
pub(crate) use aug::spawn as spawn_aug;
pub(crate) use awp::spawn as spawn_awp;
pub(crate) use famas::spawn as spawn_famas;
pub(crate) use flashbang::spawn as spawn_flashbang;
pub(crate) use g3sg1::spawn as spawn_g3sg1;
pub(crate) use galil::spawn as spawn_galil;
pub(crate) use hegrenade::spawn as spawn_hegrenade;
pub(crate) use m249::spawn as spawn_m249;
pub(crate) use m4a1::spawn as spawn_m4a1;
pub(crate) use mac10::spawn as spawn_mac10;
pub(crate) use mp5navy::spawn as spawn_mp5navy;
pub(crate) use p90::spawn as spawn_p90;
pub(crate) use scout::spawn as spawn_scout;
pub(crate) use sg550::spawn as spawn_sg550;
pub(crate) use sg552::spawn as spawn_sg552;
pub(crate) use smokegrenade::spawn as spawn_smokegrenade;
pub(crate) use tmp::spawn as spawn_tmp;
pub(crate) use ump45::spawn as spawn_ump45;

pub(crate) use base::Weapons;
pub(crate) use info::{item_info, write_weapon_list, Registry};

/// `MAX_WEAPONS`: the size of the item table, indexed by weapon id.
pub(crate) const MAX_WEAPONS: usize = 32;
/// `MAX_AMMO_SLOTS`: the size of the ammo table. Index 0 is unused.
pub(crate) const MAX_AMMO_SLOTS: usize = 32;

/// `WeaponIdType`. Glock (2) is a valid id, but the original has no GetItemInfo for it, so
/// `item_info` returns None for it.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WeaponId {
    None = 0,
    P228 = 1,
    Glock = 2,
    Scout = 3,
    HeGrenade = 4,
    Xm1014 = 5,
    C4 = 6,
    Mac10 = 7,
    Aug = 8,
    SmokeGrenade = 9,
    Elite = 10,
    FiveSeven = 11,
    Ump45 = 12,
    Sg550 = 13,
    Galil = 14,
    Famas = 15,
    Usp = 16,
    Glock18 = 17,
    Awp = 18,
    Mp5n = 19,
    M249 = 20,
    M3 = 21,
    M4a1 = 22,
    Tmp = 23,
    G3sg1 = 24,
    Flashbang = 25,
    Deagle = 26,
    Sg552 = 27,
    Ak47 = 28,
    Knife = 29,
    P90 = 30,
}

impl WeaponId {
    /// Every id, in value order.
    pub(crate) const ALL: [WeaponId; 31] = [
        WeaponId::None,
        WeaponId::P228,
        WeaponId::Glock,
        WeaponId::Scout,
        WeaponId::HeGrenade,
        WeaponId::Xm1014,
        WeaponId::C4,
        WeaponId::Mac10,
        WeaponId::Aug,
        WeaponId::SmokeGrenade,
        WeaponId::Elite,
        WeaponId::FiveSeven,
        WeaponId::Ump45,
        WeaponId::Sg550,
        WeaponId::Galil,
        WeaponId::Famas,
        WeaponId::Usp,
        WeaponId::Glock18,
        WeaponId::Awp,
        WeaponId::Mp5n,
        WeaponId::M249,
        WeaponId::M3,
        WeaponId::M4a1,
        WeaponId::Tmp,
        WeaponId::G3sg1,
        WeaponId::Flashbang,
        WeaponId::Deagle,
        WeaponId::Sg552,
        WeaponId::Ak47,
        WeaponId::Knife,
        WeaponId::P90,
    ];
}
