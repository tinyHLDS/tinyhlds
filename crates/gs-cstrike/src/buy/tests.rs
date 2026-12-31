//! Tests of the buy zone and the buy commands through the game loop. Each cites the original line
//! it checks.

use gs_hooks::surface::{CvarRef, EngineApi, GameDll, MsgDest};

use crate::double::Double;
use crate::player::hud::{self, HUD_PRINTCENTER};
use crate::player::{ArmorType, Menu, Msg, Team};
use crate::weapons::WeaponId;
use crate::Game;

/// The func_buyzone entity of the map (team 2, CT, as the keys say).
pub(crate) const ZONE: u16 = 20;
/// The player's client index.
pub(crate) const CLIENT: u16 = 1;
/// A floor 64 units under the spawn spots at 1088 -1000 224.
const FLOOR: ([f32; 3], [f32; 3]) = ([888.0, -1200.0, 150.0], [1288.0, -800.0, 160.0]);

/// Spawns the entity `ent` with `keys`. The engine names the edict before the game spawns it,
/// and the Double does not, so the classname is set here.
fn entity(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) {
    if let Some((_, class)) = keys.iter().find(|(k, _)| *k == "classname") {
        if let Some(v) = eng.ent_mut(ent) {
            v.classname = class.to_string();
        }
    }
    for (k, v) in keys {
        game.key_value(eng, ent, k, v);
    }
    game.spawn(eng, ent);
}

/// A map with a buy zone for CTs (func_buyzone) and spawn spots for each team, so
/// neither team is full. The zone is in the map before the server
/// activates, which sets the map flags.
pub(crate) fn map(game: &mut Game, eng: &mut Double) {
    map_with_zone_team(game, eng, "2");
}

/// The map with its buy zone for `team`: "2" is CT, and a zone with no team ("0") is for both.
fn map_with_zone_team(game: &mut Game, eng: &mut Double, team: &str) {
    map_with(game, eng, team, false);
}

/// The map with its buy zone for `team`, and an info_bomb_target when `bomb_target` is set
/// (m_bMapHasBombTarget).
pub(crate) fn map_with(game: &mut Game, eng: &mut Double, team: &str, bomb_target: bool) {
    if bomb_target {
        if let Some(v) = eng.ent_mut(30) {
            v.classname = "info_bomb_target".to_string();
        }
    }
    // The floor under the spawn spots: a bought vest is an item, and CItem::Spawn removes one with
    // nothing under it.
    eng.walls.push(FLOOR);
    eng.precache_model("*29");
    game.game_init(eng);
    entity(game, eng, 0, &[("classname", "worldspawn")]);
    entity(
        game,
        eng,
        ZONE,
        &[
            ("classname", "func_buyzone"),
            ("model", "*29"),
            ("team", team),
        ],
    );
    for n in 0..4 {
        let spot = [("origin", "1088 -1000 224"), ("angles", "0 90 0")];
        entity(
            game,
            eng,
            8 + n,
            &[("classname", "info_player_deathmatch"), spot[0], spot[1]],
        );
        entity(
            game,
            eng,
            12 + n,
            &[("classname", "info_player_start"), spot[0], spot[1]],
        );
    }
    game.server_activate(eng, 8);
}

/// Client 1 joins `team` ("2" is CT, "1" is Terrorist) and is in the game.
pub(crate) fn join(game: &mut Game, eng: &mut Double, team: &str) {
    game.client_put_in_server(eng, CLIENT);
    game.player_pre_think(eng, CLIENT);
    game.player_pre_think(eng, CLIENT);
    assert!(game.client_command(eng, CLIENT, &format!("jointeam {team}")));
    assert!(game.client_command(eng, CLIENT, "joinclass 1"));
    game.player_pre_think(eng, CLIENT);
    eng.sent.clear();
    eng.removed.clear();
}

/// A CT in the game with a buy zone on the map.
pub(crate) fn ct_in_map(game: &mut Game, eng: &mut Double) {
    map(game, eng);
    join(game, eng, "2");
}

/// The player walks into the zone at `now`: the touch sets the signal and the think takes it.
pub(crate) fn enter_zone(game: &mut Game, eng: &mut Double, now: f32) {
    eng.set_time(now);
    game.touch(eng, ZONE, CLIENT);
    game.player_pre_think(eng, CLIENT);
}

