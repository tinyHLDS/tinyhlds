//! The threads that do what the sim thread must not wait for, and the answers they send
//! back. An answer goes to the plugin state that asked, found by its serial number on a
//! later frame; when that state is gone, the answer is dropped and the log says so.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::c_int;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use luajit_sys::lua_State;

/// The answers one plugin may wait for.
pub(crate) const MAX_WAITING: usize = 256;
/// The answers handed out in one frame.
const PER_FRAME: usize = 32;

pub(crate) fn lock<T>(m: &Mutex<T>) -> Held<'_, T> {
    Held {
        guard: m.lock().unwrap_or_else(|e| e.into_inner()),
        #[cfg(debug_assertions)]
        _mark: Mark::new(),
    }
}

/// A locked shared value. A debug build counts the ones of each thread, so the call into
/// Lua can check that there is none: a handler that wants the same lock would hang.
pub(crate) struct Held<'a, T> {
    guard: MutexGuard<'a, T>,
    #[cfg(debug_assertions)]
    _mark: Mark,
}

impl<T> std::ops::Deref for Held<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.guard
    }
}

impl<T> std::ops::DerefMut for Held<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.guard
    }
}

#[cfg(debug_assertions)]
thread_local! {
    static HELD: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

#[cfg(debug_assertions)]
struct Mark;

#[cfg(debug_assertions)]
impl Mark {
    fn new() -> Self {
        HELD.with(|n| n.set(n.get() + 1));
        Mark
    }
}

#[cfg(debug_assertions)]
impl Drop for Mark {
    fn drop(&mut self) {
        HELD.with(|n| n.set(n.get() - 1));
    }
}

/// Panics in a debug build when this thread holds a lock of [`lock`].
pub(crate) fn assert_unlocked() {
    #[cfg(debug_assertions)]
    HELD.with(|n| assert_eq!(n.get(), 0, "a script is called while a shared lock is held"));
}

/// Pushes the arguments of a callback and says how many.
pub(crate) type Push = Box<dyn FnOnce(*mut lua_State) -> c_int + Send>;

pub(crate) struct Answer {
    pub(crate) serial: u64,
    pub(crate) rf: c_int,
    /// What was asked, for the log line when nobody is left to hear it.
    pub(crate) what: String,
    pub(crate) push: Push,
    /// For what a socket says, again and again: the socket and which of its callbacks.
    /// `rf` is not used then.
    pub(crate) socket: Option<(u32, usize)>,
    waiting: Arc<AtomicUsize>,
}

impl Drop for Answer {
    fn drop(&mut self) {
        self.waiting.fetch_sub(1, SeqCst);
    }
}

#[derive(Default)]
pub(crate) struct Inbox(Mutex<VecDeque<Answer>>);

/// The right to answer one call of one plugin state.
pub(crate) struct Promise {
    serial: u64,
    rf: c_int,
    what: String,
    inbox: Arc<Inbox>,
    waiting: Arc<AtomicUsize>,
    sent: bool,
}

impl Promise {
    pub(crate) fn send(mut self, push: Push) {
        self.sent = true;
        lock(&self.inbox.0).push_back(Answer {
            serial: self.serial,
            rf: self.rf,
            what: std::mem::take(&mut self.what),
            push,
            socket: None,
            waiting: Arc::clone(&self.waiting),
        });
    }
}

impl Drop for Promise {
    fn drop(&mut self) {
        if !self.sent {
            self.waiting.fetch_sub(1, SeqCst);
        }
    }
}

/// The way of one socket back to the plugin state that opened it.
pub(crate) struct Feed {
    serial: u64,
    socket: u32,
    what: String,
    inbox: Arc<Inbox>,
    /// What is queued and not yet handed out.
    waiting: Arc<AtomicUsize>,
}

impl Feed {
    pub(crate) fn send(&self, event: usize, push: Push) {
        self.waiting.fetch_add(1, SeqCst);
        lock(&self.inbox.0).push_back(Answer {
            serial: self.serial,
            rf: 0,
            what: self.what.clone(),
            push,
            socket: Some((self.socket, event)),
            waiting: Arc::clone(&self.waiting),
        });
    }

    pub(crate) fn waiting(&self) -> usize {
        self.waiting.load(SeqCst)
    }
}

type Job<S> = Box<dyn FnOnce(&mut S) + Send>;

/// One thread that runs its jobs in the order they came, from a queue with a limit.
pub(crate) struct Worker<S> {
    tx: Option<SyncSender<Job<S>>>,
    ended: Receiver<()>,
    thread: Option<JoinHandle<()>>,
    /// The jobs not yet done.
    left: Arc<AtomicUsize>,
}

impl<S: Default + 'static> Worker<S> {
    pub(crate) fn start(name: &str, queue: usize) -> Result<Worker<S>, String> {
        let (tx, rx) = sync_channel::<Job<S>>(queue);
        let (end, ended) = sync_channel::<()>(1);
        let left = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&left);
        let thread = std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let mut state = S::default();
                while let Ok(job) = rx.recv() {
                    // A job that panics answers nothing; the thread goes on.
                    let run = std::panic::AssertUnwindSafe(|| job(&mut state));
                    if std::panic::catch_unwind(run).is_err() {
                        state = S::default();
                    }
                    count.fetch_sub(1, SeqCst);
                }
                drop(state);
                let _ = end.send(());
            })
            .map_err(|e| format!("cannot start a thread: {e}"))?;
        Ok(Worker {
            tx: Some(tx),
            ended,
            thread: Some(thread),
            left,
        })
    }

    /// Queues `job`. Never waits.
    pub(crate) fn send(&self, job: impl FnOnce(&mut S) + Send + 'static) -> Result<(), String> {
        let tx = self.tx.as_ref().ok_or("the server is stopping")?;
        self.left.fetch_add(1, SeqCst);
        tx.try_send(Box::new(job)).map_err(|_| {
            self.left.fetch_sub(1, SeqCst);
            "too many wait in the queue".to_string()
        })
    }

    /// Finishes the queued jobs, until `end`. Returns how many were given up.
    pub(crate) fn stop(&mut self, end: Instant) -> usize {
        self.tx = None;
        let Some(thread) = self.thread.take() else {
            return 0;
        };
        let wait = end.saturating_duration_since(Instant::now());
        if self.ended.recv_timeout(wait).is_ok() {
            let _ = thread.join();
            return 0;
        }
        self.left.load(SeqCst)
    }
}

