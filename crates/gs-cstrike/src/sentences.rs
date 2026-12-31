//! The `sound/sentences.txt` name and group table used by ambient and lock sounds.

use gs_hooks::surface::{AlertType, EngineApi};
use gs_proto::text::Text as _;

use crate::consts::CHAN_VOICE;

/// MAX_SENTENCE_NAME: names and group names keep 15 bytes.
const MAX_SENTENCE_NAME: usize = 16;
/// MAX_SENTENCE_VOXFILE.
const MAX_SENTENCE_VOXFILE: usize = 1536;
/// MAX_SENTENCE_GROUPS.
const MAX_SENTENCE_GROUPS: usize = 200;
/// MAX_SENTENCE_LRU.
const MAX_SENTENCE_LRU: i32 = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Group {
    name: String,
    count: i32,
    /// rgblru: the shuffled sentence numbers not yet picked, 0xFF once picked.
    lru: [u8; MAX_SENTENCE_LRU as usize],
}

/// The first `MAX_SENTENCE_NAME - 1` bytes of `s`, as Q_strlcpy into a `char[16]` keeps.
fn truncated(s: &str) -> std::borrow::Cow<'_, str> {
    gs_proto::text::cut(s, MAX_SENTENCE_NAME - 1)
}

fn init_lru(eng: &mut dyn EngineApi, lru: &mut [u8; MAX_SENTENCE_LRU as usize], count: i32) {
    let count = count.min(MAX_SENTENCE_LRU);
    for (i, slot) in lru.iter_mut().enumerate().take(count as usize) {
        *slot = i as u8;
    }
    for _ in 0..count * 4 {
        let j = eng.random_long(0, count - 1) as usize;
        let k = eng.random_long(0, count - 1) as usize;
        lru.swap(j, k);
    }
}

/// The `gszallsentencenames` and `rgsentenceg` tables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SentenceTable {
    initialized: bool,
    names: Vec<String>,
    groups: Vec<Group>,
}

/// An ALERT about the sentences.
fn alert(eng: &mut dyn EngineApi, kind: AlertType, text: &str) {
    eng.alert_message(kind, &text.raw());
}

pub(crate) fn init(table: &mut SentenceTable, eng: &mut dyn EngineApi) {
    if table.initialized {
        return;
    }
    let Some(file) = eng.load_file("sound/sentences.txt") else {
        return;
    };
    let text = gs_proto::text::decode(&file);
    let mut previous = "";
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        let name = line
            .trim_start_matches(' ')
            .split_once(' ')
            .map(|(name, _)| name);
        let Some(name) =
            name.filter(|name| name.raw().first().is_some_and(u8::is_ascii_alphabetic))
        else {
            continue;
        };
        if table.names.len() > MAX_SENTENCE_VOXFILE {
            let text = "Too many sentences in sentences.txt!\n";
            alert(eng, AlertType::Error, text);
            break;
        }
        if name.raw().len() >= MAX_SENTENCE_NAME {
            let most = MAX_SENTENCE_NAME - 1;
            let text = format!("Sentence {name} longer than {most} letters\n");
            alert(eng, AlertType::Warning, &text);
        }
        table.names.push(truncated(name).into_owned());
        // A group is a name with a number after at least two other characters.
        let group = name.trim_end_matches(|c: char| c.is_ascii_digit());
        if group.len() == name.len() || group.len() < 2 {
            continue;
        }
        if group != previous {
            if table.groups.len() >= MAX_SENTENCE_GROUPS {
                let text = "Too many sentence groups in sentences.txt!\n";
                alert(eng, AlertType::Error, text);
                break;
            }
            table.groups.push(Group {
                name: truncated(group).into_owned(),
                count: 1,
                lru: [0; MAX_SENTENCE_LRU as usize],
            });
            previous = group;
        } else if let Some(last) = table.groups.last_mut() {
            last.count += 1;
        }
    }
    table.initialized = true;
    for group in &mut table.groups {
        init_lru(eng, &mut group.lru, group.count);
    }
}

/// The first sentence number left in the group's LRU list, which is then used up. With none left
/// the list is shuffled again. The count is an unsigned char; a group of more than 32 reads past
/// rgblru in the original, which tinyhlds stops at.
fn pick(eng: &mut dyn EngineApi, group: &mut Group) -> Option<(String, i32)> {
    let count = usize::from(group.count as u8).min(MAX_SENTENCE_LRU as usize);
    if count == 0 {
        // The `while (!ffound)` loop never ends in the original. No group has a count of 0.
        return None;
    }
    loop {
        if let Some(slot) = group.lru[..count].iter_mut().find(|slot| **slot != 0xFF) {
            let ipick = *slot;
            *slot = 0xFF;
            return Some((format!("!{}{ipick}", group.name), i32::from(ipick)));
        }
        init_lru(eng, &mut group.lru, group.count);
    }
}

/// A random sentence of the group `group`, by the LRU list, on CHAN_VOICE. -1 when the table
/// is not loaded or has no such group, which is told. The names are compared with their case.
#[allow(clippy::too_many_arguments)]
pub(crate) fn play_rnd_sz(
    table: &mut SentenceTable,
    eng: &mut dyn EngineApi,
    ent: u16,
    group: &str,
    volume: f32,
    attenuation: f32,
    flags: i32,
    pitch: i32,
) -> i32 {
    if !table.initialized {
        return -1;
    }
    let Some(i) = table.groups.iter().position(|row| row.name == group) else {
        let text = format!("No such sentence group {group}\n");
        alert(eng, AlertType::Console, &text);
        return -1;
    };
    let Some((name, ipick)) = pick(eng, &mut table.groups[i]) else {
        return -1;
    };
    emit_sound(
        table,
        eng,
        ent,
        CHAN_VOICE,
        &name,
        volume,
        attenuation,
        flags,
        pitch,
    );
    ipick
}

