use super::*;

fn parsed(text: &str) -> (Vec<File>, Vec<String>) {
    let mut lines = Vec::new();
    let files = parse(text, &mut lines);
    (files, lines)
}

fn check(file: &str, rest: &str) -> String {
    format!("[[check]]\nfile = \"{file}\"\n{rest}\n")
}

/// The checks of `text`, and the resources of its files.
fn checks(text: &str) -> (MapChecks, Vec<Resource>) {
    let mut resources = Vec::new();
    let mut lines = Vec::new();
    let files = parse(&format!("enabled = true\n{text}"), &mut lines);
    let (checks, _) = add(files, &mut resources, &mut lines).expect("files");
    assert_eq!(lines, Vec::<String>::new());
    (checks, resources)
}

/// The answer as a client sends it for a file whose MD5 starts with `md5`.
fn sent(md5: u32) -> u32 {
    md5.swap_bytes()
}

fn commands(checks: &MapChecks, found: &[Match]) -> Vec<String> {
    let named = |m: &Match| checks.check(*m).expect("a check").1.to_owned();
    found.iter().map(named).collect()
}

#[test]
fn an_answer_matches_as_the_rules_say() {
    let (checks, resources) = checks(
        &[
            check("a.dll", "hash = \"0123abcd\"\ncommand = \"one\""),
            check(
                "A.DLL",
                "hash = \"11111111222233334444555566667777\"\nignore = true",
            ),
            check("a.dll", "hash = \"unknown\"\ncommand = \"other\""),
            check("a.dll", "hash = \"missing\"\ncommand = \"gone\""),
        ]
        .concat(),
    );
    let file = &resources[1];
    assert_eq!(checks.name(file), Some("a.dll"));
    let run = |hash, before| commands(&checks, &checks.matches(file, hash, before));
    // The ignore entry matches always, without a command.
    assert_eq!(run(sent(0x0123_abcd), 5), ["one", "", "other"]);
    assert_eq!(run(sent(0x1111_1111), 5), [""]);
    assert_eq!(run(sent(0x9999_9999), 5), ["", "other"]);
    assert_eq!(run(5, 5), ["gone"]);
    // The first file and every other resource have no checks.
    assert_eq!(checks.name(&resources[0]), None);
    assert!(checks.matches(&resources[0], 1, 1).is_empty());
}

#[test]
fn wrong_values_name_the_check_and_the_key() {
    for (rest, wanted) in [
        ("hash = \"0123abc\"\ncommand = \"x\"", "hash must be"),
        ("hash = \"0123abcz\"\ncommand = \"x\"", "hash must be"),
        ("hash = 7\ncommand = \"x\"", "hash must be a text"),
        ("command = \"x\"", "hash is not set"),
        ("hash = \"unknown\"", "command is not set"),
        (
            "hash = \"unknown\"\ncommand = \"x\\nquit\"",
            "command must be",
        ),
        (
            "hash = \"unknown\"\ncommand = \"[name] x\"",
            "command must be",
        ),
        (
            "hash = \"unknown\"\ncommand = \"echo;[name]\"",
            "command must be",
        ),
        ("hash = \"unknown\"\nignore = true", "ignore needs a hash"),
        (
            "hash = \"0123abcd\"\nignore = true\ncommand = \"x\"",
            "command must not",
        ),
        (
            "hash = \"unknown\"\ncommand = \"x\"\nstop = 1",
            "stop must be true or false",
        ),
        (
            "hash = \"unknown\"\ncommand = \"x\"\nfoo = 1",
            "foo is not a setting",
        ),
    ] {
        let (files, lines) = parsed(&format!("enabled = true\n{}", check("a", rest)));
        assert!(files.is_empty(), "{rest}");
        assert_eq!(lines.len(), 1, "{rest}");
        let start = format!("filecheck.toml: check 1: {wanted}");
        assert!(lines[0].starts_with(&start), "{rest}: {}", lines[0]);
    }
    let long = "a".repeat(64);
    for name in [
        long.as_str(),
        "",
        "a\\\\b",
        "c:x",
        "a\\nb",
        "dir/",
        "x\\\"y",
    ] {
        let text = check(name, "hash = \"unknown\"\ncommand = \"x\"");
        let (files, lines) = parsed(&format!("enabled = true\n{text}"));
        assert!(files.is_empty() && lines.len() == 1, "{name}: {lines:?}");
    }
    for off in ["", "enabled = false\nnonsense = 1\n[[check]]\n"] {
        assert_eq!(parsed(off), (Vec::new(), Vec::new()));
    }
    for text in ["enabled = 1", "enabled = true\n[check]\n", "enabled = "] {
        let (files, lines) = parsed(text);
        assert!(files.is_empty() && lines.len() == 1, "{text}: {lines:?}");
    }
}

