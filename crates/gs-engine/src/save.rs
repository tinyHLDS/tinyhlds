//! Reads a saved game (`SAVE/*.sav`): the header with the global state, and the files of the
//! levels behind it.
//!
//! The file is untrusted. Every length and index is checked, and what the original reads outside
//! its buffers is zero here, or makes the whole file no saved game.

use gs_proto::text::Text as _;

/// The most bytes of a saved game that are read.
pub(crate) const MAX_SAVE_BYTES: u64 = 32 << 20;
/// The most tokens: a token is named by a 16-bit number.
const MAX_TOKENS: usize = 1 << 16;
/// The most files a saved game unpacks, and the most global states it holds.
pub(crate) const MAX_ENTRIES: usize = 4096;
/// MAX_PATH, the size of a file name in a saved game.
const NAME_BYTES: usize = 260;

/// One `globalentity_t` of the saved global state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedGlobal {
    pub name: String,
    pub level: String,
    pub state: i32,
}

/// What a saved game says before its files.
#[derive(Debug, PartialEq, Eq)]
pub struct SaveHeader {
    /// GAME_HEADER::mapName, up to its first zero.
    pub map: Vec<u8>,
    /// GAME_HEADER::mapCount.
    pub map_count: i32,
    /// The global state, in the order of the file.
    pub globals: Vec<SavedGlobal>,
    /// Where the files start.
    files_at: usize,
}

/// The data of the header behind its token list, read as CSaveRestoreBuffer does.
struct Buffer<'a> {
    data: &'a [u8],
    /// SAVERESTOREDATA::bufferSize. Bytes past `data` and before this are zero.
    size: usize,
    pos: usize,
    tokens: Vec<Option<Vec<u8>>>,
}

impl Buffer<'_> {
    fn byte(&self, at: usize) -> u8 {
        self.data.get(at).copied().unwrap_or(0)
    }

    /// Where the `n` bytes start, or None when nothing is read: the buffer is used up, or
    /// this would pass its end.
    fn take(&mut self, n: usize) -> Option<usize> {
        if self.pos >= self.size {
            return None;
        }
        if n > self.size - self.pos {
            self.pos = self.size;
            return None;
        }
        let at = self.pos;
        self.pos += n;
        Some(at)
    }

    fn bytes<const N: usize>(&mut self) -> [u8; N] {
        match self.take(N) {
            Some(at) => std::array::from_fn(|i| self.byte(at + i)),
            None => [0; N],
        }
    }

    fn short(&mut self) -> u16 {
        u16::from_le_bytes(self.bytes())
    }

    fn int(&mut self) -> i32 {
        i32::from_le_bytes(self.bytes())
    }

    /// The slot of `name`, which takes a free one when no slot has it.
    fn token_hash(&mut self, name: &[u8]) -> usize {
        let hash = gs_hooks::save::hash_string(name);
        let count = self.tokens.len();
        let first = usize::from((hash % count as u32) as u16);
        for i in 0..count {
            let index = (first + i) % count;
            match &self.tokens[index] {
                Some(token) if token != name => continue,
                Some(_) => return index,
                None => {
                    self.tokens[index] = Some(name.to_vec());
                    return index;
                }
            }
        }
        0
    }

    /// The block `name` of CRestore::ReadFields. For each of `fields`, where its data is, if the
    /// block has it. None when the next block has another name, and Err where the original would
    /// read through a bad pointer.
    fn read_fields<const N: usize>(
        &mut self,
        name: &[u8],
        fields: [&str; N],
    ) -> Result<Option<[Option<usize>; N]>, BadSave> {
        let _size = self.short();
        let token = self.short();
        if usize::from(token) != self.token_hash(name) {
            self.pos = self.pos.saturating_sub(4);
            return Ok(None);
        }
        let count = usize::try_from(self.int()).unwrap_or(0);
        let mut found = [None; N];
        for _ in 0..count {
            if self.pos >= self.size {
                break;
            }
            let size = self.short() as i16;
            let token = usize::from(self.short());
            let at = self.pos;
            self.take(usize::try_from(size).map_err(|_| BadSave)?);
            let field = self.tokens.get(token).and_then(Option::as_deref);
            let field = field.ok_or(BadSave)?;
            if let Some(i) = fields
                .iter()
                .position(|f| f.raw().eq_ignore_ascii_case(field))
            {
                found[i] = Some(at);
            }
        }
        Ok(Some(found))
    }

    /// A FIELD_INTEGER, zero when the block did not have it.
    fn int_at(&self, at: Option<usize>) -> i32 {
        at.map_or(0, |at| {
            i32::from_le_bytes(std::array::from_fn(|i| self.byte(at + i)))
        })
    }

    /// A FIELD_CHARACTER array of `len`, up to its first zero.
    fn chars_at(&self, at: Option<usize>, len: usize) -> Vec<u8> {
        at.map_or_else(Vec::new, |at| {
            (at..at + len)
                .map(|i| self.byte(i))
                .take_while(|&c| c != 0)
                .collect()
        })
    }
}

