//! `filecheck.toml`: files of a player's game that the owner wants checked, and what to do
//! with the answer. The files join the map's consistency list, and the client answers them
//! with the first four bytes of each file's MD5. Without the file, or with `enabled = false`,
//! nothing here changes anything.
//!
//! A file that a client does not have gets the answer of the file before it, which is how
//! `missing` is told from a hash. The first file asked is one that every client has.

use std::sync::Arc;

use toml::{Table, Value};

use crate::cvars::Cvars;
use crate::fs::GameFs;
use crate::resources::{ResType, Resource, RESOURCE_MAX_COUNT, RES_CHECKFILE};

pub(crate) const CONFIG: &str = "addons/th/configs/filecheck.toml";
/// The file asked first, which every client has.
const FIRST: &str = "delta.lst";
/// The index of its entry. The entries of the checked files follow it. No other resource has
/// an index this high; on the wire they are all the highest one of 12 bits.
const FIRST_INDEX: usize = RESOURCE_MAX_COUNT - 1;
/// The position of a checked resource has 10 bits.
const MAX_CHECKED: usize = 1024;
const MAX_CHECKS: usize = 2048;
/// `MAX_QPATH` without the zero byte.
const MAX_NAME: usize = 63;
/// The longest command line, its newline included.
const MAX_COMMAND: usize = 255;
/// The bits the resource list may take, with room for what comes before it in its message.
const LIST_BITS: usize = (65_536 - 1024) * 8;

/// What the answer for a file must be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    /// This hash, as the client sends it.
    Hash(u32),
    /// The client does not have the file.
    Missing,
    /// Any hash that no earlier `ignore` of the file names.
    Unknown,
    /// This hash is a good one: `unknown` passes over it.
    Ignore(u32),
}

#[derive(Clone, Debug, PartialEq)]
struct Check {
    rule: Rule,
    command: String,
    stop: bool,
}

/// One file and its checks, in the order of the settings.
#[derive(Clone, Debug, PartialEq)]
struct File {
    name: String,
    checks: Vec<Check>,
}

/// The checks of the running map, for the files that are in its resource list.
#[derive(Debug, Default, PartialEq)]
pub struct MapChecks {
    files: Vec<File>,
}

/// A check that an answer matched: the file and the check.
pub(crate) type Match = (u16, u16);

/// Whether `resource` is one that the file checks added.
pub(crate) fn is_added(resource: &Resource) -> bool {
    resource.index >= FIRST_INDEX
}

/// The file number of a checked resource; None for the first file and for every other one.
fn file_number(resource: &Resource) -> Option<usize> {
    resource.index.checked_sub(FIRST_INDEX + 1)
}

impl MapChecks {
    /// The name of the file that `resource` asks about, for one of the checked files.
    pub(crate) fn name(&self, resource: &Resource) -> Option<&str> {
        Some(&self.files.get(file_number(resource)?)?.name)
    }

    /// The checks that `hash` matches for the file of `resource`, after the answer `before`.
    pub(crate) fn matches(&self, resource: &Resource, hash: u32, before: u32) -> Vec<Match> {
        let Some(number) = file_number(resource) else {
            return Vec::new();
        };
        let Some(file) = self.files.get(number) else {
            return Vec::new();
        };
        let mut good = Vec::new();
        let mut found = Vec::new();
        for (at, check) in file.checks.iter().enumerate() {
            let matched = match check.rule {
                Rule::Missing => hash == before,
                _ if hash == before => false,
                Rule::Hash(wanted) => hash == wanted,
                Rule::Unknown => !good.contains(&hash),
                // Matches whatever the answer is, so that its `stop` counts.
                Rule::Ignore(wanted) => {
                    good.push(wanted);
                    true
                }
            };
            if matched {
                found.push((number as u16, at as u16));
            }
        }
        found
    }

    /// The file's name, the command and `stop` of a match of these checks.
    pub(crate) fn check(&self, (file, check): Match) -> Option<(&str, &str, bool)> {
        let file = self.files.get(usize::from(file))?;
        let check = file.checks.get(usize::from(check))?;
        Some((&file.name, &check.command, check.stop))
    }
}

/// What the placeholders of a command stand for.
pub(crate) struct Values<'a> {
    pub(crate) file: &'a str,
    /// As the client sent it.
    pub(crate) hash: u32,
    pub(crate) id: usize,
    pub(crate) userid: i32,
    pub(crate) steamid: &'a str,
    pub(crate) ip: &'a str,
    pub(crate) name: &'a str,
}

