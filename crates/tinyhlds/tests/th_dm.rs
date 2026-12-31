//! Deathmatch, on the real server: a test client, bots and the server console.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;
#[allow(dead_code)]
mod th;

use th::{Th, BOSS, USER};

const ASK: (&str, &str) = (
    "scripting/zz_ask/zz_ask.lua",
    r#"
hl.plugin{ name = "ask" }
local GUNS = { "m4a1", "ak47", "famas", "galil", "aug", "sg552", "mp5navy", "p90", "m3",
  "xm1014", "awp", "scout", "ump45", "mac10", "tmp", "g3sg1", "sg550", "m249", "usp", "glock18", "deagle", "p228", "fiveseven", "elite" }
local fired, unprotected = {}, {}
hl.on_weapon_primary_attack(function(weapon)
  local owner = hl.get(weapon, "weapon_owner")
  if owner then fired[owner] = true end
end)
hl.on_post_remove_spawn_protection(function(player) unprotected[player] = true end)

local function find(name) return hl.players{ name = name }[1] end
local function server(name, args, run)
  hl.command{ name = name, places = { "server" }, args_min = args, run = function(_, a)
    run(a)
    return true
  end }
end

server("zz_check", 0, function()
  local alive = hl.players{ alive = true }
  local overlap, stuck, armed, c4 = 0, 0, 0, 0
  for i, p in ipairs(alive) do
    local x, y, z = hl.get(p, "origin")
    if hl.trace({ x, y, z }, { x, y, z }, { hull = "human", monsters = false }).start_solid
      and hl.get(p, "flags") % 32768 < 16384 then -- ducking players fit smaller places
      stuck = stuck + 1
    end
    for j = i + 1, #alive do
      local a, b, c = hl.get(alive[j], "origin")
      if math.abs(a - x) < 31 and math.abs(b - y) < 31 and math.abs(c - z) < 60 then
        overlap = overlap + 1
      end
    end
    for _, gun in ipairs(GUNS) do
      if hl.find_by_owner("weapon_" .. gun, p) then
        armed = armed + 1
        break
      end
    end
    if hl.find_by_owner("weapon_c4", p) then c4 = c4 + 1 end
  end
  hl.log(string.format("check alive=%d overlap=%d stuck=%d armed=%d c4=%d;", #alive, overlap,
    stuck, armed, c4))
end)
server("zz_killall", 0, function()
  for _, p in ipairs(hl.players{ alive = true }) do hl.kill(p) end
  hl.log("killed")
end)
server("zz_at", 1, function(a)
  local x, y, z = hl.get(find(a[1]), "origin")
  hl.log(string.format("at %.0f %.0f %.0f;", x, y, z))
end)
server("zz_put", 4, function(a)
  hl.set_origin(find(a[1]), tonumber(a[2]), tonumber(a[3]), tonumber(a[4]))
  hl.log("put")
end)
server("zz_kill", 1, function(a) hl.kill(find(a[1])); hl.log("killed") end)
server("zz_who", 1, function(a)
  local p = find(a[1])
  local info = p and hl.player_info(p)
  local guns = {}
  for _, gun in ipairs(GUNS) do
    if p and hl.find_by_owner("weapon_" .. gun, p) then guns[#guns + 1] = gun end
  end
  hl.log(string.format("who %s %s %s guns=%s;", a[1], info and info.team or "none",
    info and info.alive and "alive" or "dead", table.concat(guns, ",")))
end)
server("zz_left", 0, function()
  hl.log(string.format("left boxes=%d grenades=%d;", #hl.find{ class = "weaponbox" },
    #hl.find{ class = "grenade" }))
end)
server("zz_fired", 0, function()
  local shot, kept = 0, 0
  for p in pairs(fired) do
    shot = shot + 1
    if not unprotected[p] then kept = kept + 1 end
  end
  hl.log(string.format("fired some=%s kept=%d;", tostring(shot > 0), kept))
end)
server("zz_state", 1, function(a)
  local p = find(a[1])
  local r, g, b = hl.get(p, "rendercolor")
  hl.log(string.format("state frags=%.0f deaths=%d armor=%.0f money=%d fx=%d color=%.0f,%.0f,%.0f;",
    hl.get(p, "frags"), hl.get(p, "deaths"), hl.get(p, "armorvalue"), hl.get(p, "money"),
    hl.get(p, "renderfx"), r, g, b))
end)
server("zz_score", 1, function(a)
  local p = find(a[1])
  hl.set(p, "frags", 7)
  hl.set(p, "deaths", 3)
  hl.log("scored")
end)
server("zz_map", 0, function()
  local n = 0
  for _, class in ipairs{ "func_bomb_target", "info_bomb_target", "func_buyzone",
    "armoury_entity" } do
    n = n + #hl.find{ class = class }
  end
  hl.log("map objects=" .. n .. ";")
end)
server("zz_cvars", 0, function()
  local out = {}
  for _, name in ipairs{ "mp_forcerespawn", "mp_roundrespawn_time", "mp_round_infinite",
    "mp_buytime", "mp_give_player_c4", "mp_freeforall", "mp_respawn_immunitytime" } do
    out[#out + 1] = tostring(hl.get_cvar(name))
  end
  hl.log("cvars " .. table.concat(out, " ") .. ";")
end)
"#,
);

const ON: (&str, &str) = ("configs/plugins/deathmatch.toml", "enabled = true\n");

/// Spawn places for the map.
const PLACE: (&str, &str) = (
    "configs/plugins/deathmatch/spawns-de_dust2.toml",
    // The game takes a file of one place for none; the second is for terrorists only.
    "points = [[352, 2464, -86, 0, 90, 0, 0, 0, 90, 0], [-1024, -704, 182, 0, 90, 0, 1, 0, 90, 0]]\n",
);

const SETTINGS: &str = include_str!("../../../plugins/th/configs/plugins/deathmatch/settings.toml");

/// The shipped settings with `key` of `[section]` changed from `from` to `to`.
fn set(settings: &str, section: &str, key: &str, from: &str, to: &str) -> String {
    let (head, tail) = settings
        .split_once(&format!("\n[{section}]\n"))
        .expect("the section");
    let tail = tail.replacen(
        &format!("\n{key} = {from}\n"),
        &format!("\n{key} = {to}\n"),
        1,
    );
    format!("{head}\n[{section}]\n{tail}")
}

/// Asks `command` of the helper plugin and gives the answer that starts with `start`.
fn ask(t: &mut Th, command: &str, start: &str) -> String {
    t.server_command(command, start);
    t.all(start).pop().expect("an answer")
}

fn at(t: &mut Th, name: &str) -> Vec<f32> {
    let line = ask(t, &format!("zz_at {name}"), "at ");
    let line = line.rsplit_once("at ").expect("a place").1;
    let numbers = line.trim_end_matches(';').split(' ');
    numbers.map(|n| n.parse().expect("a number")).collect()
}

fn cvars(t: &mut Th) -> String {
    let line = ask(t, "zz_cvars", "cvars ");
    line.split_once("cvars ").expect("the values").1.to_string()
}

#[test]
fn t4_deathmatch_respawns_everybody_armed_and_unloaded_gives_the_game_back() {
    let test = "t4_deathmatch_respawns_everybody_armed_and_unloaded_gives_the_game_back";
    if play::game_with_bots(test).is_none() {
        return;
    }
    let Some(mut t) = Th::start_with("dm-bots", &[BOSS], &[ASK, ON], 32) else {
        return;
    };
    // The bots else keep one slot of a full server free.
    t.server_command("bot_auto_vacate 0; echo full", "full");
    // Bots that stand still, so that nobody dies but by the test.
    t.server_command("bot_zombie 1; echo still", "still");
    t.server.add_bots(15, 16);
    t.play(BOSS, 2);
    t.wait(600);
    let now = ask(&mut t, "zz_check", "check ");
    assert!(now.contains("alive=32 overlap=0 stuck=0"), "{now}");
    // The test client has its pistol taken and is at its gun menu, or past it.
    let armed = now.contains("armed=31 c4=0;") || now.contains("armed=32 c4=0;");
    assert!(armed, "{now}");
    let map = ask(&mut t, "zz_map", "map ");
    assert!(map.contains("objects=0;"), "{map}");
    for _ in 0..3 {
        t.server_command("zz_killall", "killed");
        t.wait(200);
        let now = ask(&mut t, "zz_check", "check ");
        assert!(now.contains("alive=32 overlap=0 stuck=0"), "{now}");
    }
    let left = ask(&mut t, "zz_left", "left ");
    assert!(left.contains("boxes=0"), "{left}");

    assert!(cvars(&mut t).starts_with("0 "), "mp_forcerespawn");
    t.server_command("th unload deathmatch", "unloading deathmatch");
    t.wait(20);
    t.server_command("zz_killall", "killed");
    t.wait(40);
    let now = ask(&mut t, "zz_check", "check ");
    assert!(!now.contains("alive=32"), "{now}");
    t.stop();
}

#[test]
fn t4_deathmatch_gun_menus_spawn_place_and_protection() {
    let Some(mut t) = Th::start_with("dm-menu", &[BOSS], &[ASK, ON, PLACE], 8) else {
        return;
    };
    t.play(BOSS, 2);
    t.hear(BOSS, "CSDM: Equip", "the first spawn");
    // At the file's only place, protected and glowing in the color of the team.
    let now = at(&mut t, "boss");
    assert!(
        (now[0] - 352.0).abs() < 2.0 && (now[1] - 2464.0).abs() < 2.0,
        "{now:?}"
    );
    let state = ask(&mut t, "zz_state boss", "state ");
    assert!(state.contains("fx=19 color=0,0,255;"), "{state}");
    // New weapons: the second pistol, the second main weapon; armor and grenades come by
    // themselves.
    t.run(BOSS, "menuselect 1", "CSDM: Secondary Weapons");
    t.run(BOSS, "menuselect 2", "CSDM: Primary Weapons");
    t.client(BOSS).send("menuselect 2");
    t.wait(30);
    let who = ask(&mut t, "zz_who boss", "who boss");
    assert!(who.contains("guns=ak47,glock18;"), "{who}");
    let state = ask(&mut t, "zz_state boss", "state ");
    assert!(state.contains("armor=100"), "{state}");
    // The protection is over after three seconds.
    t.wait(400);
    let state = ask(&mut t, "zz_state boss", "state ");
    assert!(state.contains("fx=0 "), "{state}");

    // Don't show the menu again: the same weapons, no menu.
    t.client(BOSS).heard.clear();
    t.server_command("zz_kill boss", "killed");
    t.hear(BOSS, "Previous Setup", "the respawn");
    t.run(BOSS, "menuselect 3", "to re-enable your equip menu.");
    t.client(BOSS).heard.clear();
    t.server_command("zz_kill boss", "killed");
    t.wait(200);
    assert!(!t.client(BOSS).has("CSDM: Equip"));
    let who = ask(&mut t, "zz_who boss", "who boss");
    assert!(who.contains("alive guns=ak47,glock18;"), "{who}");
    t.run(BOSS, "say guns", "Your equip menu has been re-enabled.");
    t.run(BOSS, "csdm", "Version 1.0 -tinyhlds-");
    // What a menu changes outlasts a reload of the file.
    t.run(BOSS, "csdm_mst_menu", "Strip Weapons Enabled");
    t.run(BOSS, "menuselect 1", "configuration saved successfully");
    t.run(BOSS, "csdm_reload", "reloaded.");
    t.client(BOSS).heard.clear();
    t.run(BOSS, "csdm_mst_menu", "Strip Weapons Disabled");
    t.stop();
}

#[test]
fn t4_deathmatch_every_plugin_item_mode_and_packs() {
    let settings = set(SETTINGS, "items", "enabled", "false", "true");
    let settings = set(&settings, "items", "drop_packs", "0", "2");
    let settings = set(&settings, "ffa", "enabled", "false", "true");
    let files = [
        ASK,
        ON,
        (
            "configs/plugins/deathmatch/settings.toml",
            settings.as_str(),
        ),
        (
            "configs/plugins/deathmatch/items-de_dust2.toml",
            "items = [[\"weapon_awp\", -1024, -704, 182]]\n",
        ),
    ];
    let Some(mut t) = Th::start_with("dm-items", &[BOSS, USER], &files, 4) else {
        return;
    };
    t.play(BOSS, 2);
    t.play(USER, 1);
    t.wait(600);
    // The item mode takes the place of the gun menu; the bomb and the pistol are gone.
    assert!(!t.client(BOSS).has("CSDM: Equip"));
    let who = ask(&mut t, "zz_who boss", "who boss");
    assert!(who.contains("alive guns=;"), "{who}");
    t.server_command("zz_put boss -1024 -704 168", "put");
    t.wait(100);
    let who = ask(&mut t, "zz_who boss", "who boss");
    assert!(who.contains("guns=awp;"), "{who}");
    // The dead leave a pack, which gives its weapons to who walks over it.
    t.server_command("zz_put boss 352 2464 -86", "put");
    t.wait(100);
    t.server_command("zz_kill boss", "killed");
    // Soon: the round is over with its only counter-terrorist, and a restart clears packs.
    t.wait(30);
    t.server_command("zz_put user 352 2464 -92", "put");
    t.wait(30);
    let who = ask(&mut t, "zz_who user", "who user");
    assert!(who.contains("awp"), "{who}");
    let all = t.stop();
    let bad: Vec<_> = all
        .iter()
        .filter(|(_, l)| l.contains("script") && l.contains("error"))
        .collect();
    assert!(bad.is_empty(), "{bad:?}");
}
