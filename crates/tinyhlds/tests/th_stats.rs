//! The statistics plugins of `plugins/th`. See th_admin.rs.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;
#[allow(dead_code)]
mod th;

use th::{Th, BOSS, MOD, USER};

/// Kills and hits that a test asks for.
/// Test clients have no validated Steam ID, so the ranks go by name.
const BY_NAME: (&str, &str) = ("configs/plugins/statsx.toml", "rank_by = \"name\"\n");

const ASK: (&str, &str) = (
    "scripting/zz_ask/zz_ask.lua",
    r#"
hl.plugin{ name = "ask" }
local function find(name)
  for _, p in ipairs(hl.players()) do
    if hl.player_info(p).name == name then return p end
  end
end
local stats = hl.stats()
local gun = stats.custom_weapon("testgun")
hl.command{ name = "zz_count", places = { "server" }, args_min = 2, run = function(_, args)
  stats.weapon_damage(gun, find(args[1]), find(args[2]), 20, 2)
  return true
end }
hl.command{ name = "zz_hit", places = { "server" }, args_min = 3, run = function(_, args)
  local attacker, victim = find(args[1]), find(args[2])
  hl.damage(victim, attacker, attacker, tonumber(args[3]), 2)
  return true
end }
"#,
);

#[test]
fn t4_statistics_are_shown_and_logged() {
    let Some(mut t) = Th::start_with("stats-show", &[BOSS, USER], &[ASK, BY_NAME], 32) else {
        return;
    };
    t.server_command("mp_freezetime 0; echo warm", "warm");
    t.play(BOSS, 2);
    t.play(USER, 1);
    t.wait(240);
    t.run(BOSS, "say /rank", "no rank");
    t.run(BOSS, "say /hp", "Nobody has killed you.");
    t.client(USER).heard.clear();
    t.server_command("zz_count boss user; echo hit", "hit");
    t.run(BOSS, "say /me", "You hit:");
    t.server_command("zz_hit boss user 500; echo dead", "dead");
    // The summary of the dead player, and the call of the kill.
    t.hear(USER, "You were hit by:", "the death");
    t.hear(BOSS, "First blood by boss", "the death");
    t.run(USER, "say /hp", "boss got you: 100 health");
    t.run(BOSS, "say /rank", "Your rank is 1 of ");
    t.run(BOSS, "say_team /rankstats", "Kills: 1");
    t.run(BOSS, "say /top15", "1. boss - 1/0/0");
    t.run(BOSS, "say /statsme", "This map");
    t.run(BOSS, "say /stats", "Whose statistics?");
    t.run(BOSS, "menuselect 2", "user: ");
    t.run(BOSS, "say /report", "boss: ");
    t.run(BOSS, "say /score", "Counter-Terrorists ");
    t.run(BOSS, "say /switch", "The summary is off.");
    t.run(BOSS, "say /switch", "The summary is on.");
    t.run(BOSS, "say /hudtest", "You hit:");
    t.run(BOSS, "say /msounds", "The announcer is off for you.");
    t.run(BOSS, "say_team /msounds", "The announcer is on for you.");
    // A leaving player's numbers go to the log.
    t.client(BOSS).send("dropclient");
    t.line("triggered \"weaponstats\"");
    t.stop();
}

#[test]
fn t4_announcement_settings_check_right_and_argument() {
    let Some(mut t) = Th::start("stats-cfg", &[BOSS, MOD, USER]) else {
        return;
    };
    for command in ["th_statscfg list", "th_statscfgmenu"] {
        t.run(USER, command, "You have no access to that command.");
        t.run(MOD, command, "You have no access to that command.");
    }
    t.run(BOSS, "th_statscfg", "Usage: ");
    t.run(BOSS, "th_statscfg on \"x; quit\"", "There is no switch");
    t.run(BOSS, "th_statscfg off headshot", "headshot: off");
    t.run(BOSS, "th_statscfg save", "The switches are saved.");
    t.run(BOSS, "th_statscfg on headshot", "headshot: on");
    t.run(BOSS, "th_statscfg load", "The switches are loaded.");
    t.run(BOSS, "th_statscfg list", "headshot: off");
    t.run(BOSS, "th_statscfgmenu", "Announcements");
    t.run(BOSS, "menuselect 1", "bomb: off");
    t.line("statscfg off bomb");
    t.stop();
}

/// Handlers that are asked while the statistics are saved, and that read the statistics.
const NOSY: (&str, &str) = (
    "scripting/zz_nosy/zz_nosy.lua",
    r#"
hl.plugin{ name = "nosy" }
local stats = hl.stats()
hl.on_player_auth_id(function() stats.ranked() end)
hl.on_info_key_value(function() stats.ranked() end)
"#,
);

/// A handler of an id or a name that calls `hl.stats` while a player is
/// saved, and in the calls that save.
#[test]
fn t4_a_handler_that_reads_statistics_during_a_save_does_not_hang() {
    th::within(60, || {
        let files = [ASK, BY_NAME, NOSY];
        let Some(mut t) = Th::start_with("stats-nosy", &[BOSS, USER], &files, 32) else {
            return;
        };
        t.server_command("mp_freezetime 0; echo warm", "warm");
        t.play(BOSS, 2);
        t.play(USER, 1);
        t.wait(240);
        t.run(BOSS, "say /rank", "no rank");
        t.server_command("zz_hit boss user 500; echo dead", "dead");
        // The counts are saved half a second after the kill.
        t.wait(30);
        t.run(BOSS, "say /rank", "Your rank is 1 of ");
        t.run(BOSS, "say /top15", "1. boss - 1/0/0");
        t.client(BOSS).send("dropclient");
        t.line("triggered \"weaponstats\"");
        t.stop();
    });
}