/// The original would crash or read garbage.
struct BadSave;

fn int_of(file: &[u8], at: usize) -> Option<usize> {
    let bytes = file.get(at..at + 4)?.try_into().ok()?;
    let value = i32::from_le_bytes(bytes);
    u64::try_from(value)
        .ok()
        .filter(|&v| v <= MAX_SAVE_BYTES)
        .and_then(|v| usize::try_from(v).ok())
}

/// The first `count` zero-ended strings of the token list, which is `len` bytes, those that
/// the file is too short for being zero. An empty one is no token.
fn token_list(list: &[u8], count: usize) -> Vec<Option<Vec<u8>>> {
    let mut rest = list;
    (0..count)
        .map(|_| {
            let end = rest.iter().position(|&c| c == 0).unwrap_or(rest.len());
            let token = (end > 0).then(|| rest[..end].to_vec());
            rest = rest.get(end + 1..).unwrap_or_default();
            token
        })
        .collect()
}

/// The header of a saved game and its global state. None for a file that is no saved game.
pub fn read_header(file: &[u8]) -> Option<SaveHeader> {
    if file.get(..8)? != b"JSAV\x71\0\0\0" {
        return None;
    }
    let size = int_of(file, 8)?;
    let token_count = int_of(file, 12)?;
    let token_size = int_of(file, 16)?;
    // Without a token TokenHash divides by zero.
    if token_count == 0 || token_count > MAX_TOKENS || token_size == 0 {
        return None;
    }
    let after = file.get(20..).unwrap_or_default();
    let (list, data) = after.split_at(after.len().min(token_size));
    let mut buffer = Buffer {
        data: &data[..data.len().min(size)],
        size,
        pos: 0,
        tokens: token_list(list, token_count),
    };
    let fields = ["mapCount", "mapName", "comment"];
    let header = buffer.read_fields(b"GameHeader", fields).ok()??;
    let map_count = buffer.int_at(header[0]);
    let map = buffer.chars_at(header[1], 32);
    let globals = read_globals(&mut buffer).ok()?;
    Some(SaveHeader {
        map,
        map_count,
        globals,
        files_at: (20 + token_size + size).min(file.len()),
    })
}

fn read_globals(buffer: &mut Buffer<'_>) -> Result<Vec<SavedGlobal>, BadSave> {
    let mut globals = Vec::new();
    let Some([count]) = buffer.read_fields(b"GLOBAL", ["m_listCount"])? else {
        return Ok(globals);
    };
    let count = usize::try_from(buffer.int_at(count)).unwrap_or(0);
    for _ in 0..count.min(MAX_ENTRIES) {
        if buffer.pos >= buffer.size {
            break;
        }
        let fields = ["name", "levelName", "state"];
        let Some([name, level, state]) = buffer.read_fields(b"GENT", fields)? else {
            break;
        };
        let text = |bytes: Vec<u8>| gs_proto::text::decode(&bytes).into_owned();
        globals.push(SavedGlobal {
            name: text(buffer.chars_at(name, 64)),
            level: text(buffer.chars_at(level, 32)),
            state: buffer.int_at(state),
        });
    }
    Ok(globals)
}

