//! The weapon names of bot profiles and bot commands, and the weapon classes.

use super::WeaponId;

/// WEAPON_SHIELDGUN: the shield's id. It is no CBasePlayerItem, so `WeaponId` does not have it.
pub(crate) const WEAPON_SHIELDGUN: i32 = 99;

/// WeaponClassType.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WeaponClass {
    None,
    Knife,
    Pistol,
    Grenade,
    SubMachineGun,
    Shotgun,
    MachineGun,
    Rifle,
    SniperRifle,
}

impl WeaponClass {
    /// The class of a number, as the scripts of the bots name it.
    pub(crate) fn from_number(number: i32) -> Option<WeaponClass> {
        use WeaponClass::*;
        let all = [
            None,
            Knife,
            Pistol,
            Grenade,
            SubMachineGun,
            Shotgun,
            MachineGun,
            Rifle,
            SniperRifle,
        ];
        all.into_iter().find(|&class| class as i32 == number)
    }

    /// The classes of primary weapons, as BotProfile::HasPrimaryPreference lists them.
    pub(crate) fn is_primary(self) -> bool {
        use WeaponClass::*;
        matches!(
            self,
            SubMachineGun | Shotgun | MachineGun | Rifle | SniperRifle
        )
    }
}

/// g_weaponAliasInfo, each with the class g_weaponClassAliasInfo has for the same alias. The first
/// row of an id gives the id its alias.
const ALIASES: [(&str, i32, WeaponClass); 38] = {
    use WeaponClass::*;
    [
        ("p228", WeaponId::P228 as i32, Pistol),
        ("???", WeaponId::Glock as i32, Pistol),
        ("scout", WeaponId::Scout as i32, SniperRifle),
        ("hegren", WeaponId::HeGrenade as i32, Grenade),
        ("xm1014", WeaponId::Xm1014 as i32, Shotgun),
        ("c4", WeaponId::C4 as i32, Grenade),
        ("mac10", WeaponId::Mac10 as i32, SubMachineGun),
        ("aug", WeaponId::Aug as i32, Rifle),
        ("sgren", WeaponId::SmokeGrenade as i32, Grenade),
        ("elites", WeaponId::Elite as i32, Pistol),
        ("fn57", WeaponId::FiveSeven as i32, Pistol),
        ("ump45", WeaponId::Ump45 as i32, SubMachineGun),
        ("sg550", WeaponId::Sg550 as i32, SniperRifle),
        ("galil", WeaponId::Galil as i32, Rifle),
        ("famas", WeaponId::Famas as i32, Rifle),
        ("usp", WeaponId::Usp as i32, Pistol),
        ("glock", WeaponId::Glock18 as i32, Pistol),
        ("awp", WeaponId::Awp as i32, SniperRifle),
        ("mp5", WeaponId::Mp5n as i32, SubMachineGun),
        ("m249", WeaponId::M249 as i32, MachineGun),
        ("m3", WeaponId::M3 as i32, Shotgun),
        ("m4a1", WeaponId::M4a1 as i32, Rifle),
        ("tmp", WeaponId::Tmp as i32, SubMachineGun),
        ("g3sg1", WeaponId::G3sg1 as i32, SniperRifle),
        ("flash", WeaponId::Flashbang as i32, Grenade),
        ("deagle", WeaponId::Deagle as i32, Pistol),
        ("sg552", WeaponId::Sg552 as i32, Rifle),
        ("ak47", WeaponId::Ak47 as i32, Rifle),
        ("knife", WeaponId::Knife as i32, Knife),
        ("p90", WeaponId::P90 as i32, SubMachineGun),
        ("shield", WEAPON_SHIELDGUN, Pistol),
        ("none", WeaponId::None as i32, None),
        ("grenade", WeaponId::HeGrenade as i32, Grenade),
        ("hegrenade", WeaponId::HeGrenade as i32, Grenade),
        ("glock18", WeaponId::Glock18 as i32, Pistol),
        ("elite", WeaponId::Elite as i32, Pistol),
        ("fiveseven", WeaponId::FiveSeven as i32, Pistol),
        ("mp5navy", WeaponId::Mp5n as i32, SubMachineGun),
    ]
};

pub(crate) fn alias_to_weapon_id(alias: &str) -> i32 {
    let row = ALIASES.iter().find(|r| r.0.eq_ignore_ascii_case(alias));
    row.map_or(WeaponId::None as i32, |r| r.1)
}

/// The rows of g_weaponClassAliasInfo that name a class and no weapon.
const CLASS_ALIASES: [(&str, WeaponClass); 6] = [
    ("pistol", WeaponClass::Pistol),
    ("SMG", WeaponClass::SubMachineGun),
    ("machinegun", WeaponClass::MachineGun),
    ("shotgun", WeaponClass::Shotgun),
    ("rifle", WeaponClass::Rifle),
    ("sniper", WeaponClass::SniperRifle),
];

pub(crate) fn alias_to_weapon_class(alias: &str) -> WeaponClass {
    let weapons = ALIASES.iter().map(|r| (r.0, r.2));
    let mut rows = weapons.chain(CLASS_ALIASES);
    let row = rows.find(|r| r.0.eq_ignore_ascii_case(alias));
    row.map_or(WeaponClass::None, |r| r.1)
}

pub(crate) fn weapon_id_to_alias(id: i32) -> Option<&'static str> {
    ALIASES.iter().find(|r| r.1 == id).map(|r| r.0)
}

pub(crate) fn weapon_class(id: i32) -> WeaponClass {
    ALIASES
        .iter()
        .find(|r| r.1 == id)
        .map_or(WeaponClass::None, |r| r.2)
}

/// `item` is an armoury item (ArmouryItemPack), whose numbers are no weapon ids. The armour and the
/// shield have no class.
pub(crate) fn armoury_class(item: i32) -> WeaponClass {
    match item {
        0..=3 | 23 => WeaponClass::SubMachineGun,
        4..=7 | 20 | 22 => WeaponClass::Rifle,
        8..=10 | 21 => WeaponClass::SniperRifle,
        11 | 12 => WeaponClass::Shotgun,
        13 => WeaponClass::MachineGun,
        14 | 15 | 18 => WeaponClass::Grenade,
        24..=29 => WeaponClass::Pistol,
        _ => WeaponClass::None,
    }
}
