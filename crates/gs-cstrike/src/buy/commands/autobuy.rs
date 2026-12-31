//! Autobuy and rebuy: cl_setautobuy, cl_setrebuy, cl_autobuy and cl_rebuy and the lists they keep
//! on the player.

use super::{Buyer, PISTOL_SLOT, PRIMARY_WEAPON_SLOT};
use gs_hooks::shared_util::shared_parse;
use gs_proto::text::Text as _;

use crate::player::{is_dead, ArmorType};
use crate::weapons::WeaponId;

/// MAX_AUTOBUY_LENGTH and MAX_REBUY_LENGTH.
const MAX_AUTOBUY_LENGTH: usize = 256;
const MAX_REBUY_LENGTH: usize = 256;

/// The word buffer of ParseAutoBuyString: `command[32]`, so a word is cut at 31 bytes.
const COMMAND_LEN: usize = 32;

/// The AUTOBUYCLASS flags.
const PRIMARY: u32 = 1 << 0;
const SECONDARY: u32 = 1 << 1;
const AMMO: u32 = 1 << 2;
const ARMOR: u32 = 1 << 3;
const DEFUSER: u32 = 1 << 4;
const PISTOL: u32 = 1 << 5;
const SMG: u32 = 1 << 6;
const RIFLE: u32 = 1 << 7;
const SNIPERRIFLE: u32 = 1 << 8;
const SHOTGUN: u32 = 1 << 9;
const MACHINEGUN: u32 = 1 << 10;
const GRENADE: u32 = 1 << 11;
const NIGHTVISION: u32 = 1 << 12;
const SHIELD: u32 = 1 << 13;

/// One word of the autobuy string: the flags of the item, the command it runs and the classname of
/// the weapon it buys (AutoBuyInfoStruct).
struct AutoBuyInfo {
    class: u32,
    command: &'static str,
    classname: &'static str,
}

/// g_autoBuyInfo, in table order.
const AUTO_BUY_INFO: &[AutoBuyInfo] = &[
    AutoBuyInfo {
        class: PRIMARY | RIFLE,
        command: "galil",
        classname: "weapon_galil",
    },
    AutoBuyInfo {
        class: PRIMARY | RIFLE,
        command: "ak47",
        classname: "weapon_ak47",
    },
    AutoBuyInfo {
        class: PRIMARY | SNIPERRIFLE,
        command: "scout",
        classname: "weapon_scout",
    },
    AutoBuyInfo {
        class: PRIMARY | RIFLE,
        command: "sg552",
        classname: "weapon_sg552",
    },
    AutoBuyInfo {
        class: PRIMARY | SNIPERRIFLE,
        command: "awp",
        classname: "weapon_awp",
    },
    AutoBuyInfo {
        class: PRIMARY | SNIPERRIFLE,
        command: "g3sg1",
        classname: "weapon_g3sg1",
    },
    AutoBuyInfo {
        class: PRIMARY | RIFLE,
        command: "famas",
        classname: "weapon_famas",
    },
    AutoBuyInfo {
        class: PRIMARY | RIFLE,
        command: "m4a1",
        classname: "weapon_m4a1",
    },
    AutoBuyInfo {
        class: PRIMARY | RIFLE,
        command: "aug",
        classname: "weapon_aug",
    },
    AutoBuyInfo {
        class: PRIMARY | SNIPERRIFLE,
        command: "sg550",
        classname: "weapon_sg550",
    },
    AutoBuyInfo {
        class: SECONDARY | PISTOL,
        command: "glock",
        classname: "weapon_glock18",
    },
    AutoBuyInfo {
        class: SECONDARY | PISTOL,
        command: "usp",
        classname: "weapon_usp",
    },
    AutoBuyInfo {
        class: SECONDARY | PISTOL,
        command: "p228",
        classname: "weapon_p228",
    },
    AutoBuyInfo {
        class: SECONDARY | PISTOL,
        command: "deagle",
        classname: "weapon_deagle",
    },
    AutoBuyInfo {
        class: SECONDARY | PISTOL,
        command: "elites",
        classname: "weapon_elite",
    },
    AutoBuyInfo {
        class: SECONDARY | PISTOL,
        command: "fn57",
        classname: "weapon_fiveseven",
    },
    AutoBuyInfo {
        class: PRIMARY | SHOTGUN,
        command: "m3",
        classname: "weapon_m3",
    },
    AutoBuyInfo {
        class: PRIMARY | SHOTGUN,
        command: "xm1014",
        classname: "weapon_xm1014",
    },
    AutoBuyInfo {
        class: PRIMARY | SMG,
        command: "mac10",
        classname: "weapon_mac10",
    },
    AutoBuyInfo {
        class: PRIMARY | SMG,
        command: "tmp",
        classname: "weapon_tmp",
    },
    AutoBuyInfo {
        class: PRIMARY | SMG,
        command: "mp5",
        classname: "weapon_mp5navy",
    },
    AutoBuyInfo {
        class: PRIMARY | SMG,
        command: "ump45",
        classname: "weapon_ump45",
    },
    AutoBuyInfo {
        class: PRIMARY | SMG,
        command: "p90",
        classname: "weapon_p90",
    },
    AutoBuyInfo {
        class: PRIMARY | MACHINEGUN,
        command: "m249",
        classname: "weapon_m249",
    },
    AutoBuyInfo {
        class: PRIMARY | AMMO,
        command: "primammo",
        classname: "primammo",
    },
    AutoBuyInfo {
        class: SECONDARY | AMMO,
        command: "secammo",
        classname: "secammo",
    },
    AutoBuyInfo {
        class: ARMOR,
        command: "vest",
        classname: "item_kevlar",
    },
    AutoBuyInfo {
        class: ARMOR,
        command: "vesthelm",
        classname: "item_assaultsuit",
    },
    AutoBuyInfo {
        class: GRENADE,
        command: "flash",
        classname: "weapon_flashbang",
    },
    AutoBuyInfo {
        class: GRENADE,
        command: "hegren",
        classname: "weapon_hegrenade",
    },
    AutoBuyInfo {
        class: GRENADE,
        command: "sgren",
        classname: "weapon_smokegrenade",
    },
    AutoBuyInfo {
        class: NIGHTVISION,
        command: "nvgs",
        classname: "nvgs",
    },
    AutoBuyInfo {
        class: DEFUSER,
        command: "defuser",
        classname: "defuser",
    },
    AutoBuyInfo {
        class: PRIMARY | SHIELD,
        command: "shield",
        classname: "shield",
    },
];

