//! The buffer a level is saved into (SAVERESTOREDATA), which the engine and the game both
//! write. A record is a `u16` size, a `u16` slot of the token table and the data.

use crate::surface::EngineApi;
use gs_proto::text::Text as _;

/// The bytes a level may take, SaveInit's size 0.
pub const SAVE_BYTES: usize = 0x8_0000;
/// The slots of the token table.
pub const SAVE_TOKENS: usize = 0xFFF;
/// MAX_LEVEL_CONNECTIONS.
pub const MAX_LEVEL_CONNECTIONS: usize = 16;

/// The FENTTABLE_* flags of ENTITYTABLE. The low 16 bits say which connections take the
/// entity along.
pub const FENTTABLE_PLAYER: u32 = 0x8000_0000;
pub const FENTTABLE_REMOVED: u32 = 0x4000_0000;
pub const FENTTABLE_MOVEABLE: u32 = 0x2000_0000;
pub const FENTTABLE_GLOBAL: u32 = 0x1000_0000;

/// A field's value by the type TYPEDESCRIPTION gives it.
#[derive(Clone, Copy, Debug)]
pub enum Value<'a> {
    Int(i32),
    Float(f32),
    /// Written relative to the buffer's time.
    Time(f32),
    Vector([f32; 3]),
    /// Written relative to the landmark, when the buffer uses one.
    Position([f32; 3]),
    Str(&'a str),
    /// A char array, at its full length.
    Chars(&'a [u8]),
    /// An edict, written as its index in the entity table. None is a null pointer.
    Entity(Option<u16>),
}

impl Value<'_> {
    /// CSave::DataEmpty: every byte of the field is zero.
    fn is_empty(&self) -> bool {
        match *self {
            Value::Int(x) => x == 0,
            Value::Float(x) | Value::Time(x) => x.to_bits() == 0,
            Value::Vector(x) | Value::Position(x) => x.iter().all(|x| x.to_bits() == 0),
            Value::Str(x) => x.is_empty(),
            Value::Chars(x) => x.iter().all(|&c| c == 0),
            Value::Entity(x) => x.is_none(),
        }
    }
}

/// One ENTITYTABLE row. Its `id` is its place in the table, which is the edict number.
#[derive(Clone, Debug, Default)]
pub struct TableEntry {
    pub location: i32,
    pub size: i32,
    pub flags: u32,
    pub classname: String,
}

/// One LEVELLIST: a connection to another map.
#[derive(Clone, Debug)]
pub struct Connection {
    pub map: String,
    pub landmark: String,
    pub landmark_ent: u16,
    pub origin: [f32; 3],
}

/// The saved level while it is written.
#[derive(Debug)]
pub struct SaveData {
    pub data: Vec<u8>,
    capacity: usize,
    tokens: Vec<Option<String>>,
    pub time: f32,
    /// vecLandmarkOffset, None without fUseLandmark.
    pub landmark: Option<[f32; 3]>,
    pub table: Vec<TableEntry>,
    pub connections: Vec<Connection>,
}

impl SaveData {
    #[must_use]
    pub fn new(edicts: usize, time: f32) -> Self {
        Self {
            data: Vec::new(),
            capacity: SAVE_BYTES,
            tokens: vec![None; SAVE_TOKENS],
            time,
            landmark: None,
            table: vec![TableEntry::default(); edicts],
            connections: Vec::new(),
        }
    }

    fn token(&mut self, name: &str) -> u16 {
        let count = self.tokens.len();
        let first = usize::from((hash_string(&name.raw()) % count as u32) as u16);
        for i in 0..count {
            let index = (first + i) % count;
            match &self.tokens[index] {
                Some(token) if token != name => continue,
                Some(_) => {}
                None => self.tokens[index] = Some(name.to_owned()),
            }
            return index as u16;
        }
        0
    }

    /// CSave::BufferData: what does not fit fills the buffer, so that nothing after it is written
    /// either.
    fn push(&mut self, bytes: &[u8]) {
        if self.data.len() + bytes.len() > self.capacity {
            self.capacity = self.data.len();
            return;
        }
        self.data.extend_from_slice(bytes);
    }

    fn record(&mut self, name: &str, payload: &[u8]) {
        let token = self.token(name);
        // The size is a short, so a longer field's is cut.
        self.push(&(payload.len() as u16).to_le_bytes());
        self.push(&token.to_le_bytes());
        self.push(payload);
    }

