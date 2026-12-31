//! Text that is not UTF-8 goes through each border of the engine with every byte.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;

use gs_proto::text::{decode, Text as _};

use crate::cmd::{Console, Env};
use crate::cvars::Cvars;
use crate::fs::GameFs;
use crate::log::Sink;
use crate::rcon::{Rcon, RconRequest};
use gs_hooks::surface::CvarRef;

/// "Привет" in cp1251, then a lead byte with no continuation and the last byte.
const NAME: &[u8] = b"\xcf\xf0\xe8\xe2\xe5\xf2 \xc3 \x80\xff";

/// A folder under the system temp dir, unique to this test.
fn game_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("tinyhlds-bytes-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    dir
}

fn run(cvars: &mut Cvars, files: Option<&GameFs>, line: &[u8]) -> String {
    let mut console = Console::new();
    let mut out = String::new();
    let mut env = Env {
        cvars,
        files,
        out: &mut out,
        sv: None,
        meta: None,
        game: None,
        engine_hooks: None,
    };
    console.add_text(&mut env, line);
    console.execute(&mut env);
    out
}

fn has(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn quoted(start: &str, value: &[u8]) -> Vec<u8> {
    [start.as_bytes(), b" \"", value, b"\"\n"].concat()
}

#[test]
fn a_config_file_sets_a_cvar_to_its_bytes() {
    let dir = game_dir("cfg");
    std::fs::write(dir.join("server.cfg"), quoted("hostname", NAME)).unwrap();
    let files = GameFs::of_game(&dir);
    let mut cvars = Cvars::engine();
    run(&mut cvars, Some(&files), b"exec server.cfg\n");
    let value = cvars.string(CvarRef::Name("hostname")).raw().into_owned();
    let shown = run(&mut cvars, Some(&files), b"hostname\n");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(value, NAME);
    assert!(has(&shown.raw(), NAME), "{shown:?}");
}

/// Info_SetValueForStarKey takes valid UTF-8 only.
#[test]
fn the_serverinfo_takes_utf8_only_as_the_original() {
    let mut cvars = Cvars::engine();
    let text = "\u{416}".as_bytes();
    cvars.set_serverinfo_cvar(b"motto", text);
    let pair = [b"\\motto\\".as_slice(), text].concat();
    assert_eq!(cvars.serverinfo(), pair);
    cvars.set_serverinfo_cvar(b"motto", NAME);
    assert_eq!(cvars.serverinfo(), pair);
}

#[test]
fn rcon_compares_and_echoes_the_bytes() {
    let mut cvars = Cvars::engine();
    run(&mut cvars, None, &quoted("rcon_password", b"\xcf\xff"));
    let mut ask = |password: &[u8]| {
        let mut console = Console::new();
        let mut text = String::new();
        let sink: Sink = Arc::new(|_, _| {});
        let mut env = Env {
            cvars: &mut cvars,
            files: None,
            out: &mut text,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        let req = RconRequest {
            from: SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 5), 27005),
            body: [b"rcon 1 ".as_slice(), password, b" echo \x80\xfe"].concat(),
            challenge_ok: true,
            connects: 0,
        };
        let mut out = Vec::new();
        Rcon::default().run(&req, 1.0, &mut env, &mut console, &sink, &mut out);
        out.into_iter().flat_map(|o| o.data).collect::<Vec<u8>>()
    };
    let reply = ask(b"\xcf\xff");
    assert!(has(&reply, b"\x80\xfe"), "{reply:?}");
    // Another byte that is no UTF-8 is another password.
    let reply = ask(b"\xcf\xfe");
    assert!(has(&reply, b"Bad rcon_password."), "{reply:?}");
}

#[test]
fn a_bad_address_is_named_by_its_one_byte() {
    for c in [0x80u8, 0xc3, 0xff] {
        let Err(message) = crate::ipfilter::string_to_filter(&decode(&[c])) else {
            panic!("{c} is no address");
        };
        let want = [b"got '".as_slice(), &[c], b"'\n"].concat();
        assert!(has(&message.raw(), &want), "{message:?}");
    }
}

#[test]
fn a_list_file_is_written_under_the_bytes_of_its_name() {
    let dir = game_dir("list");
    let files = GameFs::of_game(&dir);
    let mut out = String::new();
    let name = decode(b"ip\xe9\xff.cfg");
    crate::ipfilter::write_list(Some(&files), &mut out, &name, "addip 0 1.2.3.4\n");
    let file = dir.join(&*gs_proto::text::path(&decode(b"ip\xe9\xff.cfg")));
    let written = std::fs::read(file);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(written.unwrap(), b"addip 0 1.2.3.4\n", "{out:?}");
}

#[test]
fn a_map_with_a_name_that_is_not_utf8_is_listed_and_found() {
    let dir = game_dir("map");
    let file = decode(b"de_\xcf\xff.bsp");
    let bsp = [30i32.to_le_bytes().as_slice(), &[7; 200]].concat();
    std::fs::write(dir.join("maps").join(gs_proto::text::path(&file)), bsp).unwrap();
    let files = GameFs::of_game(&dir);
    let listed = files.list_maps(|_| ());
    let found = files.resolve(&decode(b"maps/de_\xcf\xff.bsp")).is_some();
    let _ = std::fs::remove_dir_all(&dir);
    let listed: Vec<_> = listed.iter().map(|name| name.raw().into_owned()).collect();
    assert_eq!(listed, [b"de_\xcf\xff.bsp".to_vec()]);
    assert!(found);
}
