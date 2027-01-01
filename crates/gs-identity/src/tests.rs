//! The numbers here were computed with the reference add-on's own functions, outside this
//! repository, with `SALT`.

use std::net::Ipv4Addr;

use super::*;

const SALT: &str = "tinyhlds-test-salt-0123";
const IP: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 77);
const LONG: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ012345";

fn config(more: &str) -> Config {
    let mut lines = Vec::new();
    let text = format!("enabled = true\nsalt = \"{SALT}\"\n{more}");
    let config = parse(&text, &mut lines).unwrap();
    assert_eq!(lines, Vec::<String>::new());
    config
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap())
        .collect()
}

fn put(ticket: &mut [u8], at: usize, word: u32) {
    ticket[at..at + 4].copy_from_slice(&word.to_le_bytes());
}

fn head(len: usize, version: u32, hash: u32) -> Vec<u8> {
    let mut ticket = vec![0; len];
    for (at, word) in [(0, version), (4, hash), (8, 0x0072_6576), (16, hash << 1)] {
        put(&mut ticket, at, word);
    }
    ticket
}

/// A ticket of the newer formats; `len` 136 or 120.
fn encrypted(len: usize, hash: u32, data: &str, digest: &str) -> Vec<u8> {
    const KEY: &str = "8ed9b42ea8c0b622bf0637123893d5375801d1c8d2137bd230b35177c2963d56";
    let mut ticket = head(len, 0x53, hash);
    ticket[len - 96..].copy_from_slice(&unhex(&format!("{data}{KEY}{digest}")));
    ticket
}

fn plain(hash: u32, serial: &[u8]) -> Vec<u8> {
    let mut ticket = head(152, 0x4A, hash);
    ticket[24..24 + serial.len()].copy_from_slice(serial);
    ticket
}

fn words(len: usize, words: &[(usize, u32)]) -> Vec<u8> {
    let mut ticket = vec![0; len];
    for &(at, word) in words {
        let kept = (len - at).min(4);
        ticket[at..at + kept].copy_from_slice(&word.to_le_bytes()[..kept]);
    }
    ticket
}

fn see_hid(config: &Config, ticket: &[u8], protocol: i32, hid: &[u8]) -> (Kind, Option<Id>) {
    let given = Given {
        ticket,
        protocol,
        hid,
        hltv: b"",
        ip: IP,
    };
    recognise(config, &given).unwrap()
}

fn see(ticket: &[u8]) -> (Kind, Option<Id>) {
    see_hid(&config(""), ticket, 48, b"")
}

fn own(prefix: u8, account: u32) -> Option<Id> {
    Some(Id::Account {
        valve: false,
        prefix,
        account,
    })
}

#[test]
fn encrypted_tickets_give_the_reference_ids() {
    // hash, encrypted data, digest, prefix, account
    let cases = [
        (
            2_426_675_787,
            "814c378e502fc19b4644b6dbee498147cc47f702b30c83f9a8dbffc479f18bf0",
            "697ef568b95027bd546200feae68f7d3e674f40f9b1d98fd272bc5792d11028b",
            1,
            447_540_877,
        ),
        (
            2_910_798_096,
            "a52e2fc51e541781a0c228ca62713384d4f32710756f7093a74d37b95c0f184d",
            "c4a99d5721134be89e5546777b074a70eac93d060d908d5bb2f9894466c1758f",
            2,
            4_030_957_255,
        ),
        (
            1_746_939_927,
            "f4fdbb7ddb9dc16bb8a29676323c26595845f164962cfd7bdd6beb361107f289",
            "d2a48babd961499791931d942308c62fa154f103b3423a54cbeef01179f1c9ea",
            2,
            3_124_044_840,
        ),
        (
            1_630_312_351,
            "93615310710c95b45787899f8ad4735c17c2efbc8094398bfaf717da149dfaf0",
            "1636625a8f11ef12a39c8cd22d8fc9ae1db95923363d162218029e59e13014a6",
            2,
            1_208_103_244,
        ),
    ];
    for (hash, data, digest, prefix, account) in cases {
        let ticket = encrypted(136, hash, data, digest);
        assert_eq!(see(&ticket), (Kind::RevEmu2013, own(prefix, account)));
        let ticket = encrypted(120, hash, data, digest);
        assert_eq!(see(&ticket), (Kind::SteamClient2009, own(prefix, account)));
    }
}

#[test]
fn a_bad_serial_gets_an_id_from_the_address() {
    let ticket = encrypted(
        136,
        4_181_943_923,
        "a2183b2beab8847a9f4f20c378d8921b36b6f415a64c4d8418a929b4bac4b752",
        "b1bd25598a2d640d4597f25c202a19a9d33597e5956ffd9719af9237c3dd7c90",
    );
    let id = Id::Account {
        valve: true,
        prefix: 6,
        account: 298_731,
    };
    assert_eq!(see(&ticket), (Kind::RevEmu2013, Some(id)));
}

