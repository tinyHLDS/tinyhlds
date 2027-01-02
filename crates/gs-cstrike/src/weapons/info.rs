//! ItemInfo of each weapon, the item and ammo registry of WeaponsPrecache, and the WeaponList
//! messages of WriteSigonMessages.
//!
//! Every constant below takes the values of one GetItemInfo in D/wpn_shared. The MAX_AMMO_*,
//! *_MAX_CLIP and *_WEIGHT values are the enums of D/weapontype.h (clip, weight, max ammo).

use gs_hooks::surface::{EngineApi, MsgDest};
use gs_proto::text::Text as _;

use super::{WeaponId, MAX_AMMO_SLOTS, MAX_WEAPONS};
use crate::player::{Ids, Msg};

/// ITEM_FLAG_LIMITINWORLD.
pub(crate) const ITEM_FLAG_LIMITINWORLD: i32 = 1 << 3;
/// ITEM_FLAG_EXHAUSTIBLE.
pub(crate) const ITEM_FLAG_EXHAUSTIBLE: i32 = 1 << 4;
/// ITEM_FLAG_NOFIREUNDERWATER.
const ITEM_FLAG_NOFIREUNDERWATER: i32 = 1 << 5;

/// `ItemInfo`. The ammo names are the spellings of the original, and a missing ammo or a missing
/// limit is None or -1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ItemInfo {
    pub(crate) slot: i32,
    pub(crate) position: i32,
    pub(crate) ammo1: Option<&'static str>,
    pub(crate) max_ammo1: i32,
    pub(crate) ammo2: Option<&'static str>,
    pub(crate) max_ammo2: i32,
    pub(crate) name: &'static str,
    pub(crate) max_clip: i32,
    pub(crate) id: WeaponId,
    pub(crate) flags: i32,
    pub(crate) weight: i32,
}

/// The item and ammo tables of WeaponsPrecache: `m_ItemInfoArray`, the ammo names of
/// `m_AmmoInfoArray` and `giAmmoIndex`. The ammo name of slot `i` is `ammo[i]`, and `ammo_count` is
/// the last slot used.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Registry {
    items: [Option<ItemInfo>; MAX_WEAPONS],
    ammo: [Option<&'static str>; MAX_AMMO_SLOTS],
    ammo_count: i32,
    /// What a script changed of an item, which lasts until the map changes.
    changed: [Option<ItemInfo>; MAX_WEAPONS],
}

impl Registry {
    /// The memsets and `giAmmoIndex = 0` of WeaponsPrecache. Every map starts from an empty table.
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// The ItemInfo of `id` as this map has it: what a script changed, else what the
    /// item's GetItemInfo answers.
    pub(crate) fn info(&self, id: WeaponId) -> Option<ItemInfo> {
        self.changed[id as usize].or_else(|| item_info(id))
    }

    /// iMaxClip of `id`, 0 for an id with no item.
    pub(crate) fn max_clip(&self, id: WeaponId) -> i32 {
        self.info(id).map_or(0, |info| info.max_clip)
    }

    /// Changes one field of the ItemInfo of `id`, after its range check.
    pub(crate) fn change(&mut self, id: WeaponId, field: &str, value: i32) -> Result<(), String> {
        let mut info = self.info(id).ok_or("no item has this class")?;
        check_field(field, value)?;
        let had = |limit: i32| match limit < 0 {
            true => Err(format!("this weapon has no {field}")),
            false => Ok(value),
        };
        match field {
            "clip" => info.max_clip = had(info.max_clip)?,
            "max_ammo" => info.max_ammo1 = had(info.max_ammo1)?,
            "slot" => info.slot = value - 1,
            "position" => info.position = value,
            "flags" => info.flags = value,
            _ => info.weight = value,
        }
        self.changed[id as usize] = Some(info);
        Ok(())
    }

    /// The registry half of UTIL_PrecacheOtherWeapon: the item is stored at its id, then its ammo
    /// names are added.
    pub(crate) fn register(&mut self, id: WeaponId) {
        let Some(info) = item_info(id) else {
            return;
        };
        self.items[info.id as usize] = Some(info);
        self.add_ammo(info.ammo1);
        self.add_ammo(info.ammo2);
    }

