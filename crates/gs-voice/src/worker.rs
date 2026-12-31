//! The thread that converts, so that the server never waits for a codec. It takes the
//! packets in order and keeps one [`Converter`] for each speaker.

use std::sync::mpsc::{channel, sync_channel, Receiver, SyncSender};

use crate::{Converter, Kind};

/// The most packets that wait. What comes on top of them is lost, as on a slow line.
const WAITING: usize = 256;

#[derive(Debug)]
pub struct Job {
    /// The slot of the speaker.
    pub speaker: u8,
    /// A number that is the server's own, given back with the result.
    pub stamp: u64,
    /// A new value means another client in the slot.
    pub connection: u64,
    /// The count of the speaker's packets, converted or not.
    pub number: u64,
    pub from: Kind,
    /// The slots that need the other kind.
    pub listeners: u32,
    pub data: Vec<u8>,
}

/// A converted [`Job`].
#[derive(Debug)]
pub struct Done {
    pub speaker: u8,
    pub stamp: u64,
    pub connection: u64,
    pub listeners: u32,
    pub data: Vec<u8>,
}

#[derive(Debug)]
pub struct Worker {
    jobs: SyncSender<Job>,
    done: Receiver<Done>,
}

impl Worker {
    /// Starts the thread, which ends when the `Worker` is dropped. None where no thread can
    /// start.
    pub fn start() -> Option<Self> {
        let (jobs, taken) = sync_channel::<Job>(WAITING);
        let (give, done) = channel();
        std::thread::Builder::new()
            .name("voice".into())
            .spawn(move || {
                let mut speakers: Vec<(u64, Converter)> = Vec::new();
                for job in taken {
                    let slot = usize::from(job.speaker);
                    if slot >= speakers.len() {
                        speakers.resize_with(slot + 1, Default::default);
                    }
                    let (connection, converter) = &mut speakers[slot];
                    if *connection != job.connection {
                        (*connection, *converter) = (job.connection, Converter::default());
                    }
                    let data = converter.convert(job.from, job.number, &job.data);
                    let done = Done {
                        speaker: job.speaker,
                        stamp: job.stamp,
                        connection: job.connection,
                        listeners: job.listeners,
                        data,
                    };
                    if give.send(done).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self { jobs, done })
    }

    /// Hands a packet over without waiting. False when too many wait already.
    pub fn send(&self, job: Job) -> bool {
        self.jobs.try_send(job).is_ok()
    }

    /// The next result that is ready, without waiting.
    pub fn take(&self) -> Option<Done> {
        self.done.try_recv().ok()
    }
}
