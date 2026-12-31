//! The menus, help, languages and plugin pausing of `plugins/th`. See th_admin.rs.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;
#[allow(dead_code)]
mod th;

use th::{Th, BOSS, MOD, USER};

const DENIED: &str = "You have no access to that command.";

#[test]
fn t1_menus_check_right_and_run_the_command_with_immunity() {
    let Some(mut t) = Th::start("menu-right", &[BOSS, MOD, USER]) else {
        return;
    };
    for command in [
        "th_menu",
        "th_kickmenu",
        "th_banmenu",
        "th_slapmenu",
        "th_teammenu",
        "th_clcmdmenu",
        "th_cvarmenu",
        "th_plugincvarmenu",
        "th_plugincmdmenu",
        "th_changecvar 1",
        "th_executecmd x",
        "th_pausecfg list",
        "th_pausecfgmenu",
        "th_off",
        "th_on",
    ] {
        t.run(USER, command, DENIED);
    }
    // The moderator picks the boss, who has immunity.
    t.run(MOD, "th_kickmenu", "Kick whom?");
    t.run(MOD, "menuselect 1", "boss has immunity.");
    t.run(BOSS, "th_menu", "Admin menu");
    t.run(BOSS, "menuselect 1", "Kick whom?");
    t.run(BOSS, "menuselect 3", "kicked user");
    t.join(USER);
    t.run(BOSS, "th_clcmdmenu", "Whom?");
    t.run(BOSS, "menuselect 3", "Kick");
    t.run(BOSS, "menuselect 1", "kicked");
    t.join(USER);
    t.run(BOSS, "th_banmenu", "Ban whom?");
    t.run(BOSS, "menuselect 3", "Ban user for");
    t.run(BOSS, "menuselect 2", "banned user for 5 minutes");
    // The ban of loopback silences every test client, so it is the last thing.
    t.stop();
}

#[test]
fn t2_a_menu_never_hits_who_took_the_place() {
    let Some(mut t) = Th::start("menu-slot", &[BOSS, USER]) else {
        return;
    };
    t.run(BOSS, "th_banmenu", "Ban whom?");
    t.run(BOSS, "menuselect 2", "Ban user for");
    t.client(USER).send("dropclient");
    t.wait(10);
    t.join("late");
    t.run(BOSS, "menuselect 1", "No player matches.");
    t.run(BOSS, "th_who", "late");
    // Arguments that are no number are not taken.
    t.run(BOSS, "th_slapmenu", "Slap whom?");
    t.run(BOSS, "menuselect 2", "Slap late");
    t.run(BOSS, "th_teammenu", "Move whom?");
    t.run(BOSS, "menuselect 2", "Move late to");
    t.run(BOSS, "menuselect 3", "moved late to the team spectator");
    t.stop();
}

#[test]
fn t1_settings_and_command_menus() {
    let Some(mut t) = Th::start("menu-cvar", &[BOSS, MOD]) else {
        return;
    };
    t.run(BOSS, "th_changecvar 1", "Choose from the menu first.");
    t.run(BOSS, "th_executecmd 1", "Choose from the menu first.");
    t.run(BOSS, "th_cvarmenu", "Server settings");
    t.client(BOSS).send("menuselect 3");
    t.server_command("mp_timelimit", "\"20\"");
    t.run(BOSS, "th_plugincvarmenu", "Settings of which plugin?");
    t.run(BOSS, "menuselect 1", "th_mode ***");
    t.run(BOSS, "menuselect 1", "messagemode \"th_changecvar\"");
    t.run(BOSS, "th_changecvar 1", "th_mode is \"***\"");
    t.run(BOSS, "th_plugincmdmenu", "Commands of which plugin?");
    t.run(BOSS, "menuselect 1", "th_addadmin");
    t.run(BOSS, "menuselect 1", "messagemode \"th_executecmd\"");
    t.run(BOSS, "th_executecmd only", "Usage: ");
    t.stop();
}

#[test]
fn t1_help_lists_what_the_player_may_do() {
    let Some(mut t) = Th::start("help", &[BOSS, USER]) else {
        return;
    };
    t.run(USER, "th_searchcmd kick", "Commands found: 0");
    t.run(BOSS, "th_searchcmd kickm", "Commands found: 1");
    t.run(USER, "th_searchcmd", "Usage: ");
    t.run(USER, "th_help", "page 1 of 1");
    t.run(BOSS, "th_help 2", "page 2 of");
    t.run(BOSS, "th_help nonsense", "page 1 of");
    t.stop();
}

#[test]
fn t1_menus_of_everybody_languages_and_added_entries() {
    let german = ("lang/de.toml", "x = \"y\"\n");
    let Some(mut t) = Th::start_with("menu-client", &[USER], &[german], 32) else {
        return;
    };
    t.server
        .console("th_addclientmenuitem \"My entry\" \"th_help 1\"");
    t.wait(5);
    t.run(USER, "th_clientmenu", "My entry");
    t.run(USER, "menuselect 2", "page 1 of");
    t.run(USER, "th_langmenu", "Language");
    t.run(USER, "menuselect 1", "Your language is now");
    t.stop();
}

#[test]
fn t1_pausing_plugins_holds_over_a_restart() {
    let Some(mut t) = Th::start("pause", &[BOSS]) else {
        return;
    };
    t.run(BOSS, "th_pausecfg dance", "Unknown action: dance");
    t.run(
        BOSS,
        "th_pausecfg pause nothing",
        "There is no plugin nothing.",
    );
    t.run(BOSS, "th_pausecfg pause admin", "admin is never paused.");
    t.run(
        BOSS,
        "th_pausecfg stop adminhelp",
        "paused the plugin adminhelp",
    );
    t.client(BOSS).heard.clear();
    t.client(BOSS).send("th_help");
    t.wait(10);
    assert!(!t.client(BOSS).has("Commands you may use"));
    t.run(
        BOSS,
        "th_pausecfg enable adminhelp",
        "enabled the plugin adminhelp",
    );
    t.run(BOSS, "th_help", "page 1 of");
    t.run(BOSS, "th_off", "paused all plugins");
    t.run(BOSS, "th_on", "enabled all plugins");
    t.run(
        BOSS,
        "th_pausecfg add adminhelp",
        "adminhelp is never paused.",
    );
    t.run(
        BOSS,
        "th_pausecfg stop antiflood",
        "paused the plugin antiflood",
    );
    t.run(BOSS, "th_pausecfgmenu", "antiflood (off)");
    let mut t = t.restart(&[]);
    t.join(BOSS);
    t.run(BOSS, "th_pausecfg list", "antiflood        paused");
    t.run(BOSS, "th_pausecfg clear", "No plugin is remembered");
    t.stop();
}

/// A menu whose end opens one for somebody else, while the ended ones are looked for.
const CHAIN: (&str, &str) = (
    "scripting/zz/zz.lua",
    r"hl.plugin{ name = 'chain' }
local next_menu = hl.menu{ title = 'Next', items = { 'a' } }
local first = hl.menu{ title = 'First', items = { 'a' }, on_close = function()
  next_menu:show(hl.players()[2])
  hl.log_message('chain closed')
end }
hl.command{ name = 'chain', run = function(player) first:show(player, 1) end }",
);

#[test]
fn a_menu_that_ends_may_open_a_menu_for_another() {
    let Some(mut t) = Th::start_with("menu-chain", &["a", "b", "c"], &[CHAIN], 32) else {
        return;
    };
    t.run("c", "chain", "First");
    t.line("chain closed");
    t.wait(20);
    t.stop();
}
