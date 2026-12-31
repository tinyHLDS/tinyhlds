//! The entity lump: a sequence of `{ "key" "value" ... }` blocks.

use gs_proto::strtools::com_parse;

use crate::error::BspError;

/// What `keyname[256]` holds of a key.
const MAX_KEY: usize = 255;

/// One entity: its key/value pairs in file order. A key still has the spaces at its end.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entity {
    pub keys: Vec<(String, String)>,
}

impl Entity {
    /// The first value stored under `key`.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.keys
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// Parses the entity lump, which ends at the first NUL byte. The first entity is the world. Each
/// one after it needs a classname: without one its block is not read, so its first word stands
/// where the next `{` is due. That word is then the only key of the last entity, and the map
/// loader stops there, after the entities before it have spawned.
///
/// The loader (spawn_server) does the rest: the edicts, the entities that are not for deathmatch,
/// and the spawns.
pub fn parse_entities(lump: &[u8]) -> Result<Vec<Entity>, BspError> {
    let mut out = Vec::new();
    let mut words = Words::new(lump);
    while words.next() {
        if words.first() != Some(b'{') {
            let found = gs_proto::text::decode(&words.token);
            return Err(BspError::Entities(format!(
                "ED_LoadFromFile: found {found} when expecting {{"
            )));
        }
        if out.is_empty() || words.clone().has_classname() {
            out.push(words.entity()?);
            continue;
        }
        let mut unread = words.clone();
        if unread.next() && unread.first() != Some(b'{') {
            let word = gs_proto::text::decode(&unread.token).into_owned();
            let keys = vec![(word, String::new())];
            out.push(Entity { keys });
            return Ok(out);
        }
    }
    Ok(out)
}

/// The words of the entity lump.
#[derive(Clone)]
struct Words<'a> {
    text: &'a [u8],
    at: usize,
    in_quotes: bool,
    /// `com_token`.
    token: Vec<u8>,
}

impl<'a> Words<'a> {
    fn new(text: &'a [u8]) -> Self {
        Self {
            text,
            at: 0,
            in_quotes: false,
            token: Vec::new(),
        }
    }

    /// Reads the next word. False at the end of the text.
    fn next(&mut self) -> bool {
        let next = com_parse(self.text, self.at, &mut self.in_quotes, &mut self.token);
        self.at = next.unwrap_or(self.text.len());
        next.is_some()
    }

    fn first(&self) -> Option<u8> {
        self.token.first().copied()
    }

    /// The word as a key.
    fn key(&self) -> &[u8] {
        &self.token[..self.token.len().min(MAX_KEY)]
    }

    /// Whether the block has the key that SuckOutClassname looks for. A brace in the place of a
    /// value does not end its search.
    fn has_classname(mut self) -> bool {
        while self.next() && self.first() != Some(b'}') {
            if self.key() == b"classname" {
                return true;
            }
            if !self.next() {
                break;
            }
        }
        false
    }

    /// Reads the keys and values up to the closing brace, as the loop of ED_ParseEdict does.
    fn entity(&mut self) -> Result<Entity, BspError> {
        let error = |text: &str| Err(BspError::Entities(format!("ED_ParseEdict: {text}")));
        let mut entity = Entity::default();
        loop {
            let more = self.next();
            if self.first() == Some(b'}') {
                return Ok(entity);
            }
            let key = gs_proto::text::decode(self.key()).into_owned();
            if !more || !self.next() {
                return error("EOF without closing brace");
            }
            if self.first() == Some(b'}') {
                return error("closing brace without data");
            }
            let value = gs_proto::text::decode(&self.token).into_owned();
            entity.keys.push((key, value));
        }
    }
}
