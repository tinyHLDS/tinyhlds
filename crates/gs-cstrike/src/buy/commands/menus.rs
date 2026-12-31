//! The old-style buy menus: the `buy` and `buyequip` commands and the `menuselect` the Menu_Buy*
//! states answer. A client with VGUI menus gets the menus as VGUIMenu messages and its menuselect
//! buys nothing. The radio menus are text menus for every client (player/radio.rs).

use gs_hooks::surface::AlertType;

use crate::entvars::atoi;
use crate::player::hud;
use crate::player::join;
use crate::player::radio;
use crate::player::{Joining, Menu, Team};
use crate::weapons::WeaponId as W;

use super::Buyer;

/// The VGUI menu ids (`VGUI_Menu_Buy` to `VGUI_Menu_Buy_Item`).
const VGUI_MENU_BUY: i32 = 28;
const VGUI_MENU_BUY_PISTOL: i32 = 29;
const VGUI_MENU_BUY_SHOTGUN: i32 = 30;
const VGUI_MENU_BUY_RIFLE: i32 = 31;
const VGUI_MENU_BUY_SMG: i32 = 32;
const VGUI_MENU_BUY_MACHINEGUN: i32 = 33;
const VGUI_MENU_BUY_ITEM: i32 = 34;

/// The VGUIMenuSlot picks of the Menu_Buy state.
const SLOT_BUY_PISTOL: i32 = 1;
const SLOT_BUY_SHOTGUN: i32 = 2;
const SLOT_BUY_SMG: i32 = 3;
const SLOT_BUY_RIFLE: i32 = 4;
const SLOT_BUY_MACHINEGUN: i32 = 5;
const SLOT_BUY_PRIMAMMO: i32 = 6;
const SLOT_BUY_SECAMMO: i32 = 7;
const SLOT_BUY_ITEM: i32 = 8;

/// The keys every buy menu lists: 1 to 8 and 0 (MENU_KEY_0 is BIT(9)).
const ALL_KEYS: &[u8] = &[1, 2, 3, 4, 5, 6, 7, 8, 0];

/// The MENU_KEY bits of the keys in `keys`: digit `n` is BIT(n - 1), and 0 is BIT(9).
fn menu_keys(keys: &[u8]) -> i32 {
    keys.iter().fold(0, |bits, &key| {
        bits | if key == 0 { 1 << 9 } else { 1 << (key - 1) }
    })
}