#[test]
fn the_other_formats_give_the_reference_ids() {
    let serials: [(&[u8], u32, u8, u32); 3] = [
        (b"123456789", 2_426_675_787, 1, 447_540_877),
        (b"WD-WCC1 2345/67\\8", 2_910_798_096, 2, 4_030_957_255),
        (LONG, 2_295_583_132, 2, 2_228_810_700),
    ];
    for (serial, hash, prefix, account) in serials {
        let ticket = plain(hash, serial);
        assert_eq!(see(&ticket), (Kind::RevEmu, own(prefix, account)));
    }
    let old = words(10, &[(0, 0xFFFF), (4, 0x89AB_CDEF)]);
    assert_eq!(see(&old), (Kind::OldRevEmu, own(1, 4_154_171_874)));
    for (number, account) in [(0x1234_5678, 1_943_661_906), (0xFFFF_FFF0, 409_776_984)] {
        let ticket = words(768, &[(80, u32::MAX), (84, number)]);
        assert_eq!(see(&ticket), (Kind::SteamEmu, own(1, account)));
    }
    for (number, account) in [(555_000_111, 3_672_091_372), (8, 1_222_147_227)] {
        let ticket = words(28, &[(0, 0x14), (12, number)]);
        assert_eq!(see(&ticket), (Kind::Avsmp, own(3, account)));
    }
    let sxe = config("sxe_ids = true");
    for (hid, account) in [("1A2B3C4D", 2_594_909_745), ("FFFFFFFF", 1_092_100_508)] {
        let seen = see_hid(&sxe, b"", 48, hid.as_bytes());
        assert_eq!(seen, (Kind::Sxe, own(4, account)));
    }
    let previous = config("id_scheme = \"previous\"");
    let seen = see_hid(&previous, &plain(2_295_583_132, LONG), 48, b"");
    assert_eq!(seen, (Kind::RevEmu, own(2, 2_512_363_732)));
    for (ip, account) in [
        ([127, 0, 0, 1], 1_041_864_441),
        ([10, 1, 2, 3], 1_341_835_644),
        ([255, 255, 255, 255], 409_188_107),
    ] {
        assert_eq!(address_account(Ipv4Addr::from(ip)), account);
    }
}

#[test]
fn numbers_that_are_none_are_pending_and_refused() {
    let pending = (Kind::SteamPending, None);
    assert_eq!(see(&words(10, &[(0, 0xFFFF), (4, 0x8000_0000)])), pending);
    for number in [0xC971_0266, 8, 777] {
        assert_eq!(see(&words(768, &[(80, u32::MAX), (84, number)])), pending);
    }
    for number in [0, 1, 1234] {
        assert_eq!(see(&words(28, &[(0, 0x14), (12, number)])), pending);
    }
    assert_eq!(see_hid(&config("sxe_ids = true"), b"", 48, b"0"), pending);
}

#[test]
fn kinds_without_a_number_and_the_default_rules() {
    let config = config("");
    let setti = words(768, &[(20, 0xB4C4_3105)]);
    let account = address_account(IP);
    assert_eq!(see(&setti), (Kind::Setti, own(6, account)));
    assert_eq!(see(b""), (Kind::NoSteam48, None));
    assert_eq!(see_hid(&config, b"", 47, b""), (Kind::NoSteam47, None));
    // sXe ids are off unless the owner says so: *HID is only what the client typed.
    assert_eq!(see_hid(&config, b"", 48, b"1A"), (Kind::NoSteam48, None));
    let hltv = |ip| {
        let given = Given {
            ticket: b"",
            protocol: 48,
            hid: b"",
            hltv: b"1",
            ip,
        };
        recognise(&config, &given).unwrap()
    };
    assert_eq!(hltv(IP), (Kind::Hltv, None));
    assert_eq!(hltv(Ipv4Addr::LOCALHOST), (Kind::Hltv, Some(Id::Hltv)));
}

#[test]
fn without_a_salt_no_id_comes_from_client_data() {
    for salt in ["", "salt = \"fifteen-letters\""] {
        let mut lines = Vec::new();
        let config = parse(&format!("enabled = true\n{salt}"), &mut lines).unwrap();
        assert!(lines.len() == 1 && lines[0].contains("salt needs 16"));
        let seen = see_hid(&config, &plain(2_426_675_787, b"123456789"), 48, b"");
        assert_eq!(seen, (Kind::RevEmu, None));
    }
}

