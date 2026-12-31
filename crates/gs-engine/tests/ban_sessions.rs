//! The ban commands against sessions recorded on the original engine over rcon
//! (`fixtures/addip.txt` and `fixtures/banid.txt`): each `> command` is run here, and every byte it
//! prints must be the same.

use std::path::PathBuf;

use gs_engine::cmd::{Console, Env};
use gs_engine::cvars::Cvars;
use gs_engine::fs::GameFs;
use gs_engine::ipfilter;
use gs_engine::svcmd::SvView;
use gs_hooks::surface::CvarRef;

/// A server without players, in an empty game folder.
struct Server {
    console: Console,
    cvars: Cvars,
    sv: SvView,
    dir: PathBuf,
}

impl Server {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tinyhlds-bans-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("cstrike")).unwrap();
        let mut cvars = Cvars::engine();
        cvars.set_string(CvarRef::Name("sv_lan"), "1");
        let clock = 100.0;
        let sv = SvView {
            clock,
            ..SvView::default()
        };
        Self {
            console: Console::new(),
            cvars,
            sv,
            dir,
        }
    }

    /// Runs `line` as rcon does, with the newline of the packet, and returns what it prints.
    fn run(&mut self, line: &str) -> String {
        let files = GameFs::new(vec![self.dir.join("cstrike")]);
        let mut out = String::new();
        let mut env = Env {
            cvars: &mut self.cvars,
            files: Some(&files),
            out: &mut out,
            sv: Some(&mut self.sv),
            meta: None,
            game: None,
            engine_hooks: None,
        };
        // The filter sees the packet first, which takes the ended bans off the list.
        ipfilter::lock(&env.sv.as_ref().unwrap().filters).filter_packet([127, 0, 0, 1], 100.0);
        self.console
            .execute_string(&mut env, format!("{line}\n").as_bytes());
        out
    }

    fn replay(&mut self, session: &str) {
        let mut wrong = String::new();
        for step in session.trim_end().split("\n> ") {
            let (command, want) = step.split_once('\n').unwrap_or((step, ""));
            let got = self.run(command.trim_start_matches("> "));
            let end = if want.is_empty() { "" } else { "\n" };
            if got != format!("{want}{end}") {
                wrong += &format!("> {command}\n-- the original engine:\n{want}\n-- here:\n{got}");
            }
        }
        assert!(wrong.is_empty(), "{wrong}");
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join("cstrike").join(name)).unwrap_or_default()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn the_address_ban_commands_print_and_write_what_the_reference_does() {
    let mut server = Server::new("addip");
    server.replay(include_str!("fixtures/addip.txt"));
    assert_eq!(
        server.file("t_bans"),
        "addip 0 10.0.0.0\naddip 0 1.2.3.6\naddip 0 1.2.3.9\naddip 0 1.2.3.12\n\
         addip 0 1.2.3.15\naddip 0 1.2.3.18\n"
    );
}

#[test]
fn the_id_ban_commands_print_and_write_what_the_reference_does() {
    let mut server = Server::new("banid");
    server.replay(include_str!("fixtures/banid.txt"));
    let written = server.file("t_ids.cfg");
    let ids: Vec<&str> = written
        .lines()
        .map(|l| l.strip_prefix("banid 0.0 ").unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "STEAM_0:1:2",
            "STEAM_0:1:22",
            "STEAM_0:1:25",
            "STEAM_0:1:2147483647",
            "STEAM_0:1:5",
            "STEAM_0:1:9",
            "STEAM_0:0:7",
            "VALVE_0:0:7",
            "STEAM_0:0:2147483645",
            "UNKNOWN",
            "STEAM_0:0:2147483647",
            "STEAM_0:0:10",
        ]
    );
    assert_eq!(server.file("t_bans.CFG"), written);
    assert_eq!(server.file(".txt.cfg"), written);
    assert_eq!(server.file(".cfg"), written);
}