    /// An empty or missing name is skipped, a name already in the table (case-insensitive) is
    /// kept, and a new name takes the next slot. The slot counter wraps to 1 at MAX_AMMO_SLOTS.
    fn add_ammo(&mut self, name: Option<&'static str>) {
        let Some(name) = name.filter(|n| !n.is_empty()) else {
            return;
        };
        let known = (1..MAX_AMMO_SLOTS)
            .any(|i| self.ammo[i].is_some_and(|ammo| ammo.eq_ignore_ascii_case(name)));
        if known {
            return;
        }
        self.ammo_count += 1;
        if self.ammo_count >= MAX_AMMO_SLOTS as i32 {
            self.ammo_count = 1;
        }
        self.ammo[self.ammo_count as usize] = Some(name);
    }

    /// The carry limit of an ammo name, from the first registered item that has the name as
    /// its ammo1 or ammo2 (case-insensitive), or -1 for a name no item has.
    pub(crate) fn max_ammo_carry(&self, name: &str) -> i32 {
        for item in self.items.iter().flatten() {
            let info = self.info(item.id).unwrap_or(*item);
            if info
                .ammo1
                .is_some_and(|ammo| ammo.eq_ignore_ascii_case(name))
            {
                return info.max_ammo1;
            }
            if info
                .ammo2
                .is_some_and(|ammo| ammo.eq_ignore_ascii_case(name))
            {
                return info.max_ammo2;
            }
        }
        -1
    }

    /// The registered spelling of an ammo name, matched as the original `Q_stricmp` does.
    pub(crate) fn ammo_name(&self, name: &str) -> Option<&'static str> {
        self.ammo
            .iter()
            .flatten()
            .copied()
            .find(|ammo| ammo.eq_ignore_ascii_case(name))
    }

    /// The slot of an ammo name, case-insensitive, or -1 for None and for a name nobody
    /// registered.
    pub(crate) fn ammo_index(&self, name: Option<&str>) -> i32 {
        let Some(name) = name else {
            return -1;
        };
        (1..MAX_AMMO_SLOTS)
            .find(|&i| self.ammo[i].is_some_and(|ammo| ammo.eq_ignore_ascii_case(name)))
            .map_or(-1, |i| i as i32)
    }
}

/// The ItemInfo of a weapon, with its name, or None for an id with no GetItemInfo.
/// The bomb, the knife and the grenades have a row too.
pub(crate) fn item_info(id: WeaponId) -> Option<ItemInfo> {
    Some(match id {
        WeaponId::None | WeaponId::Glock => return None,
        WeaponId::P228 => P228,
        WeaponId::Scout => SCOUT,
        WeaponId::HeGrenade => HEGRENADE,
        WeaponId::Xm1014 => XM1014,
        WeaponId::C4 => C4,
        WeaponId::Mac10 => MAC10,
        WeaponId::Aug => AUG,
        WeaponId::SmokeGrenade => SMOKEGRENADE,
        WeaponId::Elite => ELITE,
        WeaponId::FiveSeven => FIVESEVEN,
        WeaponId::Ump45 => UMP45,
        WeaponId::Sg550 => SG550,
        WeaponId::Galil => GALIL,
        WeaponId::Famas => FAMAS,
        WeaponId::Usp => USP,
        WeaponId::Glock18 => GLOCK18,
        WeaponId::Awp => AWP,
        WeaponId::Mp5n => MP5N,
        WeaponId::M249 => M249,
        WeaponId::M3 => M3,
        WeaponId::M4a1 => M4A1,
        WeaponId::Tmp => TMP,
        WeaponId::G3sg1 => G3SG1,
        WeaponId::Flashbang => FLASHBANG,
        WeaponId::Deagle => DEAGLE,
        WeaponId::Sg552 => SG552,
        WeaponId::Ak47 => AK47,
        WeaponId::Knife => KNIFE,
        WeaponId::P90 => P90,
    })
}

/// One WeaponList message per registered item, in id order. The body is the classname, then
/// the bytes ammo1 index, max1, ammo2 index, max2, slot, position, id and flags. WRITE_BYTE
/// truncates, so -1 goes out as 255.
pub(crate) fn write_weapon_list(eng: &mut dyn EngineApi, ids: &Ids, registry: &Registry) {
    let kind = ids.get(Msg::WeaponList);
    for item in registry.items.iter().flatten() {
        write_weapon(eng, MsgDest::Init, kind, registry, item);
    }
}

/// The WeaponList of `item` as the registry has it now.
pub(crate) fn write_weapon(
    eng: &mut dyn EngineApi,
    dest: MsgDest,
    kind: u8,
    registry: &Registry,
    item: &ItemInfo,
) {
    let info = registry.info(item.id).unwrap_or(*item);
    write_weapon_as(eng, dest, kind, registry, &info, info.name);
}

