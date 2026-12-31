//! Voice between old and new clients: which kind each client speaks, and the packets that a
//! listener of the other kind gets converted. The codecs are in `gs_voice`. With
//! `addons/th/configs/voice.toml` off, which it is without the file, nothing here runs.

use gs_voice::{kind_of_version, packet, Config, Job, Kind, Rate, Worker};

use crate::cvars::Cvars;
use crate::fs::GameFs;
use crate::messages::MsgQueues;
use crate::signon::SlotInfo;

/// The slots a `u32` mask of listeners holds.
const SLOTS: usize = 32;
pub(crate) const CONFIG: &str = "addons/th/configs/voice.toml";

#[derive(Debug, Default, Clone, Copy)]
struct Speaker {
    /// The stamp of his connection. A packet from before it is not for him.
    connection: u64,
    /// None until he is known, which counts as the default.
    kind: Option<Kind>,
    /// Whether he was asked for his game version, and the number of the open question.
    asked: bool,
    question: Option<i32>,
    rate: Rate,
    /// His packets so far.
    number: u64,
}

#[derive(Debug, Default)]
pub(crate) struct Voice {
    config: Config,
    speakers: [Speaker; SLOTS],
    worker: Option<Worker>,
    /// Counts connections and jobs, to order the two.
    stamp: u64,
    /// Results of jobs up to this stamp are too old: a map ended since.
    floor: u64,
    last_question: i32,
    /// The host clock of the frame.
    pub(crate) now: f64,
}

/// A copy of the queues converts with a thread of its own.
impl Clone for Voice {
    fn clone(&self) -> Self {
        Self {
            config: self.config,
            speakers: self.speakers,
            worker: None,
            stamp: self.stamp,
            floor: self.floor,
            last_question: self.last_question,
            now: self.now,
        }
    }
}

impl Voice {
    /// Reads `voice.toml`, at the start of the server and of each map.
    pub(crate) fn load(&mut self, files: &GameFs, cvars: &mut Cvars) {
        let text = files.game_path(CONFIG).map(std::fs::read_to_string);
        let (config, complaints) = match text {
            Some(Ok(text)) => Config::parse(&text),
            Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => {
                (Config::default(), vec![format!("voice.toml: {error}")])
            }
            _ => Default::default(),
        };
        for line in complaints {
            cvars.log_mut().print(&format!("{line}\n"));
        }
        self.floor = self.stamp;
        if config != self.config {
            // The questions are asked again, as for new clients.
            for speaker in &mut self.speakers {
                (speaker.kind, speaker.asked, speaker.question) = (None, false, None);
            }
        }
        self.config = config;
    }

    pub(crate) fn enabled(&self) -> bool {
        self.config.enabled
    }

    /// A new client took `slot`.
    pub(crate) fn joined(&mut self, slot: usize) {
        self.stamp += 1;
        if let Some(speaker) = self.speakers.get_mut(slot) {
            *speaker = Speaker {
                connection: self.stamp,
                ..Speaker::default()
            };
        }
    }

    /// The client in `slot` asks for the serverinfo, on his first map and each one after.
    /// Gives the number of the question to send him, when one is due. A client of the `old`
    /// protocol gets none, as he may not know the message, and keeps the default.
    pub(crate) fn entering(&mut self, slot: usize, proxy: bool, old: bool) -> Option<i32> {
        if !self.config.enabled {
            return None;
        }
        let speaker = self.speakers.get_mut(slot)?;
        speaker.rate = Rate::default();
        if proxy {
            speaker.kind = Some(self.config.hltv_codec);
            return None;
        }
        if old || std::mem::replace(&mut speaker.asked, true) {
            return None;
        }
        // The questions of plugins count up from 1, these down from -2: an answer to a
        // question that was not read is -1.
        self.last_question = self.last_question.checked_sub(1).unwrap_or(-2).min(-2);
        speaker.question = Some(self.last_question);
        Some(self.last_question)
    }

    /// The client's answer to question `id`. True when it was the question asked here, so
    /// that no one else gets it.
    pub(crate) fn answer(&mut self, slot: usize, id: i32, version: &str) -> bool {
        let Some(speaker) = self.speakers.get_mut(slot) else {
            return false;
        };
        if speaker.question != Some(id) {
            return false;
        }
        speaker.question = None;
        if let Some(kind) = kind_of_version(version) {
            speaker.kind = Some(kind);
        }
        true
    }

    /// What the client in `slot` speaks and understands.
    pub(crate) fn kind(&self, slot: usize) -> Kind {
        let kind = self.speakers.get(slot).and_then(|s| s.kind);
        kind.unwrap_or(self.config.default_codec)
    }

    /// Takes a packet of the speaker in `slot`: his kind and the number of the packet, or
    /// none when nobody gets it, for its size, its rate or its bytes.
    pub(crate) fn speak(&mut self, slot: usize, data: &[u8]) -> Option<(Kind, u64)> {
        let kind = self.kind(slot);
        let speaker = self.speakers.get_mut(slot)?;
        if !speaker.rate.allow(self.now, data.len(), kind) {
            return None;
        }
        if kind == Kind::Opus && packet::payload(data).is_none() {
            return None;
        }
        speaker.number += 1;
        Some((kind, speaker.number))
    }

    /// Has the packet converted for the `listeners`, on the voice thread.
    pub(crate) fn convert(
        &mut self,
        slot: usize,
        (from, number): (Kind, u64),
        listeners: u32,
        data: &[u8],
    ) {
        if self.worker.is_none() {
            self.worker = Worker::start();
        }
        let Some(worker) = &self.worker else {
            return;
        };
        self.stamp += 1;
        worker.send(Job {
            speaker: slot as u8,
            stamp: self.stamp,
            connection: self.speakers[slot].connection,
            number,
            from,
            listeners,
            data: data.to_vec(),
        });
    }
}

impl MsgQueues {
    /// Writes the packets the voice thread has converted into the listeners' datagrams.
    pub(crate) fn deliver_voice(&mut self, infos: &[SlotInfo]) {
        while let Some(done) = self.voice.worker.as_ref().and_then(Worker::take) {
            let speaker = usize::from(done.speaker);
            let speakers = &self.voice.speakers;
            let stale = done.stamp <= self.voice.floor
                || speakers[speaker].connection != done.connection
                || done.data.is_empty();
            if stale {
                continue;
            }
            for slot in 0..infos.len().min(SLOTS) {
                let joined_before = self.voice.speakers[slot].connection < done.stamp;
                if done.listeners >> slot & 1 != 0 && joined_before && infos[slot].connected() {
                    self.add_voice(slot, done.speaker, &done.data);
                }
            }
        }
    }
}
