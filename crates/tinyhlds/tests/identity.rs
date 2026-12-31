//! `identity.toml` on a running server: who gets in, with which id, and whose admin rights
//! count. Needs TINYHLDS_DE_DUST2.

#[allow(dead_code)]
mod common;

#[allow(dead_code)]
mod play;

#[allow(dead_code)]
mod th;

use std::net::UdpSocket;
use std::time::Duration;

use th::Th;

/// The id of the ticket of `ticket()` with `SALT`, as the engine's tests have it.
const ID: &str = "STEAM_1:1:223770438";
const SALT: &str = "tinyhlds-test-salt-0123";
const WHO: &str = r#"
hl.command({ name = "th_test_who", places = { "console", "chat" }, run = function(player)
  local who = hl.identity(player)
  hl.log(("IDWHO %s %s %s %s kick=%s"):format(hl.player_info(player).steam_id, who.kind, who.protocol,
    tostring(who.confirmed), tostring(hl.has_right(player, "kick"))))
end })
"#;

/// A RevEmu ticket.
fn ticket() -> Vec<u8> {
    let mut ticket = vec![0; 152];
    let hash = 2_426_675_787u32;
    for (at, word) in [(0, 0x4A), (4, hash), (8, 0x0072_6576), (16, hash << 1)] {
        ticket[at..at + 4].copy_from_slice(&u32::to_le_bytes(word));
    }
    ticket[24..33].copy_from_slice(b"123456789");
    ticket
}

#[test]
fn an_emulators_id_gives_admin_rights_only_when_the_owner_says_so() {
    let admins = format!("[[admin]]\nsteam_id = \"{ID}\"\ncan = [\"kick\"]\n");
    for (test, extra, kick) in [
        ("identity-unconfirmed", "", false),
        ("identity-trusted", "admin_by_unconfirmed_id = true\n", true),
    ] {
        let identity = format!("enabled = true\nsalt = \"{SALT}\"\n{extra}");
        let files = [
            ("configs/identity.toml", identity.as_str()),
            ("configs/admins.toml", admins.as_str()),
            ("scripting/zz_who/zz_who.lua", WHO),
        ];
        let Some(mut th) = Th::start_with(test, &[], &files, 8) else {
            return;
        };
        th.join_as("old", 47, &ticket()).expect("let in");
        th.client("old").send("th_test_who");
        let line = th.line("IDWHO ");
        let want = format!("IDWHO {ID} revemu 47 false kick={kick}");
        assert!(line.contains(&want), "{line}");
        // The log names the id from the first line on.
        let connected = format!("<{ID}><>\" connected, address");
        assert!(!th.all(&connected).is_empty(), "{:#?}", th.lines());
    }
}

#[test]
fn without_the_file_the_older_protocol_and_the_emulator_id_do_not_exist() {
    let files = [("scripting/zz_who/zz_who.lua", WHO)];
    let Some(mut th) = Th::start_with("identity-off", &[], &files, 8) else {
        return;
    };
    let told = th.join_as("old", 47, &ticket()).expect_err("protocol 47");
    assert!(told.contains("protocol"), "{told}");
    th.join_as("new", 48, &ticket()).expect("let in");
    th.client("new").send("th_test_who");
    let line = th.line("IDWHO ");
    assert!(line.contains(" steam 48 false kick=false"), "{line}");
    assert!(!line.contains(ID), "{line}");
}

/// The kinds of the replies to `query`, its `FF FF FF FF` added, until none has come for a
/// while.
fn ask(sock: &UdpSocket, query: &[u8]) -> Vec<u8> {
    let mut packet = vec![0xff; 4];
    packet.extend_from_slice(query);
    sock.send(&packet).expect("send");
    let mut kinds = Vec::new();
    let mut reply = [0; 4096];
    while let Ok(len) = sock.recv(&mut reply) {
        assert!(len > 4);
        kinds.push(reply[4]);
    }
    kinds
}

#[test]
fn queries_are_answered_as_the_file_says_and_as_ever_without_it() {
    for on in [false, true] {
        let identity = format!(
            "enabled = {on}\nsalt = \"{SALT}\"\n[queries]\nanswer = \"hybrid\"\n\
             fix_server_browser = false\n"
        );
        let files = [("configs/identity.toml", identity.as_str())];
        let Some(th) = Th::start_with(&format!("identity-queries-{on}"), &[], &files, 8) else {
            return;
        };
        let socket = || {
            let sock = UdpSocket::bind("127.0.0.1:0").expect("a socket");
            sock.set_read_timeout(Some(Duration::from_millis(300)))
                .expect("a timeout");
            sock.connect(th.server.address()).expect("connect");
            sock
        };
        let sock = socket();
        let info = ask(&sock, b"TSource Engine Query\0");
        let players = ask(&sock, b"U\xff\xff\xff\xff");
        let details = ask(&sock, b"details");
        if on {
            assert_eq!(info, b"mI");
            // A number to send back first, so that a forged address gets little.
            assert_eq!(players, b"A");
            assert_eq!(details, b"m");
        } else {
            assert_eq!(info, b"I");
            assert_eq!(players, b"D");
            assert_eq!(details, b"");
        }
        // More challenges than a player needs, at once.
        let sock = socket();
        sock.set_nonblocking(true).expect("nonblocking");
        for _ in 0..60 {
            sock.send(b"\xff\xff\xff\xffgetchallenge\n").expect("send");
        }
        std::thread::sleep(Duration::from_millis(500));
        let answered = std::iter::from_fn(|| sock.recv(&mut [0; 256]).ok()).count();
        if on {
            // The count may start anew once or twice while they arrive.
            assert!((1..40).contains(&answered), "{answered}");
        } else {
            assert_eq!(answered, 60);
        }
    }
}
