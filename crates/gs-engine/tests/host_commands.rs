//! The dedicated-server commands that Host_InitCommands registers.

use std::fs;
use std::path::PathBuf;

#[path = "common/save_writer.rs"]
mod save_writer;

use gs_engine::cmd::{Console, Env};
use gs_engine::cvars::Cvars;
use gs_engine::fs::GameFs;
use gs_engine::precache::RES_FATALIFMISSING;
use gs_engine::resources::{ResType, Resource, RES_CHECKFILE};
use gs_engine::svcmd::{self, shared_local_address, HostStats, LevelChange, PlayerRow, SvView};

fn game_fs(name: &str) -> GameFs {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("maps")).unwrap();
    GameFs::new(vec![root])
}

fn root(files: &GameFs) -> PathBuf {
    files.game_path("").expect("the game root")
}

fn run(files: &GameFs, sv: &mut SvView, cvars: &mut Cvars, line: &str) -> String {
    let mut console = Console::new();
    let mut out = String::new();
    let mut env = Env {
        cvars,
        files: Some(files),
        out: &mut out,
        sv: Some(sv),
        meta: None,
        game: None,
        engine_hooks: None,
    };
    console.execute_string(&mut env, line.as_bytes());
    out
}

fn active() -> SvView {
    SvView {
        active: true,
        hostname: "test server".into(),
        version: "1.0.1.4".into(),
        product: "cstrike".into(),
        build: 10211,
        local_address: shared_local_address(Some("127.0.0.1:27015".into())),
        map: "de_test".into(),
        max_clients: 8,
        ..SvView::default()
    }
}

#[test]
fn motd_reads_only_a_safe_txt_file_and_preserves_its_line_prints() {
    let files = game_fs("host-command-motd");
    fs::write(root(&files).join("motd.txt"), b"first\nsecond").unwrap();
    let mut sv = active();
    let mut cvars = Cvars::engine();

    assert_eq!(
        run(&files, &mut sv, &mut cvars, "motd"),
        "Unable to open motd.txt (contains illegal characters)\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "motd_write changed\\nmessage"),
        "Done.\n"
    );
    assert_eq!(
        fs::read(root(&files).join("motd.txt")).unwrap(),
        b"changed\nmessage"
    );
    cvars.set_string(
        gs_hooks::surface::CvarRef::Name("motdfile"),
        "../secret.txt",
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "motd_write cannot escape"),
        "Invalid motdfile name (../secret.txt)\n"
    );
    cvars.set_string(
        gs_hooks::surface::CvarRef::Name("motdfile"),
        "../secret.txt",
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "motd"),
        "Unable to open ../secret.txt (contains illegal characters)\n"
    );
    cvars.set_string(gs_hooks::surface::CvarRef::Name("motdfile"), "motd.cfg");
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "motd"),
        "Unable to open motd.cfg (contains illegal characters)\n"
    );
}

#[test]
fn maps_lists_game_maps_and_has_the_reference_usage() {
    let files = game_fs("host-command-maps");
    fs::write(root(&files).join("maps/de_test.bsp"), 30i32.to_le_bytes()).unwrap();
    let mut sv = active();
    let mut cvars = Cvars::engine();

    assert_eq!(
        run(&files, &mut sv, &mut cvars, "maps"),
        "Usage:  maps <substring>\nmaps * for full listing\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "maps de_"),
        "-------------\nde_test.bsp\n"
    );
}

/// FindFirstFile. COM_ListMaps looks twice, so the line comes twice.
// Unix file modes.
#[cfg(unix)]
#[test]
fn maps_names_a_folder_that_it_cannot_read() {
    use std::os::unix::fs::PermissionsExt;
    let files = game_fs("host-command-maps-unreadable");
    let maps = root(&files).join("maps");
    fs::set_permissions(&maps, fs::Permissions::from_mode(0o000)).unwrap();
    let readable = fs::read_dir(&maps).is_ok();
    let out = run(&files, &mut active(), &mut Cvars::engine(), "maps *");
    fs::set_permissions(&maps, fs::Permissions::from_mode(0o755)).unwrap();
    if readable {
        eprintln!("skipped: this user reads every folder");
        return;
    }
    let line = format!("scandir failed:{}\n", maps.display());
    assert_eq!(out, format!("-------------\n{line}{line}"));
}

