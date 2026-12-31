//! The ready plugins of `plugins/th`, copied into a server's addons/th and driven by real
//! client commands. Each test is named with its scenario. Needs `--features scripts` and
//! TINYHLDS_DE_DUST2.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;
#[allow(dead_code)]
mod th;

use th::{Th, BOSS, MOD, USER};

const DENIED: &str = "You have no access to that command.";

/// Each command: a player without the right is refused, and the immune moderator is no
/// target of the second admin.
fn refused(t: &mut Th, commands: &[&str]) {
    for command in commands {
        t.run(USER, command, DENIED);
    }
}

#[test]
fn t2_kick_slay_and_slap_check_right_immunity_and_argument() {
    let immune = "hl.plugin{name = 'bots'}
        hl.command{name = 'zz_immune', places = {'server'}, run = function()
          for _, bot in ipairs(hl.players{ bots = true }) do
            local info = hl.player_info(bot)
            if info.bot then
              hl.add_admin{ player_name = info.name, password = 'pw', can = { 'immunity' } }
              hl.set_user_info(bot, '_pw', 'pw')
            end
          end
        end}";
    let file = ("scripting/zz/zz.lua", immune);
    let Some(mut t) = Th::start_with("kick", &[BOSS, MOD, USER], &[file], 32) else {
        return;
    };
    refused(&mut t, &["th_kick boss", "th_slay boss", "th_slap boss"]);
    for command in ["th_kick", "th_slay", "th_slap"] {
        // The moderator may kick and slay, and the boss is immune.
        if command == "th_kick" {
            t.run(MOD, "th_kick boss", "boss has immunity.");
        }
        t.run(MOD, &format!("{command} nobody"), "No player matches.");
        t.run(MOD, command, "Usage: ");
    }
    // An immune player who is alive: a bot, which a script of the test makes immune.
    if play::game_with_bots("kick-immune-bot").is_some() {
        t.server.add_bots(1, 1);
        t.wait(20);
        t.server.console("zz_immune");
        t.wait(5);
        for command in ["th_slay", "th_slap"] {
            t.run(MOD, &format!("{command} #4"), "has immunity.");
        }
    }
    t.run(BOSS, "th_slap user much", "Not a number that works here");
    t.run(BOSS, "th_slay user", "user is not alive.");
    t.run(MOD, "say /th_kick user \"go; quit %s\"", "kicked user");
    t.line("Kick: \"mod<");
    let lines = t.stop();
    assert!(lines
        .iter()
        .any(|(_, l)| l.contains("(reason \"go  quit %s\")")));
}

#[test]
fn t2_bans_are_checked_and_stay() {
    let Some(mut t) = Th::start("ban", &[BOSS, MOD, USER]) else {
        return;
    };
    refused(
        &mut t,
        &[
            "th_ban boss 1",
            "th_banip boss 1",
            "th_addban 1.2.3.4 1",
            "th_unban 1.2.3.4",
        ],
    );
    t.run(MOD, "th_ban boss 5", "boss has immunity.");
    t.run(MOD, "th_banip boss 5", "boss has immunity.");
    t.run(MOD, "th_ban user nine", "Not a number that works here");
    // Without ban_forever only short bans.
    t.run(MOD, "th_ban user 0", "You can ban for 1 to 4320 minutes.");
    t.run(MOD, "th_addban 1.2.3.4 999999", "You can ban for 1 to");
    t.run(MOD, "th_addban here 5", "Not a SteamID or an address");
    t.run(MOD, "th_addban 10.9.8.7 5", "banned 10.9.8.7 for 5 minutes");
    t.run(
        BOSS,
        "th_addban \"STEAM_0:1:42\" 0",
        "banned STEAM_0:1:42 for good",
    );
    t.run(MOD, "th_unban \"STEAM_0:1:42\"", "your own temporary bans");
    t.run(MOD, "th_unban 10.9.8.7", "took back the ban of 10.9.8.7");
    t.run(BOSS, "th_addban 10.1.1.1 0", "banned 10.1.1.1 for good");
    // A restart keeps them, also with the ban files gone.
    let mut t = t.restart(&["listip.cfg", "banned.cfg"]);
    t.server_command("listip", "10.  1.  1.  1");
    t.server_command("listid", "UserID filter list: 1 entries");
    t.line("1 STEAM_0:1:42 : permanent");
    t.stop();
}