/// The WeaponList of `info` under another name, whose `sprites/<name>.txt` the client reads.
pub(crate) fn write_weapon_as(
    eng: &mut dyn EngineApi,
    dest: MsgDest,
    kind: u8,
    registry: &Registry,
    info: &ItemInfo,
    name: &str,
) {
    let mut body = name.raw().to_vec();
    body.push(0);
    let bytes = [
        registry.ammo_index(info.ammo1),
        info.max_ammo1,
        registry.ammo_index(info.ammo2),
        info.max_ammo2,
        info.slot,
        info.position,
    ];
    body.extend(bytes.iter().map(|&b| b as u8));
    body.push(info.id as u8);
    body.push(info.flags as u8);
    eng.message(dest, kind, &body);
}

/// The WeaponList of every item a script changed, for a client that has the map's list only.
pub(crate) fn write_changed(eng: &mut dyn EngineApi, to: u16, ids: &Ids, registry: &Registry) {
    let kind = ids.get(Msg::WeaponList);
    for info in registry.changed.iter().flatten() {
        write_weapon(eng, MsgDest::One(to), kind, registry, info);
    }
}

/// The fields [`Registry::change`] writes, in the order [`fields`] has them.
pub(crate) const FIELDS: [&str; 6] = ["clip", "max_ammo", "slot", "position", "flags", "weight"];

/// The numbers of `info` a script reads.
pub(crate) fn fields(info: &ItemInfo) -> [i32; 6] {
    [
        info.max_clip,
        info.max_ammo1,
        info.slot + 1,
        info.position,
        info.flags,
        info.weight,
    ]
}

/// The weapon classes a script changed, for the plugins to read.
pub(crate) fn changed_fields(registry: &Registry) -> impl Iterator<Item = (u8, [i32; 6])> + '_ {
    let changed = registry.changed.iter().flatten();
    changed.map(|info| (info.id as u8, fields(info)))
}

/// The item of the class `class`.
pub(crate) fn item_of_class(class: &str) -> Option<ItemInfo> {
    let mut all = WeaponId::ALL.into_iter().filter_map(item_info);
    all.find(|info| info.name == class)
}

/// The range of each field [`Registry::change`] writes. A WeaponList carries bytes, and the
/// client's HUD holds 5 slots of 32 places.
pub(crate) fn check_field(field: &str, value: i32) -> Result<(), String> {
    let range = match field {
        "clip" => 1..=254,
        "max_ammo" => 0..=254,
        "slot" => 1..=5,
        "position" => 0..=31,
        "flags" => 0..=255,
        "weight" => 0..=10_000,
        _ => return Err(format!("an item has no field {field:?}")),
    };
    match range.contains(&value) {
        true => Ok(()),
        false => Err(format!(
            "{field}: {} to {} is expected",
            range.start(),
            range.end()
        )),
    }
}

const P228: ItemInfo = ItemInfo {
    slot: 1,
    position: 3,
    ammo1: Some("357SIG"),
    max_ammo1: 52,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_p228",
    max_clip: 13,
    id: WeaponId::P228,
    flags: 0,
    weight: 5,
};

const SCOUT: ItemInfo = ItemInfo {
    slot: 0,
    position: 9,
    ammo1: Some("762Nato"),
    max_ammo1: 90,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_scout",
    max_clip: 10,
    id: WeaponId::Scout,
    flags: 0,
    weight: 30,
};

/// Its row of g_weaponInfo_default gives MAX_AMMO_HEGRENADE (1) and WEAPON_NOCLIP (-1), and the
/// fallbacks are the same.
const HEGRENADE: ItemInfo = ItemInfo {
    slot: 3,
    position: 1,
    ammo1: Some("HEGrenade"),
    max_ammo1: 1,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_hegrenade",
    max_clip: -1,
    id: WeaponId::HeGrenade,
    flags: ITEM_FLAG_LIMITINWORLD | ITEM_FLAG_EXHAUSTIBLE,
    weight: 2,
};

const XM1014: ItemInfo = ItemInfo {
    slot: 0,
    position: 12,
    ammo1: Some("buckshot"),
    max_ammo1: 32,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_xm1014",
    max_clip: 7,
    id: WeaponId::Xm1014,
    flags: ITEM_FLAG_NOFIREUNDERWATER,
    weight: 20,
};