#[test]
fn stat_uses_the_fixed_formatted_status_header() {
    let files = game_fs("host-command-stat");
    let mut sv = active();
    sv.players.push(PlayerRow {
        slot: 0,
        name: "bot".into(),
        userid: 7,
        frags: 2,
        connected_secs: 125,
        ping: 10,
        loss: 0,
        // Fake clients have no netchan remote address (SV_BotConnect).
        address: String::new(),
        active: true,
        fake: true,
        ..PlayerRow::default()
    });
    let mut cvars = Cvars::engine();
    // The name is the cvar's of this moment.
    cvars.set_string(gs_hooks::surface::CvarRef::Name("hostname"), "test server");
    let got = run(&files, &mut sv, &mut cvars, "stat");

    let head = format!(
        "hostname:  test server\nversion :  48/1.0.1.4 10211 insecure tinyhlds {}\ntcp/ip  :  127.0.0.1:27015\nmap     :  de_test at: 0 x, 0 y, 0 z\nplayers :  1 active (8 max)\n\n# \tname",
        gs_engine::VERSION
    );
    assert!(got.starts_with(&head), "{got}");
    assert!(got.contains("\tBOT                 \t2   \t02:05   \t10  \t0   \t"));
    assert!(
        !got.contains("10.0.0.2:27005"),
        "bots have no remote address"
    );
    assert!(got.ends_with("1 users\n"));

    let logged = run(&files, &mut sv, &mut cvars, "stat log");
    assert_eq!(
        fs::read_to_string(root(&files).join("status.log")).unwrap(),
        logged
    );
    let twice = run(&files, &mut sv, &mut cvars, "stat log");
    assert_eq!(
        fs::read_to_string(root(&files).join("status.log")).unwrap(),
        format!("{logged}{twice}")
    );

    // Each piece has at most 1022 bytes in the file, its line end included (COM_Log), and all of
    // them in the console.
    cvars.set_string(
        gs_hooks::surface::CvarRef::Name("hostname"),
        &"h".repeat(1100),
    );
    fs::remove_file(root(&files).join("status.log")).unwrap();
    let long = run(&files, &mut sv, &mut cvars, "stat log");
    let version = long.find("version :").unwrap();
    assert_eq!(version, "hostname:  ".len() + 1100 + 1);
    assert_eq!(
        fs::read_to_string(root(&files).join("status.log")).unwrap(),
        format!("{}{}", &long[..1022], &long[version..])
    );

    sv.players[0].name = "ЖЖЖЖ".into();
    assert!(
        run(&files, &mut sv, &mut cvars, "stat").contains("\"ЖЖЖЖ\t"),
        "the name field is nine bytes, as %-9.9s is"
    );
}

