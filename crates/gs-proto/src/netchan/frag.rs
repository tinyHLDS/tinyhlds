//! Fragments: the message or file that goes out in pieces, and the
//! ordered list the receiver keeps for each stream (`fragbuf_t`).

use crate::text::Text as _;
use std::sync::Arc;

use super::FileSource;

/// The bytes of a message or file that goes out in pieces.
pub enum Body {
    Bytes(Vec<u8>),
    /// The bytes that other channels send too.
    Shared(Arc<[u8]>),
    /// Each piece is read when it goes out.
    File(Arc<dyn FileSource>),
}

/// `fragbufwaiting_t`: one message or file, and how much of it is sent. The original engine makes a
/// list of its fragments; here they are cut when they go out.
pub struct Batch {
    /// `fragbuf_t::filename`.
    pub name: String,
    /// What the first piece has before its part of the body.
    header: Vec<u8>,
    body: Body,
    size: usize,
    /// How much of the body is in the first piece.
    first: usize,
    chunk: usize,
    count: u32,
    sent: u32,
    pos: usize,
}

/// An entry of `chan->waitlist`.
pub enum Waiting {
    Ready(Batch),
    /// A file that is opened when its turn comes.
    File(String),
    /// A file from memory that waits for its bytes, and the size of its pieces.
    Buffer(String, usize),
}

impl Batch {
    /// Splits `size` bytes into pieces of `chunk`. The first one has less of the body when it
    /// would not fit beside the header. None when the header needs more than that.
    pub fn new(name: &str, header: Vec<u8>, body: Body, size: usize, chunk: usize) -> Option<Self> {
        let mut first = size.min(chunk);
        if chunk - first < header.len() {
            first = first.checked_sub(header.len())?;
        }
        let count = if size == 0 {
            0
        } else {
            1 + (size - first).div_ceil(chunk)
        };
        Some(Self {
            name: super::truncate_name(&name.raw(), super::MAX_PATH),
            header,
            body,
            size,
            first,
            chunk,
            count: count as u32,
            sent: 0,
            pos: 0,
        })
    }

    pub fn done(&self) -> bool {
        self.sent == self.count
    }

    /// How much of the body the next piece has.
    fn next_len(&self) -> usize {
        if self.sent == 0 {
            self.first
        } else {
            self.chunk.min(self.size - self.pos)
        }
    }

    /// The size that decides whether the next piece fits in a packet. The engine leaves out the
    /// header of a file that it reads from the disk.
    pub fn next_size(&self) -> usize {
        match self.body {
            Body::Bytes(_) | Body::Shared(_) if self.sent == 0 => self.header.len() + self.first,
            _ => self.next_len(),
        }
    }

    /// Adds the next piece to `out` and returns its fragid.
    pub fn send_next(&mut self, out: &mut Vec<u8>) -> u32 {
        let len = self.next_len();
        if self.sent == 0 {
            out.extend_from_slice(&self.header);
        }
        match &self.body {
            Body::Bytes(bytes) => out.extend_from_slice(&bytes[self.pos..self.pos + len]),
            Body::Shared(bytes) => out.extend_from_slice(&bytes[self.pos..self.pos + len]),
            Body::File(file) => file.read_piece(self.pos, len, out),
        }
        self.sent += 1;
        self.pos += len;
        super::make_fragid(self.sent, self.count)
    }
}

/// A received `fragbuf_t`. `bufferid` is the full fragid, count included.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FragBuf {
    pub bufferid: u32,
    pub data: Vec<u8>,
}

/// Returns the buffer with `id` and adds it when it is missing, or None when the list already
/// has `max`.
pub fn find_or_insert(list: &mut Vec<FragBuf>, id: u32, max: usize) -> Option<&mut FragBuf> {
    let at = match list.iter().position(|b| b.bufferid == id) {
        Some(at) => at,
        None if list.len() >= max => return None,
        None => {
            let buf = FragBuf {
                bufferid: id,
                data: Vec::new(),
            };
            add_buffer_to_list(list, buf)
        }
    };
    Some(&mut list[at])
}

/// Returns where the buffer is.
///
/// Keeps the list sorted by piece number (the high 16 bits of the fragid).
/// The engine inserts in the middle with `pbuf->next = n->next; pprev->next = pbuf;`,
/// which unlinks the node `n` it steps over and never frees it. That node is
/// replaced here, so the list loses one entry. The lockstep sender avoids the case in
/// practice.
fn add_buffer_to_list(list: &mut Vec<FragBuf>, pbuf: FragBuf) -> usize {
    let id = super::frag_getid(pbuf.bufferid);
    // The first one is never compared.
    let next = list
        .iter()
        .skip(1)
        .position(|b| super::frag_getid(b.bufferid) > id);
    match next {
        Some(i) => {
            list[i + 1] = pbuf;
            i + 1
        }
        None => {
            list.push(pbuf);
            list.len() - 1
        }
    }
}