/// The bodies of the messages of kind `msg` sent since the last clear.
fn bodies(game: &Game, eng: &Double, msg: Msg) -> Vec<Vec<u8>> {
    let kind = game.ids.get(msg);
    eng.sent
        .iter()
        .filter(|(_, k, _)| *k == kind)
        .map(|(_, _, body)| body.clone())
        .collect()
}

/// The body of a centre print (TextMsg, HUD_PRINTCENTER) of `msg` with `params`.
fn print_body(msg: &str, params: &[&str]) -> Vec<u8> {
    hud::text_msg_body(HUD_PRINTCENTER, msg, params)
}

/// The Money message body: the account as a little-endian i32, then the track byte.
fn money_body(account: i32, track: bool) -> Vec<u8> {
    let mut body = account.to_le_bytes().to_vec();
    body.push(u8::from(track));
    body
}

/// Types `cmd` as client 1.
fn type_command(game: &mut Game, eng: &mut Double, cmd: &str) {
    assert!(game.client_command(eng, CLIENT, cmd));
}

fn held(game: &Game, id: WeaponId) -> bool {
    game.players[&CLIENT]
        .active
        .and_then(|item| game.state.weapons.get(item))
        .is_some_and(|w| w.id == id)
}

/// CT in the zone types `m4a1` with 16000: the price (3100) comes off, the Money message says so,
/// and the rifle is in hand. ClientCommand's alias and BuyWeaponByWeaponID with the account.
#[test]
fn ct_in_zone_buys_m4a1() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;
    eng.sent.clear();

    type_command(&mut game, &mut eng, "m4a1");

    assert_eq!(game.players[&CLIENT].account, 12900);
    assert_eq!(
        bodies(&game, &eng, Msg::Money),
        vec![money_body(12900, true)]
    );
    assert!(held(&game, WeaponId::M4a1));
}

/// BuyWeaponByWeaponID: mp_refill_bpammo_weapons above 1 gives the bought gun its whole reserve.
#[test]
fn a_bought_gun_comes_with_its_reserve_when_the_server_refills_it() {
    for (refill, reserve) in [(1.0, 0), (2.0, 90)] {
        let mut game = Game::default();
        let mut eng = Double::new(32);
        ct_in_map(&mut game, &mut eng);
        enter_zone(&mut game, &mut eng, 1.0);
        eng.cvar_set_float(CvarRef::Name("mp_refill_bpammo_weapons"), refill);
        game.players.get_mut(&CLIENT).expect("client 1").account = 16000;

        type_command(&mut game, &mut eng, "m4a1");

        let slot = game.state.registry.ammo_index(Some("556Nato"));
        assert_eq!(game.players[&CLIENT].ammo[slot as usize], reserve);
    }
}

/// Out of the zone the alias refuses silently: the original CanPlayerBuy returns false with no
/// print when SIGNAL_BUY is not set. The brief's `#Not_in_buy_zone` print does not exist in the
/// original game, so there is no TextMsg and no change.
#[test]
fn out_of_zone_refuses_silently() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;

    type_command(&mut game, &mut eng, "m4a1");

    assert!(bodies(&game, &eng, Msg::TextMsg).is_empty());
    assert_eq!(game.players[&CLIENT].account, 16000);
    assert!(!held(&game, WeaponId::M4a1));
}

/// PreThink's press-buy hint: none out of the zone, one ordinary hint on the first think in the
/// zone, and DHF_ROUND_STARTED stops a second.
#[test]
fn entering_the_buy_zone_queues_the_press_buy_hint_once() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    let player = game.players.get_mut(&CLIENT).expect("client 1");
    player.show_hints = true;
    player.hint_queue.reset();
    let press = b"#Hint_press_buy_to_purchase\0\x01\x00".to_vec();
    // Queued or already sent as HudTextArgs (hint.rs update_queue).
    let count = |game: &Game, eng: &Double| {
        let queued = game.players[&CLIENT].hint_queue.texts();
        let queued = queued
            .iter()
            .filter(|t| t.as_bytes() == &press[..press.len() - 3])
            .count();
        let sent = bodies(game, eng, Msg::HudTextArgs);
        queued + sent.iter().filter(|b| **b == press).count()
    };
    game.player_pre_think(&mut eng, CLIENT);
    assert_eq!(count(&game, &eng), 0, "not in the zone");

    enter_zone(&mut game, &mut eng, 1.0);
    game.player_pre_think(&mut eng, CLIENT);
    assert_eq!(count(&game, &eng), 1);
    enter_zone(&mut game, &mut eng, 9.0);
    game.player_pre_think(&mut eng, CLIENT);
    assert_eq!(count(&game, &eng), 1, "the bit stops a second hint");
}