/// g_weaponAliasInfo. WeaponIDToAlias returns the first alias of an id, so the lookup below scans
/// in this order. The shield's alias (WEAPON_SHIELDGUN, "shield") has no WeaponId: it is
/// RebuyPrimary's ShieldGun.
const WEAPON_ALIASES: &[(&str, WeaponId)] = &[
    ("p228", WeaponId::P228),
    ("???", WeaponId::Glock),
    ("scout", WeaponId::Scout),
    ("hegren", WeaponId::HeGrenade),
    ("xm1014", WeaponId::Xm1014),
    ("c4", WeaponId::C4),
    ("mac10", WeaponId::Mac10),
    ("aug", WeaponId::Aug),
    ("sgren", WeaponId::SmokeGrenade),
    ("elites", WeaponId::Elite),
    ("fn57", WeaponId::FiveSeven),
    ("ump45", WeaponId::Ump45),
    ("sg550", WeaponId::Sg550),
    ("galil", WeaponId::Galil),
    ("famas", WeaponId::Famas),
    ("usp", WeaponId::Usp),
    ("glock", WeaponId::Glock18),
    ("awp", WeaponId::Awp),
    ("mp5", WeaponId::Mp5n),
    ("m249", WeaponId::M249),
    ("m3", WeaponId::M3),
    ("m4a1", WeaponId::M4a1),
    ("tmp", WeaponId::Tmp),
    ("g3sg1", WeaponId::G3sg1),
    ("flash", WeaponId::Flashbang),
    ("deagle", WeaponId::Deagle),
    ("sg552", WeaponId::Sg552),
    ("ak47", WeaponId::Ak47),
    ("knife", WeaponId::Knife),
    ("p90", WeaponId::P90),
    ("none", WeaponId::None),
    ("grenade", WeaponId::HeGrenade),
    ("hegrenade", WeaponId::HeGrenade),
    ("glock18", WeaponId::Glock18),
    ("elite", WeaponId::Elite),
    ("fiveseven", WeaponId::FiveSeven),
    ("mp5navy", WeaponId::Mp5n),
];

