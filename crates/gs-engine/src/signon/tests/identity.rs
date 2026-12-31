//! `identity.toml`, through `connect`, the frame and `new`.

use super::steam::{address, connect_ticket, harness_files, ticket, Harness, ON};
use super::*;
use gs_identity::Kind;

const SALT: &str = "tinyhlds-test-salt-0123";

fn settings(more: &str) -> String {
    format!("enabled = true\nsalt = \"{SALT}\"\n{more}")
}

fn server(test: &str, identity: Option<&str>) -> Harness {
    harness_files(test, None, SteamStart::default(), identity)
}

fn with_steam(test: &str, identity: &str) -> Harness {
    let mut h = harness_files(test, Some(ON), SteamStart::default(), Some(identity));
    h.logged_on();
    h
}

/// An older RevEmu ticket of the serial 123456789.
pub(super) fn emulator() -> Vec<u8> {
    let mut ticket = vec![0; 152];
    let hash = 2_426_675_787u32;
    for (at, word) in [(0, 0x4A), (4, hash), (8, 0x0072_6576), (16, hash << 1)] {
        ticket[at..at + 4].copy_from_slice(&u32::to_le_bytes(word));
    }
    ticket[24..33].copy_from_slice(b"123456789");
    ticket
}
/// What the reference add-on computes for it with `SALT`.
const EMULATOR_ID: &str = "STEAM_1:1:223770438";

/// The reply to a `connect` of `protocol` from `from` with `ticket`, without its header.
fn connect(h: &mut Harness, from: SocketAddrV4, protocol: u8, ticket: &[u8]) -> Vec<u8> {
    let mut packet = connect_ticket(*from.ip(), ticket);
    packet[12..14].copy_from_slice(protocol.to_string().as_bytes());
    let now = h.now;
    h.server.connect(from, &packet, now)[4..].to_vec()
}

fn auth_id(h: &Harness, slot: usize) -> String {
    h.server.infos[slot].id.text(false)
}

fn who(h: &Harness, slot: usize) -> (Kind, u8, bool) {
    let who = h.server.infos[slot].who.expect("identity");
    (who.kind, who.protocol, who.confirmed)
}

fn text(reply: &[u8]) -> String {
    String::from_utf8_lossy(reply).into_owned()
}

/// What a client gets for its `new`.
fn serverinfo(h: &mut Harness, from: SocketAddrV4, protocol: u8, ticket: &[u8]) -> Vec<u8> {
    let reply = connect(h, from, protocol, ticket);
    assert_eq!(reply[0], b'B', "{}", text(&reply));
    h._lobby.reap();
    let mut client = Netchan::new(PathBuf::from("/nonexistent"), SIGNON_BLOCKSIZE);
    let packet = client.transmit(&stringcmd("new")).expect("packet");
    assert!(h._lobby.route(from, &packet));
    let mut now = h.now;
    drain(&mut h._lobby, &mut h.server, &mut client, from, &mut now)
}

/// The protocol that svc_serverinfo says.
fn said_protocol(stream: &[u8]) -> Option<u32> {
    let mut r = NetMessage::new(stream.to_vec());
    assert_eq!(r.read_byte(), Some(SVC_PRINT));
    r.read_string();
    assert_eq!(r.read_byte(), Some(SVC_SERVERINFO));
    r.read_long()
}

#[test]
fn without_the_file_or_disabled_the_bytes_are_the_same_as_ever() {
    let off = format!("enabled = false\nsalt = \"{SALT}\"\n[ids]\nno-steam-47 = \"lan\"\n");
    let seen: Vec<_> = [("id-none", None), ("id-off", Some(off.as_str()))]
        .into_iter()
        .map(|(test, identity)| {
            let mut h = server(test, identity);
            let old = connect(&mut h, address(2), 47, &emulator());
            let stream = serverinfo(&mut h, address(1), 48, &ticket(7));
            assert!(h.server.infos[0].who.is_none());
            (old, stream, auth_id(&h, 0))
        })
        .collect();
    assert_eq!(seen[0], seen[1]);
    let (old, stream, id) = &seen[0];
    assert_eq!(old[0], b'9', "{}", text(old));
    assert_eq!(said_protocol(stream), Some(48));
    assert_eq!(id, "STEAM_ID_PENDING");
}

#[test]
fn an_emulator_gets_its_salted_id_and_is_never_confirmed() {
    for protocol in [47, 48] {
        let mut h = server(&format!("id-emu{protocol}"), Some(&settings("")));
        let stream = serverinfo(&mut h, address(1), protocol, &emulator());
        assert_eq!(said_protocol(&stream), Some(u32::from(protocol)));
        assert_eq!(auth_id(&h, 0), EMULATOR_ID);
        assert_eq!(who(&h, 0), (Kind::RevEmu, protocol, false));
    }
}

