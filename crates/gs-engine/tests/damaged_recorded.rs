//! Damaged models, WADs, lines, delta.lst files and deltas against recorded answers
//! of the original readers. The inputs are the committed corpus of fuzz/, each also with random
//! damage.
//!
//! Where the original reads memory that is not its own, or stops the server, tinyhlds may answer
//! what it wants, but it must come back. Everywhere else it must give the same answer.
//!
//! `DAMAGED_SEEDS` (a number of other random damages) and `DAMAGED_COPIES` make a longer run.

use std::path::{Path, PathBuf};

use gs_engine::cmd::Args;
use gs_engine::{decals, frames};
use gs_proto::bits::{BitReader, SizeBuf, PAD};
use gs_proto::delta::{lst, parse_delta};
use gs_proto::delta::{
    DT_ANGLE, DT_BYTE, DT_FLOAT, DT_INTEGER, DT_SHORT, DT_SIGNED, DT_TIMEWINDOW_BIG,
};
use gs_studio::Model;
use recorded::repo_root;
use serde_json::Value;

/// How many damaged copies of an input are tried.
const COPIES: usize = 60;
/// The tables in the order of the driver.
const TABLES: [&str; 7] = [
    "clientdata_t",
    "entity_state_t",
    "entity_state_player_t",
    "custom_entity_state_t",
    "usercmd_t",
    "weapon_data_t",
    "event_t",
];

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    let byte = |i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex digits");
    (0..s.len()).step_by(2).map(byte).collect()
}

/// xorshift64*
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % n.max(1)
    }

    /// One to three times: another byte, another number, a shorter end, or a part again.
    fn damage(&mut self, data: &mut Vec<u8>) {
        for _ in 0..=self.below(3) {
            let at = self.below(data.len());
            match self.below(6) {
                _ if data.is_empty() => return,
                0 | 1 => data[at] = self.below(256) as u8,
                2 | 3 => {
                    let near = [-1, 0, 1, 2, 5, 33, 64, 255, 256, 0x7fff_ffff, i32::MIN];
                    let number = near[self.below(near.len())].to_le_bytes();
                    let at = at & !3;
                    let len = number.len().min(data.len() - at);
                    data[at..at + len].copy_from_slice(&number[..len]);
                }
                4 => data.truncate(at + 1),
                _ => {
                    let end = at + self.below((data.len() - at).min(40));
                    let part = data[at..=end].to_vec();
                    let to = self.below(data.len());
                    data.splice(to..to, part);
                }
            }
        }
    }

    /// One or two changes that mostly leave a delta.lst readable: another digit, a comment, a line
    /// two times or not at all. One copy of eight gets the other damage, where most files end in
    /// an error and say nothing about the fields.
    fn damage_text(&mut self, data: &mut Vec<u8>) {
        if self.below(8) == 0 {
            return self.damage(data);
        }
        for _ in 0..=self.below(2) {
            let wanted: fn(&u8) -> bool = match self.below(4) {
                0 | 1 => u8::is_ascii_digit,
                2 => u8::is_ascii_whitespace,
                _ => |&b| b == b'\n',
            };
            let places: Vec<usize> = (0..data.len()).filter(|&i| wanted(&data[i])).collect();
            let Some(&at) = places.get(self.below(places.len())) else {
                continue;
            };
            if data[at].is_ascii_digit() {
                data[at] = b'0' + self.below(10) as u8;
            } else if data[at] != b'\n' {
                data.splice(at..at, *b" // 1 }\n");
            } else {
                let line = at + 1
                    ..=data[at + 1..]
                        .iter()
                        .position(|&b| b == b'\n')
                        .map_or(at, |n| at + 1 + n);
                let again = data[line.clone()].to_vec();
                let copies = again.repeat(2 * self.below(2));
                data.splice(line, copies);
            }
        }
    }
}