/// The file of the store `th_bans` with `count` bans for good, half by address and half by id.
fn stored_bans(count: usize) -> String {
    let value = r#"{"by":"test","till":0}"#;
    let mut file = "THSTORE1\n".to_string();
    for n in 0..count {
        let key = match n % 2 {
            0 => format!("10.2.{}.{}", n / 400, n % 400 / 2 + 1),
            _ => format!("STEAM_0:1:{}", 1000 + n),
        };
        // The key with its length, no time to end at, and a text with its length.
        file.push(char::from(key.len() as u8));
        file.push('\0');
        file.push_str(&key);
        file.push_str("\0\0\0\0\0\0\0\0s");
        file.push(char::from(value.len() as u8));
        file.push_str("\0\0\0");
        file.push_str(value);
    }
    file
}

#[test]
fn t2_a_thousand_stored_bans_are_all_there_after_a_map_start() {
    let stored = stored_bans(1000);
    let files = [("data/.store/th_bans.store", stored.as_str())];
    let Some(mut t) = Th::start_with("manybans", &[BOSS], &files, 32) else {
        return;
    };
    t.wait(300);
    t.server_command("listid", "UserID filter list: 500 entries");
    t.server_command("listip", "10.  2.  2.100");
    let listed = t.lines().iter().filter(|l| l.1.contains("10.  2.")).count();
    assert_eq!(listed, 500, "addresses");
    let with = |text: &str| t.lines().iter().filter(|l| l.1.contains(text)).count();
    assert_eq!(with("overflow"), 0);
    // One slow frame can be the machine's; a plugin that works too long each frame goes
    // over in many, and is paused after some in a row.
    assert!(with("plugin admincmd over budget") <= 2);
    assert_eq!(with("plugin admincmd paused"), 0);
    t.stop();
}

#[test]
fn a_ban_that_the_full_store_cannot_keep_is_told() {
    // As many keys as a store holds.
    let stored = stored_bans(10_000);
    let files = [("data/.store/th_bans.store", stored.as_str())];
    let Some(mut t) = Th::start_with("fullbans", &[], &files, 32) else {
        return;
    };
    t.server_command("th_addban 1.2.3.4 0", "lasts only until the server stops");
    assert_eq!(t.all("the ban of 1.2.3.4 is not stored").len(), 1);
    t.stop();
}

#[test]
fn t2_banip_drops_the_player_and_lists_the_address() {
    let Some(mut t) = Th::start("banip", &[BOSS, USER]) else {
        return;
    };
    t.run(BOSS, "th_banip user 3 rude", "banned user for 3 minutes");
    t.line("ban and kick \"user<");
    t.server_command("listip", "127.  0.  0.  1");
    t.server_command("removeip 127.0.0.1", "removed");
    t.stop();
}

/// Ids as a plugin that knows them would tell them.
const IDS: (&str, &str) = (
    "scripting/zz/zz.lua",
    r"hl.plugin{ name = 'ids' }
hl.on_player_auth_id(function(ent)
  local name = hl.get(ent, 'netname')
  if name == '' then name = hl.info_buffer('userinfo', ent):match('\\name\\([^\\]*)') end
  if name == 'victim' then return hl.BLOCK, 'STEAM_0:1:8' end
  if name == 'other' then return hl.BLOCK, 'STEAM_0:1:9' end
end)",
);

/// `name` connects and asks to join, and hears `answer`.
fn connects(t: &mut Th, name: &str, answer: &str) {
    let mut client = t.server.client_with(&format!("\\name\\{name}"));
    client.send("new");
    client.expect(answer);
}

