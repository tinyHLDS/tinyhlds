//! A client that asks for the resources and answers for its files, as a game client does.

use std::path::Path;
use std::time::{Duration, Instant};

use gs_proto::bits::{BitReader, BitWriter, SizeBuf, PAD};
use gs_proto::md5::md5;
use gs_proto::munge::{com_munge, com_munge2, com_unmunge};

use super::Client;

/// One entry of the resource list.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub kind: u32,
    pub name: String,
    pub index: u32,
    pub size: u32,
    pub flags: u32,
    reserved: Option<[u8; 32]>,
}

/// What the server sent for `sendres`.
pub struct List {
    pub entries: Vec<Entry>,
    /// The positions of the files that it asks about.
    pub asked: Vec<usize>,
}

/// The answer for one file.
pub enum Answer {
    Hash(u32),
    Bounds([u8; 24]),
}

/// The hash that a client sends for a file with these first bytes of its MD5.
pub fn sent(md5: &str) -> u32 {
    u32::from_str_radix(&md5[..8], 16)
        .expect("hex")
        .swap_bytes()
}

impl Client {
    fn pump_for(&mut self, steps: u32) {
        for _ in 0..steps {
            std::thread::sleep(Duration::from_millis(20));
            self.pump();
        }
    }

    /// `new`, until the serverinfo is there.
    pub fn new_map(&mut self) -> u32 {
        self.heard.clear();
        self.spawncount = None;
        self.send("new");
        let start = Instant::now();
        while self.spawncount.is_none() {
            assert!(start.elapsed() < Duration::from_secs(10), "no serverinfo");
            self.pump_for(1);
        }
        self.pump_for(5);
        self.spawncount.unwrap_or_default()
    }

    /// `sendres`, until the list is there.
    pub fn resources(&mut self) -> List {
        self.heard.clear();
        self.send("sendres");
        let count = self.spawncount.expect("new first").to_le_bytes();
        let mut head = vec![45];
        head.extend_from_slice(&count);
        head.extend_from_slice(&[0, 0, 0, 0, 43]);
        let start = Instant::now();
        loop {
            if let Some(at) = self.heard.windows(head.len()).position(|w| w == head) {
                let list = parse(&self.heard[at + head.len()..], u32::from_le_bytes(count));
                self.pump_for(2);
                return list;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "no resource list"
            );
            self.pump_for(1);
        }
    }

    /// Sends the answers, each with its position in the list.
    pub fn answer(&mut self, answers: &[(usize, Answer)]) {
        let mut buf = SizeBuf::new(vec![0; 32768], 32000, 0, 0);
        let mut bits = BitWriter::start(&mut buf);
        for (position, answer) in answers {
            bits.write_one_bit(1);
            bits.write_bits(*position as u32, 12);
            match answer {
                Answer::Hash(hash) => bits.write_bits(*hash, 32),
                Answer::Bounds(bounds) => bits.write_bit_data(bounds),
            }
        }
        bits.write_one_bit(0);
        assert!(bits.end().is_none());
        let mut body = buf.bytes().to_vec();
        com_munge(&mut body, self.spawncount.expect("new first") as i32);
        let mut message = vec![7];
        message.extend_from_slice(&(body.len() as u16).to_le_bytes());
        message.extend_from_slice(&body);
        self.send_bytes(&message);
    }

    /// Bytes of a client message.
    pub fn send_bytes(&mut self, message: &[u8]) {
        self.chan.write(message);
        self.pump();
    }

    /// `spawn` for the map of the last `new`.
    pub fn spawn(&mut self) {
        let count = self.spawncount.expect("new first");
        let mut crc = [0; 4];
        com_munge2(&mut crc, (-1 - count as i32) & 0xff);
        self.send(&format!("spawn {count} {}", i32::from_le_bytes(crc)));
        self.pump_for(25);
    }
}

fn parse(data: &[u8], spawncount: u32) -> List {
    let mut padded = data.to_vec();
    padded.resize(data.len() + PAD, 0);
    let buf = SizeBuf::new(padded, data.len(), data.len(), 0);
    let mut br = BitReader::start(&buf, 0);
    let count = br.read_bits(12);
    let entries = (0..count)
        .map(|_| {
            let kind = br.read_bits(4);
            let name = String::from_utf8_lossy(&br.read_bit_string()).into_owned();
            let (index, size, flags) = (br.read_bits(12), br.read_bits(24), br.read_bits(3));
            let reserved = (br.read_one_bit() == 1).then(|| {
                let mut block: [u8; 32] = br.read_bit_data(32).try_into().expect("32 bytes");
                com_unmunge(&mut block, spawncount as i32);
                block
            });
            Entry {
                kind,
                name,
                index,
                size,
                flags,
                reserved,
            }
        })
        .collect();
    let mut asked = Vec::new();
    if br.read_one_bit() == 1 {
        let mut last = 0;
        while br.read_one_bit() == 1 {
            last = if br.read_one_bit() == 1 {
                last + br.read_bits(5) as usize
            } else {
                br.read_bits(10) as usize
            };
            asked.push(last);
        }
    }
    assert!(!br.bad_read(), "a whole list");
    List { entries, asked }
}

impl List {
    pub fn name(&self, position: usize) -> &str {
        &self.entries[position].name
    }

    /// The honest answers: `mine` gives the hash of a file that the server added (None
    /// when the client does not have it), and the game's own files are read from `game`.
    pub fn answers(&self, game: &Path, mine: &dyn Fn(&str) -> Option<u32>) -> Vec<(usize, Answer)> {
        // The wire index of an added file is the highest one.
        let mut before = 0;
        self.asked
            .iter()
            .map(|&position| {
                let entry = &self.entries[position];
                let answer = if let Some(block) = entry.reserved {
                    Answer::Bounds(block[1..25].try_into().expect("two vectors"))
                } else {
                    let hash = if entry.index == 4095 {
                        match entry.name.as_str() {
                            "delta.lst" => Some(sent("0badcafe")),
                            name => mine(name),
                        }
                    } else {
                        let folder = if entry.kind == 0 { "sound/" } else { "" };
                        let path = game.join(format!("{folder}{}", entry.name));
                        let data = std::fs::read(&path).expect("a file of the game");
                        Some(u32::from_le_bytes(
                            md5(&data)[..4].try_into().expect("four"),
                        ))
                    };
                    before = hash.unwrap_or(before);
                    Answer::Hash(before)
                };
                (position, answer)
            })
            .collect()
    }
}