/// Whether the original took a number of bits that it cannot write, where tinyhlds refuses the
/// file: the one known difference. For a signed field of 0 bits MSG_WriteSBits moves the write
/// position back, and MSG_WriteBitAngle stops the server from 23 bits on. `answer` is what the
/// driver says of a delta.lst.
fn cannot_write(answer: &str) -> bool {
    let words: Vec<&str> = answer.split(' ').collect();
    let number = |word: &str| word.parse::<i64>().expect("a number");
    words[2..].as_chunks::<6>().0.iter().any(|field| {
        let (kind, bits) = (number(field[0]) as u32, number(field[3]));
        let signed = i64::from(kind & DT_SIGNED != 0);
        let fine = match kind & !DT_SIGNED {
            DT_BYTE | DT_SHORT | DT_FLOAT | DT_INTEGER => signed..=32 + signed,
            DT_ANGLE => 0..=22,
            DT_TIMEWINDOW_BIG => 1..=33,
            _ => return false,
        };
        !fine.contains(&bits)
    })
}

/// The answer of tinyhlds, in the words of the driver. `None` when it refuses.
fn port(kind: char, data: &[u8], delta_lst: &str, size: usize) -> Option<String> {
    let table = TABLES[usize::from(*data.first().unwrap_or(&0)) % TABLES.len()];
    let rest = data.get(1..).unwrap_or_default();
    match kind {
        'b' => {
            let (mins, maxs) = Model::file_bounds(data).ok()?;
            let bytes: Vec<u8> = [mins, maxs]
                .concat()
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            Some(hex(&bytes) + " ")
        }
        'v' => Some(frames::frame_count(data).to_string()),
        'w' => {
            let lumps = decals::read_wad3(data).ok()?;
            let lump = |d: &decals::Decal| {
                let name: Vec<u8> = d.name.chars().map(|c| c as u8).collect();
                format!("{}:{} ", d.size, hex(&name))
            };
            Some(lumps.iter().map(lump).collect())
        }
        't' => {
            let mut args = Args::default();
            args.tokenize(data);
            let words: String = (0..args.argc()).map(|i| hex(args.argv(i)) + " ").collect();
            Some(format!("{} {words}{} ", args.argc(), hex(args.args())))
        }
        'd' => {
            let table = lst::load(&String::from_utf8_lossy(rest), table).ok()?;
            let mut out = format!(
                "{} {} ",
                table.fields().len(),
                hex(table.encoder.as_bytes())
            );
            for f in table.fields() {
                let scale = [f.premultiply.to_le_bytes(), f.postmultiply.to_le_bytes()].concat();
                let (kind, bits) = (f.field_type, f.significant_bits);
                out += &format!("{kind} {} {} {bits} ", f.offset, f.size);
                out += &format!("{} {} ", hex(f.name.as_bytes()), hex(&scale));
            }
            Some(out)
        }
        _ => {
            let table = lst::load(delta_lst, table).expect("the committed delta.lst");
            let sb = SizeBuf::new([rest, &[0; PAD]].concat(), rest.len(), rest.len(), 0);
            let (from, mut to) = (vec![0; size], vec![0; size]);
            let mut r = BitReader::start(&sb, 0);
            let bits = parse_delta(&from, &mut to, &table, 10.0, &mut r).ok()?;
            Some(if r.bad_read() {
                "bad".into()
            } else {
                format!("{bits} {} ", hex(&to))
            })
        }
    }
}

/// The number in an environment variable.
fn number(variable: &str, usual: usize) -> usize {
    std::env::var(variable).map_or(usual, |n| n.parse().expect("a number"))
}

#[test]
fn damaged_input_gives_the_answer_of_the_original_or_is_refused() {
    let corpus = match std::env::var_os("FUZZ_CORPUS") {
        Some(folder) => PathBuf::from(folder),
        None => repo_root().join("fuzz/corpus"),
    };
    for seed in 1..=number("DAMAGED_SEEDS", 1) as u64 {
        compare(&corpus, seed.wrapping_mul(0x1234_5678_9abc_def1));
    }
}