const C4: ItemInfo = ItemInfo {
    slot: 4,
    position: 3,
    ammo1: Some("C4"),
    max_ammo1: 1,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_c4",
    max_clip: -1,
    id: WeaponId::C4,
    flags: ITEM_FLAG_LIMITINWORLD | ITEM_FLAG_EXHAUSTIBLE,
    weight: 3,
};

const MAC10: ItemInfo = ItemInfo {
    slot: 0,
    position: 13,
    ammo1: Some("45acp"),
    max_ammo1: 100,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_mac10",
    max_clip: 30,
    id: WeaponId::Mac10,
    flags: 0,
    weight: 25,
};

const AUG: ItemInfo = ItemInfo {
    slot: 0,
    position: 14,
    ammo1: Some("556Nato"),
    max_ammo1: 90,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_aug",
    max_clip: 30,
    id: WeaponId::Aug,
    flags: 0,
    weight: 25,
};

/// The grenade fallbacks, as for HEGRENADE: MAX_AMMO_SMOKEGRENADE (1) and WEAPON_NOCLIP.
const SMOKEGRENADE: ItemInfo = ItemInfo {
    slot: 3,
    position: 3,
    ammo1: Some("SmokeGrenade"),
    max_ammo1: 1,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_smokegrenade",
    max_clip: -1,
    id: WeaponId::SmokeGrenade,
    flags: ITEM_FLAG_LIMITINWORLD | ITEM_FLAG_EXHAUSTIBLE,
    weight: 1,
};

const ELITE: ItemInfo = ItemInfo {
    slot: 1,
    position: 5,
    ammo1: Some("9mm"),
    max_ammo1: 120,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_elite",
    max_clip: 30,
    id: WeaponId::Elite,
    flags: 0,
    weight: 5,
};

const FIVESEVEN: ItemInfo = ItemInfo {
    slot: 1,
    position: 6,
    ammo1: Some("57mm"),
    max_ammo1: 100,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_fiveseven",
    max_clip: 20,
    id: WeaponId::FiveSeven,
    flags: 0,
    weight: 5,
};

const UMP45: ItemInfo = ItemInfo {
    slot: 0,
    position: 15,
    ammo1: Some("45acp"),
    max_ammo1: 100,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_ump45",
    max_clip: 25,
    id: WeaponId::Ump45,
    flags: 0,
    weight: 25,
};

const SG550: ItemInfo = ItemInfo {
    slot: 0,
    position: 16,
    ammo1: Some("556Nato"),
    max_ammo1: 90,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_sg550",
    max_clip: 30,
    id: WeaponId::Sg550,
    flags: 0,
    weight: 20,
};

const GALIL: ItemInfo = ItemInfo {
    slot: 0,
    position: 17,
    ammo1: Some("556Nato"),
    max_ammo1: 90,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_galil",
    max_clip: 35,
    id: WeaponId::Galil,
    flags: ITEM_FLAG_NOFIREUNDERWATER,
    weight: 25,
};

const FAMAS: ItemInfo = ItemInfo {
    slot: 0,
    position: 18,
    ammo1: Some("556Nato"),
    max_ammo1: 90,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_famas",
    max_clip: 25,
    id: WeaponId::Famas,
    flags: ITEM_FLAG_NOFIREUNDERWATER,
    weight: 75,
};

const USP: ItemInfo = ItemInfo {
    slot: 1,
    position: 4,
    ammo1: Some("45acp"),
    max_ammo1: 100,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_usp",
    max_clip: 12,
    id: WeaponId::Usp,
    flags: 0,
    weight: 5,
};

const GLOCK18: ItemInfo = ItemInfo {
    slot: 1,
    position: 2,
    ammo1: Some("9mm"),
    max_ammo1: 120,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_glock18",
    max_clip: 20,
    id: WeaponId::Glock18,
    flags: 0,
    weight: 5,
};

const AWP: ItemInfo = ItemInfo {
    slot: 0,
    position: 2,
    ammo1: Some("338Magnum"),
    max_ammo1: 30,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_awp",
    max_clip: 10,
    id: WeaponId::Awp,
    flags: 0,
    weight: 30,
};

const MP5N: ItemInfo = ItemInfo {
    slot: 0,
    position: 7,
    ammo1: Some("9mm"),
    max_ammo1: 120,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_mp5navy",
    max_clip: 30,
    id: WeaponId::Mp5n,
    flags: 0,
    weight: 25,
};

const M249: ItemInfo = ItemInfo {
    slot: 0,
    position: 4,
    ammo1: Some("556NatoBox"),
    max_ammo1: 200,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_m249",
    max_clip: 100,
    id: WeaponId::M249,
    flags: 0,
    weight: 25,
};

