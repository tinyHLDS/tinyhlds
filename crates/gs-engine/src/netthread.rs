//! The net thread: receives datagrams in batches, hands connect packets to the sim thread,
//! routes in-band packets to their clients, answers connectionless queries,
//! and sends the replies in batches.

use std::io;
use std::net::{SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(any(target_os = "linux", target_os = "android"))]
use std::os::fd::{FromRawFd, OwnedFd};
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
use std::os::unix::net::UnixDatagram;

use crate::connect::Lobby;
use crate::connectionless::{RateLimiter, Responder};
use crate::ipfilter::{self, SharedFilters};
use crate::log::Level;
use crate::log::Sink;
use crate::net::{self, FakeLag, Outgoing, RecvBatch, SharedLagCvars, SplitSeq, BATCH, MAX_RECV};
use crate::rcon::{self, RconRequest};
use crate::tick::PacketBell;

/// Poll timeout, so the loop notices a stop request promptly.
const POLL_MS: i32 = 10;

/// A simulation reply or the point at which `NET_Config(FALSE)` closed TCP/IP.  The marker uses
/// the same bounded FIFO as packets, so replies made before it leave the old descriptor and
/// replies made after it never can.
pub enum Reply {
    Packet(Outgoing),
    Close,
}

/// The sending half of [`Reply`]'s bounded FIFO.  One slot is reserved for a close marker, so a
/// saturated reply burst cannot leave the old descriptor open or let a later packet overtake it.
#[derive(Clone)]
pub struct ReplySender {
    tx: SyncSender<Reply>,
    packets: Arc<AtomicUsize>,
    limit: usize,
}

/// The receiving half of [`Reply`]'s bounded FIFO.
pub struct ReplyReceiver {
    rx: Receiver<Reply>,
    packets: Arc<AtomicUsize>,
}

pub fn reply_queue(limit: usize) -> (ReplySender, ReplyReceiver) {
    let (tx, rx) = mpsc::sync_channel(limit + 1);
    let packets = Arc::new(AtomicUsize::new(0));
    (
        ReplySender {
            tx,
            packets: Arc::clone(&packets),
            limit,
        },
        ReplyReceiver { rx, packets },
    )
}

impl ReplySender {
    /// Queues one ordinary packet without consuming the channel's reserved close slot.
    pub fn try_send_packet(&self, packet: Outgoing) -> Result<(), mpsc::TrySendError<Outgoing>> {
        let mut count = self.packets.load(Ordering::Acquire);
        loop {
            if count == self.limit {
                return Err(mpsc::TrySendError::Full(packet));
            }
            match self.packets.compare_exchange_weak(
                count,
                count + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(next) => count = next,
            }
        }
        match self.tx.try_send(Reply::Packet(packet)) {
            Ok(()) => Ok(()),
            Err(mpsc::TrySendError::Full(Reply::Packet(packet))) => {
                self.packets.fetch_sub(1, Ordering::AcqRel);
                Err(mpsc::TrySendError::Full(packet))
            }
            Err(mpsc::TrySendError::Disconnected(Reply::Packet(packet))) => {
                self.packets.fetch_sub(1, Ordering::AcqRel);
                Err(mpsc::TrySendError::Disconnected(packet))
            }
            Err(mpsc::TrySendError::Full(Reply::Close))
            | Err(mpsc::TrySendError::Disconnected(Reply::Close)) => unreachable!(),
        }
    }

    /// There is always one channel slot beyond the packet limit for this marker.
    pub fn try_send_close(&self) -> bool {
        match self.tx.try_send(Reply::Close) {
            Ok(()) => true,
            Err(mpsc::TrySendError::Disconnected(_)) => false,
            Err(mpsc::TrySendError::Full(_)) => unreachable!("reply queue reserves a close slot"),
        }
    }
}

impl ReplyReceiver {
    pub fn try_recv(&self) -> Result<Reply, mpsc::TryRecvError> {
        let reply = self.rx.try_recv()?;
        if matches!(reply, Reply::Packet(_)) {
            self.packets.fetch_sub(1, Ordering::AcqRel);
        }
        Ok(reply)
    }
}

/// The descriptor that `NET_Config` can replace while the packet worker is alive.  The worker
/// borrows an `Arc` for one pass, never holds the state lock while polling or sending, and tells
/// a closer when that pass has released its final descriptor reference.
#[derive(Clone)]
pub struct SharedSocket(Arc<SharedSocketState>);

struct SharedSocketState {
    slot: Mutex<SocketSlot>,
    released: Condvar,
    wake: Mutex<Option<FrameWake>>,
    /// Rings for each datagram, for the sleep of `-pingboost 3`.
    bell: Arc<PacketBell>,
}

struct SocketSlot {
    socket: Option<Arc<UdpSocket>>,
    passes: usize,
    close_waiting: bool,
    /// A one-slot map has asked NET_Config(FALSE) while its sim tick still owns replies.  The
    /// packet worker takes the replies after that tick queues them, sends them, then closes.
    close_requested: bool,
    /// The number of replies already made when that map's NET_Config(FALSE) ran. The rest of the
    /// tick belongs after original has closed its descriptor, so it cannot use this socket.
    close_reply_count: usize,
}

/// A worker's immutable socket snapshot.  Its drop is the close acknowledgement: after a
/// config transition removes the shared slot, no new pass can take this descriptor.
pub(crate) struct SocketPass<'a> {
    shared: &'a SharedSocket,
    socket: Option<Arc<UdpSocket>>,
}

impl SocketPass<'_> {
    pub(crate) fn socket(&self) -> &UdpSocket {
        self.socket
            .as_deref()
            .expect("a socket pass owns its socket")
    }
}

impl Drop for SocketPass<'_> {
    fn drop(&mut self) {
        // Release the descriptor before telling NET_Config(FALSE) that its packet pass ended.
        // Otherwise close can return while this Arc still holds the UDP port.
        drop(self.socket.take());
        let mut slot = self
            .shared
            .0
            .slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        slot.passes -= 1;
        if slot.close_waiting {
            self.shared.0.released.notify_one();
        }
    }
}

impl SharedSocket {
    pub(crate) fn bell(&self) -> &Arc<PacketBell> {
        &self.0.bell
    }

    fn new(socket: Option<UdpSocket>) -> Self {
        Self(Arc::new(SharedSocketState {
            bell: Arc::default(),
            slot: Mutex::new(SocketSlot {
                socket: socket.map(Arc::new),
                passes: 0,
                close_waiting: false,
                close_requested: false,
                close_reply_count: 0,
            }),
            released: Condvar::new(),
            wake: Mutex::new(None),
        }))
    }

    /// Installs the worker wake used by a running map.  Opening and closing then interrupt a
    /// current poll instead of waiting for its ten-millisecond timeout.
    pub fn set_wake(&self, wake: FrameWake) {
        *self
            .0
            .wake
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(wake);
    }

    /// A finished map has no packet worker.  Its next map supplies its own wake descriptor.
    pub fn clear_wake(&self) {
        *self
            .0
            .wake
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }

    fn wake_worker(&self) {
        if let Some(wake) = self
            .0
            .wake
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
        {
            wake.notify();
        }
    }

    /// Replaces an empty slot.  This is the `NET_OpenIP` handoff, before the server log clones
    /// the descriptor.
    pub fn open(&self, socket: UdpSocket) {
        let mut slot = self
            .0
            .slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        debug_assert!(slot.socket.is_none());
        slot.socket = Some(Arc::new(socket));
        drop(slot);
        self.wake_worker();
    }