/// After mp_buytime (1.5 minutes, 90 seconds) the buy is refused with the "#Cant_buy" print and the
/// time in seconds.
#[test]
fn after_buytime_prints_cant_buy() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;
    enter_zone(&mut game, &mut eng, 200.0);
    eng.sent.clear();

    type_command(&mut game, &mut eng, "m4a1");

    assert_eq!(
        bodies(&game, &eng, Msg::TextMsg),
        vec![print_body("#Cant_buy", &["90"])]
    );
    assert_eq!(game.players[&CLIENT].account, 16000);
    assert!(!held(&game, WeaponId::M4a1));
}

/// A Terrorist typing `m4a1` is refused with the "not available" print (BuyWeaponByWeaponID's
/// maptype list, and HandleBuyAliasCommands).
#[test]
fn terrorist_m4a1_is_not_available() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    map(&mut game, &mut eng);
    join(&mut game, &mut eng, "1");
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;

    type_command(&mut game, &mut eng, "m4a1");

    assert_eq!(
        bodies(&game, &eng, Msg::TextMsg),
        vec![print_body("#Alias_Not_Avail", &["#M4A1"])]
    );
    assert!(!held(&game, WeaponId::M4a1));
    assert_eq!(game.players[&CLIENT].account, 16000);
}

/// `vesthelm` with 650 is short of the assault suit (1000), so it prints and blinks the account.
/// With 1000 the suit is given: the ItemPickup names it, the ArmorType byte is 1 for the suit and
/// 1000 comes off.
#[test]
fn vesthelm_needs_the_suit_price() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 650;
    eng.sent.clear();

    type_command(&mut game, &mut eng, "vesthelm");
    assert_eq!(
        bodies(&game, &eng, Msg::TextMsg),
        vec![print_body("#Not_Enough_Money", &[])]
    );
    assert_eq!(bodies(&game, &eng, Msg::BlinkAcct), vec![vec![2u8]]);
    assert_eq!(game.players[&CLIENT].account, 650);

    game.players.get_mut(&CLIENT).expect("client 1").account = 1000;
    eng.sent.clear();
    type_command(&mut game, &mut eng, "vesthelm");

    assert_eq!(
        bodies(&game, &eng, Msg::ItemPickup),
        vec![b"item_assaultsuit\0".to_vec()]
    );
    assert_eq!(bodies(&game, &eng, Msg::ArmorType), vec![vec![1u8]]);
    assert_eq!(game.players[&CLIENT].account, 0);
    assert_eq!(bodies(&game, &eng, Msg::Money), vec![money_body(0, true)]);
}

/// The vest is bought through GiveNamedItem: a fresh edict is created as item_kevlar, spawned,
/// touched by the buyer and removed by CItem::ItemTouch (SF_NORESPAWN), so the edict is free again
/// and no item row is left.
#[test]
fn a_bought_vest_is_an_item_edict_that_is_touched_and_removed() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 1000;
    let free = eng.create_entity().expect("a free edict");
    eng.remove_entity(free);
    eng.removed.clear();
    eng.sent.clear();

    type_command(&mut game, &mut eng, "vest");

    assert!(eng.marked_for_removal(free));
    assert_eq!(game.players[&CLIENT].kevlar, ArmorType::Vest);
    assert_eq!(eng.ent(CLIENT).expect("client 1").armorvalue, 100.0);
    assert_eq!(
        bodies(&game, &eng, Msg::ItemPickup),
        vec![b"item_kevlar\0".to_vec()]
    );
    assert_eq!(game.players[&CLIENT].account, 350);
}