#[test]
fn the_settings() {
    let mut lines = Vec::new();
    assert_eq!(parse("", &mut lines), None);
    assert_eq!(parse("enabled = false\nsalt = \"x\"", &mut lines), None);
    assert_eq!(parse("enabled = ", &mut lines), None);
    assert!(lines[0].starts_with("identity.toml: "));
    lines.clear();
    let text = format!(
        "enabled = true\nsalt = \"{SALT}\"\nclients_per_id = 99\nwhat = 1\n\
         [ids]\nno-steam-48 = \"own\"\nrevemu = \"hltv\"\nsteam = 3\nnobody = \"lan\"\n\
         no-steam-47 = \"by-address\"\n"
    );
    let config = parse(&text, &mut lines).unwrap();
    assert_eq!(lines.len(), 6, "{lines:?}");
    for key in [
        "clients_per_id",
        "what",
        "no-steam-48",
        "revemu",
        "steam",
        "nobody",
    ] {
        assert!(
            lines.iter().any(|line| line.contains(key)),
            "{key}: {lines:?}"
        );
    }
    assert_eq!(config.clients_per_id, 1);
    assert_eq!(config.rule(Kind::NoSteam48), Rule::Refused);
    assert_eq!(config.rule(Kind::Steam), Rule::Own);
    assert_eq!(config.rule(Kind::NoSteam47), Rule::ByAddress);
    let shipped = include_str!("../../../plugins/th/configs/identity.toml");
    lines.clear();
    assert_eq!(parse(shipped, &mut lines), None);
    let on = shipped.replace("enabled = false", "enabled = true");
    let on = on.replace("salt = \"\"", &format!("salt = \"{SALT}\""));
    // What the shipped file says is what a file that says nothing does.
    assert_eq!(parse(&on, &mut lines), Some(self::config("")));
    assert_eq!(lines, Vec::<String>::new());
}

#[test]
fn a_salt_goes_in_only_where_the_owner_set_none() {
    let add = |text: &str| add_salt(text, SALT);
    let line = format!("salt = \"{SALT}\" # autogenerated");

    let shipped = include_str!("../../../plugins/th/configs/identity.toml");
    let salted = add(shipped).unwrap();
    assert_eq!(salted, shipped.replace("salt = \"\"", &line));
    assert_eq!(add(&salted), None);

    for (old, new) in [
        ("", format!("{line}\n")),
        ("salt=''", line.clone()),
        (
            "salt = \"  \" # mine\nsxe_ids = true",
            format!("{line} # mine\nsxe_ids = true"),
        ),
        (
            "sxe_ids = true\r\nsalt = \"\"\r\n[ids]\r\n",
            format!("sxe_ids = true\r\n{line}\r\n[ids]\r\n"),
        ),
        ("[ids]\r\n", format!("{line}\r\n[ids]\r\n")),
        ("# salt = \"\"\n", format!("{line}\n# salt = \"\"\n")),
    ] {
        assert_eq!(add(old), Some(new), "{old}");
    }
    for kept in [
        "salt = \"short\"",
        "salt = 5",
        "enabled = ",
        // Another line than the setting: better no salt than a broken file.
        "x = \"\"\"\nsalt = ''\n\"\"\"\nsalt = ''",
        "salt = \"\"\"\n\"\"\"",
    ] {
        assert_eq!(add(kept), None, "{kept}");
    }
}

#[test]
fn random_and_cut_off_tickets() {
    let config = config("sxe_ids = true");
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as u32
    };
    let whole = [
        head(136, 0x53, 5),
        head(120, 0x53, 5),
        head(152, 0x4A, 5),
        words(768, &[(80, u32::MAX)]),
        words(28, &[(0, 0x14)]),
        words(10, &[(0, 0xFFFF)]),
    ];
    for ticket in &whole {
        for len in 0..=ticket.len() {
            see_hid(&config, &ticket[..len], 48, b"-0x");
        }
    }
    for _ in 0..3000 {
        let len = random() as usize % 1100;
        let mut ticket: Vec<u8> = (0..len).map(|_| random() as u8).collect();
        // Half of them pass the first checks of a format.
        let start = &whole[random() as usize % whole.len()];
        if random() % 2 == 0 {
            for (to, from) in ticket.iter_mut().zip(start).take(20) {
                *to = *from;
            }
        }
        let hid: Vec<u8> = (0..random() % 12).map(|_| random() as u8).collect();
        let given = Given {
            ticket: &ticket,
            protocol: 46 + (random() % 4) as i32,
            hid: &hid,
            hltv: b"",
            ip: IP,
        };
        let seen = recognise(&config, &given);
        // Only Steam gives an id with its own prefix.
        if let Some((kind, Some(Id::Account { prefix, .. }))) = seen {
            assert_ne!(prefix, 0, "{kind:?}");
        }
    }
}