#[test]
fn placeholders_are_replaced_once_and_a_players_texts_are_harmless() {
    let values = Values {
        file: "../x.dll",
        hash: sent(0x0a0b_0c0d),
        id: 3,
        userid: 7,
        steamid: "STEAM_0:1:2",
        ip: "1.2.3.4",
        name: "a\"; quit //%s\r\n[userid]",
    };
    let line = command_line(
        "say \"[name]\" [userid] [id] [ip] [steamid] [file_name] [file_md5hash] [file_hash] [x] [",
        &values,
    );
    assert_eq!(
        line,
        "say \"a', quit / / s  [userid]\" #7 3 1.2.3.4 STEAM_0:1:2 ../x.dll a0b0c0d d0c0b0a [x] ["
    );
    let long = Values {
        name: &"é".repeat(400),
        ..values
    };
    let line = command_line("say [name]", &long);
    assert!(line.len() <= 254 && line.ends_with('é'), "{}", line.len());
}

#[test]
fn files_join_the_list_and_stop_at_its_limits() {
    let checked = |name: &str| {
        let mut r = entry(name, 1);
        r.flags = RES_CHECKFILE;
        r
    };
    let plain = |name: &str| Resource {
        flags: 0,
        ..entry(name, 2)
    };
    let many = |count: usize, len: usize| -> Vec<File> {
        let file = |i| File {
            name: format!("{i:0len$}"),
            checks: Vec::new(),
        };
        (0..count).map(file).collect()
    };
    let mut resources = vec![checked("orig"), plain("other")];
    let mut lines = Vec::new();
    let (_, added) = add(many(2, 1), &mut resources, &mut lines).expect("added");
    let names: Vec<&str> = resources.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["delta.lst", "orig", "0", "1", "other"]);
    assert_eq!(added, 3);
    let ours: Vec<bool> = resources.iter().map(is_added).collect();
    assert_eq!(ours, [true, false, true, true, false]);
    // The position of a checked resource has 10 bits.
    let mut resources = vec![checked("orig")];
    let (_, added) = add(many(2000, 4), &mut resources, &mut lines).expect("added");
    assert_eq!((added, resources.len()), (1023, 1024));
    // The resource count has 12 bits.
    let mut resources = vec![plain("p"); 4090];
    let (_, added) = add(many(20, 2), &mut resources, &mut lines).expect("added");
    assert_eq!((added, resources.len()), (6, 4096));
    // The message with the list has a limit too.
    let long = "n".repeat(63);
    let mut resources = vec![plain(&long); 850];
    let (checks, _) = add(many(900, 63), &mut resources, &mut lines).expect("added");
    assert!(checks.files.len() < 900);
    let bits: usize = resources
        .iter()
        .map(|r| entry_bits(&r.name, false, r.flags != 0))
        .sum();
    assert!(bits <= LIST_BITS);
    assert_eq!(lines.len(), 3, "{lines:?}");
    let mut full = vec![plain("p"); 4096];
    assert!(add(many(1, 1), &mut full, &mut lines).is_none());
    assert_eq!(full.len(), 4096);
}

#[test]
fn the_examples_of_the_shipped_file_are_right_and_switched_off() {
    let shipped = include_str!("../../../plugins/th/configs/filecheck.toml");
    assert_eq!(parsed(shipped), (Vec::new(), Vec::new()));
    let examples = shipped.split_once("# [[check]]").expect("examples").1;
    let examples = format!("[[check]]{}", examples.replace("\n# ", "\n"));
    let examples = examples.replace("\n#\n", "\n\n");
    let (files, lines) = parsed(&format!("enabled = true\n{examples}"));
    assert_eq!(lines, Vec::<String>::new());
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].checks.len(), 3);
}

#[test]
fn cut_off_and_random_settings_do_no_harm() {
    let text = format!(
        "enabled = true\n{}",
        check(
            "a",
            "hash = \"0123abcd\"\ncommand = \"x [name]\"\nstop = true"
        )
    );
    for end in 0..text.len() {
        parsed(&text[..end]);
    }
    let mut noise = 0x9e37_79b9_7f4a_7c15u64;
    for _ in 0..2000 {
        // lossy: a test changes one byte
        let mut bytes = text.clone().into_bytes();
        for _ in 0..3 {
            noise = noise
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let at = (noise >> 40) as usize % bytes.len();
            bytes[at] = (noise >> 16) as u8;
        }
        // lossy: a test reads the changed text
        parsed(&String::from_utf8_lossy(&bytes));
    }
}
