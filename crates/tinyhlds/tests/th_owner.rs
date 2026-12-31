//! The owner's view of `plugins/th`: a fresh server, hostile names, admins added in the
//! game, broken settings and bots. See th_admin.rs.

#![cfg(feature = "scripts")]

#[allow(dead_code)]
mod common;
#[allow(dead_code)]
mod play;
#[allow(dead_code)]
mod th;

use th::{Th, BOSS, MOD, USER};

const DENIED: &str = "You have no access to that command.";

// The server checks no Steam tickets, so no id is trusted by itself. A script of the test
// stands for the part that would vouch for it.
const VOUCH: (&str, &str) = (
    "scripting/zz/zz.lua",
    "hl.plugin{ name = 'vouch' }
hl.on_player_auth_id(function(ent)
  local name = hl.get(ent, 'netname')
  if name == 'owner' then return hl.BLOCK, 'STEAM_0:1:7' end
  if name == 'victim' then return hl.BLOCK, 'STEAM_0:1:8' end
end)",
);
const OWNER_ONLY: (&str, &str) = (
    "configs/admins.toml",
    "[[admin]]\nsteam_id = \"STEAM_0:1:7\"\ncan = [\"all\"]\n",
);
const QUICK: (&str, &str) = (
    "configs/plugins/adminvote.toml",
    "vote_time = 1\nvote_delay = 0\n",
);

#[test]
fn t5_a_fresh_server_with_one_steam_id_has_every_command_and_menu() {
    let files = [OWNER_ONLY, VOUCH, QUICK];
    let Some(mut t) = Th::start_with("t5", &["owner", USER], &files, 32) else {
        return;
    };
    t.run(USER, "th_kick owner", DENIED);
    t.run(USER, "th_menu", DENIED);
    let commands = [
        ("th_who", "STEAM_0:1:7"),
        ("th_help", "page 1 of"),
        ("th_searchcmd ban", "Commands found"),
        ("th_addadmin STEAM_0:1:9 kick", "STEAM_0:1:9"),
        ("th_removeadmin STEAM_0:1:9", "STEAM_0:1:9"),
        ("th_reloadadmins", "read again"),
        ("th_sqladmins", "No database"),
        ("th_slay user", "user is not alive."),
        ("th_slap user", "user is not alive."),
        ("th_addban 10.0.0.1 5", "banned 10.0.0.1"),
        ("th_unban 10.0.0.1", "took back"),
        ("th_cvar mp_timelimit 20", "set mp_timelimit to 20"),
        ("th_extendmap 1", "1 minutes longer"),
        ("th_cvar sv_gravity 700", "set sv_gravity to 700"),
        ("th_xvar_int x", "No shared number"),
        ("th_xvar_float x", "No shared number"),
        ("th_rcon echo hi", "Sent to the server."),
        ("th_cfg server.cfg", "ran server.cfg"),
        ("th_pause", "paused the game"),
        ("th_pause", "continued the game"),
        ("th_nick user other", "renamed user"),
        ("th_plugins", "Total: "),
        ("th_say hi", "(ALL) owner"),
        ("th_chat hi", "(ADMIN) owner"),
        ("th_psay user hi", "(to user)"),
        ("th_tsay red hi", "owner :  hi"),
        ("th_csay red ho", "owner :  ho"),
        ("th_vote q a b", "started a vote"),
        ("th_cancelvote", "stopped the vote"),
        ("th_votemap de_dust2", "started a vote"),
        ("th_cancelvote", "stopped the vote"),
        ("th_votekick user", "started a vote"),
        ("th_cancelvote", "stopped the vote"),
        ("th_voteban user", "started a vote"),
        ("th_cancelvote", "stopped the vote"),
        ("th_menu", "Admin menu"),
        ("th_clientmenu", "Menu"),
        ("th_kickmenu", "Kick whom?"),
        ("th_banmenu", "Ban whom?"),
        ("th_slapmenu", "Slap whom?"),
        ("th_teammenu", "Move whom?"),
        ("th_clcmdmenu", "Whom?"),
        ("th_cvarmenu", "Server settings"),
        ("th_plugincvarmenu", "Settings of which plugin?"),
        ("th_plugincmdmenu", "Commands of which plugin?"),
        ("th_changecvar 1", "Choose from the menu first."),
        ("th_executecmd x", "Choose from the menu first."),
        ("th_langmenu", "Language"),
        ("th_pausecfg list", "adminhelp"),
        ("th_pausecfgmenu", "Plugins"),
        ("th_pausecfg add zz", "zz is never paused."),
        ("th_off", "paused all plugins"),
        ("th_on", "enabled all plugins"),
        ("th_last", "Total: "),
        ("th_leave zzz", "put out 1 players"),
        ("th_last", "Total: 1"),
        ("th_map de_dust2", "changes the map to de_dust2"),
    ];
    for (command, answer) in commands {
        t.run("owner", command, answer);
        // A client may send ten commands a second.
        t.wait(3);
    }
    t.stop();
}