/// The rebuy state of a player: the struct the last BuildRebuyStruct filled and the flags of the
/// rebuy itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BuyMemory {
    /// `m_autoBuyString`: the words of the last cl_setautobuy, joined by spaces.
    pub(crate) auto_buy: String,
    /// `m_rebuyString`: the string of the last cl_setrebuy. None until one is set.
    pub(crate) rebuy: Option<String>,
    /// `m_rebuyStruct`: what the player had at the last buy.
    pub(crate) rebuy_struct: RebuyStruct,
    /// `m_bIsInRebuy`: a rebuy is running, so the struct is not refilled.
    pub(crate) in_rebuy: bool,
}

/// The primary of a RebuyStruct: a gun, or the shield, which counts as a primary (`m_primaryWeapon
/// = WEAPON_SHIELDGUN`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RebuyPrimary {
    Weapon(WeaponId),
    ShieldGun,
}

impl RebuyPrimary {
    /// WeaponIDToAlias, with the shield's "shield".
    fn alias(self) -> Option<&'static str> {
        match self {
            RebuyPrimary::Weapon(id) => weapon_alias(id),
            RebuyPrimary::ShieldGun => Some("shield"),
        }
    }
}

/// `RebuyStruct`. Weapons are None where the original has 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RebuyStruct {
    pub(crate) primary_weapon: Option<RebuyPrimary>,
    pub(crate) primary_ammo: i32,
    pub(crate) secondary_weapon: Option<WeaponId>,
    pub(crate) secondary_ammo: i32,
    pub(crate) he_grenade: i32,
    pub(crate) flashbang: i32,
    pub(crate) smoke_grenade: i32,
    pub(crate) defuser: bool,
    pub(crate) night_vision: bool,
    pub(crate) armor: ArmorType,
}

/// WeaponIDToAlias: the first alias of `id`.
fn weapon_alias(id: WeaponId) -> Option<&'static str> {
    WEAPON_ALIASES
        .iter()
        .find(|(_, weapon)| *weapon == id)
        .map(|(alias, _)| *alias)
}

/// The words of an autobuy string, as ParseAutoBuyString reads them: cut at spaces only, and a word
/// longer than the buffer continues as the next word.
fn auto_buy_words(string: &str) -> Vec<String> {
    let bytes = string.raw();
    let mut words = Vec::new();
    let mut c = 0;
    while c < bytes.len() {
        let mut word = Vec::new();
        while c < bytes.len() && bytes[c] != b' ' && word.len() < COMMAND_LEN - 1 {
            word.push(bytes[c]);
            c += 1;
        }
        if c < bytes.len() && bytes[c] == b' ' {
            c += 1;
        }
        if !word.is_empty() {
            words.push(gs_proto::text::decode(&word).into_owned());
        }
    }
    words
}

/// Appends `text` to `buf` as strlcat into a buffer of `size` bytes does: cut to fit.
fn push_capped(buf: &mut String, text: &str, size: usize) {
    let room = size - 1 - buf.raw().len();
    buf.push_str(&gs_proto::text::cut(text, room));
}

/// A second primary or secondary is not bought (the ammo words are always bought).
fn should_execute_auto_buy_command(
    info: &AutoBuyInfo,
    bought_primary: bool,
    bought_secondary: bool,
) -> bool {
    if bought_primary && info.class & PRIMARY != 0 && info.class & AMMO == 0 {
        return false;
    }
    if bought_secondary && info.class & SECONDARY != 0 && info.class & AMMO == 0 {
        return false;
    }
    true
}

fn auto_buy_command_info(command: &str) -> Option<&'static AutoBuyInfo> {
    AUTO_BUY_INFO.iter().find(|info| info.command == command)
}