/// `primammo` with a rifle, a reserve of 0 and 200: each clip costs 60 (M4A1 clip cost) and holds
/// 30 rounds (556Nato buy size), so three clips fill the reserve to 90 (the rifle's max_ammo1) and
/// leave 20.
#[test]
fn primammo_fills_the_reserve_by_clips() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;
    type_command(&mut game, &mut eng, "m4a1");
    let rifle = game.players[&CLIENT].items[1].expect("the M4A1");
    let idx = game.state.registry.ammo_index(Some("556Nato")) as usize;
    {
        let player = game.players.get_mut(&CLIENT).expect("client 1");
        player.account = 200;
        player.ammo[idx] = 0;
    }
    let free = eng.create_entity().expect("a free edict");
    eng.remove_entity(free);
    eng.removed.clear();
    eng.sent.clear();

    type_command(&mut game, &mut eng, "primammo");

    assert_eq!(game.players[&CLIENT].ammo[idx], 90);
    assert_eq!(game.players[&CLIENT].account, 20);
    assert_eq!(
        eng.sounds
            .iter()
            .filter(|sound| sound.0 == rifle && sound.2 == "items/9mmclip1.wav")
            .count(),
        3,
        "the rifle plays the sound for each clip"
    );
    assert!(eng.removed.is_empty(), "no ammo entity is made");
    assert_eq!(eng.create_entity(), Some(free));
}

/// Entering the zone shows the buy zone StatusIcon, and leaving it hides it (BuyZoneIcon_Set and
/// BuyZoneIcon_Clear). The icon is green, RGB 0,160,0 (BuyZoneIcon_Set).
#[test]
fn zone_enter_shows_and_leave_hides_status_icon() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    eng.sent.clear();

    enter_zone(&mut game, &mut eng, 1.0);
    let mut show = vec![hud::STATUSICON_SHOW];
    show.extend_from_slice(b"buyzone\0");
    show.extend_from_slice(&[0, 160, 0]);
    assert_eq!(bodies(&game, &eng, Msg::StatusIcon), vec![show]);

    // No touch this time: the think after the handle-signals interval takes the state down.
    eng.set_time(2.0);
    game.player_pre_think(&mut eng, CLIENT);
    let mut hide = vec![hud::STATUSICON_HIDE];
    hide.extend_from_slice(b"buyzone\0");
    assert_eq!(bodies(&game, &eng, Msg::StatusIcon).len(), 2);
    assert_eq!(bodies(&game, &eng, Msg::StatusIcon)[1], hide);
    assert!(eng.sent.iter().all(|(d, _, _)| *d == MsgDest::One(CLIENT)));
}

/// An info_map_parameters with `buying` 1 lets only the CTs buy, 2 only the Terrorists and 3
/// nobody: the others are in no buy zone (CanPlayerBuy), with mp_buy_anywhere as without it.
#[test]
fn a_map_that_stops_a_team_from_buying_gives_it_no_zone() {
    for (buying, team, zone) in [
        ("0", "1", true),
        ("0", "2", true),
        ("1", "1", false),
        ("1", "2", true),
        ("2", "1", true),
        ("2", "2", false),
        ("3", "1", false),
        ("3", "2", false),
    ] {
        for anywhere in [false, true] {
            let mut game = Game::default();
            let mut eng = Double::new(32);
            map_with_zone_team(&mut game, &mut eng, "0");
            let keys = [("classname", "info_map_parameters"), ("buying", buying)];
            entity(&mut game, &mut eng, 25, &keys);
            join(&mut game, &mut eng, team);
            if anywhere {
                eng.cvar_set_float(CvarRef::Name("mp_buy_anywhere"), 1.0);
                eng.set_time(1.0);
                game.player_pre_think(&mut eng, CLIENT);
            } else {
                enter_zone(&mut game, &mut eng, 1.0);
            }
            let shown = !bodies(&game, &eng, Msg::StatusIcon).is_empty();
            assert_eq!(shown, zone, "buying {buying}, team {team}, {anywhere}");
        }
    }
}

/// A CT holding an M4A1 buys `famas`. The old rifle goes to a weaponbox on the floor through
/// DropPrimary, and the FAMAS is the one primary left.
#[test]
fn buying_a_rifle_over_a_rifle_drops_the_old_one_in_a_weaponbox() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;
    type_command(&mut game, &mut eng, "m4a1");
    let m4 = game.players[&CLIENT].items[1].expect("the M4A1 is the primary");

    type_command(&mut game, &mut eng, "famas");

    let primary = game.players[&CLIENT].items[1].expect("a primary");
    assert_eq!(
        game.state.weapons.get(primary).map(|w| w.id),
        Some(WeaponId::Famas)
    );
    assert!(game
        .state
        .weapons
        .get(primary)
        .is_some_and(|w| w.next.is_none()));
    assert_eq!(
        game.state.weaponboxes.len(),
        1,
        "the M4A1 is in a weaponbox"
    );
    assert!(
        game.state.weapons.get(m4).is_some(),
        "the M4A1 still exists"
    );
}

