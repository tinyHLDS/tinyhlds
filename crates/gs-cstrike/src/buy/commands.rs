//! The buy commands a client types or binds: the alias commands of HandleBuyAliasCommands,
//! `buyammo1` and `buyammo2`, and the buys they make: BuyWeaponByWeaponID, BuyGunAmmo and BuyAmmo,
//! BuyItem, CanBuyThis, and the price and alias tables. The buy menus and their menuselect are in
//! commands/menus.rs and the autobuy and rebuy in commands/autobuy.rs.

use std::collections::BTreeMap;

use gs_proto::text::Text as _;

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

use super::{blink_account, print_center};
use crate::consts::{CHAN_ITEM, CHAN_VOICE};
use crate::entity::GameState;
use crate::multiplay::Rules;
use crate::player::hud;
use crate::player::join::JoinCtx;
use crate::player::money::add_account;
use crate::player::radio;
use crate::player::{is_dead, ArmorType, Ids, Msg, Player, Team};
use crate::restrict;
use crate::weapons::ammo::{emit_clip_sound, give_ammo};
use crate::weapons::base::slot_of;
use crate::weapons::WeaponId;

use WeaponId as W;

pub(crate) mod autobuy;
mod menus;

/// PRIMARY_WEAPON_SLOT and PISTOL_SLOT.
const PRIMARY_WEAPON_SLOT: usize = 1;
const PISTOL_SLOT: usize = 2;

/// The item slots of the buy menu.
const MENU_SLOT_ITEM_VEST: i32 = 1;
const MENU_SLOT_ITEM_VESTHELM: i32 = 2;
const MENU_SLOT_ITEM_FLASHGREN: i32 = 3;
const MENU_SLOT_ITEM_HEGREN: i32 = 4;
const MENU_SLOT_ITEM_SMOKEGREN: i32 = 5;
const MENU_SLOT_ITEM_NVG: i32 = 6;
const MENU_SLOT_ITEM_DEFUSEKIT: i32 = 7;
const MENU_SLOT_ITEM_SHIELD: i32 = 8;

/// The prices of the items.
const KEVLAR_PRICE: i32 = 650;
const HELMET_PRICE: i32 = 350;
const ASSAULTSUIT_PRICE: i32 = 1000;
const FLASHBANG_PRICE: i32 = 200;
const HEGRENADE_PRICE: i32 = 300;
const SMOKEGRENADE_PRICE: i32 = 300;
const NVG_PRICE: i32 = 1250;
const DEFUSEKIT_PRICE: i32 = 200;
/// SHIELDGUN_PRICE.
const SHIELDGUN_PRICE: i32 = 2200;

/// `DHF_NIGHTVISION`: the night vision hint was shown.
const DHF_NIGHTVISION: i32 = 1 << 20;

/// The armor the item pickups give, by the item's classname.
const KEVLAR_ITEM: &str = "item_kevlar";
const ASSAULTSUIT_ITEM: &str = "item_assaultsuit";

/// One weapon's buy data: its price (`cost`), the price of one clip of its ammo (`clip_cost`), and
/// the entity the buy gives (g_weaponInfo_default).
struct BuyWeapon {
    id: WeaponId,
    entity: &'static str,
    cost: i32,
    clip_cost: i32,
}