/// Everything the threads of `addons/th` are made from. It lives as long as the server,
/// so queued writes outlive maps and plugins.
#[derive(Default)]
pub(crate) struct Hub {
    inbox: Arc<Inbox>,
    files: Mutex<Option<Worker<()>>>,
    pub(crate) stores: crate::store::Stores,
    /// The rank records of `hl.stats`, which no script opens by name.
    pub(crate) ranks: Arc<crate::store::Stores>,
    databases: Named<crate::db::State>,
    stopped: Mutex<bool>,
    /// The threads of sockets and requests that are alive, of all plugins.
    pub(crate) connections: Arc<AtomicUsize>,
    pub(crate) web: crate::web::Web,
}

impl Hub {
    /// The answer to a call of the plugin state `serial`, whose callback is `rf`.
    /// `waiting` counts what that state still waits for.
    pub(crate) fn promise(
        &self,
        serial: u64,
        rf: c_int,
        what: String,
        waiting: &Arc<AtomicUsize>,
    ) -> Result<Promise, String> {
        if waiting.load(SeqCst) >= MAX_WAITING {
            return Err("too many answers are waited for".to_string());
        }
        waiting.fetch_add(1, SeqCst);
        Ok(Promise {
            serial,
            rf,
            what,
            inbox: Arc::clone(&self.inbox),
            waiting: Arc::clone(waiting),
            sent: false,
        })
    }

    /// The feed of the socket `socket` of the plugin state `serial`.
    pub(crate) fn feed(&self, serial: u64, socket: u32, what: String) -> Feed {
        Feed {
            serial,
            socket,
            what,
            inbox: Arc::clone(&self.inbox),
            waiting: Arc::default(),
        }
    }

    /// Queues work on the thread for files.
    pub(crate) fn file_job(&self, job: impl FnOnce() + Send + 'static) -> Result<(), String> {
        if *lock(&self.stopped) {
            return Err("the server is stopping".to_string());
        }
        let mut files = lock(&self.files);
        if files.is_none() {
            *files = Some(Worker::start("th-data", 1024)?);
        }
        match &*files {
            Some(worker) => worker.send(move |_| job()),
            None => Err("there is no thread".to_string()),
        }
    }

    /// Queues work on the thread of the database `name`.
    pub(crate) fn database_job(
        &self,
        name: &str,
        job: impl FnOnce(&mut crate::db::State) + Send + 'static,
    ) -> Result<(), String> {
        if *lock(&self.stopped) {
            return Err("the server is stopping".to_string());
        }
        let mut databases = lock(&self.databases);
        if !databases.contains_key(name) {
            if databases.len() >= crate::db::MAX_DATABASES {
                return Err("too many databases are in use".to_string());
            }
            let worker = Worker::start(&format!("th-db-{name}"), crate::db::QUEUE)?;
            databases.insert(name.to_string(), worker);
        }
        match databases.get(name) {
            Some(worker) => worker.send(job),
            None => Err("there is no thread".to_string()),
        }
    }

    /// The answers for this frame. Those of the states in `hold` stay.
    pub(crate) fn take(&self, hold: &[u64]) -> Vec<Answer> {
        let mut inbox = lock(&self.inbox.0);
        if inbox.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut keep = VecDeque::new();
        while let Some(answer) = inbox.pop_front() {
            if out.len() < PER_FRAME && !hold.contains(&answer.serial) {
                out.push(answer);
            } else {
                keep.push_back(answer);
            }
        }
        *inbox = keep;
        out
    }

    /// Puts answers that were taken but not handed out back, before those that wait.
    pub(crate) fn keep(&self, answers: Vec<Answer>) {
        let mut inbox = lock(&self.inbox.0);
        answers.into_iter().rev().for_each(|a| inbox.push_front(a));
    }

    /// At server stop: finishes what is queued, within `limit`. Returns lines to log.
    pub(crate) fn stop(&self, limit: Duration) -> Vec<String> {
        if std::mem::replace(&mut *lock(&self.stopped), true) {
            return Vec::new();
        }
        self.web.stop();
        let end = Instant::now() + limit;
        let mut lines = Vec::new();
        if !self.ranks.stop(end) {
            lines.push("the ranks are not all written".to_string());
        }
        if !self.stores.stop(end) {
            lines.push("the stores are not all written".to_string());
        }
        for (name, mut worker) in std::mem::take(&mut *lock(&self.databases)) {
            let lost = worker.stop(end);
            if lost > 0 {
                lines.push(format!("database {name}: {lost} queries are given up"));
            }
        }
        if let Some(mut files) = lock(&self.files).take() {
            let lost = files.stop(end);
            if lost > 0 {
                lines.push(format!("{lost} file writes are given up"));
            }
        }
        lines
    }
}

/// Per database or other name: workers made on first use.
pub(crate) type Named<S> = Mutex<BTreeMap<String, Worker<S>>>;