    /// The queues and the lagged packets drop with the server.
    ///
    /// Removes the descriptor and waits for one in-flight packet pass, if any.  The wake ends a
    /// socket poll immediately; when this returns the UDP port is bindable by another process.
    pub fn close(&self) {
        let (socket, waits_for_pass) = {
            let mut slot = self
                .0
                .slot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let socket = slot.socket.take();
            slot.close_requested = false;
            slot.close_reply_count = 0;
            let waits_for_pass = slot.passes != 0;
            slot.close_waiting = waits_for_pass;
            (socket, waits_for_pass)
        };
        drop(socket);
        self.wake_worker();
        if waits_for_pass {
            let slot = self
                .0
                .slot
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut slot = self
                .0
                .released
                .wait_while(slot, |slot| slot.passes != 0)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            slot.close_waiting = false;
        }
    }

    /// Defers a running map's close with no replies eligible for the old descriptor.  The
    /// map-loader boundary uses [`Self::defer_close_after`] when a closing tick already has
    /// replies made before NET_Config(FALSE).
    pub fn defer_close(&self) -> bool {
        self.defer_close_after(0)
    }

    /// Defers a close after `replies_before_close` outputs of the current simulation tick.  A
    /// pre-map or idle close has no worker, so it remains an immediate close.
    pub fn defer_close_after(&self, replies_before_close: usize) -> bool {
        if self
            .0
            .wake
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_none()
        {
            return false;
        }
        let mut slot = self
            .0
            .slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.socket.is_none() {
            return false;
        }
        if slot.close_requested {
            return true;
        }
        slot.close_requested = true;
        slot.close_reply_count = replies_before_close;
        true
    }

    /// Takes the ordered position where the packet worker must close the old descriptor.
    /// `run_sim` puts that marker in the reply FIFO after this tick's earlier replies.
    pub fn take_close_marker(&self) -> Option<usize> {
        let mut slot = self
            .0
            .slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !slot.close_requested {
            return None;
        }
        slot.close_requested = false;
        Some(slot.close_reply_count)
    }

    /// Removes the descriptor when the ordered close marker reaches the packet worker.  The
    /// current packet pass owns its last reference until the replies before that marker leave.
    pub(crate) fn close_at_marker(&self) {
        let mut slot = self
            .0
            .slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let socket = slot.socket.take();
        slot.close_reply_count = 0;
        drop(socket);
    }

    pub fn is_open(&self) -> bool {
        self.0
            .slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .socket
            .is_some()
    }

    /// Clones an independent descriptor for the server-log transport.
    pub fn try_clone(&self) -> Option<io::Result<UdpSocket>> {
        self.0
            .slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .socket
            .as_ref()
            .map(|socket| socket.try_clone())
    }

    /// Runs one operation with a packet-pass snapshot.  This is for the pre-map rcon loop,
    /// which has no packet worker but still must not borrow the shared slot across a close.
    pub fn with_socket<R>(&self, f: impl FnOnce(&UdpSocket) -> R) -> Option<R> {
        let socket = self.take_pass()?;
        Some(f(socket.socket()))
    }

    pub(crate) fn take_pass(&self) -> Option<SocketPass<'_>> {
        let mut slot = self
            .0
            .slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let socket = Arc::clone(slot.socket.as_ref()?);
        slot.passes += 1;
        Some(SocketPass {
            shared: self,
            socket: Some(socket),
        })
    }
}

pub fn shared_socket(socket: Option<UdpSocket>) -> SharedSocket {
    SharedSocket::new(socket)
}