#[test]
fn dedicated_host_commands_keep_their_registered_or_unknown_behavior() {
    let files = game_fs("host-command-registered");
    let mut sv = active();
    let mut cvars = Cvars::engine();
    cvars.set_string(gs_hooks::surface::CvarRef::Name("sv_echo_unknown_cmd"), "1");

    assert_eq!(
        run(&files, &mut sv, &mut cvars, "soundfade"),
        "soundfade <percent> <hold> [<out> <int>]\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "setmaster"),
        "Usage:\nSetmaster <enable | disable>\n"
    );
    sv.active = false;
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "setmaster"),
        "Usage:\nSetmaster unavailable, start a server first.\n"
    );
    sv.active = true;
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "rescount"),
        "--------------\nNo precached resources.\n\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "reslist"),
        "Usage:  reslist <sound | model | decal | generic | event>\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "career"),
        "map <levelname> : changes server to specified map\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "version"),
        format!(
            "Protocol version 48\nExe version 1.0.1.4 (cstrike)\ntinyhlds version: {}\nBuild date: not recorded (10211)\nBuild from: https://github.com/tinyHLDS/tinyhlds\n",
            gs_engine::VERSION,
        ),
    );
    // The command takes its process samples from Host_UpdateStats, not the map's game clock.
    sv.clock = 700.0;
    sv.stats = HostStats {
        cpu_percent: 1.25,
        uptime_secs: 125,
        users: 4,
        fps: 100.0,
    };
    sv.players = vec![
        PlayerRow {
            avg_in: 0.25,
            avg_out: 0.5,
            ..PlayerRow::default()
        },
        PlayerRow {
            avg_in: 0.75,
            avg_out: 1.5,
            ..PlayerRow::default()
        },
        PlayerRow {
            fake: true,
            avg_in: 10.0,
            avg_out: 10.0,
            ..PlayerRow::default()
        },
    ];
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "stats"),
        "CPU   In    Out   Uptime  Users   FPS    Players\n\
           \x201.25  1.00  2.00       2     4  100.00       2\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "writecfg config"),
        "skipping writecfg output, invalid filename given\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "tell bob hello"),
        "Can't \"tell\", not connected\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "cmd"),
        "Can't \"cmd\", not connected\n"
    );
    assert_eq!(run(&files, &mut sv, &mut cvars, "cmd dlfile"), "");
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "delta_stats"),
        "Delta Stats\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "delta_clear"),
        "Clearing delta stats\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "cmdlist ?"),
        "CmdList           : List all commands\nCmdList [Partial] : List commands starting with 'Partial'\nCmdList log [Partial] : Logs commands to file \"cmdlist.txt\" in the gamedir.\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "autosave"),
        "Can't save multiplayer games.\n"
    );
    assert_eq!(run(&files, &mut sv, &mut cvars, "heartbeat"), "");
    assert_eq!(run(&files, &mut sv, &mut cvars, "demos"), "");
    assert_eq!(run(&files, &mut sv, &mut cvars, "stopdemo"), "");
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "interp"),
        "Frame Interpolation OFF\n"
    );
    assert_eq!(run(&files, &mut sv, &mut cvars, "startdemos"), "");
    sv.active = false;
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "startdemos"),
        "Cannot play demos on a dedicated server.\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "cd"),
        "unknown command \"cd\"\n"
    );
}

#[test]
fn dedicated_host_init_commands_keep_the_original_replies() {
    let files = game_fs("host-command-init-replies");
    let mut sv = active();
    let mut cvars = Cvars::engine();
    for command in ["kill", "ping", "pause", "god", "notarget", "noclip"] {
        assert_eq!(
            run(&files, &mut sv, &mut cvars, command),
            format!("Can't \"{command}\", not connected\n")
        );
    }
    for command in ["setpause", "unpause", "setinfo", "setinfo a b"] {
        assert_eq!(run(&files, &mut sv, &mut cvars, command), "");
    }
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "fullinfo"),
        "fullinfo <complete info string>\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "load"),
        "load <savename> : load a game\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "load x"),
        "Loading game from SAVE/x.sav...\nError loading saved game\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "load x.sav"),
        "Loading game from SAVE/x.sav...\nError loading saved game\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "load _1"),
        "Error loading saved game\n",
        "the slot number is read from the underscore on, so it is never 1 to 12"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "load a.b/c"),
        "Loading game from SAVE/a.b/c.sav...\nError loading saved game\n"
    );
    // The byte 251 cut is inside the 123rd U+0416: its first byte, 0xD0, stays in the path.
    let long = format!("load a{}", "\u{416}".repeat(200));
    assert_eq!(
        run(&files, &mut sv, &mut cvars, &long),
        format!(
            "Loading game from SAVE/a{}{}.sav...\nError loading saved game\n",
            "\u{416}".repeat(122),
            gs_proto::text::decode(b"\xd0"),
        ),
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "load \"\""),
        "Error loading saved game\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "save"),
        "Can't save multiplayer games.\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "save x"),
        "Can't save multiplayer games.\n"
    );
    sv.cached_models = vec![("maps/de_test.bsp".into(), 0)];
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "mcache"),
        "Cached models:\n   (nil) : maps/de_test.bsp\n"
    );
}