impl Buyer<'_> {
    /// The commands that open a buy menu. True when `name` is one of them.
    pub(super) fn menu_command(&mut self, name: &str) -> bool {
        match name {
            "buy" => self.buy_menu(),
            "buyequip" => self.buyequip_menu(),
            _ => return false,
        }
        true
    }

    /// `menuselect`, which the dead can use too. True when `name` is it.
    pub(super) fn menu_select_command(&mut self, name: &str, cmd: &str) -> bool {
        if name != "menuselect" {
            return false;
        }
        self.menuselect(atoi(crate::cmd_argv(cmd, 1)));
        true
    }

    /// Sets the player's `m_iMenu` and shows `keys` with the VGUI menu `vgui_id`, or its old text
    /// `old` for a client without VGUI menus (ShowVGUIMenu).
    fn show_buy_menu(&mut self, menu: Menu, vgui_id: i32, keys: &[u8], old: &str) {
        let Some(player) = self.players.get_mut(&self.ent) else {
            return;
        };
        player.menu = menu;
        let vgui = player.vgui_menus;
        hud::show_vgui_menu(
            self.hooks,
            &mut *self.eng,
            self.ids,
            self.ent,
            vgui,
            vgui_id,
            menu_keys(keys),
            old,
        );
    }

    /// `buy`: the buy menu, in the buy zone only.
    fn buy_menu(&mut self) {
        if !self.in_buy_zone() {
            return;
        }
        self.show_buy_menu(Menu::Buy, VGUI_MENU_BUY, ALL_KEYS, "#Buy");
    }

    /// `buyequip`: the item menu, in the buy zone only.
    fn buyequip_menu(&mut self) {
        if !self.in_buy_zone() {
            return;
        }
        let (keys, text) = self.item_menu_keys();
        self.show_buy_menu(Menu::BuyItem, VGUI_MENU_BUY_ITEM, keys, text);
    }

    /// The keys and old text of the item menu, which depend on the team and on whether the map has
    /// a bomb target (and the Menu_Buy slot 8).
    fn item_menu_keys(&self) -> (&'static [u8], &'static str) {
        let ct = self.team() == Some(Team::CounterTerrorist);
        match (self.rules.map_has_bomb_target(), ct) {
            (true, true) => (ALL_KEYS, "#DCT_BuyItem"),
            (true, false) => (&[1, 2, 3, 4, 5, 6, 0], "#DT_BuyItem"),
            (false, true) => (&[1, 2, 3, 4, 5, 6, 8, 0], "#CT_BuyItem"),
            (false, false) => (&[1, 2, 3, 4, 5, 6, 0], "#T_BuyItem"),
        }
    }

    /// The menuselect command and the switch on m_iMenu. Slot 10 closes the menu, and a menu state
    /// other than the joining ones is left alone. A client with VGUI menus gets no buy from its
    /// menuselect. What the player has after a pick of a gun or an item is what a rebuy buys.
    fn menuselect(&mut self, slot: i32) {
        let Some(player) = self.players.get_mut(&self.ent) else {
            return;
        };
        let joining_menu = player.menu == Menu::ChooseAppearance || player.menu == Menu::ChooseTeam;
        if slot == 10 && (player.joining == Joining::Joined || !joining_menu) {
            player.menu = Menu::Off;
        }
        let (menu, vgui_menus) = (player.menu, player.vgui_menus);
        let who = (self.ent, menu);
        if radio::menu_select(
            self.hooks,
            self.game,
            self.players,
            self.ids,
            self.eng,
            who,
            slot,
        ) {
            return;
        }
        if menu == Menu::ClientBuy {
            let text = b"ClientCommand(): Invalid menu selected\n";
            self.eng.alert_message(AlertType::Console, text);
        }
        if vgui_menus {
            return;
        }
        match menu {
            menu @ (Menu::ChooseTeam | Menu::IgChooseTeam | Menu::ChooseAppearance) => {
                join::old_menu_select(
                    self.game,
                    self.players,
                    self.eng,
                    self.ids,
                    self.ent,
                    self.rules,
                    self.join,
                    menu,
                    slot,
                    self.hooks,
                );
            }
            Menu::Buy => self.buy_menu_slot(slot),
            Menu::BuyPistol => self.buy_pistol(slot),
            Menu::BuyShotgun => self.buy_shotgun(slot),
            Menu::BuySubMachineGun => self.buy_sub_machine_gun(slot),
            Menu::BuyRifle => self.buy_rifle(slot),
            Menu::BuyMachineGun => self.buy_machine_gun(slot),
            Menu::BuyItem => self.buy_item(slot),
            _ => {}
        }
        if matches!(
            menu,
            Menu::BuyPistol
                | Menu::BuyShotgun
                | Menu::BuySubMachineGun
                | Menu::BuyRifle
                | Menu::BuyMachineGun
                | Menu::BuyItem
        ) {
            self.build_rebuy_struct();
        }
    }

    /// The Menu_Buy switch. Each sub-menu sets its state and shows its keys; the ammo and item
    /// picks need SIGNAL_BUY.
    fn buy_menu_slot(&mut self, slot: i32) {
        let ct = self.team() == Some(Team::CounterTerrorist);
        let vip = self.rules.map_has_vip_zone();
        let t = self.team() == Some(Team::Terrorist);
        match slot {
            SLOT_BUY_PISTOL => {
                let text = if ct { "#CT_BuyPistol" } else { "#T_BuyPistol" };
                self.show_buy_menu(
                    Menu::BuyPistol,
                    VGUI_MENU_BUY_PISTOL,
                    &[1, 2, 3, 4, 5, 0],
                    text,
                );
            }
            SLOT_BUY_SHOTGUN => {
                if vip && t {
                    self.show_buy_menu(
                        Menu::BuyShotgun,
                        VGUI_MENU_BUY_SHOTGUN,
                        &[0],
                        "#AS_BuyShotgun",
                    );
                } else {
                    self.show_buy_menu(
                        Menu::BuyShotgun,
                        VGUI_MENU_BUY_SHOTGUN,
                        &[1, 2, 0],
                        "#BuyShotgun",
                    );
                }
            }
            SLOT_BUY_SMG => {
                let (keys, text): (&[u8], &str) = match (vip, ct) {
                    (true, true) => (&[1, 2, 3, 4, 0], "#AS_CT_BuySubMachineGun"),
                    (true, false) => (&[1, 3, 0], "#AS_T_BuySubMachineGun"),
                    (false, true) => (&[1, 2, 3, 4, 0], "#CT_BuySubMachineGun"),
                    (false, false) => (&[1, 2, 3, 4, 0], "#T_BuySubMachineGun"),
                };
                self.show_buy_menu(Menu::BuySubMachineGun, VGUI_MENU_BUY_SMG, keys, text);
            }
            SLOT_BUY_RIFLE => {
                let (keys, text): (&[u8], &str) = match (vip, ct) {
                    (true, true) => (&[1, 3, 4, 5, 0], "#AS_CT_BuyRifle"),
                    (true, false) => (&[1, 2, 5, 0], "#AS_T_BuyRifle"),
                    (false, true) => (&[1, 2, 3, 4, 5, 6, 0], "#CT_BuyRifle"),
                    (false, false) => (&[1, 2, 3, 4, 5, 6, 0], "#T_BuyRifle"),
                };
                self.show_buy_menu(Menu::BuyRifle, VGUI_MENU_BUY_RIFLE, keys, text);
            }
            SLOT_BUY_MACHINEGUN => {
                if vip && t {
                    self.show_buy_menu(
                        Menu::BuyMachineGun,
                        VGUI_MENU_BUY_MACHINEGUN,
                        &[0],
                        "#AS_T_BuyMachineGun",
                    );
                } else {
                    self.show_buy_menu(
                        Menu::BuyMachineGun,
                        VGUI_MENU_BUY_MACHINEGUN,
                        &[1, 0],
                        "#BuyMachineGun",
                    );
                }
            }
            SLOT_BUY_PRIMAMMO => {
                if self.in_buy_zone() {
                    self.buy_all_ammo(super::PRIMARY_WEAPON_SLOT);
                    self.build_rebuy_struct();
                }
            }
            SLOT_BUY_SECAMMO => {
                if self.in_buy_zone() {
                    self.buy_all_ammo(super::PISTOL_SLOT);
                    self.build_rebuy_struct();
                }
            }
            SLOT_BUY_ITEM if self.in_buy_zone() => {
                let (keys, text) = self.item_menu_keys();
                self.show_buy_menu(Menu::BuyItem, VGUI_MENU_BUY_ITEM, keys, text);
            }
            _ => {}
        }
    }

    fn buy_pistol(&mut self, slot: i32) {
        let id = match slot {
            1 => W::Glock18,
            2 => W::Usp,
            3 => W::P228,
            4 => W::Deagle,
            5 if self.team() == Some(Team::CounterTerrorist) => W::FiveSeven,
            5 => W::Elite,
            _ => return,
        };
        self.buy_weapon(id);
    }

    fn buy_shotgun(&mut self, slot: i32) {
        let id = match slot {
            1 => W::M3,
            2 => W::Xm1014,
            _ => return,
        };
        self.buy_weapon(id);
    }

    fn buy_sub_machine_gun(&mut self, slot: i32) {
        let ct = self.team() == Some(Team::CounterTerrorist);
        let id = match slot {
            1 if ct => W::Tmp,
            1 => W::Mac10,
            2 => W::Mp5n,
            3 => W::Ump45,
            4 => W::P90,
            _ => return,
        };
        self.buy_weapon(id);
    }

    /// Slots outside 1 to 6 return first. Slot 1 is the switch's default case, so it takes the
    /// FAMAS for a CT and the Galil for a Terrorist.
    fn buy_rifle(&mut self, slot: i32) {
        let ct = self.team() == Some(Team::CounterTerrorist);
        let id = match slot {
            2 if ct => W::Scout,
            2 => W::Ak47,
            3 if ct => W::M4a1,
            3 => W::Scout,
            4 if ct => W::Aug,
            4 => W::Sg552,
            5 if ct => W::Sg550,
            5 => W::Awp,
            6 if ct => W::Awp,
            6 => W::G3sg1,
            1 if ct => W::Famas,
            1 => W::Galil,
            _ => return,
        };
        self.buy_weapon(id);
    }

    fn buy_machine_gun(&mut self, slot: i32) {
        if slot == 1 {
            self.buy_weapon(W::M249);
        }
    }
}