enum SocketSource<'a> {
    Fixed(&'a UdpSocket),
    Shared(&'a SharedSocket),
}

enum PacketSocket<'a> {
    Fixed(&'a UdpSocket),
    Shared(SocketPass<'a>),
}

impl PacketSocket<'_> {
    fn socket(&self) -> &UdpSocket {
        match self {
            PacketSocket::Fixed(socket) => socket,
            PacketSocket::Shared(pass) => pass.socket(),
        }
    }
}

/// A nonblocking wake descriptor for the packet worker. Linux uses eventfd so the socket and
/// frame wake share one poll; other targets retain the same coalesced, nonblocking contract.
#[cfg(any(target_os = "linux", target_os = "android"))]
#[derive(Clone)]
pub struct FrameWake(Arc<OwnedFd>);

#[cfg(any(target_os = "linux", target_os = "android"))]
impl FrameWake {
    pub fn new() -> io::Result<Self> {
        // SAFETY: eventfd returns a new owned descriptor or -1 without touching Rust memory.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fd was returned above and is uniquely adopted by OwnedFd.
        Ok(Self(Arc::new(unsafe { OwnedFd::from_raw_fd(fd) })))
    }

    /// A full eventfd counter is already a pending wake. Closing or saturation is never a
    /// reason to block or stop the simulation thread.
    pub fn notify(&self) {
        let one = 1_u64.to_ne_bytes();
        loop {
            // SAFETY: the descriptor stays valid through this call and `one` is eight bytes.
            let wrote = unsafe { libc::write(self.0.as_raw_fd(), one.as_ptr().cast(), one.len()) };
            if wrote < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            // EAGAIN means the counter already has a wake pending. Other close errors are
            // deliberately ignored: neither can block or stop the simulation.
            break;
        }
    }

    pub(crate) fn wait(&self, timeout_ms: i32) -> io::Result<bool> {
        let mut pfd = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: pfd is a valid one-element poll array for this call.
        let ready = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::Interrupted {
                Ok(false)
            } else {
                Err(error)
            };
        }
        Ok(ready > 0)
    }

    fn wait_with_socket(&self, sock: &UdpSocket, timeout_ms: i32) -> io::Result<(bool, bool)> {
        let mut fds = [
            libc::pollfd {
                fd: sock.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.0.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: fds is a valid two-element poll array for this call.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout_ms) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::Interrupted {
                Ok((false, false))
            } else {
                Err(error)
            };
        }
        Ok((fds[0].revents != 0, fds[1].revents & libc::POLLIN != 0))
    }

    pub(crate) fn drain(&self) {
        let mut count = 0_u64;
        loop {
            // SAFETY: the descriptor stays valid and count points to eight writable bytes.
            let read = unsafe {
                libc::read(
                    self.0.as_raw_fd(),
                    std::ptr::addr_of_mut!(count).cast(),
                    std::mem::size_of_val(&count),
                )
            };
            if read < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
struct UnixWake {
    read: UnixDatagram,
    write: UnixDatagram,
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
#[derive(Clone)]
pub struct FrameWake(Arc<UnixWake>);

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
impl FrameWake {
    pub fn new() -> io::Result<Self> {
        let (read, write) = UnixDatagram::pair()?;
        read.set_nonblocking(true)?;
        write.set_nonblocking(true)?;
        Ok(Self(Arc::new(UnixWake { read, write })))
    }

    pub fn notify(&self) {
        loop {
            match self.0.write.send(&[0]) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                _ => break,
            }
        }
    }

    pub(crate) fn wait(&self, timeout_ms: i32) -> io::Result<bool> {
        let mut pfd = libc::pollfd {
            fd: self.0.read.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: pfd is a valid one-element poll array for this call.
        let ready = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::Interrupted {
                Ok(false)
            } else {
                Err(error)
            };
        }
        Ok(ready > 0)
    }

    fn wait_with_socket(&self, sock: &UdpSocket, timeout_ms: i32) -> io::Result<(bool, bool)> {
        let mut fds = [
            libc::pollfd {
                fd: sock.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: self.0.read.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: fds is a valid two-element poll array for this call.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout_ms) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::Interrupted {
                Ok((false, false))
            } else {
                Err(error)
            };
        }
        Ok((fds[0].revents != 0, fds[1].revents & libc::POLLIN != 0))
    }

    pub(crate) fn drain(&self) {
        let mut byte = [0];
        loop {
            match self.0.read.recv(&mut byte) {
                Ok(_) => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }
}

#[cfg(windows)]
pub use crate::win::FrameWake;

/// What the net thread shares with the sim thread.
pub struct SimLinks<'a> {
    /// Datagrams the sim thread built for clients and rcon replies.
    pub replies: &'a ReplyReceiver,
    /// Rcon datagrams the sim thread validates and runs.
    pub rcon: &'a SyncSender<RconRequest>,
    /// The IP filter list the sim thread's commands change.
    pub filters: &'a SharedFilters,
    /// The fake-lag cvars the sim thread publishes for packet handling.
    pub lag: &'a SharedLagCvars,
    /// The simulation frame whose packet-read pass the net thread mirrors.
    pub frames: &'a AtomicU64,
    /// The simulation's coalesced frame and reply notification descriptor.
    pub wake: &'a FrameWake,
    /// The newest simulation frame whose packet pass completed.
    pub completed_frames: &'a AtomicU64,
    /// The worker rings this after publishing a completed packet pass.
    pub frame_pass: &'a SyncSender<u64>,
    /// Dedicated-server console output for recoverable socket errors.
    pub log: &'a Sink,
}

/// Counters the net thread keeps; printed at exit with `--stats`.
#[derive(Debug, Default, Clone, Copy)]
pub struct NetStats {
    pub received: u64,
    pub answered: u64,
    pub routed: u64,
    pub rate_limited: u64,
    pub ignored: u64,
    pub send_failed: u64,
}

/// A fresh UDP datagram, not timestamped until `FakeLag` sees it.
struct PendingDatagram {
    from: SocketAddrV4,
    data: Vec<u8>,
}

/// One simulation-frame approximation of SV_ReadPackets -> NET_GetPacket.
///
/// `NET_QueuePacket` takes one datagram and passes it to `NET_LagPacket(TRUE)`; when that
/// produces nothing, NET_GetPacket tries `NET_LagPacket(FALSE)` before SV_ReadPackets stops.
/// `next` supplies one fresh datagram per attempt. It may have a bounded staging buffer, but it
/// must keep refilling from the socket during this pass rather than cap the pass at that buffer.
fn lag_pass(
    lag: &mut FakeLag,
    realtime: f64,
    controls: &SharedLagCvars,
    next: &mut impl FnMut() -> io::Result<Option<PendingDatagram>>,
    receive_error: &mut impl FnMut(&io::Error),
    reject: &mut impl FnMut(SocketAddrV4, net::DropReason),
    handle: &mut impl FnMut(SocketAddrV4, &[u8]),
) -> u64 {
    let mut rejected = 0;
    loop {
        // NET_GetPacket invokes NET_AdjustLag before each attempt.
        lag.adjust(realtime, controls);
        let incoming = match next() {
            Ok(incoming) => incoming,
            Err(error) => {
                receive_error(&error);
                // NET_QueuePacket keeps its existing lag list after a receive failure. The
                // fixed-side pass reports once, then makes NET_LagPacket(FALSE) attempts for
                // every packet already due without making another failing socket read.
                while let Some(packet) = lag.packet(1, realtime, None, controls) {
                    handle(packet.from, &packet.data);
                }
                break;
            }
        };
        if let Some(incoming) = incoming {
            // NET_QueuePacket keeps reading after these fixed-side drops, rather than giving a
            // malicious full or split datagram a fake-lag timestamp.
            if let Some(reason) = net::server_refuses_datagram(&incoming.data) {
                reject(incoming.from, reason);
                rejected += 1;
                continue;
            }
            if let Some(packet) =
                lag.packet(1, realtime, Some((incoming.from, &incoming.data)), controls)
            {
                handle(packet.from, &packet.data);
                continue;
            }
        }
        let Some(packet) = lag.packet(1, realtime, None, controls) else {
            break;
        };
        handle(packet.from, &packet.data);
    }
    rejected
}

/// Waits for either the UDP socket or the simulation's eventfd, then drains ready UDP packets.
/// The caller drains the wake before it checks replies, so a frame notification cannot be lost.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn wait_for_input(
    sock: &UdpSocket,
    batch: &mut RecvBatch,
    wake: &FrameWake,
    timeout_ms: i32,
) -> io::Result<(usize, bool)> {
    let (socket_ready, woke) = wake.wait_with_socket(sock, timeout_ms)?;
    let received = if socket_ready {
        net::recv_batch(sock, batch, 0)?
    } else {
        0
    };
    Ok((received, woke))
}

/// A broken wake descriptor is recoverable like a socket receive error. Its poll cannot be used
/// again for this pass, so consume one ordinary poll interval before the next frame rather than
/// spinning or ending the dedicated server.
fn wait_for_wake(wake: &FrameWake, timeout_ms: i32, log: &Sink, developer: bool) -> bool {
    match wake.wait(timeout_ms) {
        Ok(woke) => woke,
        Err(error) => {
            net::report_receive_error(log, developer, &error);
            std::thread::sleep(Duration::from_millis(timeout_ms.max(1) as u64));
            false
        }
    }
}

/// The fallback wake remains coalesced and nonblocking. Its socket reader retains the existing
/// portable timeout implementation, which resets the socket state before every receive pass.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn wait_for_input(
    sock: &UdpSocket,
    batch: &mut RecvBatch,
    wake: &FrameWake,
    timeout_ms: i32,
) -> io::Result<(usize, bool)> {
    let (socket_ready, woke) = wake.wait_with_socket(sock, timeout_ms)?;
    let received = if socket_ready {
        net::recv_batch(sock, batch, 0)?
    } else {
        0
    };
    Ok((received, woke))
}

/// The in-band packets go to the sim thread, which runs Netchan_Process on them.
/// Runs until `stop` is set. Owns the responder, the lobby and the rate limiter.
/// `links` carries the packets the sim thread has built, and the rcon requests it takes.
/// NET_GetPacketPreprocessor, with no plugin, lets every packet through.
pub fn run(
    sock: &UdpSocket,
    responder: &mut Responder,
    lobby: &mut Lobby,
    links: &SimLinks,
    seq: &mut SplitSeq,
    stop: &AtomicBool,
    start: Instant,
) -> io::Result<NetStats> {
    run_source(
        SocketSource::Fixed(sock),
        responder,
        lobby,
        links,
        seq,
        stop,
        start,
    )
}

/// Like [`run`], but `NET_Config` may close or reopen the descriptor between packet passes.
/// The no-socket branch retains the ten-millisecond poll cadence instead of spinning.
pub fn run_shared(
    sockets: &SharedSocket,
    responder: &mut Responder,
    lobby: &mut Lobby,
    links: &SimLinks,
    seq: &mut SplitSeq,
    stop: &AtomicBool,
    start: Instant,
) -> io::Result<NetStats> {
    run_source(
        SocketSource::Shared(sockets),
        responder,
        lobby,
        links,
        seq,
        stop,
        start,
    )
}

fn run_source(
    source: SocketSource<'_>,
    responder: &mut Responder,
    lobby: &mut Lobby,
    links: &SimLinks,
    seq: &mut SplitSeq,
    stop: &AtomicBool,
    start: Instant,
) -> io::Result<NetStats> {
    let mut batch = RecvBatch::new(BATCH);
    let mut limiter = RateLimiter::default();
    let mut stats = NetStats::default();
    let mut out: Vec<Outgoing> = Vec::with_capacity(BATCH);
    let mut lag = FakeLag::new(start.elapsed().as_nanos() as u64 ^ u64::from(std::process::id()));
    let mut lag_buf = [0; MAX_RECV];
    // Not `frames`: the simulation may have counted a frame before this thread ran, and with fake
    // lag it waits for that frame's pass.
    let mut lag_frame = links.completed_frames.load(Ordering::Relaxed);
    let mut receive_error_frame = None;

    while !stop.load(Ordering::Relaxed) {
        let socket = match &source {
            SocketSource::Fixed(socket) => Some(PacketSocket::Fixed(socket)),
            SocketSource::Shared(sockets) => sockets.take_pass().map(PacketSocket::Shared),
        };
        let sock = socket.as_ref().map(PacketSocket::socket);
        let lagging = lag.active()
            || lag.has_packets()
            || links.lag.values().0 != 0.0
            || links.lag.snap_pending();
        links.lag.set_frame_paced(lagging);
        let frame = links.frames.load(Ordering::Acquire);
        let retrying_receive_error = receive_error_frame == Some(frame);
        let (n, woke) = if lagging || retrying_receive_error {
            (
                0,
                wait_for_wake(links.wake, POLL_MS, links.log, links.lag.developer()),
            )
        } else if let Some(sock) = sock {
            match wait_for_input(sock, &mut batch, links.wake, POLL_MS) {
                Ok(ready) => ready,
                Err(error) => {
                    net::report_receive_error(links.log, links.lag.developer(), &error);
                    // Idle simulation frames no longer ring the wake descriptor.  With no
                    // queued reply, this receive-error retry pauses until the ordinary 10 ms
                    // worker poll ends rather than receiving a per-frame wake.
                    receive_error_frame = Some(frame);
                    (0, false)
                }
            }
        } else {
            (
                0,
                wait_for_wake(links.wake, POLL_MS, links.log, links.lag.developer()),
            )
        };
        if woke {
            links.wake.drain();
        }
        let realtime = start.elapsed().as_secs() as i64;
        lobby.reap();
        responder.take_feeds();
        out.clear();
        let received_before = stats.received;
        let mut lag_rejected = 0;
        let mut completed_frame = None;
        let mut handle = |from: std::net::SocketAddrV4, data: &[u8]| {
            stats.received += 1;
            // `recvfrom` fills the entire original buffer for either a MAX_UDP_PACKET datagram or a
            // truncated larger one. Both are discarded before any parser sees their prefix.
            if let Some(reason) = net::server_refuses_datagram(data) {
                net::report_datagram_drop(links.log, links.lag.developer(), from, reason);
                stats.ignored += 1;
                return;
            }
            let ip = *from.ip();
            if !data.starts_with(&[0xff; 4]) {
                if lobby.route(from, data) {
                    stats.routed += 1;
                } else {
                    stats.ignored += 1;
                }
                return;
            }
            if !limiter.check(ip, realtime, &responder.rate()) {
                stats.rate_limited += 1;
                // The sim thread has the log.
                let mut filters = ipfilter::lock(links.filters);
                if filters.log_blocks && filters.blocked.len() < ipfilter::BLOCKED_MAX {
                    filters.blocked.push(from);
                }
                return;
            }
            if !responder.admits(from, data) {
                stats.rate_limited += 1;
                return;
            }
            // The filter sees the connectionless packets alone, after the rate limit.
            let banned = {
                let mut filters = ipfilter::lock(links.filters);
                let realtime = filters.realtime;
                filters.filter_packet(ip.octets(), realtime)
            };
            if banned {
                out.push(Outgoing {
                    to: from,
                    data: ipfilter::ban_reply(),
                });
                stats.ignored += 1;
                return;
            }
            let reply = responder.handle(from, data);
            for line in responder.take_lines() {
                (links.log)(Level::Info, &line);
            }
            if let Some(msg) = reply {
                for msg in std::iter::once(msg).chain(responder.take_more()) {
                    net::frame_with_log(
                        seq,
                        from,
                        &msg,
                        &mut out,
                        links.lag.show_packets(),
                        links.log,
                    );
                }
                stats.answered += 1;
                return;
            }
            // The challenge table is the net thread's, so the check happens here; the
            // sim thread does the rest of SV_Rcon.
            let body = &data[4..];
            let args = responder.args();
            // SV_ConnectClient reads the clients and the cvars of the frame, so the sim
            // thread runs it and sends the reply.
            if args.argv(0) == b"connect" {
                if !lobby.forward(from, data) {
                    stats.ignored += 1;
                }
                return;
            }
            let challenge = rcon::rcon_challenge(args);
            // The sim thread has the console that some packets print to.
            if challenge.is_none() && !rcon::prints(args) {
                responder.pass_to_steam(from, data);
                stats.ignored += 1;
                return;
            }
            let request = RconRequest {
                from,
                body: body.to_vec(),
                challenge_ok: challenge.is_some_and(|c| responder.challenge_matches(ip, c)),
                connects: lobby.queued,
            };
            if links.rcon.try_send(request).is_err() {
                stats.ignored += 1;
            }
        };
        if lagging {
            let frame = links.frames.load(Ordering::Acquire);
            // `NET_AdjustLag` receives the host time of this SV_Frame. Do not retain the
            // timestamp from before this worker waited for the frame signal: that would add a
            // full frame to every fake-lag deadline.
            let lag_time = start.elapsed().as_secs_f64();
            while (frame.wrapping_sub(lag_frame) as i64) > 0 {
                lag_frame = lag_frame.wrapping_add(1);
                let mut next = || {
                    sock.map_or(Ok(None), |sock| net::recv_one(sock, &mut lag_buf))
                        .map(|packet| {
                            packet.map(|(from, len)| PendingDatagram {
                                from,
                                data: lag_buf[..len].to_vec(),
                            })
                        })
                };
                let mut reject = |from: SocketAddrV4, reason| {
                    net::report_datagram_drop(links.log, links.lag.developer(), from, reason);
                };
                let mut receive_error = |error: &io::Error| {
                    net::report_receive_error(links.log, links.lag.developer(), error);
                };
                let rejected = lag_pass(
                    &mut lag,
                    lag_time,
                    links.lag,
                    &mut next,
                    &mut receive_error,
                    &mut reject,
                    &mut handle,
                );
                lag_rejected += rejected;
                completed_frame = Some(lag_frame);
            }
        } else {
            // Even with lag off, SV_ReadPackets makes one NET_GetPacket attempt per sim
            // frame, so its static NET_AdjustLag time base stays current for a later cvar set.
            let frame = links.frames.load(Ordering::Relaxed);
            let lag_time = start.elapsed().as_secs_f64();
            if frame != lag_frame {
                lag_frame = frame;
                lag.adjust(lag_time, links.lag);
                completed_frame = Some(frame);
            }
            if n > 0 {
                for (from, data) in batch.iter() {
                    handle(from, data);
                }
            }
        }
        drop(handle);
        // After the datagrams went to the sim thread, so the frame that wakes finds them.
        if let (SocketSource::Shared(sockets), true) = (&source, stats.received != received_before)
        {
            sockets.bell().ring();
        }
        stats.ignored += lag_rejected;
        if let Some(frame) = completed_frame {
            links.completed_frames.store(frame, Ordering::Release);
            let _ = links.frame_pass.try_send(frame);
        }
        let (failed, _, close) = match sock {
            Some(sock) => send_replies(
                sock,
                links.replies,
                seq,
                &mut out,
                links.lag.show_packets(),
                links.log,
            ),
            None => {
                while links.replies.try_recv().is_ok() {}
                (0, false, false)
            }
        };
        stats.send_failed += failed;
        if close {
            if let SocketSource::Shared(sockets) = &source {
                sockets.close_at_marker();
            }
        }
        links.lag.set_frame_paced(
            lag.active()
                || lag.has_packets()
                || links.lag.values().0 != 0.0
                || links.lag.snap_pending(),
        );
        drop(socket);
    }
    Ok(stats)
}

/// Sends `out` and what the sim thread has built. A close marker ends this pass after the
/// earlier replies have been framed and sent, leaving later channel entries for the no-socket
/// worker pass to discard.
pub fn send_replies(
    sock: &UdpSocket,
    replies: &ReplyReceiver,
    seq: &mut SplitSeq,
    out: &mut Vec<Outgoing>,
    show_packets: bool,
    log: &Sink,
) -> (u64, bool, bool) {
    let mut sent_sim_reply = false;
    let mut close = false;
    while let Ok(reply) = replies.try_recv() {
        match reply {
            Reply::Packet(packet) => {
                sent_sim_reply = true;
                net::frame_owned_with_log(seq, packet, out, show_packets, log);
            }
            Reply::Close => {
                close = true;
                break;
            }
        }
    }
    if out.is_empty() {
        return (0, sent_sim_reply, close);
    }
    let send = net::send_batch(sock, out);
    let failed = send.failures().len() as u64;
    net::report_send_errors(log, &send);
    (failed, sent_sim_reply, close)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectionless::ServerInfo;
    use crate::log::Level;
    use std::net::Ipv4Addr;
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_close_marker_releases_the_socket_before_a_later_map_reopens() {
        let old = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("old socket");
        let sockets = shared_socket(Some(old));
        sockets.set_wake(FrameWake::new().expect("worker wake"));
        assert!(sockets.defer_close(), "defer the old descriptor close");
        assert_eq!(
            sockets.take_close_marker(),
            Some(0),
            "capture the close marker"
        );

        // A one-slot map has already ended before a later map can change maxplayers and call
        // NET_Config(TRUE), so this marker releases its descriptor before that later open.
        sockets.close_at_marker();
        sockets.open(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("new socket"));
        assert!(
            sockets.is_open(),
            "the later open survives the old worker close"
        );
    }

    /// One-slot `changelevel` calls NET_Config(FALSE) before SV_ActivateServer builds its new
    /// packets. The ordered close owns no later tick replies.
    #[test]
    fn a_deferred_close_drops_packets_made_after_net_config_false() {
        let sockets = shared_socket(Some(
            UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("server socket"),
        ));
        sockets.set_wake(FrameWake::new().expect("worker wake"));
        assert!(sockets.defer_close(), "one-slot map asks to close");
        assert_eq!(
            sockets.take_close_marker(),
            Some(0),
            "packets made after NET_Config(FALSE) do not use the closing descriptor"
        );
    }

    #[test]
    fn a_running_worker_sends_channel_replies_before_its_close_marker_only() {
        let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("server socket");
        let address = server.local_addr().expect("server address");
        let sockets = shared_socket(Some(server));
        let wake = FrameWake::new().expect("worker wake");
        sockets.set_wake(wake.clone());
        let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("client socket");
        client
            .set_read_timeout(Some(Duration::from_millis(200)))
            .expect("reply timeout");
        let std::net::SocketAddr::V4(to) = client.local_addr().expect("client address") else {
            panic!("IPv4 client socket");
        };
        let (reply_tx, reply_rx) = reply_queue(2);
        reply_tx
            .try_send_packet(Outgoing {
                to,
                data: b"channel reply".to_vec(),
            })
            .expect("queue reply made before NET_Config(FALSE)");
        assert!(sockets.defer_close(), "one-slot map asks to close");
        assert_eq!(
            sockets.take_close_marker(),
            Some(0),
            "queue the close marker"
        );
        assert!(
            reply_tx.try_send_close(),
            "the close marker has its reserved slot"
        );
        reply_tx
            .try_send_packet(Outgoing {
                to,
                data: b"reply after close".to_vec(),
            })
            .expect("queue reply made after NET_Config(FALSE)");

        let (rcon_tx, _rcon_rx) = mpsc::sync_channel(1);
        let (connect_tx, _connect_rx) = mpsc::sync_channel(1);
        let (_routes, route_rx) = mpsc::channel();
        let filters: SharedFilters = Arc::default();
        let lag = SharedLagCvars::default();
        let frames = AtomicU64::default();
        let completed_frames = AtomicU64::default();
        let (frame_pass, _frame_pass_rx) = mpsc::sync_channel(1);
        let log: Sink = Arc::new(|_, _| {});
        let stop = AtomicBool::new(false);

        std::thread::scope(|scope| {
            let worker_sockets = sockets.clone();
            let worker_wake = wake.clone();
            let (
                worker_stop,
                worker_filters,
                worker_lag,
                worker_frames,
                worker_completed,
                worker_log,
            ) = (&stop, &filters, &lag, &frames, &completed_frames, &log);
            let worker = scope.spawn(move || {
                let mut lobby = Lobby::new(1, connect_tx, route_rx);
                let mut responder = Responder::new(test_server_info());
                let links = SimLinks {
                    replies: &reply_rx,
                    rcon: &rcon_tx,
                    filters: worker_filters,
                    lag: worker_lag,
                    frames: worker_frames,
                    wake: &worker_wake,
                    completed_frames: worker_completed,
                    frame_pass: &frame_pass,
                    log: worker_log,
                };
                let mut seq = SplitSeq::default();
                run_shared(
                    &worker_sockets,
                    &mut responder,
                    &mut lobby,
                    &links,
                    &mut seq,
                    worker_stop,
                    Instant::now(),
                )
                .expect("packet worker ends")
            });
            wake.notify();
            let mut got = [0; 64];
            let (len, _) = client
                .recv_from(&mut got)
                .expect("channel reply arrives first");
            assert_eq!(&got[..len], b"channel reply");
            assert!(
                client.recv_from(&mut got).is_err(),
                "a reply made after NET_Config(FALSE) must not use the old descriptor"
            );
            stop.store(true, Ordering::Relaxed);
            wake.notify();
            worker.join().expect("packet worker join");
        });
        UdpSocket::bind(address).expect("close marker releases the old descriptor");
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn thread_cpu_time() -> Duration {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: CLOCK_THREAD_CPUTIME_ID writes this thread's valid `timespec`.
        assert_eq!(
            unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) },
            0
        );
        Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
    }

    fn test_server_info() -> ServerInfo {
        ServerInfo {
            hostname: "test".into(),
            map: "de_dust2".into(),
            folder: "cstrike".into(),
            game_description: "Counter-Strike".into(),
            max_players: 1,
            visible_max_players: 1,
            password: false,
            port: 27015,
            bind: "127.0.0.1".into(),
            version: "48".into(),
            rules: Default::default(),
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn wake_distinguishes_socket_and_frame_readiness_then_stays_drained() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        let wake = FrameWake::new().unwrap();

        assert_eq!(wake.wait_with_socket(&socket, 0).unwrap(), (false, false));
        sender
            .send_to(b"socket", socket.local_addr().unwrap())
            .unwrap();
        assert_eq!(wake.wait_with_socket(&socket, 0).unwrap(), (true, false));
        let mut bytes = [0; 16];
        socket.recv_from(&mut bytes).unwrap();

        wake.notify();
        assert_eq!(wake.wait_with_socket(&socket, 0).unwrap(), (false, true));
        wake.drain();
        let log: Sink = Arc::new(|_, _| {});
        assert!(
            !wait_for_wake(&wake, 0, &log, false),
            "a drained frame wake must not return ready again"
        );

        sender
            .send_to(b"both", socket.local_addr().unwrap())
            .unwrap();
        wake.notify();
        assert_eq!(wake.wait_with_socket(&socket, 0).unwrap(), (true, true));
        socket.recv_from(&mut bytes).unwrap();
        wake.drain();
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn wait_for_wake_reports_its_actual_result() {
        let wake = FrameWake::new().unwrap();
        let log: Sink = Arc::new(|_, _| {});
        assert!(!wait_for_wake(&wake, 0, &log, false));
        wake.notify();
        assert!(wait_for_wake(&wake, 0, &log, false));
        wake.drain();
    }

    /// The simulation can count its first frame before the packet thread runs.  With `fakelag`
    /// set it then waits for that frame's packet pass, so the worker still owes it.
    #[test]
    fn a_late_worker_completes_the_lag_frame_that_the_sim_already_counted() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let (_reply_tx, reply_rx) = reply_queue(1);
        let (rcon_tx, _rcon_rx) = mpsc::sync_channel(1);
        let (connect_tx, _connect_rx) = mpsc::sync_channel(1);
        let (_routes, route_rx) = mpsc::channel();
        let filters: SharedFilters = Arc::default();
        let lag = SharedLagCvars::default();
        lag.set(100.0, 0.0, true);
        let frames = AtomicU64::new(1);
        let completed_frames = AtomicU64::new(0);
        let (frame_pass, frame_pass_rx) = mpsc::sync_channel(1);
        let wake = FrameWake::new().unwrap();
        let log: Sink = Arc::new(|_, _| {});
        let stop = AtomicBool::new(false);

        let passed = std::thread::scope(|scope| {
            let (frames, completed_frames, stop_worker) = (&frames, &completed_frames, &stop);
            let (socket, filters, lag, log) = (&socket, &filters, &lag, &log);
            let worker_wake = wake.clone();
            scope.spawn(move || {
                let mut lobby = Lobby::new(1, connect_tx, route_rx);
                let mut responder = Responder::new(test_server_info());
                let links = SimLinks {
                    replies: &reply_rx,
                    rcon: &rcon_tx,
                    filters,
                    lag,
                    frames,
                    wake: &worker_wake,
                    completed_frames,
                    frame_pass: &frame_pass,
                    log,
                };
                let mut seq = SplitSeq::default();
                run(
                    socket,
                    &mut responder,
                    &mut lobby,
                    &links,
                    &mut seq,
                    stop_worker,
                    Instant::now(),
                )
                .unwrap();
            });
            let passed = frame_pass_rx.recv_timeout(Duration::from_secs(2));
            stop.store(true, Ordering::Relaxed);
            wake.notify();
            passed
        });
        assert_eq!(passed, Ok(1), "the first frame must get its packet pass");
        assert_eq!(completed_frames.load(Ordering::Acquire), 1);
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn a_failing_socket_keeps_the_worker_alive_until_stopped() {
        // A device is no socket, so every receive fails with ENOTSOCK. Closing a real socket would
        // leave its number for a test that runs beside this one.
        let device = std::fs::File::open("/dev/null").unwrap();
        let socket = UdpSocket::from(std::os::fd::OwnedFd::from(device));
        let (_reply_tx, reply_rx) = reply_queue(1);
        let (rcon_tx, _rcon_rx) = mpsc::sync_channel(1);
        let (connect_tx, _connect_rx) = mpsc::sync_channel(1);
        let (_routes, route_rx) = mpsc::channel();
        let filters: SharedFilters = Arc::default();
        let lag = SharedLagCvars::default();
        let frames = Arc::new(AtomicU64::default());
        let completed_frames = Arc::new(AtomicU64::default());
        let (frame_pass, _frame_pass_rx) = mpsc::sync_channel(1);
        let wake = FrameWake::new().unwrap();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&lines);
        let (error_cpu_tx, error_cpu_rx) = mpsc::sync_channel(1);
        let log: Sink = Arc::new(move |_, line| {
            captured.lock().unwrap().push(line.to_owned());
            let _ = error_cpu_tx.try_send(thread_cpu_time());
        });
        let stop = Arc::new(AtomicBool::new(false));

        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let worker_wake = wake.clone();
        let worker_stop = Arc::clone(&stop);
        let worker_frames = Arc::clone(&frames);
        let worker = std::thread::spawn(move || {
            let mut lobby = Lobby::new(1, connect_tx, route_rx);
            let mut responder = Responder::new(test_server_info());
            let links = SimLinks {
                replies: &reply_rx,
                rcon: &rcon_tx,
                filters: &filters,
                lag: &lag,
                frames: &worker_frames,
                wake: &worker_wake,
                completed_frames: &completed_frames,
                frame_pass: &frame_pass,
                log: &log,
            };
            let mut seq = SplitSeq::default();
            done_tx
                .send((
                    run(
                        &socket,
                        &mut responder,
                        &mut lobby,
                        &links,
                        &mut seq,
                        &worker_stop,
                        Instant::now(),
                    ),
                    thread_cpu_time(),
                ))
                .unwrap();
        });
        let after_first_error = error_cpu_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the failing socket must make one receive attempt");
        std::thread::sleep(Duration::from_millis(500));
        assert!(
            done_rx.try_recv().is_err(),
            "a receive error must not end the packet worker"
        );
        for frame in 1..=3 {
            frames.store(frame, Ordering::Release);
            wake.notify();
            error_cpu_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("the next simulation frame must make one receive attempt");
        }
        stop.store(true, Ordering::Relaxed);
        wake.notify();
        let (result, at_stop) = done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the worker must stop on request");
        assert!(result.is_ok());
        assert_eq!(
            lines.lock().unwrap().len(),
            4,
            "one receive attempt must follow each of four simulation frames"
        );
        assert!(
            at_stop.saturating_sub(after_first_error) < Duration::from_millis(100),
            "a failing socket must wait instead of using a CPU in a busy loop"
        );
        worker.join().unwrap();
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn run_drains_a_one_shot_wake_before_its_next_poll() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let (_reply_tx, reply_rx) = reply_queue(1);
        let (rcon_tx, _rcon_rx) = mpsc::sync_channel(1);
        let (connect_tx, _connect_rx) = mpsc::sync_channel(1);
        let (_routes, route_rx) = mpsc::channel();
        let filters: SharedFilters = Arc::default();
        let lag = SharedLagCvars::default();
        let frames = Arc::new(AtomicU64::default());
        let completed_frames = Arc::new(AtomicU64::default());
        let (frame_pass, _frame_pass_rx) = mpsc::sync_channel(1);
        let wake = FrameWake::new().unwrap();
        let log: Sink = Arc::new(|_, _| {});
        let stop = Arc::new(AtomicBool::new(false));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let worker_wake = wake.clone();
        let worker_stop = Arc::clone(&stop);
        let worker_frames = Arc::clone(&frames);
        let worker = std::thread::spawn(move || {
            let mut lobby = Lobby::new(1, connect_tx, route_rx);
            let mut responder = Responder::new(test_server_info());
            let links = SimLinks {
                replies: &reply_rx,
                rcon: &rcon_tx,
                filters: &filters,
                lag: &lag,
                frames: &worker_frames,
                wake: &worker_wake,
                completed_frames: &completed_frames,
                frame_pass: &frame_pass,
                log: &log,
            };
            let mut seq = SplitSeq::default();
            started_tx.send(()).unwrap();
            let before = thread_cpu_time();
            let result = run(
                &socket,
                &mut responder,
                &mut lobby,
                &links,
                &mut seq,
                &worker_stop,
                Instant::now(),
            );
            done_tx
                .send((result, thread_cpu_time().saturating_sub(before)))
                .unwrap();
        });
        started_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("packet worker starts");
        wake.notify();
        std::thread::sleep(Duration::from_millis(500));
        stop.store(true, Ordering::Relaxed);
        wake.notify();
        let (result, cpu) = done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the worker stops");
        assert!(result.is_ok());
        assert!(
            cpu < Duration::from_millis(100),
            "an already-read wake must not leave the packet worker polling at 100% CPU"
        );
        worker.join().unwrap();
    }

    /// The sleep of `-pingboost 3` listens to the server socket.
    #[test]
    fn a_datagram_rings_the_bell_of_the_socket() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = socket.local_addr().unwrap();
        let sockets = shared_socket(Some(socket));
        let bell = Arc::clone(sockets.bell());
        let mut ticker = crate::tick::Ticker::new(Duration::from_millis(1));
        ticker.set_net_sleep(Some(100), &bell);
        let (rcon_tx, _rcon_rx) = mpsc::sync_channel(1);
        let (connect_tx, _connect_rx) = mpsc::sync_channel(1);
        let (_route_tx, route_rx) = mpsc::channel();
        let filters = SharedFilters::default();
        let lag = crate::net::LagCvars::shared();
        let frames = AtomicU64::default();
        let completed_frames = AtomicU64::default();
        let (frame_pass, _frame_pass_rx) = mpsc::sync_channel(1);
        let wake = FrameWake::new().unwrap();
        let log: Sink = Arc::new(|_, _| {});
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let (_reply_tx, reply_rx) = reply_queue(1);
                let links = SimLinks {
                    replies: &reply_rx,
                    rcon: &rcon_tx,
                    filters: &filters,
                    lag: &lag,
                    frames: &frames,
                    wake: &wake,
                    completed_frames: &completed_frames,
                    frame_pass: &frame_pass,
                    log: &log,
                };
                run_shared(
                    &sockets,
                    &mut Responder::new(test_server_info()),
                    &mut Lobby::new(1, connect_tx, route_rx),
                    &links,
                    &mut SplitSeq::default(),
                    &stop,
                    Instant::now(),
                )
                .unwrap();
            });
            assert!(!bell.waiting());
            let client = UdpSocket::bind("127.0.0.1:0").unwrap();
            client.send_to(b"in band", addr).unwrap();
            let began = Instant::now();
            while !bell.waiting() && began.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(1));
            }
            let rung = bell.waiting();
            stop.store(true, Ordering::Relaxed);
            wake.notify();
            assert!(rung);
        });
    }

    /// A one-slot dedicated map has no UDP descriptor after NET_Config(FALSE), but its packet
    /// worker still drains the live-info/rules feeds.  Its idle wait must not become a busy loop.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn shared_worker_without_a_socket_sleeps_between_feed_polls() {
        let sockets = shared_socket(None);
        let (_reply_tx, reply_rx) = reply_queue(1);
        let (rcon_tx, _rcon_rx) = mpsc::sync_channel(1);
        let (connect_tx, _connect_rx) = mpsc::sync_channel(1);
        let (_routes, route_rx) = mpsc::channel();
        let filters: SharedFilters = Arc::default();
        let lag = SharedLagCvars::default();
        let frames = Arc::new(AtomicU64::default());
        let completed_frames = Arc::new(AtomicU64::default());
        let (frame_pass, _frame_pass_rx) = mpsc::sync_channel(1);
        let wake = FrameWake::new().unwrap();
        let log: Sink = Arc::new(|_, _| {});
        let stop = Arc::new(AtomicBool::new(false));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let worker_sockets = sockets.clone();
        let worker_wake = wake.clone();
        let worker_stop = Arc::clone(&stop);
        let worker_frames = Arc::clone(&frames);
        let worker = std::thread::spawn(move || {
            let mut lobby = Lobby::new(1, connect_tx, route_rx);
            let mut responder = Responder::new(test_server_info());
            let links = SimLinks {
                replies: &reply_rx,
                rcon: &rcon_tx,
                filters: &filters,
                lag: &lag,
                frames: &worker_frames,
                wake: &worker_wake,
                completed_frames: &completed_frames,
                frame_pass: &frame_pass,
                log: &log,
            };
            let mut seq = SplitSeq::default();
            started_tx.send(()).unwrap();
            let before = thread_cpu_time();
            let result = run_shared(
                &worker_sockets,
                &mut responder,
                &mut lobby,
                &links,
                &mut seq,
                &worker_stop,
                Instant::now(),
            );
            done_tx
                .send((result, thread_cpu_time().saturating_sub(before)))
                .unwrap();
        });
        started_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("packet worker starts");
        std::thread::sleep(Duration::from_millis(500));
        stop.store(true, Ordering::Relaxed);
        wake.notify();
        let (result, cpu) = done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the worker stops");
        assert!(result.is_ok());
        assert!(
            cpu < Duration::from_millis(100),
            "a no-socket worker must wait rather than consume a CPU: {cpu:?}"
        );
        worker.join().unwrap();
    }

    /// NET_Config(FALSE) wakes a worker that is polling and does not return until the port can
    /// be bound again. Repeating the transition makes a mutex held across every poll starve the
    /// configuration thread, while this snapshot handoff stays below a deliberately roomy bound.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn every_shared_socket_close_wakes_the_worker_and_releases_its_port() {
        let first = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = first.local_addr().unwrap();
        let sockets = shared_socket(Some(first));
        let (_reply_tx, reply_rx) = reply_queue(1);
        let (rcon_tx, _rcon_rx) = mpsc::sync_channel(1);
        let (connect_tx, _connect_rx) = mpsc::sync_channel(1);
        let (_routes, route_rx) = mpsc::channel();
        let filters: SharedFilters = Arc::default();
        let lag = SharedLagCvars::default();
        let frames = Arc::new(AtomicU64::default());
        let completed_frames = Arc::new(AtomicU64::default());
        let (frame_pass, _frame_pass_rx) = mpsc::sync_channel(1);
        let wake = FrameWake::new().unwrap();
        sockets.set_wake(wake.clone());
        let log: Sink = Arc::new(|_, _| {});
        let stop = Arc::new(AtomicBool::new(false));
        let (started_tx, started_rx) = mpsc::sync_channel(1);
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let worker_sockets = sockets.clone();
        let worker_wake = wake.clone();
        let worker_stop = Arc::clone(&stop);
        let worker_frames = Arc::clone(&frames);
        let worker = std::thread::spawn(move || {
            let mut lobby = Lobby::new(1, connect_tx, route_rx);
            let mut responder = Responder::new(test_server_info());
            let links = SimLinks {
                replies: &reply_rx,
                rcon: &rcon_tx,
                filters: &filters,
                lag: &lag,
                frames: &worker_frames,
                wake: &worker_wake,
                completed_frames: &completed_frames,
                frame_pass: &frame_pass,
                log: &log,
            };
            let mut seq = SplitSeq::default();
            started_tx.send(()).unwrap();
            done_tx
                .send(run_shared(
                    &worker_sockets,
                    &mut responder,
                    &mut lobby,
                    &links,
                    &mut seq,
                    &worker_stop,
                    Instant::now(),
                ))
                .unwrap();
        });
        started_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("packet worker starts");
        std::thread::sleep(Duration::from_millis(2 * POLL_MS as u64));

        for _ in 0..32 {
            let started = Instant::now();
            sockets.close();
            assert!(
                started.elapsed() < Duration::from_millis(100),
                "NET_Config(FALSE) must not be starved by repeated worker polls"
            );
            let rebound = UdpSocket::bind(addr).expect("NET_Config(FALSE) released the port");
            drop(rebound);
            sockets.open(UdpSocket::bind(addr).expect("restore the next packet pass"));
        }

        stop.store(true, Ordering::Relaxed);
        wake.notify();
        assert!(done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the worker stops")
            .is_ok());
        worker.join().unwrap();
    }

    #[test]
    fn queue_drop_messages_are_developer_only_and_match_the_fixed_console_text() {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&lines);
        let log: Sink = Arc::new(move |level, text| {
            captured.lock().unwrap().push((level, text.to_owned()));
        });
        let from = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), 27005);
        net::report_datagram_drop(&log, false, from, net::DropReason::Oversize);
        net::report_datagram_drop(&log, true, from, net::DropReason::Oversize);
        net::report_datagram_drop(&log, true, from, net::DropReason::ShortSplit { len: 4 });
        net::report_datagram_drop(&log, true, from, net::DropReason::ServerSplit);
        assert_eq!(
            *lines.lock().unwrap(),
            vec![
                (
                    Level::Redirected,
                    "NET_QueuePacket: Oversize packet from 192.0.2.7:27005".to_owned()
                ),
                (
                    Level::Redirected,
                    "Invalid split packet length 4".to_owned()
                ),
                (
                    Level::Redirected,
                    "Someone tries to send split packet to the server".to_owned()
                ),
            ]
        );
    }

    #[test]
    fn lag_pass_takes_a_fresh_datagram_for_each_due_release() {
        let controls = SharedLagCvars::default();
        controls.set(100.0, 0.0, true);
        let mut lag = FakeLag::new(1);
        lag.adjust(0.0, &controls);
        lag.adjust(0.5, &controls);
        let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27005);

        // Thirty-five queued datagrams are due at the next pass.  Five are already in the
        // bounded staging FIFO and forty more wait behind it in the socket source.
        for _ in 0..35 {
            assert!(lag
                .packet(1, 0.0, Some((from, b"queued")), &controls)
                .is_none());
        }
        let mut pending: std::collections::VecDeque<PendingDatagram> = (0..5)
            .map(|_| PendingDatagram {
                from,
                data: b"pending".to_vec(),
            })
            .collect();
        let mut source_behind_pending: std::collections::VecDeque<PendingDatagram> = (0..40)
            .map(|_| PendingDatagram {
                from,
                data: b"socket".to_vec(),
            })
            .collect();
        let mut released = 0;

        let mut next = || {
            Ok(pending
                .pop_front()
                .or_else(|| source_behind_pending.pop_front()))
        };
        let rejected = lag_pass(
            &mut lag,
            1.0,
            &controls,
            &mut next,
            &mut |_| {},
            &mut |_, _| {},
            &mut |_, _| released += 1,
        );

        assert_eq!(rejected, 0);
        assert_eq!(released, 35);
        assert_eq!(pending.len(), 0);
        assert_eq!(
            source_behind_pending.len(),
            9,
            "one pass must take all 36 fresh datagrams needed by the due queue"
        );
    }

    #[test]
    fn lag_pass_drops_full_and_split_datagrams_before_the_lag_list() {
        let controls = SharedLagCvars::default();
        controls.set(100.0, 0.0, true);
        let mut lag = FakeLag::new(1);
        lag.adjust(0.0, &controls);
        lag.adjust(0.5, &controls);
        let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27005);
        let mut input = std::collections::VecDeque::from([
            PendingDatagram {
                from,
                data: vec![0; MAX_RECV],
            },
            PendingDatagram {
                from,
                data: crate::net::NET_HEADER_FLAG_SPLITPACKET
                    .to_le_bytes()
                    .to_vec(),
            },
        ]);
        let mut handled = 0;
        let rejected = lag_pass(
            &mut lag,
            1.0,
            &controls,
            &mut || Ok(input.pop_front()),
            &mut |_| {},
            &mut |_, _| {},
            &mut |_, _| handled += 1,
        );
        assert_eq!(rejected, 2);
        assert_eq!(handled, 0);
        assert!(!lag.has_packets());
    }

    #[test]
    fn a_receive_error_in_the_lag_path_does_not_end_the_packet_pass() {
        let controls = SharedLagCvars::default();
        controls.set(100.0, 0.0, true);
        let mut lag = FakeLag::new(1);
        lag.adjust(0.0, &controls);
        lag.adjust(0.5, &controls);
        let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27005);
        assert!(lag
            .packet(1, 0.0, Some((from, b"due")), &controls)
            .is_none());
        let mut errors = 0;
        let mut released = Vec::new();
        let rejected = lag_pass(
            &mut lag,
            1.0,
            &controls,
            &mut || {
                errors += 1;
                Err(io::Error::from_raw_os_error(crate::net::codes::ENETDOWN))
            },
            &mut |_| {},
            &mut |_, _| {},
            &mut |_, data| released.push(data.to_vec()),
        );
        assert_eq!(rejected, 0);
        assert_eq!(errors, 1, "one packet pass makes one receive attempt");
        assert_eq!(
            released,
            [b"due"],
            "an error still releases due lag packets"
        );
    }

    #[test]
    fn send_replies_splits_a_4000_byte_netchan_packet_before_sending() {
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
        receiver
            .set_read_timeout(Some(std::time::Duration::from_millis(100)))
            .unwrap();
        let to = match receiver.local_addr().unwrap() {
            std::net::SocketAddr::V4(to) => to,
            std::net::SocketAddr::V6(_) => unreachable!(),
        };
        let bytes: Vec<u8> = (0..4000).map(|byte| byte as u8).collect();
        let (tx, rx) = reply_queue(1);
        tx.try_send_packet(Outgoing {
            to,
            data: bytes.clone(),
        })
        .unwrap();
        let log: Sink = Arc::new(|_, _| {});
        let mut seq = SplitSeq::default();
        let (failed, drained, close) =
            send_replies(&sender, &rx, &mut seq, &mut Vec::new(), false, &log);
        assert_eq!(failed, 0);
        assert!(drained);
        assert!(!close);

        let mut pieces = Vec::new();
        let mut buf = [0; MAX_RECV];
        for _ in 0..3 {
            let len = receiver.recv(&mut buf).unwrap();
            pieces.push(buf[..len].to_vec());
        }
        pieces.sort_by_key(|piece| piece[8] >> 4);
        assert_eq!(pieces.len(), 3);
        assert!(pieces
            .iter()
            .all(|piece| net::is_split_packet(piece) && piece.len() <= net::MAX_ROUTEABLE_PACKET));
        let joined = pieces
            .iter()
            .flat_map(|piece| &piece[net::SPLIT_HEADER_LEN..])
            .copied()
            .collect::<Vec<_>>();
        assert_eq!(joined, bytes);
    }
}
