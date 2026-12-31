//! Replays recorded two-channel sessions through the netchan and compares each operation's result:
//! return values, packet bytes, payloads, the rate, file names and contents, and every console
//! line, command, cvar change and drop. A third of the sessions has a hostile peer. The sessions
//! are in `testdata/recorded/netchan.bz2`.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use gs_proto::netchan::{Env, Line, NetMessage, Netchan};
use serde_json::Value;

const SESSIONS: usize = 60;

fn unhex(s: &str) -> Vec<u8> {
    let digit = |c: u8| (c as char).to_digit(16).expect("hex") as u8;
    s.as_bytes()
        .chunks(2)
        .map(|pair| digit(pair[0]) << 4 | digit(pair[1]))
        .collect()
}

fn num(v: &Value, key: &str) -> f64 {
    v[key]
        .as_f64()
        .unwrap_or_else(|| panic!("missing number {key}"))
}

/// A double, which the recording writes as a string.
fn double(v: &Value, key: &str) -> f64 {
    let text = v[key].as_str().unwrap_or_else(|| panic!("missing {key}"));
    text.parse().expect("double")
}

fn flag(v: &Value, key: &str) -> bool {
    v[key]
        .as_bool()
        .unwrap_or_else(|| panic!("missing bool {key}"))
}

fn hexs(v: &Value, key: &str) -> Vec<u8> {
    let hex = v[key]
        .as_str()
        .unwrap_or_else(|| panic!("missing string {key}"));
    unhex(hex)
}

fn name(v: &Value) -> String {
    String::from_utf8(hexs(v, "name")).expect("ASCII name")
}

/// `%.9g` of the values that the cvar bounds set.
fn g9(value: f32) -> String {
    let s = format!("{value:.9}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The log as the recording writes it: a byte says what kind of line it is.
fn log_text(lines: &[Line]) -> String {
    lines
        .iter()
        .map(|line| match line {
            Line::Con(s) => format!("{s}\n"),
            Line::Dev(s) => format!("\x01{s}\n"),
            Line::Command(s) => format!("\x02{s}\n"),
            Line::Drop(s) => format!("\x03{s}"),
            Line::SetCvar(name, value) => format!("\x04{name} {}\n", g9(*value)),
        })
        .collect()
}

/// The state of one session: the cvars, both channels and the last received message.
struct Replay<'a> {
    root: &'a Path,
    env: Env,
    sendres: bool,
    chans: [Option<Netchan>; 2],
    msg: NetMessage,
}

impl Replay<'_> {
    fn setup(&self, v: &Value, ch: usize) -> Netchan {
        let mut chan = Netchan::new(self.root.to_path_buf(), num(v, "blocksize") as usize);
        chan.env = self.env;
        chan.rate = double(v, "rate");
        chan.addr = format!("10.0.0.{}:27005", ch + 1).parse().expect("address");
        chan.name = format!("player{ch}");
        chan.sendres = self.sendres;
        chan
    }

    fn cvars(&mut self, v: &Value) {
        let cvar = |name: &str| num(v, name) as f32;
        self.sendres = num(v, "sendres") != 0.0;
        self.env = Env {
            dedicated: flag(v, "dedicated"),
            net_showpackets: cvar("net_showpackets"),
            net_showdrop: cvar("net_showdrop"),
            sv_filetransfercompression: cvar("sv_filetransfercompression"),
            sv_filetransfermaxsize: cvar("sv_filetransfermaxsize"),
            decompression: cvar("sv_net_incoming_decompression"),
            decompression_max_ratio: cvar("sv_net_incoming_decompression_max_ratio"),
            decompression_max_size: cvar("sv_net_incoming_decompression_max_size"),
            decompression_min_failures: cvar("sv_net_incoming_decompression_min_failures"),
            decompression_max_failures: cvar("sv_net_incoming_decompression_max_failures"),
            decompression_min_failuretime: cvar("sv_net_incoming_decompression_min_failuretime"),
            decompression_punish: cvar("sv_net_incoming_decompression_punish"),
            ..Env::default()
        };
    }

    /// Runs one operation and compares it.
    fn op(&mut self, v: &Value, ctx: &str) {
        let op = v["op"].as_str().expect("op");
        let ch = num(v, "ch") as usize;
        if op == "cvars" {
            return self.cvars(v);
        }
        if op == "remove" {
            return fs::remove_file(self.root.join(name(v))).expect("remove");
        }
        if op == "setup" {
            self.chans[ch] = Some(self.setup(v, ch));
        }
        let chan = self.chans[ch].as_mut().expect("setup comes first");
        // The cvars belong to the server, so a bound that one channel set holds for both.
        chan.env = Env {
            realtime: double(v, "t"),
            time: double(v, "t"),
            ..self.env
        };
        let ret = || flag(v, "ret");
        match op {
            "setup" => {}
            "write" => chan.write(&hexs(v, "data")),
            "frags" => chan.create_fragments(&hexs(v, "data")),
            "file_buf" => {
                let got = chan.create_file_fragments_from_buffer(&name(v), &hexs(v, "data"));
                assert_eq!(got, ret(), "{ctx}: ret");
            }
            "file" => {
                let path = self.root.join(name(v));
                fs::write(&path, hexs(v, "data")).expect("write");
                let time = UNIX_EPOCH + Duration::from_secs(num(v, "mtime") as u64);
                let file = File::options().write(true).open(&path).expect("open");
                file.set_modified(time).expect("mtime");
                assert_eq!(chan.create_file_fragments(&name(v)), ret(), "{ctx}: ret");
            }
            "frag_send" => chan.frag_send(),
            "clear" => chan.clear(),
            "transmit" => {
                assert_eq!(chan.can_packet(), flag(v, "can"), "{ctx}: can");
                let packet = chan.transmit(&hexs(v, "data")).unwrap_or_default();
                assert_eq!(packet, hexs(v, "packet"), "{ctx}: packet");
                assert_eq!(chan.cleartime, double(v, "cleartime"), "{ctx}: cleartime");
            }
            "deliver" => {
                self.msg = NetMessage::new(hexs(v, "packet"));
                let got = chan.process(&mut self.msg);
                assert_eq!(got, ret(), "{ctx}: ret");
                assert_eq!(self.msg.data, hexs(v, "msg"), "{ctx}: msg");
                if got {
                    assert_eq!(self.msg.readcount, num(v, "at") as usize, "{ctx}: at");
                    assert_eq!(chan.net_drop(), num(v, "drop") as i32, "{ctx}: drop");
                }
            }
            "ready" => assert_eq!(chan.incoming_ready(), ret(), "{ctx}: ret"),
            "copy_normal" => {
                let got = chan.copy_normal_fragments(&mut self.msg);
                assert_eq!(got, ret(), "{ctx}: ret");
                assert_eq!(self.msg.data, hexs(v, "msg"), "{ctx}: msg");
            }
            "copy_file" => {
                let got = chan.copy_file_fragments(&mut self.msg);
                assert_eq!(got, ret(), "{ctx}: ret");
                assert_eq!(chan.incoming_filename, name(v), "{ctx}: name");
                let temp = chan.tempbuffer.as_deref().unwrap_or_default();
                assert_eq!(temp, hexs(v, "temp"), "{ctx}: temp");
                if v.get("written").is_some() {
                    let got = fs::read(self.root.join(name(v))).expect("written file");
                    assert_eq!(got, hexs(v, "written"), "{ctx}: written");
                }
            }
            other => panic!("unknown op {other}"),
        }
        let got = log_text(&std::mem::take(&mut chan.log));
        let want = String::from_utf8(hexs(v, "log")).expect("ASCII log");
        assert_eq!(got, want, "{ctx}: log");
        self.env = chan.env;
    }
}