const M3: ItemInfo = ItemInfo {
    slot: 0,
    position: 5,
    ammo1: Some("buckshot"),
    max_ammo1: 32,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_m3",
    max_clip: 8,
    id: WeaponId::M3,
    flags: ITEM_FLAG_NOFIREUNDERWATER,
    weight: 20,
};

const M4A1: ItemInfo = ItemInfo {
    slot: 0,
    position: 6,
    ammo1: Some("556Nato"),
    max_ammo1: 90,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_m4a1",
    max_clip: 30,
    id: WeaponId::M4a1,
    flags: 0,
    weight: 25,
};

const TMP: ItemInfo = ItemInfo {
    slot: 0,
    position: 11,
    ammo1: Some("9mm"),
    max_ammo1: 120,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_tmp",
    max_clip: 30,
    id: WeaponId::Tmp,
    flags: 0,
    weight: 25,
};

const G3SG1: ItemInfo = ItemInfo {
    slot: 0,
    position: 3,
    ammo1: Some("762Nato"),
    max_ammo1: 90,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_g3sg1",
    max_clip: 20,
    id: WeaponId::G3sg1,
    flags: 0,
    weight: 20,
};

/// The grenade fallbacks, as for HEGRENADE: MAX_AMMO_FLASHBANG (2) and WEAPON_NOCLIP.
const FLASHBANG: ItemInfo = ItemInfo {
    slot: 3,
    position: 2,
    ammo1: Some("Flashbang"),
    max_ammo1: 2,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_flashbang",
    max_clip: -1,
    id: WeaponId::Flashbang,
    flags: ITEM_FLAG_LIMITINWORLD | ITEM_FLAG_EXHAUSTIBLE,
    weight: 1,
};

const DEAGLE: ItemInfo = ItemInfo {
    slot: 1,
    position: 1,
    ammo1: Some("50AE"),
    max_ammo1: 35,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_deagle",
    max_clip: 7,
    id: WeaponId::Deagle,
    flags: 0,
    weight: 7,
};

const SG552: ItemInfo = ItemInfo {
    slot: 0,
    position: 10,
    ammo1: Some("556Nato"),
    max_ammo1: 90,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_sg552",
    max_clip: 30,
    id: WeaponId::Sg552,
    flags: 0,
    weight: 25,
};

const AK47: ItemInfo = ItemInfo {
    slot: 0,
    position: 1,
    ammo1: Some("762Nato"),
    max_ammo1: 90,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_ak47",
    max_clip: 30,
    id: WeaponId::Ak47,
    flags: 0,
    weight: 25,
};

/// No ammo, so both ammo indices are -1.
const KNIFE: ItemInfo = ItemInfo {
    slot: 2,
    position: 1,
    ammo1: None,
    max_ammo1: -1,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_knife",
    max_clip: -1,
    id: WeaponId::Knife,
    flags: 0,
    weight: 0,
};