/// Client 1 joins as a CT on the buy-zone map. Without VGUI menus the client sends `_vgui_menus 0`,
/// so its menus are the old text ones.
fn ct_in_map_with_menus(game: &mut Game, eng: &mut Double, vgui: bool) {
    map(game, eng);
    if !vgui {
        assert!(game
            .client_user_info_changed(eng, CLIENT, "\\name\\bob\\_vgui_menus\\0\\")
            .is_none());
    }
    join(game, eng, "2");
}

/// The VGUIMenu body of the menu `menu` with the key bits `bits`: the type, the bits as a short,
/// time -1, and " ".
fn vgui_menu_body(menu: u8, bits: u16) -> Vec<u8> {
    let mut body = vec![menu];
    body.extend_from_slice(&bits.to_le_bytes());
    body.extend_from_slice(&[0xFF, 0, b' ', 0]);
    body
}

/// The old ShowMenu body of `text` with the key bits `bits`: the bits as a short, time -1,
/// need-more 0, and the text (the time as a char).
fn old_menu_body(bits: u16, text: &str) -> Vec<u8> {
    let mut body = bits.to_le_bytes().to_vec();
    body.extend_from_slice(&[0xFF, 0]);
    body.extend_from_slice(text.as_bytes());
    body.push(0);
    body
}

/// `buy` in the zone sends the buy menu as a VGUIMenu (VGUI_Menu_Buy, keys 1 to 8 and 0, bits
/// 0x2FF) with VGUI menus on.
#[test]
fn buy_in_zone_sends_the_vgui_buy_menu() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map_with_menus(&mut game, &mut eng, true);
    enter_zone(&mut game, &mut eng, 1.0);
    eng.sent.clear();

    type_command(&mut game, &mut eng, "buy");

    assert_eq!(
        bodies(&game, &eng, Msg::VGUIMenu),
        vec![vgui_menu_body(28, 0x2FF)]
    );
    assert!(bodies(&game, &eng, Msg::ShowMenu).is_empty());
}

/// With VGUI menus off the same buy menu is the old text menu, "#Buy".
#[test]
fn buy_in_zone_sends_the_old_buy_menu_without_vgui() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map_with_menus(&mut game, &mut eng, false);
    enter_zone(&mut game, &mut eng, 1.0);
    eng.sent.clear();

    type_command(&mut game, &mut eng, "buy");

    assert_eq!(
        bodies(&game, &eng, Msg::ShowMenu),
        vec![old_menu_body(0x2FF, "#Buy")]
    );
    assert!(bodies(&game, &eng, Msg::VGUIMenu).is_empty());
}

/// Outside the buy zone `buy` sends nothing (SIGNAL_BUY).
#[test]
fn buy_outside_the_zone_sends_nothing() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map_with_menus(&mut game, &mut eng, false);
    eng.sent.clear();

    type_command(&mut game, &mut eng, "buy");

    assert!(bodies(&game, &eng, Msg::ShowMenu).is_empty());
    assert!(bodies(&game, &eng, Msg::VGUIMenu).is_empty());
    assert_eq!(game.players[&CLIENT].menu, Menu::Off);
}

/// In the CT buy menu, menuselect 4 opens the rifle menu and menuselect 1 in it buys slot 1, the
/// default case of BuyRifle, which is the CT's FAMAS. A VGUI client gets no buy from menuselect
/// (canOpenOldMenu), so this client has VGUI menus off.
#[test]
fn ct_menuselect_4_then_1_buys_the_first_rifle() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map_with_menus(&mut game, &mut eng, false);
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;
    type_command(&mut game, &mut eng, "buy");
    eng.sent.clear();

    type_command(&mut game, &mut eng, "menuselect 4");
    assert_eq!(game.players[&CLIENT].menu, Menu::BuyRifle);
    assert_eq!(
        bodies(&game, &eng, Msg::ShowMenu),
        vec![old_menu_body(0x23F, "#CT_BuyRifle")]
    );

    type_command(&mut game, &mut eng, "menuselect 1");

    assert_eq!(game.players[&CLIENT].account, 16000 - 2250);
    assert!(held(&game, WeaponId::Famas));
}