const BUY_WEAPONS: &[BuyWeapon] = &[
    BuyWeapon {
        id: W::P228,
        entity: "weapon_p228",
        cost: 600,
        clip_cost: 50,
    },
    BuyWeapon {
        id: W::Glock18,
        entity: "weapon_glock18",
        cost: 400,
        clip_cost: 20,
    },
    BuyWeapon {
        id: W::Scout,
        entity: "weapon_scout",
        cost: 2750,
        clip_cost: 80,
    },
    BuyWeapon {
        id: W::Xm1014,
        entity: "weapon_xm1014",
        cost: 3000,
        clip_cost: 65,
    },
    BuyWeapon {
        id: W::Mac10,
        entity: "weapon_mac10",
        cost: 1400,
        clip_cost: 25,
    },
    BuyWeapon {
        id: W::Aug,
        entity: "weapon_aug",
        cost: 3500,
        clip_cost: 60,
    },
    BuyWeapon {
        id: W::Elite,
        entity: "weapon_elite",
        cost: 800,
        clip_cost: 20,
    },
    BuyWeapon {
        id: W::FiveSeven,
        entity: "weapon_fiveseven",
        cost: 750,
        clip_cost: 50,
    },
    BuyWeapon {
        id: W::Ump45,
        entity: "weapon_ump45",
        cost: 1700,
        clip_cost: 25,
    },
    BuyWeapon {
        id: W::Sg550,
        entity: "weapon_sg550",
        cost: 4200,
        clip_cost: 60,
    },
    BuyWeapon {
        id: W::Galil,
        entity: "weapon_galil",
        cost: 2000,
        clip_cost: 60,
    },
    BuyWeapon {
        id: W::Famas,
        entity: "weapon_famas",
        cost: 2250,
        clip_cost: 60,
    },
    BuyWeapon {
        id: W::Usp,
        entity: "weapon_usp",
        cost: 500,
        clip_cost: 25,
    },
    BuyWeapon {
        id: W::Awp,
        entity: "weapon_awp",
        cost: 4750,
        clip_cost: 125,
    },
    BuyWeapon {
        id: W::Mp5n,
        entity: "weapon_mp5navy",
        cost: 1500,
        clip_cost: 20,
    },
    BuyWeapon {
        id: W::M249,
        entity: "weapon_m249",
        cost: 5750,
        clip_cost: 60,
    },
    BuyWeapon {
        id: W::M3,
        entity: "weapon_m3",
        cost: 1700,
        clip_cost: 65,
    },
    BuyWeapon {
        id: W::M4a1,
        entity: "weapon_m4a1",
        cost: 3100,
        clip_cost: 60,
    },
    BuyWeapon {
        id: W::Tmp,
        entity: "weapon_tmp",
        cost: 1250,
        clip_cost: 20,
    },
    BuyWeapon {
        id: W::G3sg1,
        entity: "weapon_g3sg1",
        cost: 5000,
        clip_cost: 80,
    },
    BuyWeapon {
        id: W::Deagle,
        entity: "weapon_deagle",
        cost: 650,
        clip_cost: 40,
    },
    BuyWeapon {
        id: W::Sg552,
        entity: "weapon_sg552",
        cost: 3500,
        clip_cost: 60,
    },
    BuyWeapon {
        id: W::Ak47,
        entity: "weapon_ak47",
        cost: 2500,
        clip_cost: 80,
    },
    BuyWeapon {
        id: W::P90,
        entity: "weapon_p90",
        cost: 2350,
        clip_cost: 50,
    },
];

/// The buy alias of each weapon, with the name the "not available" print shows
/// (g_weaponBuyAliasInfo).
const BUY_ALIASES: &[(&str, WeaponId, &str)] = &[
    ("galil", W::Galil, "#Galil"),
    ("defender", W::Galil, "#Galil"),
    ("ak47", W::Ak47, "#AK47"),
    ("cv47", W::Ak47, "#AK47"),
    ("scout", W::Scout, "#Scout"),
    ("sg552", W::Sg552, "#SG552"),
    ("krieg552", W::Sg552, "#SG552"),
    ("awp", W::Awp, "#ArcticWarfareMagnum"),
    ("magnum", W::Awp, "#ArcticWarfareMagnum"),
    ("g3sg1", W::G3sg1, "#G3SG1"),
    ("d3au1", W::G3sg1, "#G3SG1"),
    ("famas", W::Famas, "#Famas"),
    ("clarion", W::Famas, "#Famas"),
    ("m4a1", W::M4a1, "#M4A1"),
    ("aug", W::Aug, "#Aug"),
    ("bullpup", W::Aug, "#Aug"),
    ("sg550", W::Sg550, "#SG550"),
    ("krieg550", W::Sg550, "#SG550"),
    ("glock", W::Glock18, "#Glock18"),
    ("9x19mm", W::Glock18, "#Glock18"),
    ("usp", W::Usp, "#USP45"),
    ("km45", W::Usp, "#USP45"),
    ("p228", W::P228, "#P228"),
    ("228compact", W::P228, "#P228"),
    ("deagle", W::Deagle, "#DesertEagle"),
    ("nighthaw", W::Deagle, "#DesertEagle"),
    ("elites", W::Elite, "#Beretta96G"),
    ("fn57", W::FiveSeven, "#FiveSeven"),
    ("fiveseven", W::FiveSeven, "#FiveSeven"),
    ("m3", W::M3, "#Super90"),
    ("12gauge", W::M3, "#Super90"),
    ("xm1014", W::Xm1014, "#XM1014"),
    ("autoshotgun", W::Xm1014, "#XM1014"),
    ("mac10", W::Mac10, "#Mac10"),
    ("tmp", W::Tmp, "#tmp"),
    ("mp", W::Tmp, "#tmp"),
    ("mp5", W::Mp5n, "#mp5navy"),
    ("smg", W::Mp5n, "#mp5navy"),
    ("ump45", W::Ump45, "#UMP45"),
    ("p90", W::P90, "#FNP90"),
    ("c90", W::P90, "#FNP90"),
    ("m249", W::M249, "#M249"),
];

/// The weapon an alias names (case-insensitive), with its "not available" name. None for an alias that is not a weapon.
fn buy_alias(name: &str) -> Option<(WeaponId, &'static str)> {
    BUY_ALIASES
        .iter()
        .find(|(alias, _, _)| alias.eq_ignore_ascii_case(name))
        .map(|(_, id, fail)| (*id, *fail))
}