impl Buyer<'_> {
    /// `cl_setautobuy` and `cl_setrebuy`, which keep the list of the player and buy it in a buy
    /// zone. The dead can only set the first list. True when `name` was one of them.
    pub(super) fn set_auto_command(&mut self, name: &str, cmd: &str) -> bool {
        if !matches!(name, "cl_setautobuy" | "cl_setrebuy") {
            return false;
        }
        let is_dead = is_dead(self.eng, self.ent);
        let Some(player) = self.players.get(&self.ent) else {
            return true;
        };
        let memory = &player.buy_memory;
        let args: Vec<String> = (1..).map_while(|i| crate::cmd_arg(cmd, i)).collect();
        if name == "cl_setautobuy" {
            if is_dead && !memory.auto_buy.is_empty() {
                return true;
            }
            self.clear_auto_buy_data();
            for arg in &args {
                self.add_auto_buy_data(arg);
            }
            if self.in_buy_zone() {
                self.quietly(Self::auto_buy);
            }
        } else if let ([arg], false) = (args.as_slice(), is_dead && memory.rebuy.is_some()) {
            self.init_rebuy_data(arg);
            if self.in_buy_zone() {
                self.quietly(Self::rebuy);
            }
        }
        true
    }

    /// `cl_autobuy` and `cl_rebuy`. True when `name` was one of them.
    pub(super) fn auto_command(&mut self, name: &str) -> bool {
        let run = match name {
            "cl_autobuy" => Self::auto_buy,
            "cl_rebuy" => Self::rebuy,
            _ => return false,
        };
        if self.in_buy_zone() {
            self.quietly(run);
        }
        true
    }

    /// Runs `run` with the client prints and the account blink off, as the cl_* commands do around
    /// AutoBuy and Rebuy (g_bClientPrintEnable).
    fn quietly(&mut self, run: fn(&mut Self)) {
        let old = std::mem::replace(&mut self.quiet, true);
        run(self);
        self.quiet = old;
    }

    fn clear_auto_buy_data(&mut self) {
        if let Some(player) = self.players.get_mut(&self.ent) {
            player.buy_memory.auto_buy.clear();
        }
    }

    fn add_auto_buy_data(&mut self, word: &str) {
        let Some(player) = self.players.get_mut(&self.ent) else {
            return;
        };
        let buf = &mut player.buy_memory.auto_buy;
        if buf.raw().len() < MAX_AUTOBUY_LENGTH - 1 {
            if !buf.is_empty() {
                push_capped(buf, " ", MAX_AUTOBUY_LENGTH);
            }
            push_capped(buf, word, MAX_AUTOBUY_LENGTH);
        }
    }

    /// A string over MAX_REBUY_LENGTH is refused and the
    /// old string stays.
    fn init_rebuy_data(&mut self, string: &str) {
        if string.raw().len() > MAX_REBUY_LENGTH {
            return;
        }
        if let Some(player) = self.players.get_mut(&self.ent) {
            player.buy_memory.rebuy = Some(string.to_owned());
        }
    }

    /// The picks for a career task find none, so only the string of the player is bought.
    fn auto_buy(&mut self) {
        let string = self
            .players
            .get(&self.ent)
            .map(|p| p.buy_memory.auto_buy.clone())
            .unwrap_or_default();
        let (mut bought_primary, mut bought_secondary) = (false, false);
        self.parse_auto_buy_string(&string, &mut bought_primary, &mut bought_secondary);
    }

    /// Each word that the player may still buy
    /// runs its command through the client command chain.
    fn parse_auto_buy_string(
        &mut self,
        string: &str,
        bought_primary: &mut bool,
        bought_secondary: &mut bool,
    ) {
        for word in auto_buy_words(string) {
            let Some(info) = auto_buy_command_info(&word) else {
                continue;
            };
            if !should_execute_auto_buy_command(info, *bought_primary, *bought_secondary) {
                continue;
            }
            self.command(info.command);
            self.post_auto_buy_command_processing(info, bought_primary, bought_secondary);
        }
    }

    /// A shield word bought with no gun in the primary slot counts as the primary.
    fn post_auto_buy_command_processing(
        &self,
        info: &AutoBuyInfo,
        bought_primary: &mut bool,
        bought_secondary: &mut bool,
    ) {
        let player = self.players.get(&self.ent);
        let no_primary = player.is_some_and(|p| p.items[PRIMARY_WEAPON_SLOT].is_none());
        let has_shield = player.is_some_and(|p| p.has_shield());
        // The gun just bought, or the shield, which is a primary though not a real weapon.
        let shield_bought = no_primary && info.class & SHIELD == SHIELD && has_shield;
        if self.held_classname(PRIMARY_WEAPON_SLOT) == Some(info.classname) || shield_bought {
            *bought_primary = true;
        } else if self.held_classname(PISTOL_SLOT) == Some(info.classname) {
            *bought_secondary = true;
        }
    }

    /// The classname of the weapon the player holds in `slot`, if any.
    fn held_classname(&self, slot: usize) -> Option<&'static str> {
        let player = self.players.get(&self.ent)?;
        let weapon = self.game.weapons.get(player.items[slot]?)?;
        self.game.registry.info(weapon.id).map(|info| info.name)
    }

    /// The count of the ammo `index` the player has, 0 for no ammo.
    fn ammo_count(&self, index: i32) -> i32 {
        self.players
            .get(&self.ent)
            .and_then(|p| usize::try_from(index).ok().and_then(|i| p.ammo.get(i)))
            .copied()
            .unwrap_or(0)
    }

    /// Called from HandleBuyAliasCommands. With no gun in the primary slot, the shield is the
    /// primary, with no ammo.
    pub(super) fn build_rebuy_struct(&mut self) {
        let rebuy = {
            let Some(player) = self.players.get(&self.ent) else {
                return;
            };
            if player.buy_memory.in_rebuy {
                return;
            }
            let weapon =
                |slot: usize| player.items[slot].and_then(|item| self.game.weapons.get(item));
            let grenade = |name: &str| {
                let index = self.game.registry.ammo_index(Some(name));
                if index == -1 {
                    0
                } else {
                    self.ammo_count(index)
                }
            };
            let primary = weapon(PRIMARY_WEAPON_SLOT);
            let secondary = weapon(PISTOL_SLOT);
            RebuyStruct {
                primary_weapon: match primary {
                    Some(w) => Some(RebuyPrimary::Weapon(w.id)),
                    None if player.has_shield() => Some(RebuyPrimary::ShieldGun),
                    None => None,
                },
                primary_ammo: primary.map_or(0, |w| self.ammo_count(w.primary_ammo)),
                secondary_weapon: secondary.map(|w| w.id),
                secondary_ammo: secondary.map_or(0, |w| self.ammo_count(w.primary_ammo)),
                he_grenade: grenade("HEGrenade"),
                flashbang: grenade("Flashbang"),
                smoke_grenade: grenade("SmokeGrenade"),
                defuser: player.has_defuser,
                night_vision: player.has_nightvision,
                armor: player.kevlar,
            }
        };
        if let Some(player) = self.players.get_mut(&self.ent) {
            player.buy_memory.rebuy_struct = rebuy;
        }
    }

    /// The steps of the string run in the order it names them.
    fn rebuy(&mut self) {
        let Some(string) = self
            .players
            .get(&self.ent)
            .and_then(|p| p.buy_memory.rebuy.clone())
        else {
            return;
        };
        self.set_in_rebuy(true);
        let mut token = Vec::new();
        let raw = string.raw();
        let mut data = &*raw;
        while let Some(rest) = shared_parse(data, &mut token) {
            data = rest;
            match token.to_ascii_lowercase().as_slice() {
                b"primaryweapon" => self.rebuy_primary_weapon(),
                b"primaryammo" => self.rebuy_primary_ammo(),
                b"secondaryweapon" => self.rebuy_secondary_weapon(),
                b"secondaryammo" => self.rebuy_secondary_ammo(),
                b"hegrenade" => self.rebuy_grenades("HEGrenade", "hegren", |s| s.he_grenade),
                b"flashbang" => self.rebuy_grenades("Flashbang", "flash", |s| s.flashbang),
                b"smokegrenade" => {
                    self.rebuy_grenades("SmokeGrenade", "sgren", |s| s.smoke_grenade)
                }
                b"defuser" => self.rebuy_defuser(),
                b"nightvision" => self.rebuy_night_vision(),
                b"armor" => self.rebuy_armor(),
                _ => {}
            }
        }
        self.set_in_rebuy(false);
    }

    fn set_in_rebuy(&mut self, value: bool) {
        if let Some(player) = self.players.get_mut(&self.ent) {
            player.buy_memory.in_rebuy = value;
        }
    }

    fn rebuy_struct(&self) -> Option<RebuyStruct> {
        self.players
            .get(&self.ent)
            .map(|p| p.buy_memory.rebuy_struct)
    }

    /// buy the gun when the slot is empty.
    fn rebuy_primary_weapon(&mut self) {
        let empty = self
            .players
            .get(&self.ent)
            .is_some_and(|p| p.items[PRIMARY_WEAPON_SLOT].is_none());
        if !empty {
            return;
        }
        if let Some(alias) = self
            .rebuy_struct()
            .and_then(|s| s.primary_weapon)
            .and_then(RebuyPrimary::alias)
        {
            self.command(alias);
        }
    }

    /// buy the pistol the string saved.
    fn rebuy_secondary_weapon(&mut self) {
        if let Some(alias) = self
            .rebuy_struct()
            .and_then(|s| s.secondary_weapon)
            .and_then(weapon_alias)
        {
            self.command(alias);
        }
    }

    fn rebuy_primary_ammo(&mut self) {
        let want = self.rebuy_struct().map_or(0, |s| s.primary_ammo);
        self.rebuy_ammo(PRIMARY_WEAPON_SLOT, want, "primammo");
    }

    fn rebuy_secondary_ammo(&mut self) {
        let want = self.rebuy_struct().map_or(0, |s| s.secondary_ammo);
        self.rebuy_ammo(PISTOL_SLOT, want, "secammo");
    }

    /// The ammo step of RebuyPrimaryAmmo and RebuySecondaryAmmo: with a gun in `slot`, buy the
    /// ammo when the string had more than the player has now.
    fn rebuy_ammo(&mut self, slot: usize, want: i32, alias: &str) {
        let have = self.players.get(&self.ent).and_then(|p| {
            let weapon = self.game.weapons.get(p.items[slot]?)?;
            Some(self.ammo_count(weapon.primary_ammo))
        });
        if have.is_some_and(|have| want > have) {
            self.command(alias);
        }
    }

    /// Buys what the player has less than at its last buy, one at a time.
    fn rebuy_grenades(&mut self, ammo: &str, alias: &str, want: fn(&RebuyStruct) -> i32) {
        let index = self.game.registry.ammo_index(Some(ammo));
        if index == -1 {
            return;
        }
        let Some(saved) = self.rebuy_struct() else {
            return;
        };
        let count = want(&saved) - self.ammo_count(index);
        for _ in 0..count {
            self.command(alias);
        }
    }

    fn rebuy_defuser(&mut self) {
        let wanted = self.rebuy_struct().is_some_and(|s| s.defuser);
        let owned = self.players.get(&self.ent).is_some_and(|p| p.has_defuser);
        if wanted && !owned {
            self.command("defuser");
        }
    }

    fn rebuy_night_vision(&mut self) {
        let wanted = self.rebuy_struct().is_some_and(|s| s.night_vision);
        let owned = self
            .players
            .get(&self.ent)
            .is_some_and(|p| p.has_nightvision);
        if wanted && !owned {
            self.command("nvgs");
        }
    }

    /// buy the vest or the vest with helmet when the
    /// string had a better armor than the player wears.
    fn rebuy_armor(&mut self) {
        let Some(want) = self.rebuy_struct().map(|s| s.armor) else {
            return;
        };
        let have = self.players.get(&self.ent).map(|p| p.kevlar);
        if want == ArmorType::None || have.is_none_or(|have| want <= have) {
            return;
        }
        self.command(if want == ArmorType::Vest {
            "vest"
        } else {
            "vesthelm"
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_split_on_spaces_and_cut_at_31_bytes() {
        assert_eq!(auto_buy_words("m4a1  ak47 "), vec!["m4a1", "ak47"]);
        let long = "a".repeat(40);
        assert_eq!(auto_buy_words(&long), vec!["a".repeat(31), "a".repeat(9)]);
    }

    #[test]
    fn the_second_primary_is_not_bought_but_ammo_is() {
        let entry = |command: &str| {
            AUTO_BUY_INFO
                .iter()
                .find(|info| info.command == command)
                .expect("an autobuy word")
        };
        let m4a1 = entry("m4a1");
        let primammo = entry("primammo");
        assert!(should_execute_auto_buy_command(m4a1, false, false));
        assert!(!should_execute_auto_buy_command(m4a1, true, false));
        assert!(should_execute_auto_buy_command(primammo, true, false));
    }
}