/// Menuselect 10 closes the buy menu: m_iMenu goes to Menu_OFF, and a later pick does nothing (the
/// Menu_OFF case).
#[test]
fn menuselect_10_closes_the_buy_menu() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map_with_menus(&mut game, &mut eng, false);
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;
    type_command(&mut game, &mut eng, "buy");

    type_command(&mut game, &mut eng, "menuselect 10");
    assert_eq!(game.players[&CLIENT].menu, Menu::Off);
    eng.sent.clear();
    type_command(&mut game, &mut eng, "menuselect 4");

    assert_eq!(game.players[&CLIENT].menu, Menu::Off);
    assert!(bodies(&game, &eng, Msg::ShowMenu).is_empty());
    assert_eq!(game.players[&CLIENT].account, 16000);
}

/// A client without VGUI menus at the team menu (Menu_ChooseTeam) that sends `menuselect 2` joins
/// CT: HandleMenu_ChooseTeam takes the slot and m_iMenu goes to the appearance menu.
#[test]
fn old_menu_menuselect_2_joins_ct_from_the_team_menu() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    map(&mut game, &mut eng);
    assert!(game
        .client_user_info_changed(&mut eng, CLIENT, "\\name\\bob\\_vgui_menus\\0\\")
        .is_none());
    game.client_put_in_server(&mut eng, CLIENT);
    game.player_pre_think(&mut eng, CLIENT);
    game.player_pre_think(&mut eng, CLIENT);
    assert_eq!(game.players[&CLIENT].menu, Menu::ChooseTeam);

    type_command(&mut game, &mut eng, "menuselect 2");

    assert_eq!(game.players[&CLIENT].team, Some(Team::CounterTerrorist));
    assert_eq!(game.players[&CLIENT].menu, Menu::ChooseAppearance);
}

/// With VGUI menus on, the same `menuselect 2` at the team menu does nothing: the client picks its
/// team from the VGUI menu, so the old menuselect arms are not run (canOpenOldMenu).
#[test]
fn vgui_menuselect_2_at_the_team_menu_does_nothing() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    map(&mut game, &mut eng);
    game.client_put_in_server(&mut eng, CLIENT);
    game.player_pre_think(&mut eng, CLIENT);
    game.player_pre_think(&mut eng, CLIENT);
    assert_eq!(game.players[&CLIENT].menu, Menu::ChooseTeam);
    let team = game.players[&CLIENT].team;

    type_command(&mut game, &mut eng, "menuselect 2");

    assert_eq!(game.players[&CLIENT].team, team);
    assert_eq!(game.players[&CLIENT].menu, Menu::ChooseTeam);
}

/// CT: `cl_setautobuy m4a1 ak47 vesthelm` outside the zone stores the words and buys nothing. In
/// the zone `cl_autobuy` buys the M4A1 (3100), then skips the AK47 because a primary is bought
/// (ShouldExecuteAutoBuyCommand), then buys the assault suit (1000).
#[test]
fn ct_cl_autobuy_buys_the_rifle_and_the_armor_and_skips_the_second_rifle() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;

    type_command(&mut game, &mut eng, "cl_setautobuy m4a1 ak47 vesthelm");
    assert_eq!(game.players[&CLIENT].account, 16000);

    enter_zone(&mut game, &mut eng, 1.0);
    eng.sent.clear();
    type_command(&mut game, &mut eng, "cl_autobuy");

    assert_eq!(game.players[&CLIENT].account, 11900);
    assert!(held(&game, WeaponId::M4a1));
    assert_eq!(game.players[&CLIENT].kevlar, ArmorType::VestHelm);
    assert_eq!(
        bodies(&game, &eng, Msg::Money),
        vec![money_body(12900, true), money_body(11900, true)]
    );
    assert!(bodies(&game, &eng, Msg::TextMsg).is_empty());
}

/// T: the M4A1 is not the terrorist's rifle, so its alias prints nothing (g_bClientPrintEnable is
/// off) and buys nothing. The AK47 is then the first rifle bought (2500), and the assault suit
/// follows (1000). ParseAutoBuyString over the alias table.
#[test]
fn terrorist_cl_autobuy_skips_the_rifle_it_cannot_buy() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    map_with_zone_team(&mut game, &mut eng, "0");
    join(&mut game, &mut eng, "1");
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;

    type_command(&mut game, &mut eng, "cl_setautobuy m4a1 ak47 vesthelm");
    enter_zone(&mut game, &mut eng, 1.0);
    eng.sent.clear();
    type_command(&mut game, &mut eng, "cl_autobuy");

    assert_eq!(game.players[&CLIENT].account, 12500);
    assert!(held(&game, WeaponId::Ak47));
    assert_eq!(game.players[&CLIENT].kevlar, ArmorType::VestHelm);
    assert!(bodies(&game, &eng, Msg::TextMsg).is_empty());
}