/// The row of a gun. The grenades, the knife and the bomb have theirs in `item_info`, and
/// `giveable` looks a row up by its entity name.
fn buy_row(id: WeaponId) -> Option<&'static BuyWeapon> {
    BUY_WEAPONS.iter().find(|row| row.id == id)
}

/// The entity that `give` makes for the weapon entity `name`, in any case, and the weapon whose
/// ammo comes with it. `give` refuses WEAPON_GLOCK (`weapon_glock`) and the bomb.
/// A name of no weapon finds nothing: the table has no nameless last row.
pub(crate) fn giveable(name: &str) -> Option<(&'static str, Option<WeaponId>)> {
    let guns = BUY_WEAPONS.iter().map(|gun| (gun.entity, Some(gun.id)));
    let others = [
        ("weapon_knife", None),
        ("weapon_hegrenade", Some(W::HeGrenade)),
        ("weapon_smokegrenade", Some(W::SmokeGrenade)),
        ("weapon_flashbang", Some(W::Flashbang)),
        ("weapon_shield", None),
    ];
    let mut all = guns.chain(others);
    all.find(|(entity, _)| entity.eq_ignore_ascii_case(name))
}

/// The buy count of one ammo kind, from its ammo table entry (g_ammoInfo_default). The count is the
/// ammo entity's buyClipSize; a name with no entry gives 0.
pub(crate) fn ammo_buy_size(name: &str) -> i32 {
    match name.to_ascii_lowercase().as_str() {
        "338magnum" => 10,
        "357sig" => 13,
        "45acp" => 12,
        "50ae" => 7,
        "556nato" | "556natobox" => 30,
        "57mm" => 50,
        "762nato" => 30,
        "9mm" => 30,
        "buckshot" => 8,
        _ => 0,
    }
}

/// A map with a VIP safety zone (assassination)
/// has its own lists; the team is the player's (None for no team or spectator).
/// The shield, for counter-terrorists only, is no WeaponId: `buy_item` and its alias ask the team.
fn can_buy_by_maptype(team: Option<Team>, id: WeaponId, vip_zone: bool) -> bool {
    let list: &[WeaponId] = match (team, vip_zone) {
        (Some(Team::CounterTerrorist), true) => &[
            W::P228,
            W::Xm1014,
            W::Aug,
            W::FiveSeven,
            W::Ump45,
            W::Sg550,
            W::Famas,
            W::Usp,
            W::Glock18,
            W::Mp5n,
            W::M249,
            W::M3,
            W::M4a1,
            W::Tmp,
            W::Deagle,
            W::P90,
        ],
        (Some(Team::Terrorist), true) => &[
            W::P228,
            W::Mac10,
            W::Elite,
            W::Ump45,
            W::Galil,
            W::Usp,
            W::Glock18,
            W::Awp,
            W::Deagle,
            W::Ak47,
        ],
        (Some(Team::CounterTerrorist), false) => &[
            W::P228,
            W::Scout,
            W::Xm1014,
            W::Aug,
            W::FiveSeven,
            W::Ump45,
            W::Sg550,
            W::Famas,
            W::Usp,
            W::Glock18,
            W::Awp,
            W::Mp5n,
            W::M249,
            W::M3,
            W::M4a1,
            W::Tmp,
            W::Deagle,
            W::P90,
        ],
        (Some(Team::Terrorist), false) => &[
            W::P228,
            W::Scout,
            W::Xm1014,
            W::Mac10,
            W::Elite,
            W::Ump45,
            W::Galil,
            W::Usp,
            W::Glock18,
            W::Awp,
            W::Mp5n,
            W::M249,
            W::M3,
            W::G3sg1,
            W::Deagle,
            W::Sg552,
            W::Ak47,
            W::P90,
        ],
        _ => return false,
    };
    list.contains(&id)
}

/// The most clips one `primammo` or `secammo` buys.
const MAX_CLIP_BUYS: u32 = 256;

/// The state of one buy command: the game, the players, the rules and the client `ent` that
/// types it.
struct Buyer<'a> {
    game: &'a mut GameState,
    players: &'a mut BTreeMap<u16, Player>,
    rules: &'a mut Rules,
    ids: &'a Ids,
    eng: &'a mut dyn EngineApi,
    /// What the old-menu team and model picks read (menuselect).
    join: &'a JoinCtx<'a>,
    ent: u16,
    hooks: &'a gs_hooks::CombatHooks,
    /// g_bClientPrintEnable off: the client prints and the account blink are not sent.
    quiet: bool,
}

