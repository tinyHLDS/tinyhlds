//! Writes a saved game as SaveGameSlot, lays it out.

/// The header of a saved game, block by block.
#[derive(Default)]
pub struct Writer {
    tokens: Vec<Vec<u8>>,
    data: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self {
            tokens: vec![Vec::new(); 61],
            data: Vec::new(),
        }
    }

    fn token(&mut self, name: &str) -> u16 {
        let hash = name
            .bytes()
            .fold(0u32, |h, c| h.rotate_right(4) ^ (c as i8 as u32));
        let mut index = (hash % self.tokens.len() as u32) as usize;
        while !self.tokens[index].is_empty() && self.tokens[index] != name.as_bytes() {
            index = (index + 1) % self.tokens.len();
        }
        self.tokens[index] = name.as_bytes().to_vec();
        index as u16
    }

    pub fn block(&mut self, name: &str, fields: &[(&str, &[u8])]) {
        let token = self.token(name);
        self.data.extend_from_slice(&4u16.to_le_bytes());
        self.data.extend_from_slice(&token.to_le_bytes());
        self.data
            .extend_from_slice(&(fields.len() as i32).to_le_bytes());
        for (name, value) in fields {
            let token = self.token(name);
            self.data
                .extend_from_slice(&(value.len() as u16).to_le_bytes());
            self.data.extend_from_slice(&token.to_le_bytes());
            self.data.extend_from_slice(value);
        }
    }

    pub fn finish(&self, files: &[(&[u8], &[u8])]) -> Vec<u8> {
        let list: Vec<u8> = self
            .tokens
            .iter()
            .flat_map(|t| t.iter().copied().chain([0]))
            .collect();
        let mut out = b"JSAV\x71\0\0\0".to_vec();
        for n in [self.data.len(), self.tokens.len(), list.len()] {
            out.extend_from_slice(&(n as i32).to_le_bytes());
        }
        out.extend_from_slice(&list);
        out.extend_from_slice(&self.data);
        for (name, content) in files {
            let mut field = [0; 260];
            field[..name.len()].copy_from_slice(name);
            out.extend_from_slice(&field);
            out.extend_from_slice(&(content.len() as i32).to_le_bytes());
            out.extend_from_slice(content);
        }
        out
    }
}