/// CT buys the M4A1 (3100), a flashbang (200) and the vest (650), then loses them. `cl_setrebuy`
/// with the string below buys them again in the order the string names them (Rebuy; the struct from
/// BuildRebuyStruct). The Money messages show the order: the rifle, then the flashbang, then the
/// vest. The string is ours: the original has no default rebuy string.
#[test]
fn buy_m4a1_flash_vest_then_rebuy_buys_them_again_in_string_order() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;
    type_command(&mut game, &mut eng, "m4a1");
    type_command(&mut game, &mut eng, "flash");
    type_command(&mut game, &mut eng, "vest");
    assert_eq!(game.players[&CLIENT].account, 12050);

    let flash = game.state.registry.ammo_index(Some("Flashbang"));
    let player = game.players.get_mut(&CLIENT).expect("client 1");
    player.items[1] = None;
    player.active = None;
    player.kevlar = ArmorType::None;
    player.ammo[flash as usize] = 0;
    if let Some(vars) = eng.ent_mut(CLIENT) {
        vars.armorvalue = 0.0;
    }
    eng.sent.clear();

    type_command(
        &mut game,
        &mut eng,
        "cl_setrebuy \"primaryWeapon flashbang armor\"",
    );

    assert_eq!(
        bodies(&game, &eng, Msg::Money),
        vec![
            money_body(8950, true),
            money_body(8750, true),
            money_body(8100, true)
        ]
    );
    assert!(held(&game, WeaponId::M4a1));
    assert_eq!(game.players[&CLIENT].ammo[flash as usize], 1);
    assert_eq!(game.players[&CLIENT].kevlar, ArmorType::Vest);
}

/// CT in the zone types `shield` with 16000: the price (2200) comes off, the player owns the
/// shield, and the gunpickup2 sound goes out.
#[test]
fn ct_in_zone_buys_the_shield() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;
    eng.sent.clear();
    eng.sounds.clear();

    type_command(&mut game, &mut eng, "shield");

    let player = &game.players[&CLIENT];
    assert_eq!(player.account, 13800);
    assert!(player.owns_shield);
    assert_eq!(
        bodies(&game, &eng, Msg::Money),
        vec![money_body(13800, true)]
    );
    // The client draws the shield as a weapon of its own (GiveShield).
    let shield = b"weapon_shieldgun\0\xff\xff\xff\xff\0\0\0\0".to_vec();
    assert_eq!(bodies(&game, &eng, Msg::WeaponList), vec![shield]);
    assert_eq!(bodies(&game, &eng, Msg::WeapPickup), vec![vec![0]]);
    // EMIT_SOUND(CHAN_ITEM, VOL_NORM, ATTN_NORM).
    assert_eq!(
        eng.sounds,
        vec![(
            CLIENT,
            crate::consts::CHAN_ITEM,
            "items/gunpickup2.wav".to_string(),
            1.0,
            0.8,
            0,
            100
        )]
    );
}

/// A terrorist does not get the shield: the alias is CT only (with the `#TactShield_Desc` fail
/// item), so the account and the ownership do not change.
#[test]
fn terrorist_cannot_buy_the_shield() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    map(&mut game, &mut eng);
    join(&mut game, &mut eng, "1");
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;

    type_command(&mut game, &mut eng, "shield");

    assert_eq!(game.players[&CLIENT].account, 16000);
    assert!(!game.players[&CLIENT].owns_shield);
}

/// The shielded player cannot buy an Elite (CanBuyThis): the account is unchanged and no pistol is
/// given.
#[test]
fn shielded_player_cannot_buy_an_elite() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;
    type_command(&mut game, &mut eng, "shield");
    let account = game.players[&CLIENT].account;

    type_command(&mut game, &mut eng, "elites");

    assert_eq!(game.players[&CLIENT].account, account);
    assert!(!held(&game, WeaponId::Elite));
}