/// Runs a chain whose original is a method of this buyer: the buyer is taken apart, and put
/// together again over the engine that the chain hands on.
macro_rules! chained {
    ($buyer:ident.$chain:ident($($arg:expr),*), |$inner:ident, $($p:pat_param),*| $body:expr) => {{
        let Buyer { game, players, rules, ids, eng, join, ent, hooks, quiet } = $buyer;
        let chains: &gs_hooks::CombatHooks = hooks;
        chains.$chain.dispatch(&mut (), &mut **eng, *ent, $($arg),*, |_, eng, a_player, $($p),*| {
            let mut $inner = Buyer {
                game, players, rules, ids, eng, join, ent: a_player, hooks, quiet: *quiet,
            };
            $body
        })
    }};
}

/// The end of InternalCommand for client `ent`: the menus, the radio and the buy commands. Only
/// `menuselect`, `cl_setautobuy`, `cl_setrebuy` and `ignorerad` are also for the dead. True when
/// `cmd` was a command.
#[allow(clippy::too_many_arguments)]
pub(crate) fn command(
    game: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    rules: &mut Rules,
    ids: &Ids,
    eng: &mut dyn EngineApi,
    join: &JoinCtx,
    ent: u16,
    cmd: &str,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let name = &crate::cmd_argv(cmd, 0);
    if radio::command(hooks, players, ids, eng, ent, name) {
        return true;
    }
    let mut buyer = Buyer {
        hooks,
        game,
        players,
        rules,
        ids,
        eng,
        join,
        ent,
        quiet: false,
    };
    if buyer.menu_select_command(name, cmd) || buyer.set_auto_command(name, cmd) {
        return true;
    }
    if is_dead(buyer.eng, ent) {
        return true;
    }
    if buyer.menu_command(name) || buyer.auto_command(name) || buyer.command(name) {
        return true;
    }
    if radio::alias_command(hooks, buyer.game, buyer.players, ids, buyer.eng, ent, name) {
        return true;
    }
    unknown_command(buyer.eng, ids, ent, name);
    false
}

/// Tells the player that it typed an unknown command. The name is cut to 126 bytes.
fn unknown_command(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, name: &str) {
    let mut name = name.raw().into_owned();
    name.truncate(126);
    let mut body = hud::text_msg_body(hud::HUD_PRINTCONSOLE, "#Game_unknown_command", &[]);
    body.extend_from_slice(&name);
    body.extend_from_slice(b"\n\0");
    eng.message(MsgDest::One(ent), ids.get(Msg::TextMsg), &body);
}