const P90: ItemInfo = ItemInfo {
    slot: 0,
    position: 8,
    ammo1: Some("57mm"),
    max_ammo1: 100,
    ammo2: None,
    max_ammo2: -1,
    name: "weapon_p90",
    max_clip: 50,
    id: WeaponId::P90,
    flags: 0,
    weight: 26,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::player::usermsg;

    /// The order of the UTIL_PrecacheOtherWeapon lines of WeaponsPrecache.
    const PRECACHE_ORDER: [WeaponId; 29] = [
        WeaponId::Awp,
        WeaponId::G3sg1,
        WeaponId::Ak47,
        WeaponId::Scout,
        WeaponId::M249,
        WeaponId::M4a1,
        WeaponId::Sg552,
        WeaponId::Aug,
        WeaponId::Sg550,
        WeaponId::M3,
        WeaponId::Xm1014,
        WeaponId::Usp,
        WeaponId::Mac10,
        WeaponId::Ump45,
        WeaponId::FiveSeven,
        WeaponId::P90,
        WeaponId::Deagle,
        WeaponId::P228,
        WeaponId::Knife,
        WeaponId::Glock18,
        WeaponId::Mp5n,
        WeaponId::Tmp,
        WeaponId::Elite,
        WeaponId::Flashbang,
        WeaponId::HeGrenade,
        WeaponId::SmokeGrenade,
        WeaponId::C4,
        WeaponId::Galil,
        WeaponId::Famas,
    ];

    fn precached() -> Registry {
        let mut registry = Registry::default();
        for id in PRECACHE_ORDER {
            registry.register(id);
        }
        registry
    }

    /// The WeaponList bodies that ServerActivate sends for a registry.
    fn weapon_lists(registry: &Registry) -> Vec<Vec<u8>> {
        let mut eng = Double::new(1);
        let ids = usermsg::link(&mut eng);
        eng.sent.clear();
        write_weapon_list(&mut eng, &ids, registry);
        let kind = ids.get(Msg::WeaponList);
        eng.sent
            .into_iter()
            .filter(|(dest, k, _)| *dest == MsgDest::Init && *k == kind)
            .map(|(_, _, body)| body)
            .collect()
    }

    /// The ammo table of WeaponsPrecache, in slot order (the registrations with
    /// AddAmmoNameToAmmoRegistry). Slot 6 is "45acp", and the ammo boxes' "45ACP" finds it.
    #[test]
    fn the_ammo_table_follows_the_precache_order() {
        let registry = precached();
        let names: Vec<_> = (1..=14).map(|i| registry.ammo[i].unwrap()).collect();
        assert_eq!(
            names,
            [
                "338Magnum",
                "762Nato",
                "556NatoBox",
                "556Nato",
                "buckshot",
                "45acp",
                "57mm",
                "50AE",
                "357SIG",
                "9mm",
                "Flashbang",
                "HEGrenade",
                "SmokeGrenade",
                "C4",
            ]
        );
        assert_eq!(registry.ammo[15], None);
        assert_eq!(registry.ammo_index(Some("45ACP")), 6);
        assert_eq!(registry.ammo_index(Some("nothing")), -1);
        assert_eq!(registry.ammo_index(None), -1);
    }

    /// The usp's WeaponList body, byte for byte: the classname, the.45 index 6, 100 rounds, no
    /// secondary ammo (-1, sent as 255), slot 1, position 4, id 16, no flags (WriteSigonMessages).
    #[test]
    fn the_usp_weapon_list_body_is_byte_for_byte() {
        let bodies = weapon_lists(&precached());
        let mut want = b"weapon_usp\0".to_vec();
        want.extend_from_slice(&[6, 100, 255, 255, 1, 4, 16, 0]);
        assert!(bodies.contains(&want), "usp body {:?}", bodies);
    }

    /// The knife's WeaponList body, byte for byte: no ammo in either slot, so 255 for each index
    /// and each max of -1, slot 2, position 1, id 29, no flags (WriteSigonMessages).
    #[test]
    fn the_knife_weapon_list_body_is_byte_for_byte() {
        let bodies = weapon_lists(&precached());
        let mut want = b"weapon_knife\0".to_vec();
        want.extend_from_slice(&[255, 255, 255, 255, 2, 1, 29, 0]);
        assert!(bodies.contains(&want), "knife body {:?}", bodies);
    }

    /// WriteSigonMessages sends one WeaponList per weapon with an ItemInfo, in id order (the loop
    /// over MAX_WEAPONS). That is 29: every id but Glock.
    #[test]
    fn one_weapon_list_per_weapon_in_id_order() {
        let bodies = weapon_lists(&precached());
        assert_eq!(bodies.len(), 29);
        let ids: Vec<u8> = bodies.iter().map(|b| b[b.len() - 2]).collect();
        let want: Vec<u8> = (1..=30).filter(|&id| id != 2).collect();
        assert_eq!(ids, want);
    }

    /// WeaponsPrecache clears both tables and `giAmmoIndex` before it precaches, so a second
    /// precache after `clear` gives the same table.
    #[test]
    fn a_second_precache_after_clear_gives_the_same_table() {
        let fresh = precached();
        let mut registry = precached();
        registry.clear();
        assert_eq!(registry, Registry::default());
        for id in PRECACHE_ORDER {
            registry.register(id);
        }
        assert_eq!(registry, fresh);
        assert_eq!(weapon_lists(&registry), weapon_lists(&fresh));
    }

    /// The grenades carry their MAX_AMMO and have no clip.
    #[test]
    fn grenades_carry_their_max_ammo_and_no_clip() {
        let hegrenade = item_info(WeaponId::HeGrenade).expect("HE grenade has an ItemInfo");
        assert_eq!((hegrenade.max_ammo1, hegrenade.max_clip), (1, -1));
        let flashbang = item_info(WeaponId::Flashbang).expect("flashbang has an ItemInfo");
        assert_eq!((flashbang.max_ammo1, flashbang.max_clip), (2, -1));
    }
}