    /// The block `name`: the count of the fields that are not all zero, then those fields.
    pub fn write_fields(&mut self, name: &str, fields: &[(&str, Value<'_>)]) {
        let count = fields.iter().filter(|(_, v)| !v.is_empty()).count();
        self.record(name, &(count as i32).to_le_bytes());
        for &(field, value) in fields.iter().filter(|(_, v)| !v.is_empty()) {
            let floats = |v: [f32; 3]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
            match value {
                Value::Int(x) => self.record(field, &x.to_le_bytes()),
                Value::Float(x) => self.record(field, &x.to_le_bytes()),
                Value::Time(x) => self.record(field, &(x - self.time).to_le_bytes()),
                Value::Vector(x) => self.record(field, &floats(x)),
                Value::Position(x) => {
                    let at = self.landmark.unwrap_or_default();
                    let moved = [x[0] - at[0], x[1] - at[1], x[2] - at[2]];
                    self.record(field, &floats(moved));
                }
                Value::Str(x) => {
                    let mut text = x.raw().to_vec();
                    text.push(0);
                    self.record(field, &text);
                }
                Value::Chars(x) => self.record(field, x),
                Value::Entity(x) => {
                    let index = x.filter(|&e| usize::from(e) < self.table.len());
                    let index = index.map_or(-1, i32::from);
                    self.record(field, &index.to_le_bytes());
                }
            }
        }
    }

    /// The token list of the file: every slot's name, or nothing, each ended by a zero.
    #[must_use]
    pub fn token_list(&self) -> Vec<u8> {
        let mut list = Vec::new();
        for token in &self.tokens {
            list.extend_from_slice(&token.as_deref().unwrap_or("").raw());
            list.push(0);
        }
        list
    }
}

#[must_use]
pub fn hash_string(name: &[u8]) -> u32 {
    name.iter()
        .fold(0u32, |hash, &c| hash.rotate_right(4) ^ (c as i8 as u32))
}

/// The part of the old `DLL_FUNCTIONS` that saves a level. No plugin hooks it.
pub trait SaveGame {
    /// `pfnParmsChangeLevel`: fills the connections and flags the entities they take.
    fn parms_change_level(&mut self, eng: &mut dyn EngineApi, save: &mut SaveData) {
        let _ = (eng, save);
    }
    /// `pfnSave`: writes the entity at `ent` and its row of the table.
    fn save_entity(&mut self, eng: &mut dyn EngineApi, ent: u16, save: &mut SaveData) {
        let _ = (eng, ent, save);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The block counts the fields that are not all zero; a time is relative, -0.0 is not
    /// zero, and a null pointer is left out while edict 0 is not.
    #[test]
    fn a_block_keeps_the_fields_that_are_not_zero() {
        let mut save = SaveData::new(3, 10.0);
        let fields = [
            ("a", Value::Int(0)),
            ("b", Value::Time(12.5)),
            ("c", Value::Float(-0.0)),
            ("d", Value::Entity(None)),
            ("e", Value::Entity(Some(0))),
            ("f", Value::Str("x")),
        ];
        save.write_fields("T", &fields);
        let names = save.token_list();
        let names: Vec<&[u8]> = names.split(|&c| c == 0).collect();
        assert_eq!(names.len(), SAVE_TOKENS + 1);
        let mut at = 0;
        let mut records = Vec::new();
        while at < save.data.len() {
            let short = |i| usize::from(u16::from_le_bytes([save.data[i], save.data[i + 1]]));
            let (len, name) = (short(at), names[short(at + 2)]);
            records.push((name, save.data[at + 4..at + 4 + len].to_vec()));
            at += 4 + len;
        }
        let want: [(&[u8], Vec<u8>); 5] = [
            (b"T", 4i32.to_le_bytes().to_vec()),
            (b"b", 2.5f32.to_le_bytes().to_vec()),
            (b"c", (-0.0f32).to_le_bytes().to_vec()),
            (b"e", 0i32.to_le_bytes().to_vec()),
            (b"f", b"x\0".to_vec()),
        ];
        assert_eq!(records, want);
    }

    /// Once a record does not fit, nothing more is written.
    #[test]
    fn an_overflow_ends_the_buffer() {
        let mut save = SaveData::new(0, 0.0);
        let big = vec![1; 40_000];
        for _ in 0..20 {
            save.write_fields("T", &[("big", Value::Chars(&big))]);
        }
        assert!(save.data.len() <= SAVE_BYTES);
        let full = save.data.len();
        save.write_fields("T", &[("a", Value::Int(1))]);
        assert_eq!(save.data.len(), full);
    }
}