impl Buyer<'_> {
    fn command(&mut self, name: &str) -> bool {
        match name {
            // The ammo buys only count while the player is in a zone.
            "buyammo1" => {
                if self.in_buy_zone() {
                    self.buy_ammo(PRIMARY_WEAPON_SLOT, true);
                    self.build_rebuy_struct();
                }
                true
            }
            "buyammo2" => {
                if self.in_buy_zone() {
                    self.buy_ammo(PISTOL_SLOT, true);
                    self.build_rebuy_struct();
                }
                true
            }
            _ => self.handle_buy_alias(name),
        }
    }

    /// ClientPrint(HUD_PRINTCENTER) under g_bClientPrintEnable: not sent while autobuy or rebuy
    /// runs.
    fn client_print_center(&mut self, msg: &str, params: &[&str]) {
        if !self.quiet {
            print_center(&mut *self.eng, self.ids, self.ent, msg, params);
        }
    }

    /// BlinkAccount under the same gate as the prints.
    fn client_blink(&mut self) {
        if !self.quiet {
            blink_account(&mut *self.eng, self.ids, self.ent);
        }
    }

    /// The buy signal the player's state holds (`m_signals.GetState() & SIGNAL_BUY`).
    fn in_buy_zone(&self) -> bool {
        self.players
            .get(&self.ent)
            .is_some_and(|p| p.signals.get_state() & super::SIGNAL_BUY != 0)
    }

    fn account(&self) -> i32 {
        self.players.get(&self.ent).map_or(0, |p| p.account)
    }

    fn team(&self) -> Option<Team> {
        self.players.get(&self.ent).and_then(|p| p.team)
    }

    /// CanPlayerBuy(display) for this player.
    fn can_buy(&mut self, display: bool) -> bool {
        let Some(player) = self.players.get(&self.ent) else {
            return false;
        };
        let buying = self.game.map_buying();
        super::can_player_buy(
            self.rules,
            &mut *self.eng,
            self.ids,
            self.ent,
            player,
            buying,
            display,
        )
    }

    /// AddAccount(amount, RT_PLAYER_BOUGHT_SOMETHING), with the track flag on.
    fn add_account(&mut self, amount: i32) {
        if let Some(player) = self.players.get_mut(&self.ent) {
            add_account(
                player,
                &mut *self.eng,
                self.ids,
                self.ent,
                amount,
                crate::player::money::RewardType::BoughtSomething,
                true,
                self.hooks,
            );
        }
    }

    /// The alias runs, and then the rebuy struct is built whether or not the name was an alias.
    fn handle_buy_alias(&mut self, name: &str) -> bool {
        let matched = self.buy_alias_command(name);
        self.build_rebuy_struct();
        matched
    }

    /// The weapon aliases buy the weapon when the map lets the team have it; the item aliases
    /// fall through to the else chain.
    fn buy_alias_command(&mut self, name: &str) -> bool {
        if let Some((id, fail_name)) = buy_alias(name) {
            if can_buy_by_maptype(self.team(), id, self.rules.map_has_vip_zone()) {
                self.buy_weapon(id);
            } else {
                self.client_print_center("#Alias_Not_Avail", &[fail_name]);
            }
            return true;
        }
        let mut fail_item: Option<&str> = None;
        match name {
            "primammo" => {
                self.buy_all_ammo(PRIMARY_WEAPON_SLOT);
            }
            "secammo" => {
                self.buy_all_ammo(PISTOL_SLOT);
            }
            "vest" => self.buy_item(MENU_SLOT_ITEM_VEST),
            "vesthelm" => self.buy_item(MENU_SLOT_ITEM_VESTHELM),
            "flash" => self.buy_item(MENU_SLOT_ITEM_FLASHGREN),
            "hegren" => self.buy_item(MENU_SLOT_ITEM_HEGREN),
            "sgren" => self.buy_item(MENU_SLOT_ITEM_SMOKEGREN),
            "nvgs" => self.buy_item(MENU_SLOT_ITEM_NVG),
            "defuser" => {
                if self.team() == Some(Team::CounterTerrorist) {
                    self.buy_item(MENU_SLOT_ITEM_DEFUSEKIT);
                } else {
                    fail_item = Some("#Bomb_Defusal_Kit");
                }
            }
            "shield" => {
                if self.team() == Some(Team::CounterTerrorist) {
                    self.buy_item(MENU_SLOT_ITEM_SHIELD);
                } else {
                    fail_item = Some("#TactShield_Desc");
                }
            }
            _ => return false,
        }
        if let Some(item) = fail_item {
            self.client_print_center("#Alias_Not_Avail", &[item]);
        }
        true
    }

    /// `can_buy_this` for WEAPON_SHIELDGUN, which is no WeaponId. The refusals are silent.
    fn shield_can_buy(&self) -> bool {
        let Some(player) = self.players.get(&self.ent) else {
            return false;
        };
        if player.owns_shield {
            return false;
        }
        player.items[PISTOL_SLOT]
            .and_then(|item| self.game.weapons.get(item))
            .is_none_or(|w| w.id != WeaponId::Elite)
    }

    /// An Elite is not bought while the player has a shield.
    fn can_buy_this(&mut self, id: WeaponId) -> bool {
        let Some(player) = self.players.get(&self.ent) else {
            return false;
        };
        let held = |slot: usize| {
            player.items[slot]
                .and_then(|item| self.game.weapons.get(item))
                .map(|w| w.id)
        };
        let (primary, pistol) = (held(PRIMARY_WEAPON_SLOT), held(PISTOL_SLOT));
        let team = player.team;
        if player.owns_shield && id == WeaponId::Elite {
            return false;
        }
        if primary == Some(id) || pistol == Some(id) {
            self.client_print_center("#Cstrike_Already_Own_Weapon", &[]);
            return false;
        }
        if !can_buy_by_maptype(team, id, self.rules.map_has_vip_zone()) {
            self.client_print_center("#Cannot_Buy_This", &[]);
            return false;
        }
        true
    }

    /// (the `#else` of the game additions).
    /// The old weapon of the slot is dropped first (DropPrimary or DropSecondary).
    fn buy_weapon(&mut self, id: WeaponId) {
        chained!(self.buy_weapon_by_weapon_id(id as i32), |buyer, weapon| {
            let id = WeaponId::ALL.into_iter().find(|w| *w as i32 == weapon)?;
            buyer.buy_weapon_port(id)
        });
    }

    /// The body of buy_weapon, the original of its chain: the gun bought, if one was made.
    fn buy_weapon_port(&mut self, id: WeaponId) -> Option<u16> {
        if !self.can_buy(true) || self.restricted(id as i32) || !self.can_buy_this(id) {
            return None;
        }
        let row = buy_row(id)?;
        if self.account() < row.cost {
            self.client_print_center("#Not_Enough_Money", &[]);
            self.client_blink();
            return None;
        }
        let slot = if slot_of(&self.game.registry, id) == PRIMARY_WEAPON_SLOT {
            PRIMARY_WEAPON_SLOT
        } else {
            PISTOL_SLOT
        };
        self.drop_slot(slot);
        let gun = crate::weapons::inventory::give_named_item(
            &mut *self.game,
            &mut *self.eng,
            self.ids,
            self.rules,
            &mut *self.players,
            self.ent,
            row.entity,
            self.hooks,
        );
        self.add_account(-row.cost);
        let refill = CvarRef::Handle(self.rules.cvars.refill_bpammo_weapons);
        if gun.is_some() && self.eng.cvar_get_float(refill) > 1.0 {
            if let Some((info, player)) = self
                .game
                .registry
                .info(id)
                .zip(self.players.get_mut(&self.ent))
            {
                give_ammo(
                    &self.game.registry,
                    &mut *self.eng,
                    self.ids,
                    self.ent,
                    player,
                    info.max_ammo1,
                    info.ammo1,
                    info.max_ammo1,
                    self.hooks,
                );
            }
        }
        gun
    }

    /// HasRestrictItem of `item` for a purchase.
    fn restricted(&mut self, item: i32) -> bool {
        restrict::has_restrict_item(
            &mut *self.eng,
            self.ent,
            item,
            restrict::ITEM_TYPE_BUYING,
            self.hooks,
        )
    }

    /// DropPrimary or DropSecondary, by the slot of the bought gun.
    fn drop_slot(&mut self, slot: usize) {
        let drop = if slot == PRIMARY_WEAPON_SLOT {
            crate::weaponbox::drop_primary
        } else {
            crate::weaponbox::drop_secondary
        };
        drop(
            &mut *self.game,
            &mut *self.eng,
            self.ids,
            &mut *self.rules,
            &mut *self.players,
            self.ent,
            self.join.hooks,
        );
    }

    /// One clip for the weapon `item`, when
    /// the reserve is not full and the player can pay the clip.
    fn buy_gun_ammo(&mut self, item: u16, blink: bool) -> bool {
        chained!(self.buy_gun_ammo(item, blink), |buyer, item, blink| buyer
            .buy_gun_ammo_port(item, blink))
    }

    /// The body of buy_gun_ammo, the original of its chain.
    fn buy_gun_ammo_port(&mut self, item: u16, blink: bool) -> bool {
        if !self.can_buy(true) {
            return false;
        }
        let Some(weapon) = self.game.weapons.get(item) else {
            return false;
        };
        let id = weapon.id;
        let ammo =
            crate::questions::primary_ammo_index(self.hooks, &mut *self.eng, self.game, item);
        if ammo < 0 {
            return false;
        }
        let Some(info) = self.game.registry.info(id) else {
            return false;
        };
        let Some(row) = buy_row(id) else {
            return false;
        };
        let Some(player) = self.players.get_mut(&self.ent) else {
            return false;
        };
        if player
            .ammo
            .get(ammo as usize)
            .is_none_or(|have| *have >= info.max_ammo1)
        {
            return false;
        }
        if player.account >= row.clip_cost {
            // FIXES gives the ammo without an entity, and the weapon makes the sound.
            let Some(name) = info.ammo1 else {
                return false;
            };
            let given = give_ammo(
                &self.game.registry,
                &mut *self.eng,
                self.ids,
                self.ent,
                player,
                ammo_buy_size(name),
                Some(name),
                info.max_ammo1,
                self.hooks,
            );
            if given == -1 {
                return false;
            }
            emit_clip_sound(&mut *self.eng, item);
            self.add_account(-row.clip_cost);
            return true;
        }
        if blink {
            self.client_print_center("#Not_Enough_Money", &[]);
            self.client_blink();
        }
        false
    }

    /// one clip for each weapon of the slot, in list order.
    /// The result is true when every weapon of the slot got its clip.
    fn buy_ammo(&mut self, slot: usize, blink: bool) -> bool {
        if !self.can_buy(true) {
            return false;
        }
        if !(PRIMARY_WEAPON_SLOT..=PISTOL_SLOT).contains(&slot) {
            return false;
        }
        // With a shield the pistol slot is used when it holds a gun.
        let Some(player) = self.players.get(&self.ent) else {
            return false;
        };
        let item = if player.owns_shield && player.items[PISTOL_SLOT].is_some() {
            player.items[PISTOL_SLOT]
        } else {
            player.items[slot]
        };
        let Some(mut cur) = item else {
            return false;
        };
        loop {
            if !self.buy_gun_ammo(cur, blink) {
                return false;
            }
            match self.game.weapons.get(cur).and_then(|w| w.next) {
                Some(next) => cur = next,
                None => return true,
            }
        }
    }

    /// BuyAmmo with the first buy blinking the account, then the rest without it (and the secondary
    /// ammo).
    fn buy_all_ammo(&mut self, slot: usize) {
        if self.buy_ammo(slot, true) {
            // A handler can answer true for ever; no weapon takes this many clips.
            for _ in 0..MAX_CLIP_BUYS {
                if !self.buy_ammo(slot, false) {
                    break;
                }
            }
        }
    }

    /// Whether the reserve of the ammo `name` is at its carry limit (AmmoInventory against
    /// MaxAmmoCarry).
    fn ammo_at_carry_limit(&self, name: &str) -> bool {
        let index = self.game.registry.ammo_index(Some(name));
        let have = self
            .players
            .get(&self.ent)
            .and_then(|p| {
                usize::try_from(index)
                    .ok()
                    .and_then(|i| p.ammo.get(i).copied())
            })
            .unwrap_or(-1);
        have >= self.game.registry.max_ammo_carry(name)
    }

    /// the armor, the grenades, the night vision and the
    /// defuser kit and the shield.
    fn buy_item(&mut self, slot: i32) {
        chained!(self.buy_item(slot), |buyer, slot| buyer.buy_item_port(slot))
    }

    /// The body of buy_item, the original of its chain.
    fn buy_item_port(&mut self, slot: i32) {
        if !self.can_buy(true) {
            return;
        }
        let max_slot = if self.team() == Some(Team::CounterTerrorist) {
            8
        } else {
            6
        };
        if !(1..=max_slot).contains(&slot) {
            return;
        }
        let Some(player) = self.players.get(&self.ent) else {
            return;
        };
        let full_armor = self
            .eng
            .ent(self.ent)
            .is_some_and(|v| v.armorvalue >= 100.0);
        let has_helmet = player.kevlar == ArmorType::VestHelm;
        let account = player.account;
        let mut enough = false;
        let mut item: Option<(&'static str, i32)> = None;

        match slot {
            MENU_SLOT_ITEM_VEST => {
                if self.restricted(restrict::ITEM_KEVLAR) {
                    return;
                }
                if full_armor {
                    self.client_print_center("#Already_Have_Kevlar", &[]);
                    return;
                }
                if account >= KEVLAR_PRICE {
                    if has_helmet {
                        self.client_print_center("#Already_Have_Helmet_Bought_Kevlar", &[]);
                    }
                    enough = true;
                    item = Some((KEVLAR_ITEM, KEVLAR_PRICE));
                }
            }
            MENU_SLOT_ITEM_VESTHELM => {
                if self.restricted(restrict::ITEM_ASSAULT) {
                    return;
                }
                if full_armor {
                    if has_helmet {
                        self.client_print_center("#Already_Have_Kevlar_Helmet", &[]);
                        return;
                    }
                    if account >= HELMET_PRICE {
                        self.client_print_center("#Already_Have_Kevlar_Bought_Helmet", &[]);
                        enough = true;
                        item = Some((ASSAULTSUIT_ITEM, HELMET_PRICE));
                    }
                } else if has_helmet {
                    if account >= KEVLAR_PRICE {
                        self.client_print_center("#Already_Have_Helmet_Bought_Kevlar", &[]);
                        enough = true;
                        item = Some((ASSAULTSUIT_ITEM, KEVLAR_PRICE));
                    }
                } else if account >= ASSAULTSUIT_PRICE {
                    enough = true;
                    item = Some((ASSAULTSUIT_ITEM, ASSAULTSUIT_PRICE));
                }
            }
            MENU_SLOT_ITEM_FLASHGREN | MENU_SLOT_ITEM_HEGREN | MENU_SLOT_ITEM_SMOKEGREN => {
                let (ammo, entity, price) = match slot {
                    MENU_SLOT_ITEM_FLASHGREN => ("Flashbang", "weapon_flashbang", FLASHBANG_PRICE),
                    MENU_SLOT_ITEM_HEGREN => ("HEGrenade", "weapon_hegrenade", HEGRENADE_PRICE),
                    _ => ("SmokeGrenade", "weapon_smokegrenade", SMOKEGRENADE_PRICE),
                };
                let grenade = match slot {
                    MENU_SLOT_ITEM_FLASHGREN => WeaponId::Flashbang,
                    MENU_SLOT_ITEM_HEGREN => WeaponId::HeGrenade,
                    _ => WeaponId::SmokeGrenade,
                };
                if self.restricted(grenade as i32) {
                    return;
                }
                if self.ammo_at_carry_limit(ammo) {
                    self.client_print_center("#Cannot_Carry_Anymore", &[]);
                    return;
                }
                if account >= price {
                    enough = true;
                    item = Some((entity, price));
                }
            }
            MENU_SLOT_ITEM_NVG => {
                if self.restricted(restrict::ITEM_NVG) {
                    return;
                }
                let Some(player) = self.players.get_mut(&self.ent) else {
                    return;
                };
                if player.has_nightvision {
                    self.client_print_center("#Already_Have_One", &[]);
                    return;
                }
                if account >= NVG_PRICE {
                    if player.display_history & DHF_NIGHTVISION == 0 {
                        hud_hint(
                            self.hooks,
                            &mut *self.eng,
                            self.ent,
                            player,
                            "#Hint_use_nightvision",
                        );
                        player.display_history |= DHF_NIGHTVISION;
                    }
                    self.eng.emit_sound(
                        self.ent,
                        CHAN_ITEM,
                        "items/equip_nvg.wav",
                        1.0,
                        0.8,
                        0,
                        100,
                    );
                    enough = true;
                    player.has_nightvision = true;
                    add_account(
                        player,
                        &mut *self.eng,
                        self.ids,
                        self.ent,
                        -NVG_PRICE,
                        crate::player::money::RewardType::BoughtSomething,
                        true,
                        self.hooks,
                    );
                    send_item_status(&mut *self.eng, self.ids, self.ent, player);
                }
            }
            MENU_SLOT_ITEM_DEFUSEKIT => {
                if self.restricted(restrict::ITEM_DEFUSEKIT) {
                    return;
                }
                if self.team() != Some(Team::CounterTerrorist) || !self.rules.map_has_bomb_target()
                {
                    return;
                }
                let Some(player) = self.players.get_mut(&self.ent) else {
                    return;
                };
                if player.has_defuser {
                    self.client_print_center("#Already_Have_One", &[]);
                    return;
                }
                if account >= DEFUSEKIT_PRICE {
                    enough = true;
                    give_defuser(player, &mut *self.eng, self.ids, self.ent);
                    // GiveDefuser's SetScoreboardAttributes (BUILD_LATEST), before AddAccount's
                    // Money message.
                    crate::rules::broadcast_score(
                        &mut *self.eng,
                        self.ids,
                        self.ent,
                        &*self.players,
                        self.join.hooks,
                    );
                    let Some(player) = self.players.get_mut(&self.ent) else {
                        return;
                    };
                    add_account(
                        player,
                        &mut *self.eng,
                        self.ids,
                        self.ent,
                        -DEFUSEKIT_PRICE,
                        crate::player::money::RewardType::BoughtSomething,
                        true,
                        self.hooks,
                    );
                    self.eng
                        .emit_sound(self.ent, CHAN_VOICE, "items/kevlar.wav", 1.0, 0.8, 0, 100);
                }
            }
            MENU_SLOT_ITEM_SHIELD => {
                if self.restricted(restrict::ITEM_SHIELDGUN) {
                    return;
                }
                if !self.shield_can_buy() {
                    return;
                }
                if account >= SHIELDGUN_PRICE {
                    enough = true;
                    crate::weaponbox::drop_primary(
                        &mut *self.game,
                        &mut *self.eng,
                        self.ids,
                        &mut *self.rules,
                        &mut *self.players,
                        self.ent,
                        self.join.hooks,
                    );
                    if let Some(player) = self.players.get_mut(&self.ent) {
                        crate::player::shield::give_shield(
                            &mut *self.game,
                            &mut *self.eng,
                            self.ids,
                            &*self.rules,
                            self.ent,
                            player,
                            true,
                            self.join.hooks,
                        );
                        add_account(
                            player,
                            &mut *self.eng,
                            self.ids,
                            self.ent,
                            -SHIELDGUN_PRICE,
                            crate::player::money::RewardType::BoughtSomething,
                            true,
                            self.hooks,
                        );
                    }
                    self.eng.emit_sound(
                        self.ent,
                        CHAN_ITEM,
                        "items/gunpickup2.wav",
                        1.0,
                        0.8,
                        0,
                        100,
                    );
                }
            }
            _ => return,
        }

        if !enough {
            self.client_print_center("#Not_Enough_Money", &[]);
            self.client_blink();
            return;
        }
        // The weapons and the armor items alike go through GiveNamedItem, so a vest is an edict
        // that is spawned, touched and removed.
        if let Some((name, price)) = item {
            self.game.item_bought = true;
            crate::weapons::inventory::give_named_item(
                &mut *self.game,
                &mut *self.eng,
                self.ids,
                self.rules,
                &mut *self.players,
                self.ent,
                name,
                self.hooks,
            );
            self.game.item_bought = false;
            self.add_account(-price);
        }
    }
}

/// HintMessage for the player `ent` (hint.rs), the night vision hint of BuyItem.
fn hud_hint(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    text: &str,
) {
    crate::player::hint::hint_message(hooks, eng, ent, player, text);
}

/// SendItemStatus: the night vision bit (BIT(0)) and the defuser bit (BIT(1)).
pub(crate) fn send_item_status(eng: &mut dyn EngineApi, ids: &Ids, ent: u16, player: &Player) {
    let bits = u8::from(player.has_nightvision) | (u8::from(player.has_defuser) << 1);
    hud::item_status(eng, ids, ent, bits);
}

/// The defuser's body, its StatusIcon and the item status.
/// Each caller sends the scoreboard line after it, which needs the whole table.
pub(crate) fn give_defuser(player: &mut Player, eng: &mut dyn EngineApi, ids: &Ids, ent: u16) {
    player.has_defuser = true;
    if let Some(v) = eng.ent_mut(ent) {
        v.body = 1;
    }
    hud::status_icon_show(eng, MsgDest::One(ent), ids, "defuser", [0, 160, 0]);
    send_item_status(eng, ids, ent, player);
}
