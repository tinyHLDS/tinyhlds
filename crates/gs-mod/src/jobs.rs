//! A fixed set of worker threads for plugin I/O. A job never touches game state:
//! it runs on a worker, and its result comes back through `PluginHost::pump`,
//! which calls the plugin's completion on the sim thread, on a later frame.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use gs_hooks::surface::EngineApi;

use crate::plugin::PluginId;

/// The completion a plugin gave `submit`, run on the sim thread by `pump`.
type Run = Box<dyn FnOnce(&mut dyn EngineApi) + Send>;

/// A finished job, waiting for `pump`. `frame` is the frame it was submitted in.
pub(crate) struct Done {
    pub(crate) plugin: PluginId,
    pub(crate) frame: u64,
    pub(crate) run: Run,
}

type Work = Box<dyn FnOnce() + Send>;

struct Inner {
    /// The frame the host is in: `end_frame` advances it.
    frame: AtomicU64,
    /// None once the host is gone: a clone a plugin kept cannot hold the workers open.
    work: Mutex<Option<Sender<Work>>>,
    done: Sender<Done>,
}

/// Handle to the job workers. Clones share the pool.
#[derive(Clone)]
pub struct JobPool {
    inner: Arc<Inner>,
}

impl JobPool {
    /// Starts `workers` threads (at least one) and returns the pool, the receiver of
    /// finished jobs, which the host drains, and the workers, which the host owns.
    pub(crate) fn start(workers: usize) -> (JobPool, Receiver<Done>, Workers) {
        let (work_tx, work_rx) = channel::<Work>();
        let (done_tx, done_rx) = channel();
        let work_rx = Arc::new(Mutex::new(work_rx));
        let threads = (0..workers.max(1))
            .map(|i| {
                let rx = Arc::clone(&work_rx);
                thread::Builder::new()
                    .name(format!("plugin-job-{i}"))
                    .spawn(move || loop {
                        let next = {
                            let guard = rx.lock().unwrap_or_else(|e| e.into_inner());
                            guard.recv()
                        };
                        match next {
                            Ok(work) => work(),
                            Err(_) => break,
                        }
                    })
                    .expect("plugin job worker")
            })
            .collect();
        let inner = Arc::new(Inner {
            frame: AtomicU64::new(0),
            work: Mutex::new(Some(work_tx)),
            done: done_tx,
        });
        let workers = Workers {
            inner: Arc::clone(&inner),
            threads,
        };
        (JobPool { inner }, done_rx, workers)
    }

    /// Runs `job` on a worker. Then `done` runs on the sim thread, in `pump` of a
    /// later frame, with the job's result.
    pub fn submit<R: Send + 'static>(
        &self,
        plugin: PluginId,
        job: impl FnOnce() -> R + Send + 'static,
        done: impl FnOnce(R, &mut dyn EngineApi) + Send + 'static,
    ) {
        let frame = self.frame();
        let tx = self.inner.done.clone();
        let work: Work = Box::new(move || {
            let result = job();
            let run: Run = Box::new(move |eng: &mut dyn EngineApi| done(result, eng));
            // The host is gone when the send fails; the result has no one to go to.
            let _ = tx.send(Done { plugin, frame, run });
        });
        // After the host is gone the job is dropped: its result has no one to go to.
        if let Some(tx) = self
            .inner
            .work
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            let _ = tx.send(work);
        }
    }

    /// The frame the host is in.
    pub fn frame(&self) -> u64 {
        self.inner.frame.load(Relaxed)
    }

    pub(crate) fn advance(&self) {
        self.inner.frame.fetch_add(1, Relaxed);
    }
}

/// The worker threads. Dropping it closes the queue and waits for them, so no worker
/// outlives the host: an embedder that stops the server and starts it again must not
/// collect threads. A job already queued still runs first.
pub(crate) struct Workers {
    inner: Arc<Inner>,
    threads: Vec<JoinHandle<()>>,
}

impl Drop for Workers {
    fn drop(&mut self) {
        drop(
            self.inner
                .work
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take(),
        );
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}
