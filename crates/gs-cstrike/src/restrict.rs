//! HasRestrictItem: the game restricts nothing, and a plugin may.

use gs_hooks::surface::EngineApi;

/// The ItemIDs that are no WeaponIdType. A weapon's ItemID is its WeaponIdType.
pub(crate) const ITEM_SHIELDGUN: i32 = 0;
pub(crate) const ITEM_NVG: i32 = 31;
pub(crate) const ITEM_DEFUSEKIT: i32 = 32;
pub(crate) const ITEM_KEVLAR: i32 = 33;
pub(crate) const ITEM_ASSAULT: i32 = 34;
pub(crate) const ITEM_LONGJUMP: i32 = 35;
pub(crate) const ITEM_SODACAN: i32 = 36;
pub(crate) const ITEM_HEALTHKIT: i32 = 37;
pub(crate) const ITEM_ANTIDOTE: i32 = 38;
pub(crate) const ITEM_BATTERY: i32 = 39;

/// ItemRestType.
pub(crate) const ITEM_TYPE_BUYING: i32 = 0;
pub(crate) const ITEM_TYPE_TOUCHED: i32 = 1;
pub(crate) const ITEM_TYPE_EQUIPPED: i32 = 2;

pub(crate) fn has_restrict_item(
    eng: &mut dyn EngineApi,
    player: u16,
    item: i32,
    kind: i32,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks
        .has_restrict_item
        .dispatch(&mut (), eng, player, item, kind, |_, _, _, _, _| false)
}

pub(crate) fn item_id_by_name(name: &str) -> Option<i32> {
    let other = [
        ("weapon_shield", ITEM_SHIELDGUN),
        ("weapon_glock", 2),
        ("item_thighpack", ITEM_DEFUSEKIT),
        ("item_kevlar", ITEM_KEVLAR),
        ("item_assaultsuit", ITEM_ASSAULT),
        ("item_longjump", ITEM_LONGJUMP),
        ("item_healthkit", ITEM_HEALTHKIT),
        ("item_antidote", ITEM_ANTIDOTE),
        ("item_battery", ITEM_BATTERY),
    ];
    let weapon = || {
        crate::weapons::WeaponId::ALL
            .into_iter()
            .find(|&id| crate::weapons::item_info(id).is_some_and(|info| info.name == name))
            .map(|id| id as i32)
    };
    other
        .into_iter()
        .find(|&(other, _)| other == name)
        .map(|(_, id)| id)
        .or_else(weapon)
}