#[test]
fn dedicated_setinfo_and_fullinfo_keep_the_local_client_rules() {
    let files = game_fs("host-command-info");
    let mut sv = active();
    let mut cvars = Cvars::engine();
    let mut console = Console::new();
    let run = |line: &str, console: &mut Console, sv: &mut SvView, cvars: &mut Cvars| {
        let mut out = String::new();
        let mut env = Env {
            cvars,
            files: Some(&files),
            out: &mut out,
            sv: Some(sv),
            meta: None,
            game: None,
            engine_hooks: None,
        };
        console.execute_string(&mut env, line.as_bytes());
        out
    };
    assert_eq!(
        run("setinfo a", &mut console, &mut sv, &mut cvars),
        "usage: setinfo [ <key> <value> ]\n"
    );
    assert_eq!(
        run("setinfo a b c", &mut console, &mut sv, &mut cvars),
        "usage: setinfo [ <key> <value> ]\n"
    );
    assert_eq!(run("setinfo a b", &mut console, &mut sv, &mut cvars), "");
    assert_eq!(
        run("setinfo", &mut console, &mut sv, &mut cvars),
        "a                   b\n"
    );
    assert_eq!(
        run("fullinfo \\a", &mut console, &mut sv, &mut cvars),
        "MISSING VALUE\n"
    );
    assert_eq!(
        run("fullinfo \\a\\b", &mut console, &mut sv, &mut cvars),
        "Can't \"fullinfo\", not connected\n"
    );
    assert_eq!(
        run("fullinfo \\*a\\b", &mut console, &mut sv, &mut cvars),
        "Can't set * keys\nCan't \"fullinfo\", not connected\n"
    );
    let long_key = format!("fullinfo \\{}\\b", "a".repeat(300));
    assert_eq!(
        run(&long_key, &mut console, &mut sv, &mut cvars),
        "MISSING VALUE\n"
    );
    assert_eq!(run("fullinfo text", &mut console, &mut sv, &mut cvars), "");
}

#[test]
fn cmdlist_log_checks_all_search_paths_and_opens_before_printing() {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("host-command-cmdlist");
    let _ = fs::remove_dir_all(&base);
    let (search, game) = (base.join("search"), base.join("game"));
    fs::create_dir_all(&search).unwrap();
    fs::create_dir_all(&game).unwrap();
    fs::write(search.join("cmdlist00.txt"), "already occupied").unwrap();
    let files = GameFs::new(vec![search, game.clone()]);
    let mut sv = active();
    let mut cvars = Cvars::engine();
    let logged = run(&files, &mut sv, &mut cvars, "cmdlist log");
    assert!(logged.starts_with("Command List\n--------------\n"));
    assert!(logged.ends_with("cmdlist logged to cmdlist01.txt\n"));
    assert!(game.join("cmdlist01.txt").is_file());
    assert!(!game.join("cmdlist00.txt").exists());

    let blocked = base.join("not-a-directory");
    fs::write(&blocked, "plain file").unwrap();
    let blocked_files = GameFs::new(vec![blocked]);
    assert_eq!(
        run(&blocked_files, &mut sv, &mut cvars, "cmdlist log"),
        "Couldn't open \"cmdlist00.txt\" for writing!\n"
    );
    fs::remove_dir_all(base).unwrap();
}

/// `Cmd_CvarList_f`: reserve the first unused cvarlistNN.txt after looking through every search
/// path, print to the console, and write the cvar rows (not the heading or count) to the game
/// folder.
#[test]
fn cvarlist_log_keeps_the_reference_console_and_file_text() {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("host-command-cvarlist");
    let _ = fs::remove_dir_all(&base);
    let (search, game) = (base.join("search"), base.join("game"));
    fs::create_dir_all(&search).unwrap();
    fs::create_dir_all(&game).unwrap();
    fs::write(search.join("cvarlist00.txt"), "already occupied").unwrap();
    let files = GameFs::new(vec![search, game.clone()]);
    let mut sv = active();
    let mut cvars = Cvars::new();
    cvars.register("sv_string", "alpha", gs_hooks::surface::fcvar::SERVER);
    let got = run(&files, &mut sv, &mut cvars, "cvarlist log sv_");
    assert_eq!(
        got,
        "CVar List\n--------------\n\
         sv_string                    :            alpha, sv\n\
         --------------\n  1 CVars for [sv_]\nCvarList ? for syntax\n\
         cvarlist logged to cvarlist01.txt\n"
    );
    assert_eq!(
        fs::read(game.join("cvarlist01.txt")).unwrap(),
        b"sv_string                    :            alpha, sv\n"
    );
    fs::remove_dir_all(base).unwrap();
}