fn compare(corpus: &Path, seed: u64) {
    let mut random = Random(seed);
    let copies = number("DAMAGED_COPIES", COPIES);
    let mut cases: Vec<(char, Vec<u8>)> = Vec::new();
    for (folder, kinds) in [
        ("mdl", "bv"),
        ("wad", "w"),
        ("rcon", "t"),
        ("connect", "t"),
        ("query", "t"),
        ("delta_lst", "d"),
        ("delta", "p"),
    ] {
        let files = std::fs::read_dir(corpus.join(folder)).expect("a corpus folder");
        let mut paths: Vec<_> = files.map(|f| f.expect("a file").path()).collect();
        paths.sort();
        for path in paths {
            let whole = std::fs::read(path).expect("an input");
            // Every table reads a delta.lst.
            let firsts = if folder == "delta_lst" {
                0..TABLES.len() as u8
            } else {
                0..1
            };
            for (first, kind) in firsts.flat_map(|f| kinds.chars().map(move |k| (f, k))) {
                for copy in 0..copies {
                    let mut data = whole.clone();
                    if copy > 0 && kind == 'd' {
                        random.damage_text(&mut data);
                    } else if copy > 0 {
                        random.damage(&mut data);
                    }
                    if kind == 'd' {
                        data.insert(0, first);
                    }
                    cases.push((kind, data));
                }
            }
        }
    }

    let dir = std::env::temp_dir().join(format!("tinyhlds-damaged-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the test folder");
    let record = |(kind, data): &(char, Vec<u8>)| {
        [&[*kind as u8][..], &(data.len() as i32).to_le_bytes(), data].concat()
    };
    let bytes: Vec<u8> = cases.iter().flat_map(record).collect();
    std::fs::write(dir.join("cases"), bytes).expect("the cases");
    let lst_path = repo_root().join("testdata/delta.lst");
    let text = recorded::recorded("damaged");
    assert_eq!(text.lines().count(), cases.len());

    let delta_lst = std::fs::read_to_string(lst_path).expect("the committed delta.lst");
    let mut wrong = Vec::new();
    let mut counts = std::collections::BTreeMap::new();
    for (i, (line, (kind, data))) in text.lines().zip(&cases).enumerate() {
        let want: Value = serde_json::from_str(line).expect("a JSON line");
        let end = want["end"].as_str().expect("an end");
        let answer = want["out"].as_str();
        // The answer of a delta ends with the bytes of the struct.
        let bytes = answer.and_then(|a| a.split(' ').nth(1));
        let got = port(*kind, data, &delta_lst, bytes.map_or(512, |b| b.len() / 2));
        // Tinyhlds keeps the name of an encoder as text, and looks it up there.
        let named = answer.filter(|_| *kind == 'd').map(|a| {
            let mut parts: Vec<String> = a.split(' ').map(str::to_owned).collect();
            parts[1] = hex(String::from_utf8_lossy(&unhex(&parts[1])).as_bytes());
            parts.join(" ")
        });
        let answer = named.as_deref().or(answer);
        let gap = *kind == 'd' && got.is_none() && answer.is_some_and(cannot_write);
        let end = if gap { "gap" } else { end };
        *counts.entry((*kind, end.to_owned())).or_insert(0) += 1;
        if end == "ok" && got.as_deref() != answer {
            wrong.push(format!(
                "case {i} {kind} {}\n  original {answer:?}\n  port     {got:?}",
                hex(data)
            ));
        }
    }
    println!("{seed:#x}: {counts:?}");
    assert!(
        wrong.is_empty(),
        "seed {seed:#x}: {} wrong\n{}",
        wrong.len(),
        wrong[..wrong.len().min(12)].join("\n")
    );
    // The shares of the inputs that the original answers, so that the test has much to compare.
    for (kind, least) in [
        ('b', 40),
        ('v', 70),
        ('w', 45),
        ('t', 95),
        ('d', 50),
        ('p', 95),
    ] {
        let all = cases.iter().filter(|(k, _)| *k == kind).count();
        let taken = counts.get(&(kind, "ok".to_owned())).copied().unwrap_or(0);
        assert!(
            taken * 100 >= all * least,
            "{kind}: the original answers only {taken} of {all} inputs"
        );
    }
}