#[test]
fn t5_kick_and_ban_by_the_owner() {
    let files = [OWNER_ONLY, VOUCH];
    let Some(mut t) = Th::start_with("t5-ban", &["owner", "victim"], &files, 32) else {
        return;
    };
    t.run("owner", "th_kick victim", "kicked victim");
    t.join("victim");
    // A vouched id is banned as such, and an unvouched one by its address.
    t.run("owner", "th_ban victim 1", "banned victim");
    t.line("ban and kick \"victim<");
    t.join(USER);
    t.run("owner", "th_banip user 1", "banned user");
    t.stop();
}

#[test]
fn t2_hostile_names_run_nothing_and_forge_no_line() {
    let Some(mut t) = Th::start("names", &[BOSS]) else {
        return;
    };
    const BAD: &str = "x\";quit;%s\ny";
    t.join(BAD);
    let listed = |t: &mut Th| t.run(BOSS, "th_who", "Total: 2");
    listed(&mut t);
    t.run(BOSS, "th_psay #2 %s %d", "%s %d");
    t.run(BOSS, "th_addadmin #2 kick pw", "Added the admin");
    t.run(BOSS, "th_votekick #2", "started a vote");
    t.run(BOSS, "th_cancelvote", "stopped the vote");
    t.run(BOSS, "th_slapmenu", "Slap whom?");
    t.run(BOSS, "th_ban #2 1 \"a;quit\"", "banned");
    t.wait(20);
    t.server_command("echo still here", "still here");
    let lines = t.stop();
    for (_, line) in &lines {
        assert!(!line.starts_with('y'), "a forged line: {line}");
    }
    for (_, line) in lines.iter().filter(|(_, l)| l.contains("Cmd: ")) {
        assert!(
            !line.contains('\n') || line.find('\n') == Some(line.len() - 1),
            "{line:?}"
        );
    }
}

#[test]
fn t2_admins_added_in_the_game_stay_and_only_rcon_adds_them() {
    let Some(mut t) = Th::start("add-admin", &[BOSS, MOD, USER]) else {
        return;
    };
    for command in [
        "th_addadmin user all",
        "th_removeadmin user",
        "th_reloadadmins",
        "th_sqladmins",
    ] {
        t.run(USER, command, DENIED);
        t.run(MOD, command, DENIED);
    }
    t.run(BOSS, "th_addadmin user", "Usage: ");
    t.run(
        BOSS,
        "th_addadmin user kick \"\" nothing",
        "steam_id, ip, player_name or tag",
    );
    t.run(
        BOSS,
        "th_addadmin STEAM_ID_LAN all \"\" steam_id",
        "Not added",
    );
    t.run(BOSS, "th_addadmin user kick", "Not added");
    t.run(BOSS, "th_removeadmin nobody", "added no admin");
    // A password typed in the chat is not said there, and not written down.
    t.run(
        BOSS,
        "say /th_addadmin user kick secretword",
        "Added the admin user.",
    );
    assert!(!t.client(MOD).has("secretword"));
    let mut t = t.restart(&[]);
    t.join(BOSS);
    let mut user = t.server.client_with("\\name\\user\\_pw\\secretword");
    user.join();
    user.send("th_kick boss");
    for _ in 0..20 {
        t.wait(1);
        user.pump();
    }
    user.expect("boss has immunity.");
    t.run(BOSS, "th_removeadmin user", "Removed");
    user.send("th_kick boss");
    user.expect(DENIED);
    let lines = t.stop();
    assert!(lines.iter().all(|(_, l)| !l.contains("secretword")));
}

#[test]
fn t1_mode_two_keeps_out_who_is_not_listed() {
    let mode = ("configs/plugins/admin.toml", "mode = 2\n");
    let Some(mut t) = Th::start_with("mode", &[BOSS], &[mode], 32) else {
        return;
    };
    let mut user = t.server.client_with("\\name\\user");
    user.join();
    for _ in 0..40 {
        t.wait(1);
        user.pump();
    }
    t.run(BOSS, "th_who", "Total: 1");
    t.stop();
}

#[test]
fn t5_broken_settings_say_so_and_open_no_rights() {
    let files = [
        ("configs/admins.toml", "[[admin\nsteam_id = "),
        (
            "configs/plugins/admincmd.toml",
            "tempban_maxtime = \"long\"",
        ),
        ("configs/plugins/adminvote.toml", "]["),
    ];
    let Some(mut t) = Th::start_with("broken", &[BOSS], &files, 32) else {
        return;
    };
    t.run(BOSS, "th_kick boss", DENIED);
    t.run(BOSS, "th_cvar mp_timelimit", DENIED);
    t.server_command("th_tempban_maxtime", "\"4320\"");
    t.server_command("th_vote_time", "\"10\"");
    let lines = t.server.stop();
    for file in ["admins.toml", "admincmd.toml", "adminvote.toml"] {
        assert!(
            lines.iter().any(|(_, l)| l.contains(file)),
            "{file}: {lines:#?}"
        );
    }
}

