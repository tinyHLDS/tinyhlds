//! Differential test of the .hpk files and the logo checks against recorded
//! answers of the original engine. Each line of the recording is one call:
//! the arguments, the printed text, the answer, and every file that is there after it. The same
//! calls run here in a folder of their own.
//!
//! In half of the sessions the files are damaged between the calls.

#[path = "../../gs-bsp/tests/common/mod.rs"]
mod common;

use std::collections::BTreeMap;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::hex_bytes;
use gs_engine::cmd::{Console, Env};
use gs_engine::custom::{create_customization, sizeof_resource_list, Customization, FROM_HPAK};
use gs_engine::cvars::Cvars;
use gs_engine::fs::GameFs;
use gs_engine::hashpak::{self, PakResource};
use gs_engine::server_log::LogSetup;
use gs_hooks::surface::CvarRef;
use gs_proto::md5::md5;
use serde_json::{json, Value};

const SESSIONS: u32 = 100;
/// The bytes of a resource_t in front of its padding and its list pointers.
const FIELDS_LEN: usize = 126;
const MAX_FILE_SIZE: usize = 0x20000;

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn text(v: &Value) -> &str {
    v.as_str().expect("a string")
}

fn number(v: &Value) -> i32 {
    v.as_i64().expect("a number") as i32
}

fn resource(v: &Value) -> PakResource {
    let bytes: [u8; PakResource::LEN] = hex_bytes(text(v)).try_into().expect("a resource_t");
    PakResource::from_bytes(&bytes)
}

/// The bytes of an `add`, as the driver makes them.
fn lump(seed: u32) -> Vec<u8> {
    let mut x = seed;
    let next = |_| {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (x >> 24) as u8
    };
    (0..MAX_FILE_SIZE).map(next).collect()
}

/// The file that `name` opens: any letter case, as the engine's file system.
fn path_of(fs: &GameFs, name: &str) -> PathBuf {
    fs.own_file(name).expect("the file to damage")
}

/// One session: the folder, and a server's cvars with the queue in them.
struct Session {
    dir: PathBuf,
    fs: GameFs,
    cvars: Cvars,
    list: Vec<Customization>,
}

impl Session {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("tinyhlds-hashpak-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).expect("the test folder");
        let mut cvars = Cvars::engine();
        cvars.log_mut().setup(LogSetup {
            game_dir: dir.clone(),
            game: "cstrike".into(),
            version: String::new(),
            max_clients: 32,
            con: Arc::new(|_, _| {}),
        });
        let mut session = Self {
            fs: GameFs::new(vec![dir.clone()]),
            dir,
            cvars,
            list: Vec::new(),
        };
        // The log goes to the console, where `printed` finds it.
        session.command("developer 1; mp_logfile 0; mp_logecho 1; log on");
        session
    }