/// The original engine opens the name as it is. Here a file outside the game folder is refused.
#[test]
fn no_ban_file_is_written_outside_the_game_folder() {
    let mut server = Server::new("outside");
    server.run("listipcfgfile ../out.cfg");
    assert_eq!(
        server.run("writeip"),
        "Writing ../out.cfg.\nCouldn't open ../out.cfg\n"
    );
    assert!(!server.dir.join("out.cfg").exists());
}

/// The name of either list keeps 259 bytes (`char name[MAX_PATH]`), and the files of one folder are
/// found in any case, as the original finds them.
#[test]
fn the_name_of_a_ban_file_is_cut_and_its_folder_is_found_in_any_case() {
    let mut server = Server::new("names");
    std::fs::create_dir(server.dir.join("cstrike/sub")).unwrap();
    let long = format!("{}{}", "./".repeat(125), "t_cut.cfgmore");
    for (cvar, command) in [("listipcfgfile", "writeip"), ("bannedcfgfile", "writeid")] {
        server.run("addip 0 1.2.3.4");
        server.run("banid 0 STEAM_0:1:2");
        server.run(&format!("{cvar} {long}"));
        assert_eq!(server.run(command), format!("Writing {}.\n", &long[..259]));
        server.run(&format!("{cvar} SUB/{command}.cfg"));
        assert_eq!(server.run(command), format!("Writing SUB/{command}.cfg.\n"));
    }
    assert_eq!(server.file("t_cut.cfg"), "banid 0.0 STEAM_ID_LAN\n");
    assert_eq!(server.file("sub/writeip.cfg"), "addip 0 1.2.3.4\n");
    assert_eq!(server.file("sub/writeid.cfg"), "banid 0.0 STEAM_ID_LAN\n");
    // On Windows the disk itself finds both.
    if cfg!(unix) {
        assert!(!server.dir.join("cstrike/SUB").exists());
    }
}

/// Each list takes 32768 bans (MAX_IPFILTERS and MAX_USERFILTERS), and an entry that is there can
/// still change.
#[test]
fn a_full_list_takes_no_other_ban() {
    let mut server = Server::new("full");
    server.run("sv_lan 0");
    for i in 0..32768 {
        let (high, low) = (i / 256, i % 256);
        let added = server.run(&format!("addip 0 9.1.{high}.{low}/32"));
        assert!(added.ends_with("permanently\n"), "{added}");
        let added = server.run(&format!("banid 0 STEAM_0:0:{i}"));
        assert!(added.starts_with("Ban:"), "{added}");
    }
    assert_eq!(server.run("addip 0 8.8.8.8"), "IP filter list is full\n");
    assert_eq!(
        server.run("banid 0 STEAM_0:1:1"),
        "SV_BanId_f:  User filter list is full\n"
    );
    assert_eq!(
        server.run("addip 5 9.1.0.7"),
        "Ban: \"9.1.0.7\" was added to the IP ban list for 5 minutes\n"
    );
    assert!(server.run("banid 5 STEAM_0:0:7").starts_with("Ban:"));
    assert!(server
        .run("listid")
        .starts_with("UserID filter list: 32768 entries\n"));
}

/// The check of the first connection packet after the end of a ban takes it off the list, and a ban
/// of 255.255.255.255 never ends.
#[test]
fn a_ban_ends_with_its_time_except_the_one_of_the_broadcast_address() {
    let mut server = Server::new("all");
    assert_eq!(
        server.run("addip 5 1.2.3.4/0"),
        "Ban: \"0.0.0.0\" was added to the IP ban list for 5 minutes\n"
    );
    let check = |server: &Server, clock| {
        ipfilter::lock(&server.sv.filters).filter_packet([9, 9, 9, 9], clock)
    };
    assert!(check(&server, 399.0));
    // The ban ended at 100 + 5 * 60.
    assert!(!check(&server, 400.0));
    assert_eq!(server.run("listip"), "IP filter list: empty\n");
    server.run("addip 5 255.255.255.255");
    check(&server, 1e9);
    assert_eq!(
        server.run("listip"),
        "IP filter list:\n255.255.255.255 : 5.000 min\n"
    );
}