#[test]
fn t2_a_banned_id_is_refused_when_it_joins() {
    let Some(mut t) = Th::start_with("banid", &[BOSS, "victim", "other"], &[IDS], 32) else {
        return;
    };
    t.run(BOSS, "th_ban victim 5", "banned victim for 5 minutes");
    t.server_command("listid", "STEAM_0:1:8");
    connects(
        &mut t,
        "victim",
        "STEAM UserID STEAM_0:1:8 is in server ban list",
    );
    connects(&mut t, "other", "maps/de_dust2.bsp");
    // Also after a restart, from what the plugin keeps.
    let mut t = t.restart(&["listip.cfg", "banned.cfg"]);
    t.server_command("listid", "STEAM_0:1:8");
    connects(
        &mut t,
        "victim",
        "STEAM UserID STEAM_0:1:8 is in server ban list",
    );
    t.join(BOSS);
    t.run(
        BOSS,
        "th_unban STEAM_0:1:8",
        "took back the ban of STEAM_0:1:8",
    );
    t.server_command("listid", "UserID filter list: empty");
    connects(&mut t, "victim", "maps/de_dust2.bsp");
    connects(&mut t, "other", "maps/de_dust2.bsp");
    t.stop();
}

#[test]
fn a_ban_whose_plugin_is_unloaded_in_its_frame_is_not_lost() {
    let Some(mut t) = Th::start("banunload", &[USER]) else {
        return;
    };
    t.server_command("th_ban user 5;th unload admincmd", "unloading admincmd");
    t.wait(20);
    t.server_command("listip", "127.  0.  0.  1");
    t.stop();
}