    fn command(&mut self, line: &str) -> String {
        let mut out = String::new();
        let mut console = Console::new();
        let mut env = Env {
            cvars: &mut self.cvars,
            files: Some(&self.fs),
            out: &mut out,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        console.add_text(&mut env, line.as_bytes());
        console.add_text(&mut env, b"\n");
        console.execute(&mut env);
        out
    }

    /// Runs `f` and returns what it printed. A line of the server log starts with \x01 in place
    /// of its date, as in the driver.
    fn printed<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> (String, R) {
        let mut out = String::new();
        let nested = self.cvars.log_mut().begin_redirect(&mut out);
        let result = f(self);
        self.cvars.log_mut().end_redirect(&mut out, nested);
        (out, result)
    }

    /// Runs the call of a line. Returns its text and its answer, with the fields of the driver.
    fn call(&mut self, v: &Value) -> (String, Value) {
        let name = v["name"].as_str().unwrap_or_default();
        match text(&v["op"]) {
            "add" | "add_file" => {
                let (data, queue) = match v.get("seed") {
                    Some(seed) => (lump(seed.as_u64().expect("seed") as u32), &v["queue"]),
                    None => (hex_bytes(text(&v["data"])), &v["queued"]),
                };
                let (res, queue) = (resource(&v["res"]), number(queue) != 0);
                let (out, ()) = self.printed(|s| {
                    hashpak::add_lump(&mut s.cvars, &s.fs, queue, name, &res, &data);
                });
                (out, json!({}))
            }
            "flush" => {
                let (out, ()) = self.printed(|s| hashpak::flush(&mut s.cvars, &s.fs));
                (out, json!({}))
            }
            "remove" => {
                let res = resource(&v["res"]);
                let (out, ()) =
                    self.printed(|s| hashpak::remove_lump(&mut s.cvars, &s.fs, name, &res));
                (out, json!({}))
            }
            "index" | "hash" => {
                let (out, found) = self.printed(|s| match v.get("n") {
                    Some(n) => hashpak::resource_for_index(&mut s.cvars, &s.fs, name, number(n)),
                    None => {
                        let md5 = resource(&v["res"]).md5;
                        hashpak::resource_for_hash(&mut s.cvars, &s.fs, name, &md5)
                    }
                });
                let bytes = found
                    .as_ref()
                    .map_or([0; PakResource::LEN], |r| r.to_bytes());
                let ret = i32::from(found.is_some());
                (out, json!({ "ret": ret, "out": hex(&bytes) }))
            }
            "get" => {
                let md5_of = resource(&v["res"]).md5;
                let (out, found) =
                    self.printed(|s| hashpak::data(&mut s.cvars, &s.fs, name, &md5_of));
                let data = found.as_deref().unwrap_or_default();
                let ret = i32::from(found.is_some());
                let (size, sum) = (data.len(), hex(&md5(data)));
                (out, json!({ "ret": ret, "size": size, "data": sum }))
            }
            "size" => {
                let max = CvarRef::Name("hpk_maxsize");
                let _ = self.cvars.set_string(max, text(&v["max"]));
                let (mut out, ()) =
                    self.printed(|s| hashpak::check_size(&mut s.cvars, &s.fs, name));
                // The driver writes down each Cvar_DirectSet.
                if self.cvars.string(CvarRef::Name("hpk_maxsize")) != text(&v["max"]) {
                    out += &format!("\x02{}", self.cvars.string(CvarRef::Name("hpk_maxsize")));
                }
                (out, json!({}))
            }
            "check" => {
                let (out, ()) =
                    self.printed(|s| hashpak::check_integrity(&mut s.cvars, &s.fs, name));
                (out, json!({}))
            }
            "cmd" => {
                let mut line = format!("{} \"{name}\"", text(&v["cmd"]));
                for arg in v["args"].as_array().expect("args") {
                    line += &format!(" \"{}\"", text(arg));
                }
                (self.command(&line), json!({}))
            }
            "custom" => self.custom(v),
            "sizes" => {
                let list: Vec<PakResource> = v["list"]
                    .as_array()
                    .expect("list")
                    .iter()
                    .map(|r| PakResource {
                        kind: number(&r[0]),
                        index: number(&r[1]),
                        download_size: number(&r[2]),
                        ..PakResource::from_bytes(&[0; PakResource::LEN])
                    })
                    .collect();
                let (ret, info) = sizeof_resource_list(&list);
                (String::new(), json!({ "ret": ret, "info": info }))
            }
            // What the driver does to the files itself.
            "write" => {
                let data = hex_bytes(text(&v["data"]));
                if !data.is_empty() {
                    std::fs::write(self.dir.join(name), data).expect("write");
                }
                (String::new(), json!({}))
            }
            "poke" => {
                let path = path_of(&self.fs, name);
                let (at, data) = (number(&v["at"]) as u64, hex_bytes(text(&v["data"])));
                // The driver is a 32-bit program, which can not write past this.
                if at + data.len() as u64 <= i32::MAX as u64 {
                    let file = std::fs::OpenOptions::new().write(true).open(path);
                    file.and_then(|f| f.write_all_at(&data, at)).expect("poke");
                }
                (String::new(), json!({}))
            }
            "cut" => {
                let path = path_of(&self.fs, name);
                let file = std::fs::OpenOptions::new().write(true).open(path);
                let len = number(&v["n"]) as u64;
                file.and_then(|f| f.set_len(len)).expect("cut");
                (String::new(), json!({}))
            }
            op => panic!("an unknown call: {op}"),
        }
    }

    /// The pInfo of a customization is not kept, so `info` is not looked at.
    fn custom(&mut self, v: &Value) -> (String, Value) {
        let large = number(&v["large"]).to_string();
        let cvar = CvarRef::Name("sv_tinyhlds_allow_large_sprays");
        let _ = self.cvars.set_string(cvar, &large);
        let res = resource(&v["res"]);
        let (player, flags) = (number(&v["player"]) as u8, number(&v["flags"]) as u8);
        let before = self.list.len();
        let (out, added) = self.printed(|s| {
            create_customization(&mut s.cvars, &s.fs, &mut s.list, &res, player, flags)
        });
        assert_eq!(self.list.len(), before + usize::from(added));
        if !added {
            return (out, json!({ "ret": 0 }));
        }
        let c = &self.list[0];
        if flags & FROM_HPAK != 0 {
            assert!(c.buffer.is_some());
        }
        let lumps = if c.translated { c.user_data2 } else { -1 };
        let fields = json!({
            "ret": 1,
            "lumps": lumps,
            "owner": c.resource.playernum,
            "buffer": i32::from(c.buffer.is_some()),
            "translated": i32::from(c.translated),
            "data1": c.user_data1,
            "data2": c.user_data2,
        });
        (out, fields)
    }

    fn files(&self) -> BTreeMap<String, (usize, String)> {
        fn walk(dir: &Path, prefix: &str, files: &mut BTreeMap<String, (usize, String)>) {
            for entry in std::fs::read_dir(dir).expect("the folder") {
                let path = entry.expect("an entry").path();
                let name = path.file_name().expect("a name").to_string_lossy();
                let name = format!("{prefix}{name}");
                if path.is_dir() {
                    walk(&path, &format!("{name}/"), files);
                } else {
                    let data = std::fs::read(&path).expect("read");
                    files.insert(name, (data.len(), hex(&md5(&data))));
                }
            }
        }
        let mut files = BTreeMap::new();
        walk(&self.dir, "", &mut files);
        files
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The text of a call with the date of each log line as \x01.
fn without_dates(out: &str) -> String {
    let date = "L 03/07/2026 - 09:05:02: ".len();
    out.split_inclusive('\n')
        .map(|line| match line.strip_prefix("L ") {
            Some(_) if line.len() > date && line.is_char_boundary(date) => {
                format!("\x01{}", &line[date..])
            }
            _ => line.to_owned(),
        })
        .collect()
}

#[test]
fn files_text_and_answers_match_the_original() {
    let stdout = recorded::recorded("hashpak");
    let mut lines = stdout.lines();
    let layout: Value = serde_json::from_str(lines.next().expect("layout")).expect("json");
    assert_eq!(layout["resource"], PakResource::LEN);

    let (mut session, mut sessions) = (None, 0);
    let mut calls: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    let mut messages = String::new();
    for line in lines {
        let v: Value = serde_json::from_str(line).expect("json");
        let at = || &line[..line.len().min(400)];
        if v["op"] == "start" {
            // The old one takes its folder with it, so it goes first.
            drop(session.take());
            session = Some(Session::new());
            sessions += 1;
            continue;
        }
        let session = session.as_mut().expect("a session");
        let (out, answer) = session.call(&v);
        let out = without_dates(&out);
        // Tinyhlds prints a byte that is not UTF-8 as U+FFFD.
        let want = hex_bytes(text(&v["log"]));
        let want = String::from_utf8_lossy(&want);
        assert_eq!(out, want, "{}", at());
        messages += &want;
        for (key, got) in answer.as_object().expect("fields") {
            if key == "out" {
                // Without the two list pointers: the original gives those of a damaged file.
                let fields = ..2 * FIELDS_LEN;
                assert_eq!(text(got)[fields], text(&v[key])[fields], "{}", at());
                continue;
            }
            assert_eq!(got, &v[key], "{key} of {}", at());
        }
        let want: BTreeMap<String, (usize, String)> = v["files"]
            .as_array()
            .expect("files")
            .iter()
            .map(|f| {
                (
                    text(&f[0]).to_owned(),
                    (number(&f[1]) as usize, text(&f[2]).to_owned()),
                )
            })
            .collect();
        assert_eq!(session.files(), want, "{}", at());

        let op = v.get("cmd").unwrap_or(&v["op"]);
        let count = calls.entry(text(op).to_owned()).or_default();
        count.0 += 1;
        count.1 += u32::from(v["ret"].as_i64().unwrap_or(1) != 0);
    }

    // The generator must reach each path, or the match above proves little.
    assert_eq!(sessions, SESSIONS, "session count");
    for op in [
        "add",
        "add_file",
        "flush",
        "remove",
        "index",
        "hash",
        "get",
        "size",
        "check",
        "custom",
        "sizes",
        "hpklist",
        "hpkremove",
        "hpkval",
        "hpkextract",
        "poke",
        "cut",
    ] {
        let (all, good) = calls.get(op).copied().unwrap_or_default();
        assert!(all >= 20 && good > 5, "{op}: {good} of {all} calls worked");
    }
    for part in [
        "HPAK_AddLump called with bogus lump, size:",
        "HPAK_AddLump called with bogus lump, md5 mismatch",
        "Invalid .hpk version in HPAK_AddLump",
        "ERROR: .hpk had bogus # of directory entries",
        "Creating HPAK",
        "check access rights",
        "Removing final lump from HPAK",
        "ERROR: HPAK doesn't contain specified lump",
        " from HPAK ",
        "ERROR: HPAK version outdated",
        "is not an HPAK file",
        "HPAK_List:  version mismatch",
        "is not a PAK file, deleting",
        ", deleting\nUnable to MD5 hash data lump",
        "Mismatched data in HPAK file",
        "ERROR: HPAK bogus directory entry request",
        "hpk_maxsize < 0",
        "\x01Server: Size of",
        " OK\n",
        " MISMATCHED\n",
        "Unable to MD5 hash data, size invalid",
        "Extracting all lumps",
        "Unable to extract data, size invalid",
        "Custom file doesn't have WAD3 id",
        "Custom file has wrong number of lumps",
        "Custom file has bogus infotableofs ( ",
        "Custom file has mismatched lump size",
        "Custom file has bogus lump size",
        "Custom file has bogus lump offset",
        "Custom file has bogus lump 0",
        "Bad cached wad tex size",
        "Bad cached wad size",
        "Bad cached wad palette size",
        "Bad cached wad tempdecal.wad",
    ] {
        assert!(messages.contains(part), "no call printed {part:?}");
    }
}