/// Buying the shield with a rifle in hand drops the rifle (DropPrimary): the primary slot is empty
/// and its box is on the ground.
#[test]
fn buying_the_shield_drops_the_primary() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;
    type_command(&mut game, &mut eng, "m4a1");
    assert!(game.players[&CLIENT].items[1].is_some());

    type_command(&mut game, &mut eng, "shield");

    assert!(game.players[&CLIENT].items[1].is_none());
    assert!(game.players[&CLIENT].owns_shield);
    assert_eq!(game.state.weaponboxes.len(), 1);
    assert_eq!(game.players[&CLIENT].account, 12900 - 2200);
}

/// CT: `cl_autobuy` over `shield m4a1 vesthelm` buys the shield (2200), then skips the M4A1: with
/// no gun in the primary slot the shield counts as the primary (PostAutoBuyCommandProcessing), so
/// ShouldExecuteAutoBuyCommand refuses the rifle. The assault suit follows (1000).
#[test]
fn ct_cl_autobuy_buys_the_shield_as_the_primary() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;
    type_command(&mut game, &mut eng, "cl_setautobuy shield m4a1 vesthelm");
    enter_zone(&mut game, &mut eng, 1.0);

    type_command(&mut game, &mut eng, "cl_autobuy");

    let player = &game.players[&CLIENT];
    assert!(player.owns_shield);
    assert!(player.items[1].is_none());
    assert_eq!(player.kevlar, ArmorType::VestHelm);
    assert_eq!(player.account, 16000 - 2200 - 1000);
}

/// CT buys the shield, then loses it. The rebuy struct took the shield as the primary
/// (WEAPON_SHIELDGUN, BuildRebuyStruct), so `primaryWeapon` runs the "shield" alias
/// (RebuyPrimaryWeapon) and buys it again.
#[test]
fn rebuy_buys_the_shield_again() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;
    type_command(&mut game, &mut eng, "shield");
    assert_eq!(game.players[&CLIENT].account, 13800);

    let player = game.players.get_mut(&CLIENT).expect("client 1");
    player.owns_shield = false;
    player.has_primary = false;

    type_command(&mut game, &mut eng, "cl_setrebuy \"primaryWeapon\"");

    let player = &game.players[&CLIENT];
    assert!(player.owns_shield);
    assert_eq!(player.account, 13800 - 2200);
}

/// CT in the zone opens the client-side buy menu (`client_buy_open` sets Menu_ClientBuy), then
/// dies. Killed's BuyZoneIcon_Clear hides the icon and sends BuyClose for that menu.
#[test]
fn dying_with_the_client_buy_menu_open_closes_it() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    ct_in_map(&mut game, &mut eng);
    enter_zone(&mut game, &mut eng, 1.0);
    type_command(&mut game, &mut eng, "client_buy_open");
    assert_eq!(game.players[&CLIENT].menu, Menu::ClientBuy);
    eng.sent.clear();

    eng.set_time(2.0);
    game.client_kill(&mut eng, CLIENT);

    assert_eq!(bodies(&game, &eng, Msg::BuyClose), vec![Vec::<u8>::new()]);
}

/// CT buys the defuse kit. GiveDefuser sends the StatusIcon, the ItemStatus and, under
/// BUILD_LATEST, the ScoreAttrib with the DEFKIT bit to every player, all before AddAccount's Money
/// message.
#[test]
fn bought_defuser_sends_score_attrib_before_money() {
    let mut game = Game::default();
    let mut eng = Double::new(32);
    map_with(&mut game, &mut eng, "2", true);
    join(&mut game, &mut eng, "2");
    enter_zone(&mut game, &mut eng, 1.0);
    game.players.get_mut(&CLIENT).expect("client 1").account = 16000;
    eng.sent.clear();

    type_command(&mut game, &mut eng, "defuser");

    let score = game.ids.get(Msg::ScoreAttrib);
    let money = game.ids.get(Msg::Money);
    let kinds: Vec<_> = eng
        .sent
        .iter()
        .filter(|(_, k, _)| *k == score || *k == money)
        .cloned()
        .collect();
    assert_eq!(
        kinds,
        vec![
            (MsgDest::One(CLIENT), score, vec![CLIENT as u8, 1 << 3]),
            (MsgDest::One(CLIENT), money, money_body(15800, true)),
        ]
    );
    // On the channel of the FIXES side.
    let sound = eng.sounds.last().map(|it| (it.1, it.2.as_str()));
    let kit = (crate::consts::CHAN_VOICE, "items/kevlar.wav");
    assert_eq!(sound, Some(kit));
}