#[test]
fn t2_addadmin_takes_an_address_as_it_is_and_searches_nobody() {
    let Some(mut t) = Th::start("addliteral", &[BOSS, "10.9.8.7"]) else {
        return;
    };
    t.run(BOSS, "th_addadmin 10.9.8.7 all", "Added the admin 10.9.8.7");
    t.line(r#"add admin "10.9.8.7" (ip) rights "all""#);
    t.run(BOSS, "th_ban 10.9.8.7 3", "No player matches");
    t.stop();
}

#[test]
fn t2_map_nick_leave_and_lists() {
    let Some(mut t) = Th::start("maps", &[BOSS, MOD, USER]) else {
        return;
    };
    refused(
        &mut t,
        &[
            "th_map de_dust2",
            "th_extendmap 5",
            "th_nick boss x",
            "th_leave abc",
            "th_who",
            "th_last",
            "th_plugins",
        ],
    );
    t.run(BOSS, "th_map \"de_dust2;quit\"", "There is no map");
    t.run(BOSS, "th_map de_nowhere", "There is no map de_nowhere.");
    t.run(BOSS, "th_extendmap -4", "Not a number that works here");
    t.server.console("mp_timelimit 20");
    t.run(BOSS, "th_extendmap 5", "made the map 5 minutes longer");
    t.server_command("mp_timelimit", "\"25\"");
    t.run(BOSS, "th_who", "Total: 3");
    t.run(BOSS, "th_plugins", "Total: ");
    t.run(MOD, "th_nick boss other", "boss has immunity.");
    t.run(
        BOSS,
        "th_nick user a\"b;quit%s",
        "renamed user to ab;quit%s",
    );
    // The game gives the dead their new name when they come back.
    t.line("change nick of \"user\" to \"ab;quit%s\"");
    t.run(MOD, "th_leave zzz", "put out 1 players");
    t.run(BOSS, "th_last", "Total: 1");
    t.run(BOSS, "th_map de_dust2", "changes the map to de_dust2");
    t.line("changelevel \"de_dust2\"");
    t.stop();
}

#[test]
fn t2_cvar_and_rcon_keep_passwords_to_the_highest_right() {
    let Some(mut t) = Th::start("cvar", &[BOSS, MOD, USER]) else {
        return;
    };
    t.server.console("rcon_password hunter2");
    t.server.console("sv_password sesame");
    refused(
        &mut t,
        &[
            "th_cvar mp_timelimit",
            "th_rcon echo x",
            "th_cfg server.cfg",
            "th_pause",
            "th_xvar_int a",
            "th_xvar_float a",
        ],
    );
    // The moderator may change settings, but no password and nothing about rights.
    for name in [
        "rcon_password",
        "sv_password",
        "th_mode",
        "servercfgfile",
        "TH_RESERVATION",
    ] {
        t.run(
            MOD,
            &format!("th_cvar {name} 1"),
            "You have no access to that.",
        );
    }
    // Nor one that names a file or a place: the message of the day set to server.cfg
    // would show the rcon password to everybody.
    for command in [
        "th_cvar motdfile server.cfg",
        "th_cvar motdfile",
        "th_cvar MOTDFILE server.cfg",
        "th_cvar mapcyclefile server.cfg",
        "th_cvar sv_downloadurl http://x",
        "th_cvar logsdir x",
    ] {
        t.run(MOD, command, "You have no access to that.");
    }
    t.run(BOSS, "th_cvar motdfile", "motdfile is \"(protected)\"");
    t.run(BOSS, "th_cvar motdfile news.txt", "motdfile is \"***\"");
    t.server_command("motdfile", "\"news.txt\"");
    t.run(MOD, "th_cvar mp_timelimit 17", "mp_timelimit is \"17\"");
    t.run(
        MOD,
        "th_cvar nothing_here",
        "There is no setting nothing_here.",
    );
    for name in ["rcon_password", "sv_password"] {
        t.run(BOSS, &format!("th_cvar {name}"), "is \"(protected)\"");
    }
    t.run(BOSS, "say /th_cvar sv_password open", "is \"***\"");
    assert!(!t.client(MOD).has("open") && !t.client(USER).has("sesame"));
    t.run(
        BOSS,
        "th_rcon rcon_password newsecret",
        "Sent to the server.",
    );
    t.line("(cmdline \"(hidden)\")");
    t.run(BOSS, "th_rcon mp_timelimit 33", "Sent to the server.");
    t.server_command("mp_timelimit", "\"33\"");
    t.run(BOSS, "th_cfg ../server.cfg", "Not a config file name");
    t.run(BOSS, "th_cfg server.cfg", "ran server.cfg");
    t.run(
        BOSS,
        "th_xvar_int nothing 3",
        "No shared number is named nothing.",
    );
    t.run(
        BOSS,
        "th_xvar_float nothing",
        "No shared number is named nothing.",
    );
    t.run(BOSS, "th_pause", "paused the game");
    t.run(BOSS, "th_pause", "continued the game");
    let lines = t.stop();
    let admin_log = lines.iter().filter(|(_, l)| l.contains("Cmd: \""));
    assert!(admin_log.clone().count() > 3);
    for (_, l) in admin_log {
        assert!(
            !l.contains("newsecret") && !l.contains("open\"") && !l.contains("hunter2"),
            "{l}"
        );
    }
}

#[test]
fn t1_chat_of_and_to_the_admins() {
    let Some(mut t) = Th::start("chat", &[BOSS, MOD, USER]) else {
        return;
    };
    refused(
        &mut t,
        &[
            "th_say x",
            "th_chat x",
            "th_psay boss x",
            "th_tsay red x",
            "th_csay x",
        ],
    );
    for command in [
        "th_say",
        "th_chat",
        "th_psay boss",
        "th_tsay red",
        "th_csay red",
    ] {
        t.run(BOSS, command, "Usage: ");
    }
    t.run(BOSS, "th_say hello all", "(ALL) boss :  hello all");
    t.client(USER).expect("(ALL) boss :  hello all");
    t.run(BOSS, "th_chat only us", "(ADMIN) boss :  only us");
    t.client(MOD).expect("(ADMIN) boss :  only us");
    assert!(!t.client(USER).has("only us"));
    t.run(BOSS, "th_psay mod psst %s", "(to mod) :  psst %s");
    t.client(MOD).expect("(boss) :  psst %s");
    t.run(BOSS, "th_psay nobody x", "No player matches.");
    t.run(BOSS, "th_tsay green up", "boss :  up");
    t.run(BOSS, "th_csay red centre", "boss :  centre");
    t.run(BOSS, "say @r red words", "boss :  red words");
    t.client(USER).expect("boss :  red words");
    // To the admins, from anybody; a name cannot end the line of the log.
    t.run(
        USER,
        "say_team @help %s \"; quit",
        "(PLAYER) user :  help %s \"; quit",
    );
    t.client(MOD).expect("(PLAYER) user :  help %s");
    // Without the right, say @ is a plain line.
    t.run(USER, "say @not mine", "@not mine");
    t.line("chat \"help %s ; quit\"");
    t.stop();
}

#[test]
fn t1_flood_protection_holds_fast_chat_back() {
    let Some(mut t) = Th::start("flood", &[BOSS, USER]) else {
        return;
    };
    for i in 0..8 {
        t.client(USER).send(&format!("say line{i}"));
    }
    t.client(USER).expect("You write too fast");
    t.run(BOSS, "th_cvar th_flood_time 0", "th_flood_time is \"0\"");
    // The game has a pause of its own between lines.
    t.wait(30);
    t.run(USER, "say free again", "free again");
    t.stop();
}

#[test]
fn t1_reserved_slots_keep_room_and_never_drop_an_admin() {
    let Some(mut t) = Th::start_with(
        "slots",
        &[USER, USER],
        &[(
            "configs/plugins/adminslots.toml",
            "reservation = 1\nhideslots = true\n",
        )],
        3,
    ) else {
        return;
    };
    // Two of three slots are open to everybody: the third player is put out.
    let mut third = t.server.client_with("\\name\\late");
    third.send("new");
    t.line("refuse \"late\"");
    third.expect("the free slots are reserved");
    t.join(BOSS);
    t.run(BOSS, "th_who", "Total: 3");
    t.server_command("sv_visiblemaxplayers", "\"2\"");
    t.stop();
}

/// A camera that goes away, and a handler of the view change that reads a player setting.
const WATCH: (&str, &str) = (
    "scripting/zz_watch/zz_watch.lua",
    r#"
hl.plugin{ name = "watch" }
local camera
hl.on_set_view(function(player, view)
  hl.speak(player)
  if view ~= player then camera = view
  elseif camera then
    camera = nil
    hl.log("the view is back")
  end
end)
hl.command{ name = "zz_look", places = { "server" }, run = function()
  hl.set_view(hl.players()[1], "third_person")
  hl.log("looking")
  return true
end }
hl.command{ name = "zz_gone", places = { "server" }, run = function()
  hl.remove_entity(camera)
  return true
end }
"#,
);

/// The camera that lost its entity gives the view back with no lock held.
#[test]
fn a_view_handler_that_reads_settings_does_not_hang_when_a_camera_goes() {
    th::within(60, || {
        let Some(mut t) = Th::start_with("camera-gone", &[BOSS], &[WATCH], 32) else {
            return;
        };
        t.play(BOSS, 2);
        t.server_command("zz_look", "looking");
        t.wait(5);
        t.server_command("zz_gone", "the view is back");
        t.wait(5);
        t.server_command("echo alive", "alive");
        t.stop();
    });
}

/// Handlers that give the same entity to every search.
const SAME: (&str, &str) = (
    "scripting/zz_same/zz_same.lua",
    r#"
hl.plugin{ name = "same" }
local asked, on = 0, false
local function same() if on then asked = asked + 1 return hl.BLOCK, 1 end end
hl.on_find_entity_by_string(same)
hl.on_find_entity_in_sphere(same)
hl.command{ name = "zz_same", places = { "server" }, run = function()
  on = true
  hl.restart_round(1)
  hl.timer(3, function() on = false hl.log("asked " .. (asked > 0 and "some" or "none")) end)
  return true
end }
"#,
);

/// The game walks on from each answer of a search.
#[test]
fn a_search_handler_that_repeats_an_entity_ends_the_search() {
    th::within(60, || {
        let Some(mut t) = Th::start_with("search-same", &[BOSS], &[SAME], 32) else {
            return;
        };
        t.play(BOSS, 2);
        t.server_command("zz_same", "asked some");
        t.server_command("echo alive", "alive");
        t.stop();
    });
}