#[test]
fn t1_all_plugins_with_bots_stay_in_the_frame_budget() {
    if play::game_with_bots("th-budget").is_none() {
        return;
    }
    let Some(mut t) = Th::start("budget", &[BOSS, USER]) else {
        return;
    };
    t.server.add_bots(10, 10);
    // Play with chat: what runs every frame or on every line must fit the budget.
    for second in 0..30 {
        if second % 3 == 0 {
            t.client(USER).send("say hello");
        }
        t.wait(20);
    }
    t.server_command("status", "active (32 max)");
    // The long lists with all 22 players: the menu, five times, and th_who.
    for _ in 0..5 {
        t.run(BOSS, "th_kickmenu", "Kick whom?");
        t.wait(20);
    }
    t.run(BOSS, "th_who", "Total: 22");
    let lines = t.stop();
    assert!(
        lines.iter().all(|(_, l)| !l.contains("paused after")),
        "{lines:#?}"
    );
    // A debug build is slow everywhere; the numbers count in a release build.
    if !cfg!(debug_assertions) {
        let slow: Vec<_> = lines
            .iter()
            .filter(|(_, l)| l.contains("over budget"))
            .collect();
        assert!(slow.is_empty(), "{slow:#?}");
    }
}

/// With the MariaDB or MySQL server of TINYHLDS_MYSQL, `mysql://user:password@address:port/db`.
#[test]
fn d6_th_sqladmins_reads_the_admins_of_a_mariadb() {
    let Ok(url) = std::env::var("TINYHLDS_MYSQL") else {
        eprintln!("skipped d6_th_sqladmins: TINYHLDS_MYSQL is not set");
        return;
    };
    let parts = || {
        let (login, place) = url.strip_prefix("mysql://")?.rsplit_once('@')?;
        let (user, password) = login.split_once(':')?;
        let (address, database) = place.split_once('/')?;
        let (host, port) = address.rsplit_once(':')?;
        Some(format!(
            "[t]\ntype = \"mysql\"\nhost = {host:?}\nport = {port}\nuser = {user:?}\n\
             password = {password:?}\ndatabase = {database:?}\n"
        ))
    };
    // The variable holds a password, so no message shows it.
    let entry = parts().expect("TINYHLDS_MYSQL is a URL");
    let fill = (
        "scripting/zz_fill/zz_fill.lua",
        r##"
        local db = hl.database('t')
        local function all(queries, say)
          db:transaction(queries, function(r, e)
            if not r then return hl.log_error(e) end
            hl.log(say)
          end)
        end
        hl.command{ name = 'fill_first', places = { 'server' }, run = function()
          all({ 'drop table if exists th_admins_test',
            'create table th_admins_test (steam_id text, ip text, player_name text, ' ..
              'password text, can text) character set utf8mb4',
            { 'insert into th_admins_test values (null, null, ?, ?, ?)',
              { 'Zoë', 'hasło', 'kick,chat' } } }, 'filled first')
        end }
        hl.command{ name = 'fill_second', places = { 'server' }, run = function()
          all({ "insert into th_admins_test values (null, '10.1.2.3', null, null, 'kick')" },
            'filled second')
        end }
        hl.command{ name = 'fill_drop', places = { 'server' }, run = function()
          all({ 'drop table th_admins_test' }, 'dropped')
        end }
    "##,
    );
    let files = [("configs/databases.toml", entry.as_str()), fill];
    let Some(mut t) = Th::start_with("sqladmins", &[BOSS], &files, 32) else {
        return;
    };
    t.server_command("fill_first", "filled first");
    std::fs::write(
        t.path("configs/plugins/admin.toml"),
        "database = \"t\"\ndatabase_table = \"th_admins_test\"\n",
    )
    .expect("write");
    let mut t = t.restart(&[]);
    t.line("admins from the database: 1");
    t.join(BOSS);
    t.join(USER);
    let mut zoe = t.server.client_with("\\name\\Zoë\\_pw\\hasło");
    zoe.join();
    zoe.send("th_kick user");
    for _ in 0..40 {
        t.wait(1);
        zoe.pump();
    }
    zoe.expect("kicked user");
    t.server_command("fill_second", "filled second");
    t.run(BOSS, "th_sqladmins", "Admins from the database: 2");
    t.server_command("fill_drop", "dropped");
    let password = t.path("configs/databases.toml");
    t.stop();
    std::fs::remove_file(password).expect("remove");
}