/// Cmd_CvarList_f: all 100 of the original engine's names occupied in a search path stop the
/// command before it prints the list or overwrites one of them.
#[test]
fn cvarlist_log_refuses_after_the_hundredth_existing_file() {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("host-command-cvarlist-full");
    let _ = fs::remove_dir_all(&base);
    let (search, game) = (base.join("search"), base.join("game"));
    fs::create_dir_all(&search).unwrap();
    fs::create_dir_all(&game).unwrap();
    for index in 0..100 {
        fs::write(search.join(format!("cvarlist{index:02}.txt")), "occupied").unwrap();
    }
    let files = GameFs::new(vec![search, game]);
    assert_eq!(
        run(&files, &mut active(), &mut Cvars::new(), "cvarlist log"),
        "Can't cvarlist! Too many existing cvarlist output files in the gamedir!\n"
    );
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn resource_admin_commands_list_the_precache_records() {
    let files = game_fs("host-command-resources");
    let mut sv = active();
    sv.resources = vec![Resource {
        kind: ResType::Sound,
        name: "sound/a.wav".into(),
        size: 1024,
        flags: RES_CHECKFILE | RES_FATALIFMISSING,
        index: 7,
        md5: [0xab; 16],
        reserved: [0; 32],
    }]
    .into();
    let mut cvars = Cvars::engine();

    assert_eq!(
        run(&files, &mut sv, &mut cvars, "rescount"),
        "\n  Type    : Total Limit\n\n\
           \x20 model   : 0     510  \n\
           \x20 sound   : 1     511  \n\
           \x20 generic : 0     4096 \n\
           \x20 event   : 0     255  \n\
           \x20 decal   : 0     511  \n\
           ------------------------\n\
           1 Total of precached resource count\n\n"
    );
    assert_eq!(
        run(&files, &mut sv, &mut cvars, "reslist sound"),
        "\n\
           \x20  #  Index : FileName    Size       MD5      Flags                     \n\n\
           \x20  1. 7     : sound/a.wav 1.00K      abababab CHECKFILE FATALIFMISSING  \n\
           --------------\n\
           1 Total sound's\n\n"
    );
    assert!(run(&files, &mut sv, &mut cvars, "reslist \"\"").ends_with("1 Total 's\n\n"));
}

#[test]
fn map_counts_the_raw_argument_text_like_cmd_args() {
    let files = game_fs("host-command-map-raw-args");
    fs::write(root(&files).join("maps/de_test.bsp"), 30i32.to_le_bytes()).unwrap();
    let mut sv = active();
    let mut cvars = Cvars::engine();
    assert_eq!(
        run(
            &files,
            &mut sv,
            &mut cvars,
            &format!("map de_test{}", " ".repeat(50)),
        ),
        "map change failed: command string is too long.\n"
    );
}

/// Runs `text` from the command buffer, with what the commands put into the buffer behind it.
fn run_buffer(files: &GameFs, sv: &mut SvView, cvars: &mut Cvars, text: &str) -> String {
    let mut console = Console::new();
    let mut out = String::new();
    // A level change holds the rest of the buffer back: the second turn is on the new map.
    for text in [text, ""] {
        let mut env = Env {
            cvars: &mut *cvars,
            files: Some(files),
            out: &mut out,
            sv: Some(&mut *sv),
            meta: None,
            game: None,
            engine_hooks: None,
        };
        console.add_text(&mut env, text.as_bytes());
        console.execute(&mut env);
        let mut change = env.sv.as_deref_mut().and_then(|sv| sv.level_change.take());
        // The sim thread ends the level and then reads the saved game.
        if let Some(LevelChange::Reload) = change {
            svcmd::host_reload(&mut console, &mut env);
            change = env.sv.as_deref_mut().and_then(|sv| sv.level_change.take());
        }
        if let Some(change) = change {
            out.push_str(&format!("{change:?}\n"));
        }
    }
    out
}

/// Writes `data` as the saved game `name`, last changed `ahead` seconds after now.
fn save_file(files: &GameFs, name: &str, data: &[u8], ahead: u64) {
    let folder = root(files).join("SAVE");
    fs::create_dir_all(&folder).unwrap();
    let file = fs::File::create(folder.join(name)).unwrap();
    std::io::Write::write_all(&mut &file, data).unwrap();
    let time = std::time::SystemTime::now() + std::time::Duration::from_secs(ahead);
    file.set_modified(time).unwrap();
}

fn saved_files(files: &GameFs) -> Vec<String> {
    let entries = fs::read_dir(root(files).join("SAVE")).unwrap();
    let mut names: Vec<_> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Host_Motd_f: only a name with a leading slash passes the check, and FS_Open looks for it in the
/// folders of the search path. The text ends at a zero byte.
#[test]
fn motd_with_a_leading_slash_is_a_file_of_the_search_path() {
    let files = game_fs("host-command-motd-slash");
    fs::write(root(&files).join("rules.txt"), b"first\nsecond\0\nhidden").unwrap();
    let mut cvars = Cvars::engine();
    for (name, want) in [
        ("/rules.txt", "motd:first\nsecond\n"),
        ("\\rules.txt", "motd:first\nsecond\n"),
        ("/none.txt", "Unable to open /none.txt\n"),
        (
            "/rules.cfg",
            "Invalid motdfile name /rules.cfg (wrong file extension, must be .txt)\n",
        ),
        (
            "/../rules.txt",
            "Unable to open /../rules.txt (contains illegal characters)\n",
        ),
    ] {
        cvars.set_string(gs_hooks::surface::CvarRef::Name("motdfile"), name);
        let out = run(&files, &mut active(), &mut cvars, "motd");
        assert_eq!(out, want, "{name}");
    }
}

/// Host_Load: a file that is no saved game clears the state of the last one, and the original then
/// queues `disconnect`, which a dedicated server does not know.
#[test]
fn load_of_a_file_that_is_no_saved_game_clears_the_state_and_queues_disconnect() {
    let files = game_fs("host-command-load-broken");
    let version_72 = b"JSAV\x72\0\0\0 and more";
    for (data, active_map) in [
        (&b""[..], true),
        (b"no save", true),
        (version_72, true),
        (b"JSAV", false),
    ] {
        save_file(&files, "x.sav", data, 0);
        save_file(&files, "de_test.HL1", b"", 0);
        save_file(&files, "de_test.hl3", b"", 0);
        save_file(&files, "de_test.b.HL1", b"", 0);
        let mut cvars = Cvars::engine();
        cvars.set_string(gs_hooks::surface::CvarRef::Name("sv_echo_unknown_cmd"), "1");
        let mut sv = active();
        sv.active = active_map;
        assert_eq!(
            run_buffer(&files, &mut sv, &mut cvars, "load x;echo next"),
            "Loading game from SAVE/x.sav...\nError loading saved game\nnext \n\
             unknown command \"disconnect\"\n"
        );
        assert_eq!(saved_files(&files), ["de_test.b.HL1", "x.sav"]);
    }
    // Without the file nothing is cleared.
    save_file(&files, "de_test.HL1", b"", 0);
    assert_eq!(
        run_buffer(&files, &mut active(), &mut Cvars::engine(), "load y"),
        "Loading game from SAVE/y.sav...\nError loading saved game\n"
    );
    assert_eq!(
        saved_files(&files),
        ["de_test.HL1", "de_test.b.HL1", "x.sav"]
    );
}

/// Host_FindRecentSave, and Host_Reload_f.
#[test]
fn reload_tries_the_newest_saved_game_before_the_map() {
    let files = game_fs("host-command-reload");
    let mut cvars = Cvars::engine();
    cvars.set_string(gs_hooks::surface::CvarRef::Name("HostMap"), "de_nuke");
    cvars.set_string(gs_hooks::surface::CvarRef::Name("sv_echo_unknown_cmd"), "1");
    let map = "Restart(\"de_nuke\")\n";
    assert_eq!(run_buffer(&files, &mut active(), &mut cvars, "reload"), map);

    save_file(&files, "b.sav", b"", 100);
    save_file(&files, "a.sav", b"", 200);
    save_file(&files, "c.sav", b"", 0);
    save_file(&files, "hlsave.SAV", b"", 300);
    save_file(&files, "d.txt", b"", 400);
    save_file(&files, "de_test.HL1", b"", 0);
    assert_eq!(
        run_buffer(&files, &mut active(), &mut cvars, "reload"),
        format!("Loading game from SAVE/a.sav...\n{map}unknown command \"disconnect\"\n")
    );
    assert!(!saved_files(&files).contains(&"de_test.HL1".into()));

    // Host_Load opens the file by the rules of `load`: this name asks for a slot.
    save_file(&files, "_1.sav", b"", 500);
    assert_eq!(run_buffer(&files, &mut active(), &mut cvars, "reload"), map);

    // Without a map the command does nothing.
    let mut sv = active();
    sv.active = false;
    save_file(&files, "de_test.HL1", b"", 0);
    assert_eq!(run_buffer(&files, &mut sv, &mut cvars, "reload"), "");
    assert!(saved_files(&files).contains(&"de_test.HL1".into()));
}

/// Host_FindRecentSave: a later file must be newer, and FindNextFile hands the names out from the
/// last one.
#[test]
fn of_two_saved_games_with_one_time_reload_takes_the_last_name() {
    let files = game_fs("host-command-reload-tie");
    let time = std::time::SystemTime::now() + std::time::Duration::from_secs(100);
    for name in ["a.sav", "b.sav"] {
        save_file(&files, name, b"", 0);
        let path = root(&files).join("SAVE").join(name);
        let file = fs::File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }
    let out = run_buffer(&files, &mut active(), &mut Cvars::engine(), "reload");
    assert!(
        out.starts_with("Loading game from SAVE/b.sav...\n"),
        "{out}"
    );
}

/// Host_ClearSaveDirectory, which `map` and `restart` reach through Host_ClearGameState.
#[test]
fn map_and_restart_delete_the_level_files_of_a_saved_game() {
    let files = game_fs("host-command-clear-saves");
    fs::write(root(&files).join("maps/de_test.bsp"), 30i32.to_le_bytes()).unwrap();
    for (line, want) in [
        ("map de_test", &["keep.sav"][..]),
        ("restart", &["keep.sav"]),
        ("map de_missing", &["de_a.HL1", "de_b.HL2", "keep.sav"]),
        ("changelevel de_test", &["de_a.HL1", "de_b.HL2", "keep.sav"]),
    ] {
        for name in ["de_a.HL1", "de_b.HL2", "keep.sav"] {
            save_file(&files, name, b"", 0);
        }
        run(&files, &mut active(), &mut Cvars::engine(), line);
        assert_eq!(saved_files(&files), want, "{line}");
    }
}

/// A saved game of `map` with one global state and `files`, in the folder of `files_root`.
fn saved_game(map: &str, files: &[(&[u8], &[u8])]) -> Vec<u8> {
    let mut save = save_writer::Writer::new();
    // DirectoryExtract gives each file this many bytes.
    let count = 9i32.to_le_bytes();
    let map = format!("{map}\0");
    save.block(
        "GameHeader",
        &[("mapCount", &count), ("mapName", map.as_bytes())],
    );
    save.block("GLOBAL", &[("m_listCount", &1i32.to_le_bytes())]);
    save.block(
        "GENT",
        &[
            ("name", b"door\0"),
            ("levelName", b"de_test\0"),
            ("state", &1i32.to_le_bytes()),
        ],
    );
    save.finish(files)
}

fn put_map(files: &GameFs, name: &str) {
    fs::create_dir_all(root(files).join("maps")).unwrap();
    fs::write(root(files).join("maps").join(name), b"").unwrap();
}

/// Host_Load: a saved game unpacks its levels, each cut to `mapCount` bytes as DirectoryExtract
/// cuts it, sets `deathmatch` and `coop` to 0 and asks for its map.
#[test]
fn load_of_a_saved_game_unpacks_it_and_starts_its_map() {
    let files = game_fs("host-command-load-good");
    put_map(&files, "de_test.bsp");
    save_file(
        &files,
        "x.sav",
        &saved_game("de_test", &[(b"de_test.HL1", b"123456789")]),
        0,
    );
    save_file(&files, "old.HL1", b"", 0);
    let mut cvars = Cvars::engine();
    let deathmatch = gs_hooks::surface::CvarRef::Name("deathmatch");
    let coop = gs_hooks::surface::CvarRef::Name("coop");
    cvars.set_string(deathmatch, "1");
    cvars.set_string(coop, "1");
    let mut sv = active();
    assert_eq!(
        run_buffer(&files, &mut sv, &mut cvars, "load x"),
        "Loading game from SAVE/x.sav...\n\
         Load { map: \"de_test\", globals: [SavedGlobal { name: \"door\", level: \"de_test\", \
         state: 1 }], there: true, one_slot: false }\n"
    );
    assert_eq!(cvars.float(deathmatch), 0.0);
    assert_eq!(cvars.float(coop), 0.0);
    assert_eq!(saved_files(&files), ["de_test.HL1", "x.sav"]);
    let level = root(&files).join("SAVE/de_test.HL1");
    assert_eq!(fs::read(level).unwrap(), b"123456789");

    // `reload` takes the newest one, and not the map of the last `map` command.
    let out = run_buffer(&files, &mut active(), &mut cvars, "reload");
    assert!(
        out.ends_with("state: 1 }], there: true, one_slot: false }\n"),
        "{out}"
    );
    assert!(!out.contains("Restart"), "{out}");
}

/// DirectoryExtract writes `mapCount` bytes of a level file also when the saved game ends before
/// them. The original has no set value for the bytes past the end; here zeros.
#[test]
fn load_gives_a_level_file_cut_short_its_full_length() {
    let files = game_fs("host-command-load-cut");
    put_map(&files, "de_test.bsp");
    let mut data = saved_game("de_test", &[(b"de_test.HL1", b"123456789")]);
    data.truncate(data.len() - 5);
    save_file(&files, "x.sav", &data, 0);
    run_buffer(&files, &mut active(), &mut Cvars::engine(), "load x");
    let level = root(&files).join("SAVE/de_test.HL1");
    assert_eq!(fs::read(level).unwrap(), b"1234\0\0\0\0\0");
}

/// The names in a saved game are untrusted: nothing is written outside `SAVE`, or through a
/// link, and a map that is not one of `maps` ends the running one (SV_SpawnServer fails).
#[test]
fn load_writes_no_file_outside_the_save_folder() {
    let files = game_fs("host-command-load-names");
    put_map(&files, "de_test.bsp");
    fs::write(root(&files).join("target"), b"kept").unwrap();
    fs::create_dir_all(root(&files).join("SAVE/sub")).unwrap();
    // Symbolic links need a right that a Windows user lacks.
    #[cfg(unix)]
    std::os::unix::fs::symlink(root(&files).join("target"), root(&files).join("SAVE/link"))
        .unwrap();
    let outside = root(&files).join("absolute");
    let absolute = outside.to_str().unwrap().as_bytes();
    for name in [
        &b"../escaped"[..],
        b"..\\escaped",
        b"sub/inner",
        b"..",
        b".",
        b"",
        b"link",
        b"sub",
        absolute,
    ] {
        save_file(
            &files,
            "x.sav",
            &saved_game("de_test", &[(name, b"123456789")]),
            0,
        );
        run_buffer(&files, &mut active(), &mut Cvars::engine(), "load x");
    }
    assert_eq!(fs::read(root(&files).join("target")).unwrap(), b"kept");
    assert!(!root(&files).join("escaped").exists());
    assert!(!outside.exists());
    assert_eq!(
        fs::read_dir(root(&files).join("SAVE/sub")).unwrap().count(),
        0
    );

    for map in ["de_none", "../maps/de_test", ""] {
        save_file(&files, "x.sav", &saved_game(map, &[]), 0);
        let mut sv = active();
        // The sim thread ends the level, then prints "Couldn't spawn server" and stops.
        let out = run_buffer(&files, &mut sv, &mut Cvars::engine(), "load x");
        let asked = format!("Loading game from SAVE/x.sav...\nLoad {{ map: \"{map}\",");
        assert!(out.starts_with(&asked), "{out}");
        assert!(out.ends_with("there: false, one_slot: false }\n"), "{out}");
    }
}
