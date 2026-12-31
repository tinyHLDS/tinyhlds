//! The weapon restrictions of `plugins/th`. See th_admin.rs.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;
#[allow(dead_code)]
mod th;

use th::{Th, BOSS, MOD, USER};

/// What a test asks and gives a player's weapons with.
const ASK: (&str, &str) = (
    "scripting/zz_ask/zz_ask.lua",
    r#"
hl.plugin{ name = "ask" }
local WEAPONS = { "m4a1", "famas", "awp", "ak47", "galil", "deagle", "usp", "glock18" }
local function each(who, fn)
  for _, p in ipairs(hl.players()) do
    local info = hl.player_info(p)
    if who == "bots" and info.bot or info.name == who then fn(p) end
  end
end
hl.command{ name = "zz_spawn", places = { "server" }, args_min = 1, run = function(_, args)
  each(args[1], function(p) hl.respawn(p) end)
  return true
end }
hl.command{ name = "zz_money", places = { "server" }, args_min = 1, run = function(_, args)
  each(args[1], function(p) hl.set_money(p, 16000) end)
  return true
end }
hl.command{ name = "zz_strip", places = { "server" }, args_min = 1, run = function(_, args)
  each(args[1], function(p) hl.strip_weapons(p, false) end)
  return true
end }
hl.command{ name = "zz_give", places = { "server" }, args_min = 2, run = function(_, args)
  each(args[1], function(p) hl.give_item(p, args[2]) end)
  return true
end }
hl.command{ name = "zz_has", places = { "server" }, args_min = 1, run = function(_, args)
  each(args[1], function(p)
    local out = {}
    for _, name in ipairs(WEAPONS) do
      if hl.find_by_owner("weapon_" .. name, p) then out[#out + 1] = name end
    end
    hl.log_message("has " .. table.concat(out, " ") .. " ;")
  end)
  return true
end }
"#,
);

fn has(t: &mut Th, who: &str) -> String {
    t.wait(4);
    t.server_command(&format!("zz_has {who}"), "has ");
    t.all("has ").pop().expect("an answer")
}

fn buy(t: &mut Th, commands: &[&str]) {
    for command in commands {
        t.server.console("zz_money boss");
        t.wait(4);
        t.client(BOSS).send(command);
        t.wait(8);
    }
}

#[test]
fn t4_restrictions_check_right_and_argument() {
    let Some(mut t) = Th::start("rest-rights", &[BOSS, MOD, USER]) else {
        return;
    };
    for command in ["th_restrict on awp", "th_restmenu"] {
        t.run(USER, command, "You have no access to that command.");
        t.run(MOD, command, "You have no access to that command.");
    }
    t.run(BOSS, "th_restrict", "Usage: ");
    t.run(
        BOSS,
        "th_restrict on \"awp; quit\"",
        "There is no weapon or group",
    );
    t.run(BOSS, "th_restrict on awp", "Restricted: awp");
    t.run(BOSS, "th_restrict on pistols", "usp glock18");
    t.run(BOSS, "th_restrict off pistols", "Restricted: awp");
    t.run(BOSS, "th_restrict save", "The restrictions are saved.");
    t.run(BOSS, "th_restrict off all", "Restricted: -");
    t.run(BOSS, "th_restrict load", "are loaded.");
    t.run(BOSS, "th_restrict status", "Restricted: awp");
    t.run(BOSS, "th_restrict list", "snipers: scout awp");
    t.run(BOSS, "th_restmenu", "Restrict");
    t.run(BOSS, "menuselect 7", "vesthelm");
    t.run(BOSS, "menuselect 1", "vest - restricted");
    t.line("restrict on vest");
    t.stop();
}

#[test]
fn t4_a_restricted_weapon_cannot_be_had() {
    let Some(mut t) = Th::start_with("rest-have", &[BOSS], &[ASK], 32) else {
        return;
    };
    t.server.console("mp_buytime 9");
    t.play(BOSS, 2);
    t.wait(100);
    // The control: without a restriction the weapon is bought.
    buy(&mut t, &["m4a1"]);
    assert!(has(&mut t, "boss").contains("m4a1"));
    t.server_command("zz_strip boss; echo stripped", "stripped");
    let held = has(&mut t, "boss");
    assert!(held.ends_with("has  ;"), "{held}");
    t.server_command("th_restrict on m4a1; echo on", "on");
    t.server_command("th_restrict on awp; echo awp", "awp");
    buy(&mut t, &["m4a1", "awp", "rebuy"]);
    t.client(BOSS).send("cl_setautobuy m4a1 famas");
    buy(&mut t, &["autobuy"]);
    let held = has(&mut t, "boss");
    assert!(!held.contains("m4a1") && !held.contains("awp"), "{held}");
    assert!(held.contains("famas"), "autobuy takes the next: {held}");
    t.server_command("zz_give boss weapon_awp; echo given", "given");
    let held = has(&mut t, "boss");
    assert!(!held.contains("awp"), "{held}");
    t.server_command("zz_give boss weapon_ak47; echo given2", "given2");
    assert!(has(&mut t, "boss").contains("ak47"));
    t.stop();
}

#[test]
fn t4_bots_get_no_restricted_weapon() {
    let Some(mut t) = Th::start_with("rest-bots", &[], &[ASK], 32) else {
        return;
    };
    if play::game_with_bots("rest-bots-have").is_none() {
        return;
    }
    for group in ["rifles", "snipers", "shotguns", "smgs", "machineguns"] {
        t.server_command(&format!("th_restrict on {group}; echo {group}"), group);
    }
    t.server.add_bots(3, 3);
    t.server.console("mp_startmoney 16000");
    t.server.console("sv_restart 1");
    t.wait(200);
    t.server_command("zz_has bots", "has ");
    t.wait(4);
    for line in t.all("has ") {
        for name in ["m4a1", "famas", "awp", "ak47", "galil"] {
            assert!(!line.contains(name), "{line}");
        }
    }
    t.stop();
}