/// A text of a player with nothing that ends a command, a quoted text or a line, or starts a
/// comment.
fn harmless(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let c = match c {
            '"' => '\'',
            ';' => ',',
            '%' => ' ',
            c if c.is_control() => ' ',
            c => c,
        };
        if c == '/' && out.ends_with('/') {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// The command line of a check: each placeholder of `template` is replaced once, so no value
/// is read for placeholders again.
pub(crate) fn command_line(template: &str, values: &Values<'_>) -> String {
    let keys: [(&str, String); 8] = [
        ("[file_name]", values.file.to_owned()),
        ("[file_hash]", format!("{:x}", values.hash)),
        ("[file_md5hash]", format!("{:x}", values.hash.swap_bytes())),
        ("[id]", values.id.to_string()),
        ("[userid]", format!("#{}", values.userid)),
        ("[steamid]", harmless(values.steamid)),
        ("[ip]", harmless(values.ip)),
        ("[name]", harmless(values.name)),
    ];
    let mut out = String::new();
    let mut rest = template;
    while let Some(at) = rest.find('[') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        match keys.iter().find(|(key, _)| rest.starts_with(key)) {
            Some((key, value)) => {
                out.push_str(value);
                rest = &rest[key.len()..];
            }
            None => {
                out.push('[');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    gs_proto::text::cut(&out, MAX_COMMAND - 1).into_owned()
}

fn hash_of(text: &str) -> Option<u32> {
    if !(8..=32).contains(&text.len()) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(u32::from_str_radix(&text[..8], 16).ok()?.swap_bytes())
}

fn good_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len())
        && !name.ends_with('/')
        && !name.contains(|c: char| c.is_control() || "\\:*?\"<>|".contains(c))
}

/// Whether a player's name would be the first word of a command.
fn starts_with_name(command: &str) -> bool {
    command.split([';', '\n']).any(|part| {
        part.trim_start_matches([' ', '\t', '"'])
            .starts_with("[name]")
    })
}

/// One `[[check]]`: the file and the check, or what is wrong with it.
fn read_check(table: &Table) -> Result<(String, Check), String> {
    let (mut name, mut hash, mut command) = (None, None, "");
    let (mut ignore, mut stop) = (false, false);
    for (key, value) in table {
        let wrong = |wanted: &str| format!("{key} must be {wanted}");
        match key.as_str() {
            "file" => {
                let text = value.as_str().filter(|text| good_name(text));
                name =
                    Some(text.ok_or_else(|| {
                        wrong("a path of 1 to 63 bytes without \\ : * ? \" < > |")
                    })?);
            }
            "hash" => hash = Some(value.as_str().ok_or_else(|| wrong("a text in quotes"))?),
            "command" => {
                command = value
                    .as_str()
                    .filter(|text| !text.contains(char::is_control) && !starts_with_name(text))
                    .ok_or_else(|| wrong("one line in quotes that does not start with [name]"))?;
            }
            "ignore" => ignore = value.as_bool().ok_or_else(|| wrong("true or false"))?,
            "stop" => stop = value.as_bool().ok_or_else(|| wrong("true or false"))?,
            _ => return Err(format!("{key} is not a setting")),
        }
    }
    let name = name.ok_or("file is not set")?;
    let hash = hash.ok_or("hash is not set")?;
    let wrong_hash = "hash must be \"missing\", \"unknown\" or 8 to 32 hex digits";
    let rule = match hash {
        h if h.eq_ignore_ascii_case("missing") => Rule::Missing,
        h if h.eq_ignore_ascii_case("unknown") => Rule::Unknown,
        h => Rule::Hash(hash_of(h).ok_or(wrong_hash)?),
    };
    let rule = match (ignore, rule) {
        (false, rule) => rule,
        (true, Rule::Hash(hash)) => Rule::Ignore(hash),
        (true, _) => return Err("ignore needs a hash in hex digits".to_owned()),
    };
    if ignore && !command.is_empty() {
        return Err("command must not be set with ignore".to_owned());
    }
    if !ignore && !stop && command.is_empty() {
        return Err("command is not set".to_owned());
    }
    let check = Check {
        rule,
        command: command.to_owned(),
        stop,
    };
    Ok((name.to_owned(), check))
}

/// The checked files in the text of `filecheck.toml`, none unless it says `enabled`. Each
/// wrong value adds a line to `lines`; a wrong check is left out.
fn parse(text: &str, lines: &mut Vec<String>) -> Vec<File> {
    let table = match text.parse::<Table>() {
        Ok(table) => table,
        Err(error) => {
            let error = error.message().replace('\n', " ");
            lines.push(format!("filecheck.toml: {error}; no file is checked"));
            return Vec::new();
        }
    };
    match table.get("enabled") {
        Some(Value::Boolean(true)) => {}
        Some(Value::Boolean(false)) | None => return Vec::new(),
        Some(_) => {
            lines.push("filecheck.toml: enabled must be true or false".to_owned());
            return Vec::new();
        }
    }
    for key in table.keys().filter(|k| *k != "enabled" && *k != "check") {
        lines.push(format!("filecheck.toml: {key} is not a setting"));
    }
    let checks = match table.get("check") {
        Some(Value::Array(checks)) => checks.as_slice(),
        Some(_) => {
            lines.push("filecheck.toml: check must be written as [[check]]".to_owned());
            &[]
        }
        None => &[],
    };
    if checks.len() > MAX_CHECKS {
        lines.push(format!(
            "filecheck.toml: check: only the first {MAX_CHECKS} are used"
        ));
    }
    let mut files: Vec<File> = Vec::new();
    for (number, value) in checks.iter().take(MAX_CHECKS).enumerate() {
        let read = value
            .as_table()
            .ok_or_else(|| "it must be a table".to_owned())
            .and_then(read_check);
        match read {
            Err(why) => lines.push(format!("filecheck.toml: check {}: {why}", number + 1)),
            // A client's file system may not tell the case of letters apart.
            Ok((name, check)) => match files
                .iter_mut()
                .find(|f| f.name.eq_ignore_ascii_case(&name))
            {
                Some(file) => file.checks.push(check),
                None => files.push(File {
                    name,
                    checks: vec![check],
                }),
            },
        }
    }
    files
}

/// The bits of one entry of the resource list, with its place in the consistency list.
fn entry_bits(name: &str, reserved: bool, checked: bool) -> usize {
    4 + 8 * (name.len() + 1)
        + 12
        + 24
        + 3
        + 1
        + 256 * usize::from(reserved)
        + 12 * usize::from(checked)
}

fn entry(name: &str, index: usize) -> Resource {
    Resource {
        kind: ResType::Decal,
        name: name.to_owned(),
        size: 0,
        flags: RES_CHECKFILE,
        index,
        md5: [0; 16],
        reserved: [0; 32],
    }
}

/// Adds `files` to the resource list, whose checked entries are at the front: the first file
/// goes before them and the others behind. Gives the checks and the number of entries added.
fn add(
    mut files: Vec<File>,
    resources: &mut Vec<Resource>,
    lines: &mut Vec<String>,
) -> Option<(MapChecks, usize)> {
    if files.is_empty() {
        return None;
    }
    let checked = resources
        .iter()
        .filter(|r| r.flags & RES_CHECKFILE != 0)
        .count();
    let mut bits: usize = resources
        .iter()
        .map(|r| {
            let reserved = r.reserved.iter().any(|&b| b != 0);
            entry_bits(&r.name, reserved, r.flags & RES_CHECKFILE != 0)
        })
        .sum();
    bits += entry_bits(FIRST, false, true);
    let mut taken = 0;
    for file in &files {
        let entry_bits = entry_bits(&file.name, false, true);
        // The first file and the files taken so far, and this one.
        if resources.len() + taken + 2 > RESOURCE_MAX_COUNT
            || checked + taken + 2 > MAX_CHECKED
            || bits + entry_bits > LIST_BITS
        {
            break;
        }
        bits += entry_bits;
        taken += 1;
    }
    if taken < files.len() {
        lines.push(format!(
            "filecheck.toml: file: the resources are full; \"{}\" and the files after it are \
             not checked",
            files[taken].name
        ));
        files.truncate(taken);
    }
    if files.is_empty() {
        return None;
    }
    let entries: Vec<Resource> = files
        .iter()
        .enumerate()
        .map(|(number, file)| entry(&file.name, FIRST_INDEX + 1 + number))
        .collect();
    resources.splice(checked..checked, entries);
    resources.insert(0, entry(FIRST, FIRST_INDEX));
    let added = files.len() + 1;
    Some((MapChecks { files }, added))
}

/// Reads `filecheck.toml` for a new map and adds its files to the resource list, whose checked
/// entries are at the front.
pub(crate) fn load(
    files: &GameFs,
    resources: &mut Vec<Resource>,
    cvars: &mut Cvars,
) -> Option<(Arc<MapChecks>, usize)> {
    let mut lines = Vec::new();
    let read = match files.game_path(CONFIG).map(std::fs::read_to_string) {
        Some(Ok(text)) => parse(&text, &mut lines),
        Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => {
            lines.push(format!("{CONFIG}: {error}"));
            Vec::new()
        }
        _ => Vec::new(),
    };
    let added = add(read, resources, &mut lines);
    for line in lines {
        cvars.log_mut().print(&format!("{line}\n"));
    }
    added.map(|(checks, count)| (Arc::new(checks), count))
}

#[cfg(test)]
#[path = "filecheck_tests.rs"]
mod tests;