#[test]
fn netchan_sessions_match_the_engine() {
    let root = std::env::temp_dir().join(format!("netchan-the recording-{}", std::process::id()));
    fs::create_dir_all(&root).expect("scratch dir");
    // A file that an upload must not replace.
    fs::write(root.join("have.txt"), "mine").expect("have.txt");
    let mut replay = Replay {
        root: &root,
        env: Env::default(),
        sendres: false,
        chans: [None, None],
        msg: NetMessage::default(),
    };

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let text = recorded::recorded("netchan");
    for (n, line) in text.lines().enumerate() {
        let v: Value = serde_json::from_str(line).expect("json line");
        let op = v["op"].as_str().expect("op");
        let ctx = format!("line {} s={} op={op} ch={}", n + 1, v["s"], v["ch"]);
        replay.op(&v, &ctx);
        let good = v.get("ret").is_none_or(|ret| ret == true);
        *counts.entry(format!("{op} {good}")).or_default() += 1;
    }
    assert_eq!(
        fs::read(root.join("have.txt")).expect("have.txt"),
        b"mine",
        "an upload replaced a file"
    );
    fs::remove_dir_all(&root).expect("remove the scratch dir");

    // Guard against sessions that stopped covering something.
    let count = |key: &str| counts.get(key).copied().unwrap_or(0);
    assert_eq!(count("cvars true"), SESSIONS);
    for key in [
        "deliver true",
        "deliver false",
        "copy_normal true",
        "copy_normal false",
        "copy_file true",
        "copy_file false",
        "file_buf true",
        "file true",
        "file false",
        "clear true",
        "remove true",
    ] {
        assert!(count(key) >= 10, "{key}: {counts:?}");
    }
}