#[test]
fn clients_without_data_are_refused_unless_the_owner_lets_them_in() {
    let mut h = server("id-nobody", Some(&settings("")));
    for protocol in [47, 48] {
        let reply = connect(&mut h, address(1), protocol, b"");
        assert!(text(&reply).contains("kind of client"), "{}", text(&reply));
    }
    assert!(!h.connected(0));
    let more = "[ids]\nno-steam-47 = \"by-address\"\nno-steam-48 = \"lan\"\n";
    let mut h = server("id-some", Some(&settings(more)));
    assert_eq!(connect(&mut h, address(1), 47, b"")[0], b'B');
    assert_eq!(connect(&mut h, address(2), 48, b"")[0], b'B');
    let account = gs_identity::address_account(*address(1).ip());
    let by_address = format!("STEAM_6:{}:{}", account % 2, account / 2);
    assert_eq!(auth_id(&h, 0), by_address);
    assert_eq!(who(&h, 0), (Kind::NoSteam47, 47, false));
    assert_eq!(auth_id(&h, 1), "STEAM_ID_LAN");
}

#[test]
fn only_an_approval_by_steam_confirms_an_id() {
    let more = "[ids]\nno-steam-48 = \"lan\"\n";
    let mut h = with_steam("id-steam", &settings(more));
    assert_eq!(h.join(address(1), &ticket(7))[0], b'B');
    h.until("approval", |h| h.account(0) == Some(7));
    assert_eq!(auth_id(&h, 0), "STEAM_0:1:3");
    assert_eq!(who(&h, 0), (Kind::Steam, 48, true));
    // Steam refuses this ticket, so it is an emulator's, under an id that Steam's never is.
    assert_eq!(h.join(address(2), &emulator())[0], b'B');
    assert_eq!(auth_id(&h, 1), EMULATOR_ID);
    assert_eq!(who(&h, 1), (Kind::RevEmu, 48, false));
    for _ in 0..50 {
        h.tick();
    }
    assert_eq!(who(&h, 1), (Kind::RevEmu, 48, false));
}

#[test]
fn steam_players_can_be_given_another_id_and_it_is_not_confirmed() {
    let mut h = with_steam("id-steam-ip", &settings("[ids]\nsteam = \"by-address\"\n"));
    assert_eq!(h.join(address(1), &ticket(7))[0], b'B');
    for _ in 0..50 {
        h.tick();
    }
    assert!(auth_id(&h, 0).starts_with("STEAM_6:"), "{}", auth_id(&h, 0));
    assert_eq!(who(&h, 0), (Kind::Steam, 48, false));
}

#[test]
fn one_id_is_for_one_player_unless_the_owner_says_more() {
    let mut h = server("id-twice", Some(&settings("")));
    assert_eq!(connect(&mut h, address(1), 48, &emulator())[0], b'B');
    let reply = connect(&mut h, address(2), 48, &emulator());
    assert!(text(&reply).contains("has your id"), "{}", text(&reply));
    assert!(!h.connected(1));
    // The same player again, from the same address and port.
    assert_eq!(connect(&mut h, address(1), 48, &emulator())[0], b'B');
    let mut h = server("id-thrice", Some(&settings("clients_per_id = 2")));
    for (n, answer) in [(1, b'B'), (2, b'B'), (3, b'9')] {
        assert_eq!(connect(&mut h, address(n), 48, &emulator())[0], answer);
    }
}

#[test]
fn hostile_connects_are_bounded() {
    let mut h = server("id-hostile", Some(&settings("sxe_ids = true")));
    let from = address(1);
    let now = h.now;
    let long = connect(&mut h, from, 47, &[7; 1024]);
    assert!(
        text(&long).contains("certificate length"),
        "{}",
        text(&long)
    );
    let whole = connect_ticket(*from.ip(), &emulator());
    for len in 0..whole.len() {
        h.server.connect(from, &whole[..len], now);
    }
    let mut state = 0x2545_F491u32;
    for _ in 0..3000 {
        let mut packet = whole.clone();
        for _ in 0..8 {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let at = 4 + state as usize % (packet.len() - 4);
            packet[at] = (state >> 24) as u8;
        }
        h.server.connect(from, &packet, now);
    }
}

#[test]
fn a_client_of_the_older_protocol_is_not_asked_for_its_game_version() {
    for (protocol, asked) in [(47, false), (48, true)] {
        let mut h = server(&format!("id-voice-{protocol}"), Some(&settings("")));
        let voice = h.folder.dir.join("addons/th/configs/voice.toml");
        std::fs::write(voice, "enabled = true\n").expect("voice.toml");
        let SignonServer {
            files, msgs, cvars, ..
        } = &mut h.server;
        msgs.voice.load(files, cvars);
        let stream = serverinfo(&mut h, address(1), protocol, &emulator());
        let question = stream.windows(10).any(|bytes| bytes == b"sv_version");
        assert_eq!(question, asked, "protocol {protocol}");
    }
}