pub(crate) fn lookup(table: &SentenceTable, sample: &str) -> Option<String> {
    let name = sample.strip_prefix('!')?;
    table
        .names
        .iter()
        .position(|entry| entry.eq_ignore_ascii_case(name))
        .map(|i| format!("!{i}"))
}

/// A `!` sample is a sentence, which goes out by its number. One that is not in sentences.txt
/// makes no sound and is told.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_sound(
    table: &SentenceTable,
    eng: &mut dyn EngineApi,
    ent: u16,
    channel: i32,
    sample: &str,
    volume: f32,
    attenuation: f32,
    flags: i32,
    pitch: i32,
) {
    if sample.starts_with('!') {
        if let Some(number) = lookup(table, sample) {
            eng.emit_sound(ent, channel, &number, volume, attenuation, flags, pitch);
        } else {
            let text = format!("Unable to find {sample} in sentences.txt\n");
            alert(eng, AlertType::AiConsole, &text);
        }
    } else {
        eng.emit_sound(ent, channel, sample, volume, attenuation, flags, pitch);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_ambient(
    table: &SentenceTable,
    eng: &mut dyn EngineApi,
    ent: u16,
    pos: [f32; 3],
    sample: &str,
    volume: f32,
    attenuation: f32,
    flags: i32,
    pitch: i32,
) {
    if sample.starts_with('!') {
        if let Some(number) = lookup(table, sample) {
            eng.emit_ambient_sound(ent, pos, &number, volume, attenuation, flags, pitch);
        }
    } else {
        eng.emit_ambient_sound(ent, pos, sample, volume, attenuation, flags, pitch);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn play_sequential(
    table: &SentenceTable,
    eng: &mut dyn EngineApi,
    ent: u16,
    group: &str,
    volume: f32,
    attenuation: f32,
    flags: i32,
    pitch: i32,
    pick: i32,
) -> i32 {
    if !table.initialized {
        return -1;
    }
    let Some(group) = table.groups.iter().find(|row| row.name == group) else {
        return -1;
    };
    // USENTENCEG_PickSequential holds the count in an unsigned char.
    let count = i32::from(group.count as u8);
    if count == 0 {
        return -1;
    }
    let pick = pick.min(count - 1);
    emit_sound(
        table,
        eng,
        ent,
        CHAN_VOICE,
        &format!("!{}{pick}", group.name),
        volume,
        attenuation,
        flags,
        pitch,
    );
    pick + 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use gs_engine::random::EngineRandom;

    /// SENTENCEG_Init shuffles each group's LRU list with 2 * 4 * count RANDOM_LONG draws, and a
    /// group needs two letters before its number.
    #[test]
    fn init_shuffles_each_group_and_skips_one_letter_groups() {
        let mut eng = Double::new(16);
        eng.files.insert(
            "sound/sentences.txt".to_string(),
            b"NA0 a\nNA1 b\nX1 c\nHEV_A1 d\n".to_vec(),
        );
        let mut table = SentenceTable::default();
        init(&mut table, &mut eng);
        let mut want = EngineRandom::from_idum(-1);
        for _ in 0..2 * 4 * 2 {
            want.random_long(0, 1);
        }
        for _ in 0..2 * 4 {
            want.random_long(0, 0);
        }
        assert_eq!(eng.random_long(0, 0x7fff), want.random_long(0, 0x7fff));
        let names: Vec<_> = table.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["NA", "HEV_A"]);
    }

    fn loaded(text: &str) -> (Double, SentenceTable) {
        let mut eng = Double::new(16);
        eng.files
            .insert("sound/sentences.txt".to_string(), text.into());
        let mut table = SentenceTable::default();
        init(&mut table, &mut eng);
        (eng, table)
    }

    /// Pins the ALERTs of SENTENCEG_Init.
    #[test]
    fn init_tells_long_names_and_full_tables() {
        let (eng, table) = loaded("ABCDEFGHIJKLMNO a\nABCDEFGHIJKLMNOP a\n");
        assert_eq!(table.names, ["ABCDEFGHIJKLMNO", "ABCDEFGHIJKLMNO"]);
        let long = "Sentence ABCDEFGHIJKLMNOP longer than 15 letters\n";
        assert_eq!(eng.alerts, [(AlertType::Warning, long.to_string())]);

        let (eng, table) = loaded(&"AA b\n".repeat(1538));
        assert_eq!(table.names.len(), 1537);
        let many = "Too many sentences in sentences.txt!\n";
        assert_eq!(eng.alerts, [(AlertType::Error, many.to_string())]);

        let groups: String = (0..201)
            .map(|i| {
                let letter = |n: usize| char::from(b'A' + n as u8);
                format!("{}{}0 b\n", letter(i / 26), letter(i % 26))
            })
            .collect();
        let (eng, table) = loaded(&groups);
        assert_eq!(table.groups.len(), 200);
        let many = "Too many sentence groups in sentences.txt!\n";
        assert_eq!(eng.alerts, [(AlertType::Error, many.to_string())]);
    }

    /// Pins the ALERT of EMIT_SOUND_DYN: a sentence that is not in the file is told and makes no
    /// sound.
    #[test]
    fn a_sentence_that_is_not_there_is_told() {
        let (mut eng, table) = loaded("NA0 a\n");
        emit_sound(&table, &mut eng, 1, CHAN_VOICE, "!NONE", 1.0, 1.0, 0, 100);
        assert!(eng.sounds.is_empty());
        let text = "Unable to find !NONE in sentences.txt\n";
        assert_eq!(eng.alerts, [(AlertType::AiConsole, text.to_string())]);
    }
}