/// The files behind the header, as name and content. As the original, each file gets `mapCount`
/// bytes and not the size the saved game gives for it, so the next name is read from there. The
/// original writes stale bytes when the saved game ends early; here the data ends there, and `load`
/// fills the file with zeros.
pub fn level_files<'a>(
    file: &'a [u8],
    header: &SaveHeader,
) -> impl Iterator<Item = (Vec<u8>, &'a [u8])> {
    let count = usize::try_from(header.map_count).unwrap_or(0);
    let mut rest = file.get(header.files_at..).unwrap_or_default();
    // fread leaves the end of the buffer as it was when the file ends.
    let mut name = [0u8; NAME_BYTES];
    (0..count.min(MAX_ENTRIES)).map_while(move |_| {
        if rest.is_empty() {
            return None;
        }
        let read = rest.len().min(NAME_BYTES);
        name[..read].copy_from_slice(&rest[..read]);
        rest = &rest[read..];
        // The size of the file, which nothing uses.
        rest = &rest[rest.len().min(4)..];
        let (data, after) = rest.split_at(rest.len().min(count));
        rest = after;
        // "SAVE/" and the name go into MAX_PATH bytes.
        let max = NAME_BYTES - 1 - "SAVE/".len();
        let end = name.iter().position(|&c| c == 0).unwrap_or(NAME_BYTES);
        Some((name[..end.min(max)].to_vec(), data))
    })
}

#[cfg(test)]
#[path = "../tests/common/save_writer.rs"]
pub(crate) mod save_writer;

#[cfg(test)]
mod tests {
    use super::save_writer::Writer;
    use super::*;

    fn sample() -> Vec<u8> {
        let mut save = Writer::new();
        save.block(
            "GameHeader",
            &[
                ("mapCount", &9i32.to_le_bytes()),
                ("mapName", b"de_test\0"),
                ("comment", b"words\0"),
            ],
        );
        save.block("GLOBAL", &[("m_listCount", &2i32.to_le_bytes())]);
        for (name, state) in [("one", 1i32), ("two", 2)] {
            save.block(
                "GENT",
                &[
                    ("name", format!("{name}\0").as_bytes()),
                    ("levelName", b"de_test\0"),
                    ("state", &state.to_le_bytes()),
                ],
            );
        }
        save.finish(&[(b"de_test.HL1", b"VALVq\0\0\0 and the rest")])
    }

    #[test]
    fn a_saved_game_gives_its_map_and_its_global_state() {
        let file = sample();
        let header = read_header(&file).expect("a saved game");
        assert_eq!(header.map, b"de_test");
        assert_eq!(header.map_count, 9);
        let global = |name: &str, state| SavedGlobal {
            name: name.into(),
            level: "de_test".into(),
            state,
        };
        assert_eq!(header.globals, [global("one", 1), global("two", 2)]);
        let files: Vec<_> = level_files(&file, &header).take(1).collect();
        // mapCount bytes of the file, not its 21.
        assert_eq!(files, [(b"de_test.HL1".to_vec(), &b"VALVq\0\0\0 "[..])]);
    }

    #[test]
    fn a_file_that_the_reference_cannot_read_is_no_saved_game() {
        let good = sample();
        let with = |at: usize, value: i32| {
            let mut file = good.clone();
            file[at..at + 4].copy_from_slice(&value.to_le_bytes());
            file
        };
        for bad in [
            with(0, 0),
            with(4, 0x72),
            with(8, -1),
            with(8, i32::MAX),
            with(12, 0),
            with(12, -5),
            with(16, 0),
            with(16, i32::MIN),
            with(8, 0),
            good[..19].to_vec(),
        ] {
            assert_eq!(read_header(&bad), None);
        }
    }

    /// Cut and randomly changed files never panic, and unpack no more than they hold.
    #[test]
    fn damaged_saved_games_stay_in_bounds() {
        let good = sample();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut random = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below.max(1) as u64) as usize
        };
        let check = |file: &[u8]| {
            if let Some(header) = read_header(file) {
                assert!(header.globals.len() <= MAX_ENTRIES);
                let mut total = 0;
                for (count, (name, data)) in level_files(file, &header).enumerate() {
                    assert!(count < MAX_ENTRIES && name.len() < NAME_BYTES);
                    total += data.len();
                }
                assert!(total <= file.len());
            }
        };
        for len in 0..good.len() {
            check(&good[..len]);
        }
        for _ in 0..20_000 {
            let mut file = good.clone();
            for _ in 0..1 + random(6) {
                let at = random(file.len());
                match random(3) {
                    0 => file[at] = random(256) as u8,
                    1 => {
                        let value = [-1, 0, 1, 0x7fff, i32::MAX, i32::MIN][random(6)];
                        let end = (at + 4).min(file.len());
                        file[at..end].copy_from_slice(&value.to_le_bytes()[..end - at]);
                    }
                    _ => file.truncate(at + 1),
                }
            }
            check(&file);
        }
    }
}
