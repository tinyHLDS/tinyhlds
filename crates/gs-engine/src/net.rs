//! UDP socket I/O: batched receive and send, and split-packet framing.
//!
//! Linux and Android use `recvmmsg`/`sendmmsg` (one syscall per batch); other
//! targets move one datagram per call with plain sockets.

use gs_proto::text::Text as _;
use std::collections::VecDeque;
use std::fmt;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use gs_hooks::surface::CvarRef;

use crate::cvars::Cvars;
use crate::log::{Level, Sink};
use gs_proto::strtools::atoi;

unsafe extern "C" {
    fn inet_addr(cp: *const std::ffi::c_char) -> u32;
    #[cfg(unix)]
    fn strerror(errnum: std::ffi::c_int) -> *const std::ffi::c_char;
}

/// Larger messages are split.
pub const MAX_ROUTEABLE_PACKET: usize = 1400;
/// netID, sequenceNumber, packetID.
pub const SPLIT_HEADER_LEN: usize = 9;
pub const SPLIT_SIZE: usize = MAX_ROUTEABLE_PACKET - SPLIT_HEADER_LEN;
pub const NET_HEADER_FLAG_SPLITPACKET: i32 = -2;
/// `MAX_UDP_PACKET`. A datagram that exactly fills this buffer is discarded by `NET_QueuePacket`,
/// because the kernel may have truncated a larger datagram.
pub const MAX_RECV: usize = 4010;
/// Datagrams per recvmmsg or sendmmsg call.
pub const BATCH: usize = 32;

/// The checked-build size failure of NET_TransferRawData.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferTooLarge;

pub fn transfer_raw_data(
    destination: &mut Vec<u8>,
    max_size: usize,
    source: &[u8],
) -> Result<(), TransferTooLarge> {
    if source.len() > max_size {
        return Err(TransferTooLarge);
    }
    destination.clear();
    destination.extend_from_slice(source);
    Ok(())
}

/// `netadr_t::type`, restricted to the address kinds a Linux server can observe.
///
/// IPX is compiled out by the original engine on Linux. Keeping the unused and loopback kinds is
/// important: they do not print or compare like a UDP address.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NetAdr {
    #[default]
    Unused,
    Loopback,
    Broadcast {
        port: u16,
    },
    Ip(SocketAddrV4),
}

impl NetAdr {
    pub fn from_socket(addr: SocketAddrV4) -> Self {
        Self::Ip(addr)
    }

    /// A loopback or unused engine address
    /// has no UDP sockaddr, and `NA_BROADCAST` is the IPv4 limited broadcast address.
    pub fn socket(self) -> Option<SocketAddrV4> {
        match self {
            Self::Ip(addr) => Some(addr),
            Self::Broadcast { port } => Some(SocketAddrV4::new(Ipv4Addr::BROADCAST, port)),
            Self::Unused | Self::Loopback => None,
        }
    }

    pub fn ip(self) -> Option<Ipv4Addr> {
        match self {
            Self::Ip(addr) => Some(*addr.ip()),
            _ => None,
        }
    }
}

pub fn compare_adr(a: NetAdr, b: NetAdr) -> bool {
    match (a, b) {
        (NetAdr::Loopback, NetAdr::Loopback) => true,
        (NetAdr::Ip(a), NetAdr::Ip(b)) => a == b,
        _ => false,
    }
}

pub fn compare_class_b_adr(a: NetAdr, b: NetAdr) -> bool {
    match (a, b) {
        (NetAdr::Loopback, NetAdr::Loopback) => true,
        (NetAdr::Ip(a), NetAdr::Ip(b)) => a.ip().octets()[..2] == b.ip().octets()[..2],
        _ => false,
    }
}

pub fn compare_base_adr(a: NetAdr, b: NetAdr) -> bool {
    match (a, b) {
        (NetAdr::Loopback, NetAdr::Loopback) => true,
        (NetAdr::Ip(a), NetAdr::Ip(b)) => a.ip() == b.ip(),
        _ => false,
    }
}

/// `NET_CompareAdr` for paths that can only receive UDP IPv4 addresses.
#[inline]
pub fn compare_socket_adr(a: SocketAddrV4, b: SocketAddrV4) -> bool {
    compare_adr(NetAdr::Ip(a), NetAdr::Ip(b))
}

/// `NET_CompareBaseAdr` for paths that can only receive UDP IPv4 addresses.
#[inline]
pub fn compare_socket_base_adr(a: SocketAddrV4, b: SocketAddrV4) -> bool {
    compare_base_adr(NetAdr::Ip(a), NetAdr::Ip(b))
}

pub fn adr_to_string(addr: NetAdr) -> String {
    match addr {
        NetAdr::Unused | NetAdr::Broadcast { .. } => String::new(),
        NetAdr::Loopback => "loopback".to_owned(),
        NetAdr::Ip(addr) => format!("{}:{}", addr.ip(), addr.port()),
    }
}

pub fn base_adr_to_string(addr: NetAdr) -> String {
    match addr {
        NetAdr::Unused | NetAdr::Broadcast { .. } => String::new(),
        NetAdr::Loopback => "loopback".to_owned(),
        NetAdr::Ip(addr) => addr.ip().to_string(),
    }
}

/// `NET_AdrToString` for a received or outbound IPv4 datagram.
#[inline]
pub fn socket_adr_to_string(addr: SocketAddrV4) -> String {
    adr_to_string(NetAdr::Ip(addr))
}

impl fmt::Display for NetAdr {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&adr_to_string(*self))
    }
}

#[inline]
pub fn q_ntohs(netshort: u16) -> u16 {
    u16::from_be(netshort)
}

#[inline]
pub fn host_to_net_short(hostshort: u16) -> u16 {
    hostshort.to_be()
}

/// On Windows this is the words of the system for the code.
#[cfg(windows)]
pub fn error_string(code: i32) -> String {
    io::Error::from_raw_os_error(code).to_string()
}

/// On Linux this is the `strerror` side of the original `#if`.
#[cfg(unix)]
pub fn error_string(code: i32) -> String {
    // SAFETY: strerror returns a NUL-terminated static string for this thread's libc; it is
    // read immediately and copied before a later libc call may reuse it.
    unsafe {
        gs_proto::text::decode(std::ffi::CStr::from_ptr(strerror(code)).to_bytes()).into_owned()
    }
}

#[inline]
pub fn is_local_address(addr: NetAdr) -> bool {
    addr == NetAdr::Loopback
}

/// The `char copy[128]` made by NET_StringToSockaddr.  The C function sees a C string,
/// copies at most 127 bytes and always terminates it before it parses the first colon.
fn c_address_copy(text: &str) -> ([u8; 128], usize) {
    let input = text.raw();
    let end = input.iter().position(|&b| b == 0).unwrap_or(input.len());
    let len = end.min(127);
    let mut copy = [0; 128];
    copy[..len].copy_from_slice(&input[..len]);
    (copy, len)
}

/// On Linux the input is bounded before
/// name lookup, exactly as the C stack buffer bounds it, so a long packet cannot make an
/// unbounded resolver request.  `inet_addr` deliberately accepts its legacy numeric forms.
pub fn string_to_sockaddr(text: &str) -> Option<SocketAddrV4> {
    let (mut copy, len) = c_address_copy(text);
    let colon = copy[..len].iter().position(|&b| b == b':');
    let (host_len, port) = match colon {
        Some(i) => {
            copy[i] = 0;
            (i, atoi(&copy[i + 1..len]) as i16 as u16)
        }
        None => (len, 0),
    };
    // SAFETY: `copy` is NUL terminated and remains live for inet_addr's read-only call.
    let numeric = unsafe { inet_addr(copy.as_ptr().cast()) };
    if numeric != u32::MAX {
        return Some(SocketAddrV4::new(
            Ipv4Addr::from(numeric.to_ne_bytes()),
            port,
        ));
    }
    let host = std::str::from_utf8(&copy[..host_len]).ok()?;
    (host, port)
        .to_socket_addrs()
        .ok()?
        .find_map(|addr| match addr {
            SocketAddr::V4(addr) => Some(addr),
            SocketAddr::V6(_) => None,
        })
}

pub fn string_to_netadr(text: &str) -> Option<NetAdr> {
    if text == "localhost" {
        Some(NetAdr::Loopback)
    } else {
        string_to_sockaddr(text).map(NetAdr::Ip)
    }
}

/// The IPv4 form used by socket, log-address and bind callers.  `localhost` is converted
/// back to 127.0.0.1 because those callers cannot carry a `NA_LOOPBACK` address.
pub fn string_to_adr(text: &str) -> Option<SocketAddrV4> {
    match string_to_netadr(text)? {
        NetAdr::Ip(addr) => Some(addr),
        NetAdr::Loopback => Some(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)),
        NetAdr::Unused | NetAdr::Broadcast { .. } => None,
    }
}

/// `MAX_LOOPBACK`. The fifth unread packet overwrites the oldest one.
pub const MAX_LOOPBACK: usize = 4;
/// `NET_MAX_MESSAGE`. It is the storage size of each loopback message.
pub const MAX_LOOPBACK_MESSAGE: usize = 4037;

#[derive(Clone, Debug)]
struct LoopMessage {
    data: Vec<u8>,
}

impl Default for LoopMessage {
    fn default() -> Self {
        Self {
            data: Vec::with_capacity(MAX_LOOPBACK_MESSAGE),
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Loopback {
    msgs: [LoopMessage; MAX_LOOPBACK],
    get: u32,
    send: u32,
}

/// The two `loopbacks` queues. The current server has no local client transport, but plugin and
/// in-process callers need the same order and four-packet overwrite behavior as the original
/// engine.
#[derive(Clone, Debug, Default)]
pub struct Loopbacks {
    queues: [Loopback; 2],
}

/// The checked-build `Sys_Error` condition that a Rust caller can recover from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopPacketTooLarge;

impl Loopbacks {
    /// `to` is intentionally unused by the original too.
    pub fn send(&mut self, source: usize, data: &[u8]) -> Result<(), LoopPacketTooLarge> {
        if data.len() > MAX_LOOPBACK_MESSAGE || source >= self.queues.len() {
            return Err(LoopPacketTooLarge);
        }
        let queue = &mut self.queues[source ^ 1];
        let at = (queue.send as usize) & (MAX_LOOPBACK - 1);
        queue.send = queue.send.wrapping_add(1);
        queue.msgs[at].data.clear();
        queue.msgs[at].data.extend_from_slice(data);
        Ok(())
    }

    pub fn get(&mut self, source: usize, out: &mut Vec<u8>) -> bool {
        let Some(queue) = self.queues.get_mut(source) else {
            return false;
        };
        if queue.send.wrapping_sub(queue.get) > MAX_LOOPBACK as u32 {
            queue.get = queue.send.wrapping_sub(MAX_LOOPBACK as u32);
        }
        if queue.get == queue.send {
            return false;
        }
        let at = (queue.get as usize) & (MAX_LOOPBACK - 1);
        queue.get = queue.get.wrapping_add(1);
        transfer_raw_data(out, MAX_LOOPBACK_MESSAGE, &queue.msgs[at].data).is_ok()
    }
}

/// The cvars the packet thread reads.  Atomics avoid a mutex and allocation for every packet.
#[derive(Default)]
pub struct LagCvars {
    fakelag: AtomicU32,
    fakeloss: AtomicU32,
    cheats: AtomicBool,
    developer: AtomicBool,
    show_packets: AtomicBool,
    frame_paced: AtomicBool,
    rejected_loss: AtomicBool,
    clear: AtomicBool,
    snap: AtomicBool,
}

pub type SharedLagCvars = Arc<LagCvars>;

impl LagCvars {
    pub fn shared() -> SharedLagCvars {
        Arc::new(Self::default())
    }

    pub fn set(&self, fakelag: f32, fakeloss: f32, cheats: bool) {
        self.fakelag.store(fakelag.to_bits(), Ordering::Relaxed);
        self.fakeloss.store(fakeloss.to_bits(), Ordering::Relaxed);
        self.cheats.store(cheats, Ordering::Relaxed);
    }

    /// Publishes whether `Con_DPrintf` reaches the dedicated console. The packet worker owns
    /// the socket, while the simulation thread owns the cvar store.
    pub(crate) fn set_developer(&self, developer: bool) {
        self.developer.store(developer, Ordering::Release);
    }

    pub(crate) fn developer(&self) -> bool {
        self.developer.load(Ordering::Acquire)
    }

    /// Publishes the only `NET_SendLong` verbosity level that prints split pieces.
    pub(crate) fn set_show_packets(&self, show: bool) {
        self.show_packets.store(show, Ordering::Release);
    }

    pub(crate) fn show_packets(&self) -> bool {
        self.show_packets.load(Ordering::Acquire)
    }

    pub(crate) fn values(&self) -> (f32, f32, bool) {
        (
            f32::from_bits(self.fakelag.load(Ordering::Relaxed)),
            f32::from_bits(self.fakeloss.load(Ordering::Relaxed)),
            self.cheats.load(Ordering::Relaxed),
        )
    }

    /// Whether SV_Frame must let the packet worker finish its lag pass before it simulates.
    /// A nonzero cvar matters before the worker has observed its first frame, and a pending snap
    /// must likewise complete without leaving the simulation in a handoff wait.
    pub(crate) fn frame_paced(&self) -> bool {
        f32::from_bits(self.fakelag.load(Ordering::Acquire)) != 0.0
            || self.snap_pending()
            || self.frame_paced.load(Ordering::Acquire)
    }

    pub(crate) fn set_frame_paced(&self, paced: bool) {
        self.frame_paced.store(paced, Ordering::Release);
    }

    pub fn take_rejected_loss(&self) -> bool {
        self.rejected_loss.swap(false, Ordering::Relaxed)
    }

    /// Requests that the packet thread discard every delayed datagram.
    pub fn request_clear(&self) {
        self.clear.store(true, Ordering::Relaxed);
    }

    fn take_clear_request(&self) -> bool {
        self.clear.swap(false, Ordering::Relaxed)
    }

    /// Makes the next packet-thread adjustment apply the original cheats-off reset at once.
    pub(crate) fn request_snap(&self) {
        self.snap.store(true, Ordering::Release);
    }

    pub(crate) fn snap_pending(&self) -> bool {
        self.snap.load(Ordering::Acquire)
    }

    fn take_snap(&self) -> bool {
        self.snap.swap(false, Ordering::Acquire)
    }

    pub(crate) fn reject_loss(&self) {
        self.rejected_loss.store(true, Ordering::Relaxed);
    }
}

#[derive(Clone, Debug)]
pub struct LaggedPacket {
    pub from: SocketAddrV4,
    pub data: Vec<u8>,
    received: f32,
}

/// The `g_pLagData`, `gFakeLag`, and `losscount` state.
#[derive(Debug)]
pub struct FakeLag {
    last_time: Option<f64>,
    fake_lag: f32,
    packets: [VecDeque<LaggedPacket>; 3],
    loss_count: [i32; 3],
    random: crate::rng::ServerRng,
}

impl FakeLag {
    pub fn new(seed: u64) -> Self {
        Self {
            last_time: None,
            fake_lag: 0.0,
            packets: std::array::from_fn(|_| VecDeque::new()),
            loss_count: [0; 3],
            random: crate::rng::ServerRng::new(seed),
        }
    }

    #[allow(clippy::manual_clamp)] // The original assigns +0.0 for a negative zero dt; f64::clamp keeps it.
    pub fn adjust(&mut self, realtime: f64, controls: &LagCvars) {
        let mut dt = self.last_time.map_or(0.0, |last| realtime - last);
        // These are the two original comparisons: they leave a NaN as NaN too.
        if dt <= 0.0 {
            dt = 0.0;
        } else if dt > 0.1 {
            dt = 0.1;
        }
        self.last_time = Some(realtime);
        let (fakelag, _, cheats) = controls.values();
        if cheats || fakelag == 0.0 {
            if fakelag != self.fake_lag {
                let diff = fakelag - self.fake_lag;
                let mut converge = (dt * 200.0) as f32;
                if diff.abs() < converge {
                    converge = diff.abs();
                }
                if diff < 0.0 {
                    converge = -converge;
                }
                self.fake_lag += converge;
            }
        } else {
            self.fake_lag = 0.0;
        }
        if controls.take_snap() {
            self.fake_lag = 0.0;
        }
    }

    #[inline]
    pub fn active(&self) -> bool {
        self.fake_lag > 0.0
    }

    #[inline]
    pub fn has_packets(&self) -> bool {
        self.packets.iter().any(|packets| !packets.is_empty())
    }

    fn clear_lagged(&mut self) {
        self.packets.iter_mut().for_each(VecDeque::clear);
    }

    fn add_to_lagged(&mut self, source: usize, from: SocketAddrV4, data: &[u8], received: f32) {
        // A Rust queue entry is freshly allocated here, so the original's linked-entry diagnostic
        // cannot occur; `push_back` preserves the C list's insertion order.
        self.packets[source].push_back(LaggedPacket {
            from,
            data: data.to_vec(),
            received,
        });
    }

    /// The one `RandomLong(0, 100)` happens only
    /// for a new packet, cheats on, and a positive fakeloss value, in that exact branch.
    pub fn packet(
        &mut self,
        source: usize,
        realtime: f64,
        packet: Option<(SocketAddrV4, &[u8])>,
        controls: &LagCvars,
    ) -> Option<LaggedPacket> {
        if controls.take_clear_request() {
            self.clear_lagged();
        }
        if source >= self.packets.len() {
            return None;
        }
        // `NET_LagPacket` first assigns the double `realtime` to the original's `float curtime`;
        // both the stored arrival time and deadline begin with that same rounding.
        let curtime = realtime as f32;
        if self.fake_lag <= 0.0 {
            self.clear_lagged();
            return packet.map(|(from, data)| LaggedPacket {
                from,
                data: data.to_vec(),
                received: curtime,
            });
        }
        if let Some((from, data)) = packet {
            let (_, fakeloss, cheats) = controls.values();
            if fakeloss != 0.0 {
                if cheats {
                    self.loss_count[source] = self.loss_count[source].wrapping_add(1);
                    if fakeloss <= 0.0 {
                        let interval = gs_proto::delta::d2i32(f64::from(fakeloss.abs())).max(2);
                        if self.loss_count[source] % interval == 0 {
                            return None;
                        }
                    } else {
                        // the original engine draws the simulation's RandomLong stream here. The
                        // packet worker cannot ask that stream before deciding whether to queue
                        // this packet: fake lag makes the simulation wait for this worker each
                        // frame.
                        if self.random.below(101) as f32 <= fakeloss {
                            return None;
                        }
                    }
                } else {
                    controls.reject_loss();
                }
            }
            self.add_to_lagged(source, from, data, curtime);
        }
        let deadline = f64::from(curtime) - f64::from(self.fake_lag) / 1000.0;
        self.packets[source]
            .front()
            .is_some_and(|packet| f64::from(packet.received) <= deadline)
            .then(|| self.packets[source].pop_front())
            .flatten()
    }
}

/// The socket and the nonfatal option warnings from `NET_IPSocket`.
pub struct OpenedServerSocket {
    pub socket: UdpSocket,
    /// `Con_Printf` failures from post-bind options.
    pub warnings: Vec<String>,
    /// `Con_DPrintf` failures from post-bind options.
    pub debug_warnings: Vec<String>,
}

/// The `NET_IPSocket` operation that failed before the socket was bound. Each operation has its own
/// the original diagnostic, so retaining it here keeps the dedicated console text exact.
#[derive(Debug)]
pub enum ServerSocketError {
    Socket(io::Error),
    Nonblocking(io::Error),
    Broadcast(io::Error),
    ReuseAddr(io::Error),
    Tos(io::Error),
    Bind(io::Error),
}

impl ServerSocketError {
    pub fn kind(&self) -> io::ErrorKind {
        match self {
            Self::Socket(error)
            | Self::Nonblocking(error)
            | Self::Broadcast(error)
            | Self::ReuseAddr(error)
            | Self::Tos(error)
            | Self::Bind(error) => error.kind(),
        }
    }

    pub fn error(&self) -> &io::Error {
        match self {
            Self::Socket(error)
            | Self::Nonblocking(error)
            | Self::Broadcast(error)
            | Self::ReuseAddr(error)
            | Self::Tos(error)
            | Self::Bind(error) => error,
        }
    }

    pub fn diagnostic(&self) -> &'static str {
        match self {
            Self::Socket(_) => "socket",
            Self::Nonblocking(_) => "ioctl FIONBIO",
            Self::Broadcast(_) => "setsockopt SO_BROADCAST",
            Self::ReuseAddr(_) => "setsockopt SO_REUSEADDR",
            Self::Tos(_) => "setsockopt IP_TOS",
            Self::Bind(_) => "bind",
        }
    }
}

impl std::fmt::Display for ServerSocketError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.error().fmt(out)
    }
}

impl std::error::Error for ServerSocketError {}

/// Opens the dedicated server socket with the switches absent from the command line.
pub fn open_server_socket(
    addr: SocketAddrV4,
    reuse: bool,
    tos: bool,
) -> Result<UdpSocket, ServerSocketError> {
    Ok(open_server_socket_with_options(addr, reuse, tos, false)?.socket)
}

/// The server's UDP socket. `reuse`, `tos`, and `loopback` are the command-line switches of the
/// same name. The warnings are the two post-bind option failures which the original leaves open.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn open_server_socket_with_options(
    addr: SocketAddrV4,
    reuse: bool,
    tos: bool,
    loopback: bool,
) -> Result<OpenedServerSocket, ServerSocketError> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let check = |ret: libc::c_int| match ret {
        -1 => Err(io::Error::last_os_error()),
        n => Ok(n),
    };
    // SAFETY: `socket` takes no pointers, and the new descriptor has no other owner.
    let sock = unsafe {
        let fd = check(libc::socket(
            libc::AF_INET,
            libc::SOCK_DGRAM | libc::SOCK_CLOEXEC,
            0,
        ))
        .map_err(ServerSocketError::Socket)?;
        UdpSocket::from_raw_fd(fd)
    };
    // FIONBIO is the first option NET_IPSocket sets, before broadcast and bind.
    sock.set_nonblocking(true)
        .map_err(ServerSocketError::Nonblocking)?;
    let option = |level, name, value: libc::c_int| {
        // SAFETY: the kernel reads one c_int from `value`, which outlives the call.
        check(unsafe {
            libc::setsockopt(
                sock.as_raw_fd(),
                level,
                name,
                std::ptr::addr_of!(value).cast(),
                std::mem::size_of::<libc::c_int>() as libc::socklen_t,
            )
        })
    };
    sock.set_broadcast(true)
        .map_err(ServerSocketError::Broadcast)?;
    if reuse {
        option(libc::SOL_SOCKET, libc::SO_REUSEADDR, 1).map_err(ServerSocketError::ReuseAddr)?;
    }
    if tos {
        option(libc::IPPROTO_IP, libc::IP_TOS, libc::IPTOS_LOWDELAY.into())
            .map_err(ServerSocketError::Tos)?;
    }
    // SAFETY: sockaddr_in is a plain C struct that all-zero bytes make valid. `bind` reads
    // it for the size passed, and it outlives the call.
    check(unsafe {
        let mut sa: libc::sockaddr_in = std::mem::zeroed();
        sa.sin_family = libc::AF_INET as libc::sa_family_t;
        sa.sin_port = addr.port().to_be();
        sa.sin_addr.s_addr = u32::from_ne_bytes(addr.ip().octets());
        libc::bind(
            sock.as_raw_fd(),
            std::ptr::addr_of!(sa).cast(),
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        )
    })
    .map_err(ServerSocketError::Bind)?;
    let mut warnings = Vec::new();
    let mut debug_warnings = Vec::new();
    if let Err(error) = sock.set_multicast_loop_v4(loopback) {
        debug_warnings.push(format!(
            "WARNING: UDP_OpenSocket: port {} setsockopt IP_MULTICAST_LOOP: {}",
            addr.port(),
            socket_error(&error)
        ));
    }
    // Routers may split a large packet: the server does not look for the path's limit.
    if let Err(error) = option(
        libc::IPPROTO_IP,
        libc::IP_MTU_DISCOVER,
        libc::IP_PMTUDISC_DONT,
    ) {
        warnings.push(format!(
            "WARNING: UDP_OpenSocket: port {}  setsockopt IP_MTU_DISCOVER: {}",
            addr.port(),
            socket_error(&error)
        ));
    }
    Ok(OpenedServerSocket {
        socket: sock,
        warnings,
        debug_warnings,
    })
}

fn socket_error(error: &io::Error) -> String {
    error
        .raw_os_error()
        .map_or_else(|| error.to_string(), error_string)
}

/// Without the Linux socket calls, `-reuse` and `-tos` have no effect.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn open_server_socket_with_options(
    addr: SocketAddrV4,
    _reuse: bool,
    _tos: bool,
    loopback: bool,
) -> Result<OpenedServerSocket, ServerSocketError> {
    let sock = UdpSocket::bind(addr).map_err(ServerSocketError::Bind)?;
    sock.set_nonblocking(true)
        .map_err(ServerSocketError::Nonblocking)?;
    sock.set_broadcast(true)
        .map_err(ServerSocketError::Broadcast)?;
    let mut warnings = Vec::new();
    let mut debug_warnings = Vec::new();
    if let Err(error) = sock.set_multicast_loop_v4(loopback) {
        debug_warnings.push(format!(
            "WARNING: UDP_OpenSocket: port {} setsockopt IP_MULTICAST_LOOP: {}",
            addr.port(),
            socket_error(&error)
        ));
    }
    #[cfg(windows)]
    warnings.extend(crate::win::tune_socket(&sock));
    Ok(OpenedServerSocket {
        socket: sock,
        warnings,
        debug_warnings,
    })
}

/// The `NET_OpenIP` port choice from its cvars. Without a good one, `hostport.value` becomes
/// `port.value`; the original deliberately leaves `hostport.string` alone.
pub fn server_port(cvars: &mut Cvars) -> i32 {
    let read = |cvars: &Cvars, name| cvars.float(CvarRef::Name(name)) as i32;
    for name in ["ip_hostport", "hostport"] {
        let port = read(cvars, name);
        if check_port(port) {
            return port;
        }
    }
    let port = read(cvars, "port");
    cvars.write_value(CvarRef::Name("hostport"), port as f32);
    port
}

fn check_port(port: i32) -> bool {
    (1..=i32::from(u16::MAX)).contains(&port)
}

/// The address the server binds for the `ip` cvar: any address for `localhost` and for a name that
/// does not resolve. This is the `NET_IPSocket` branch.
pub fn bind_ip(ip: &str) -> Ipv4Addr {
    if ip.is_empty() || ip.eq_ignore_ascii_case("localhost") {
        return Ipv4Addr::UNSPECIFIED;
    }
    string_to_adr(ip).map_or(Ipv4Addr::UNSPECIFIED, |a| *a.ip())
}

/// The `NET_GetLocalAddress` hostname result for the `ip` cvar, or its unresolved name.
pub fn local_ip(ip: &str) -> Result<Ipv4Addr, String> {
    let name = if ip == "localhost" {
        host_name()
    } else {
        ip.to_string()
    };
    match string_to_adr(&name) {
        Some(addr) => Ok(*addr.ip()),
        None => Err(name),
    }
}

#[cfg(unix)]
fn host_name() -> String {
    let mut buf = [0u8; 512];
    // SAFETY: gethostname writes at most the length passed. The last byte stays 0.
    unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len() - 1) };
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    gs_proto::text::decode(&buf[..end]).into_owned()
}

/// Windows keeps the name of the computer in this variable of every process.
#[cfg(not(unix))]
fn host_name() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "localhost".to_string())
}

/// One received datagram slot, reused by every batch.
pub struct RecvBatch {
    pub(crate) bufs: Vec<[u8; MAX_RECV]>,
    pub(crate) lens: Vec<usize>,
    pub(crate) addrs: Vec<SocketAddrV4>,
    pub(crate) count: usize,
}

impl RecvBatch {
    pub fn new(slots: usize) -> Self {
        Self {
            bufs: vec![[0; MAX_RECV]; slots],
            lens: vec![0; slots],
            addrs: vec![SocketAddrV4::new(std::net::Ipv4Addr::UNSPECIFIED, 0); slots],
            count: 0,
        }
    }

    /// The datagrams the last `recv_batch` call filled, in arrival order.
    pub fn iter(&self) -> impl Iterator<Item = (SocketAddrV4, &[u8])> + '_ {
        (0..self.count).map(move |i| (self.addrs[i], &self.bufs[i][..self.lens[i]]))
    }
}

/// A datagram ready to leave: one framed piece of a message.
#[derive(Clone, Debug)]
pub struct Outgoing {
    pub to: SocketAddrV4,
    pub data: Vec<u8>,
}

/// One failed `NET_SendPacket` message. A split message contributes only its first failed piece,
/// because the original abandons its remaining pieces after that sendto error.
#[derive(Debug)]
pub struct SendFailure {
    to: SocketAddrV4,
    error: io::Error,
}

/// The outcome of a batched `NET_SendPacket` pass. The original engine makes one send attempt per
/// packet; Linux batches uninterrupted successes, then resumes at the next message after an error.
#[derive(Debug)]
pub struct SendBatch {
    sent: usize,
    failures: Vec<SendFailure>,
}

impl SendBatch {
    pub fn sent(&self) -> usize {
        self.sent
    }

    pub fn failures(&self) -> &[SendFailure] {
        &self.failures
    }
}

/// The socket errors that the server tells apart.
pub(crate) mod codes {
    #[cfg(all(test, unix))]
    pub(crate) use libc::{EACCES, ENETDOWN};
    #[cfg(unix)]
    pub(crate) use libc::{EADDRNOTAVAIL, ECONNREFUSED, ECONNRESET, EMSGSIZE, EWOULDBLOCK};
    #[cfg(all(test, windows))]
    pub(crate) use windows_sys::Win32::Networking::WinSock::{
        WSAEACCES as EACCES, WSAENETDOWN as ENETDOWN,
    };
    #[cfg(windows)]
    pub(crate) use windows_sys::Win32::Networking::WinSock::{
        WSAEADDRNOTAVAIL as EADDRNOTAVAIL, WSAECONNREFUSED as ECONNREFUSED,
        WSAECONNRESET as ECONNRESET, WSAEMSGSIZE as EMSGSIZE, WSAEWOULDBLOCK as EWOULDBLOCK,
    };
}

/// The dedicated-server `NET_SendPacket` errors that are deliberately silent, or the precise
/// console line it prints for an error an administrator can act on.
pub fn send_packet_error(error: &io::Error, to: SocketAddrV4) -> Option<String> {
    let code = error.raw_os_error()?;
    if code == codes::EWOULDBLOCK || code == codes::ECONNREFUSED || code == codes::ECONNRESET {
        return None;
    }
    if code == codes::EADDRNOTAVAIL && *to.ip() == Ipv4Addr::BROADCAST {
        return None;
    }
    Some(format!("NET_SendPacket: ERROR: {}", error_string(code)))
}

/// Prints every recoverable dedicated-server send error once, as `NET_SendPacket` does.
pub fn report_send_errors(log: &Sink, sent: &SendBatch) {
    for failure in sent.failures() {
        if let Some(text) = send_packet_error(&failure.error, failure.to) {
            log(Level::Info, &text);
        }
    }
}

/// Prints a recoverable dedicated-server receive error at the original output level. `EMSGSIZE` is
/// `Con_DPrintf`; the other non-silent errors are `Con_Printf` and must never end the server.
pub fn report_receive_error(log: &Sink, developer: bool, error: &io::Error) {
    let Some(code) = error.raw_os_error() else {
        return;
    };
    if code == codes::EWOULDBLOCK || code == codes::ECONNREFUSED || code == codes::ECONNRESET {
        return;
    }
    if code == codes::EMSGSIZE {
        if developer {
            log(
                Level::Redirected,
                "NET_QueuePacket: Ignoring oversized network message",
            );
        }
        return;
    }
    log(
        Level::Info,
        &format!("NET_QueuePacket: {}", error_string(code)),
    );
}

/// The i386 `long gSequenceNumber`. It starts at 1 and skips to 2 before its first use.
pub struct SplitSeq(i32);

impl Default for SplitSeq {
    fn default() -> Self {
        Self(1)
    }
}

impl SplitSeq {
    fn next(&mut self) -> i32 {
        self.0 = self.0.wrapping_add(1);
        if self.0 < 0 {
            self.0 = 1;
        }
        self.0
    }
}

/// a message longer than MAX_ROUTEABLE_PACKET
/// goes out as pieces, each with the split header. Shorter messages go out whole.
/// Each piece's packetID is `(number << 4) + count`.
pub fn frame(seq: &mut SplitSeq, to: SocketAddrV4, msg: &[u8], out: &mut Vec<Outgoing>) {
    frame_inner(seq, to, msg, out, None);
}

/// `frame` with NET_SendLong's `net_showpackets 4` developer diagnostic. The false branch
/// goes straight to the normal hot path, so the disabled cvar has no per-piece work.
pub fn frame_with_log(
    seq: &mut SplitSeq,
    to: SocketAddrV4,
    msg: &[u8],
    out: &mut Vec<Outgoing>,
    show_packets: bool,
    log: &Sink,
) {
    if show_packets {
        frame_inner(seq, to, msg, out, Some(log));
    } else {
        frame(seq, to, msg, out);
    }
}

fn frame_inner(
    seq: &mut SplitSeq,
    to: SocketAddrV4,
    msg: &[u8],
    out: &mut Vec<Outgoing>,
    log: Option<&Sink>,
) {
    if msg.len() <= MAX_ROUTEABLE_PACKET {
        out.push(Outgoing {
            to,
            data: msg.to_vec(),
        });
        return;
    }
    let count = msg.len().div_ceil(SPLIT_SIZE);
    let sequence = seq.next();
    for (number, piece) in msg.chunks(SPLIT_SIZE).enumerate() {
        if let Some(log) = log {
            log(
                Level::Redirected,
                &format!(
                    "Sending split {} of {count} with {} bytes and seq {sequence} to {}",
                    number + 1,
                    piece.len(),
                    socket_adr_to_string(to)
                ),
            );
        }
        let mut data = Vec::with_capacity(SPLIT_HEADER_LEN + piece.len());
        data.extend_from_slice(&NET_HEADER_FLAG_SPLITPACKET.to_le_bytes());
        data.extend_from_slice(&sequence.to_le_bytes());
        data.push(((number << 4) + count) as u8);
        data.extend_from_slice(piece);
        out.push(Outgoing { to, data });
    }
}

/// `frame` for a packet that is built already: a short one moves to `out` without a copy.
pub fn frame_owned(seq: &mut SplitSeq, packet: Outgoing, out: &mut Vec<Outgoing>) {
    if packet.data.len() <= MAX_ROUTEABLE_PACKET {
        out.push(packet);
    } else {
        frame(seq, packet.to, &packet.data, out);
    }
}

/// `frame_owned` with NET_SendLong's developer diagnostic for split connectionless replies.
pub fn frame_owned_with_log(
    seq: &mut SplitSeq,
    packet: Outgoing,
    out: &mut Vec<Outgoing>,
    show_packets: bool,
    log: &Sink,
) {
    if packet.data.len() <= MAX_ROUTEABLE_PACKET {
        out.push(packet);
    } else {
        frame_with_log(seq, packet.to, &packet.data, out, show_packets, log);
    }
}

/// True when a datagram starts with `NET_HEADER_FLAG_SPLITPACKET`. Short data is ordinary non-split
/// input; this mirrors the original check without its unaligned four-byte dereference.
#[inline]
pub fn is_split_packet(data: &[u8]) -> bool {
    data.starts_with(&NET_HEADER_FLAG_SPLITPACKET.to_le_bytes())
}

/// The fixed dedicated-server reasons that `NET_QueuePacket` discards a datagram before it
/// reaches fake lag or a connection parser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropReason {
    Oversize,
    ShortSplit { len: usize },
    ServerSplit,
}

/// The fixed dedicated-server branch of `NET_QueuePacket` decides this exactly once.
#[inline]
pub fn server_refuses_datagram(data: &[u8]) -> Option<DropReason> {
    if data.len() == MAX_RECV {
        return Some(DropReason::Oversize);
    }
    if !is_split_packet(data) {
        return None;
    }
    if data.len() < SPLIT_HEADER_LEN {
        Some(DropReason::ShortSplit { len: data.len() })
    } else {
        Some(DropReason::ServerSplit)
    }
}

/// The fixed-side `Con_NetPrintf` diagnostic, which is `Con_DPrintf` with the engine fixes.
pub fn report_datagram_drop(log: &Sink, developer: bool, from: SocketAddrV4, reason: DropReason) {
    if !developer {
        return;
    }
    let text = match reason {
        DropReason::Oversize => format!(
            "NET_QueuePacket: Oversize packet from {}",
            socket_adr_to_string(from)
        ),
        DropReason::ShortSplit { len } => format!("Invalid split packet length {len}"),
        DropReason::ServerSplit => "Someone tries to send split packet to the server".to_owned(),
    };
    log(Level::Redirected, &text);
}

/// Waits up to `timeout_ms` for datagrams, then fills `batch` with every one that is ready.
/// Returns how many arrived. Zero means the timeout passed.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn recv_batch(sock: &UdpSocket, batch: &mut RecvBatch, timeout_ms: i32) -> io::Result<usize> {
    use std::os::fd::AsRawFd;
    let fd = sock.as_raw_fd();
    batch.count = 0;
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: pfd is one valid pollfd for the call's duration.
    let ready = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
    if ready < 0 {
        let err = io::Error::last_os_error();
        return if err.kind() == io::ErrorKind::Interrupted {
            Ok(0)
        } else {
            Err(err)
        };
    }
    if ready == 0 {
        return Ok(0);
    }

    let slots = batch.bufs.len();
    let mut iov: Vec<libc::iovec> = batch
        .bufs
        .iter_mut()
        .map(|b| libc::iovec {
            iov_base: b.as_mut_ptr().cast(),
            iov_len: MAX_RECV,
        })
        .collect();
    // SAFETY: an all-zero sockaddr_in and mmsghdr are valid placeholders; every
    // field the kernel reads is set below.
    let mut addrs: Vec<libc::sockaddr_in> = vec![unsafe { std::mem::zeroed() }; slots];
    let mut msgs: Vec<libc::mmsghdr> = vec![unsafe { std::mem::zeroed() }; slots];
    for i in 0..slots {
        msgs[i].msg_hdr.msg_name = (&mut addrs[i] as *mut libc::sockaddr_in).cast();
        msgs[i].msg_hdr.msg_namelen = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
        msgs[i].msg_hdr.msg_iov = &mut iov[i];
        msgs[i].msg_hdr.msg_iovlen = 1;
    }
    // SAFETY: msgs, iov and addrs stay alive and unmoved for the call; each
    // msg_name and msg_iov points at an element of them or of batch.bufs.
    let got = unsafe {
        libc::recvmmsg(
            fd,
            msgs.as_mut_ptr(),
            slots as libc::c_uint,
            // glibc takes the flags as c_int, musl as c_uint.
            libc::MSG_DONTWAIT as _,
            std::ptr::null_mut(),
        )
    };
    if got < 0 {
        let err = io::Error::last_os_error();
        return match err.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(0),
            _ => Err(err),
        };
    }
    let got = got as usize;
    for i in 0..got {
        batch.lens[i] = (msgs[i].msg_len as usize).min(MAX_RECV);
        batch.addrs[i] = sockaddr_to_v4(&addrs[i]);
    }
    batch.count = got;
    Ok(got)
}

/// Takes one already-queued UDP datagram without waiting.
///
/// Lag mode calls this once for each `NET_GetPacket` attempt. It deliberately does not use a
/// staged batch: `NET_QueuePacket` gives every attempt one fresh kernel datagram, and the lag
/// list gives that datagram its timestamp only at that point.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn recv_one(
    sock: &UdpSocket,
    buf: &mut [u8; MAX_RECV],
) -> io::Result<Option<(SocketAddrV4, usize)>> {
    use std::os::fd::AsRawFd;

    // SAFETY: zero is a valid initial sockaddr_in; recvfrom writes at most `from_len` bytes.
    let mut from: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    let mut from_len = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
    // SAFETY: `buf` and `from` remain live and writable for recvfrom, and their passed sizes
    // describe the complete arrays/structs.
    let got = unsafe {
        libc::recvfrom(
            sock.as_raw_fd(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            libc::MSG_DONTWAIT,
            std::ptr::addr_of_mut!(from).cast(),
            &mut from_len,
        )
    };
    if got >= 0 {
        return Ok(Some((sockaddr_to_v4(&from), got as usize)));
    }
    match io::Error::last_os_error().kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(None),
        _ => Err(io::Error::last_os_error()),
    }
}

fn split_message_end(out: &[Outgoing], at: usize) -> usize {
    let packet = &out[at];
    if packet.data.len() < SPLIT_HEADER_LEN || !is_split_packet(&packet.data) {
        return at + 1;
    }
    let sequence = &packet.data[4..8];
    let mut end = at + 1;
    while end < out.len()
        && out[end].to == packet.to
        && out[end].data.len() >= SPLIT_HEADER_LEN
        && is_split_packet(&out[end].data)
        && out[end].data[4..8] == *sequence
    {
        end += 1;
    }
    end
}

/// Batches uninterrupted successes. A failed datagram and the rest of that split message are
/// discarded, exactly as `NET_SendLong` returns to the next `NET_SendPacket` caller.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn send_batch(sock: &UdpSocket, out: &[Outgoing]) -> SendBatch {
    use std::os::fd::AsRawFd;
    let fd = sock.as_raw_fd();
    let mut iov: Vec<libc::iovec> = out
        .iter()
        .map(|o| libc::iovec {
            iov_base: o.data.as_ptr() as *mut libc::c_void,
            iov_len: o.data.len(),
        })
        .collect();
    // SAFETY: an all-zero sockaddr_in and mmsghdr are valid placeholders; every
    // field the kernel reads is set below.
    let mut addrs: Vec<libc::sockaddr_in> = vec![unsafe { std::mem::zeroed() }; out.len()];
    let mut msgs: Vec<libc::mmsghdr> = vec![unsafe { std::mem::zeroed() }; out.len()];
    for (i, o) in out.iter().enumerate() {
        addrs[i] = v4_to_sockaddr(o.to);
        msgs[i].msg_hdr.msg_name = (&mut addrs[i] as *mut libc::sockaddr_in).cast();
        msgs[i].msg_hdr.msg_namelen = std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t;
        msgs[i].msg_hdr.msg_iov = &mut iov[i];
        msgs[i].msg_hdr.msg_iovlen = 1;
    }
    let mut sent = 0;
    let mut at = 0;
    let mut failures = Vec::new();
    while at < out.len() {
        // SAFETY: the pointers in msgs[at..] reference the live vectors above.
        let r = unsafe {
            libc::sendmmsg(
                fd,
                msgs[at..].as_mut_ptr(),
                (out.len() - at) as libc::c_uint,
                // glibc and musl differ in the type of the flags.
                libc::MSG_DONTWAIT as _,
            )
        };
        if r > 0 {
            let n = r as usize;
            at += n;
            sent += n;
            continue;
        }
        if r < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        let error = if r < 0 {
            io::Error::last_os_error()
        } else {
            io::Error::other("sendmmsg sent no datagram")
        };
        failures.push(SendFailure {
            to: out[at].to,
            error,
        });
        at = split_message_end(out, at);
    }
    SendBatch { sent, failures }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn sockaddr_to_v4(sa: &libc::sockaddr_in) -> SocketAddrV4 {
    // s_addr holds the address octets in memory order; port is in network order.
    SocketAddrV4::new(
        std::net::Ipv4Addr::from(sa.sin_addr.s_addr.to_ne_bytes()),
        u16::from_be(sa.sin_port),
    )
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn v4_to_sockaddr(to: SocketAddrV4) -> libc::sockaddr_in {
    // SAFETY: sockaddr_in is plain old data; zero is a valid value.
    let mut sa: libc::sockaddr_in = unsafe { std::mem::zeroed() };
    sa.sin_family = libc::AF_INET as libc::sa_family_t;
    sa.sin_port = to.port().to_be();
    sa.sin_addr.s_addr = u32::from_ne_bytes(to.ip().octets());
    sa
}

// Kept compiled for unit tests on Linux: the iOS/macOS fallback shares a socket between its
// nonblocking lag read and its timed bulk read, so its socket-state contract needs coverage here.
#[cfg(any(not(any(target_os = "linux", target_os = "android", windows)), test))]
mod portable {
    use super::*;

    /// Portable fallback: one datagram per call, with a read timeout.
    pub(crate) fn recv_batch(
        sock: &UdpSocket,
        batch: &mut RecvBatch,
        timeout_ms: i32,
    ) -> io::Result<usize> {
        batch.count = 0;
        sock.set_nonblocking(false)?;
        sock.set_read_timeout(Some(std::time::Duration::from_millis(
            timeout_ms.max(1) as u64
        )))?;
        match sock.recv_from(&mut batch.bufs[0]) {
            Ok((len, from)) => {
                if let SocketAddr::V4(from) = from {
                    batch.lens[0] = len;
                    batch.addrs[0] = from;
                    batch.count = 1;
                    Ok(1)
                } else {
                    Ok(0)
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Ok(0)
            }
            Err(e) => Err(e),
        }
    }

    /// Portable one-datagram fallback for the lag-mode `NET_GetPacket` attempt.
    pub(crate) fn recv_one(
        sock: &UdpSocket,
        buf: &mut [u8; MAX_RECV],
    ) -> io::Result<Option<(SocketAddrV4, usize)>> {
        sock.set_nonblocking(true)?;
        match sock.recv_from(buf) {
            Ok((len, SocketAddr::V4(from))) => Ok(Some((from, len))),
            Ok((_, SocketAddr::V6(_))) => Ok(None),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
pub fn recv_batch(sock: &UdpSocket, batch: &mut RecvBatch, timeout_ms: i32) -> io::Result<usize> {
    portable::recv_batch(sock, batch, timeout_ms)
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
pub fn recv_one(
    sock: &UdpSocket,
    buf: &mut [u8; MAX_RECV],
) -> io::Result<Option<(SocketAddrV4, usize)>> {
    portable::recv_one(sock, buf)
}

#[cfg(windows)]
pub fn recv_batch(sock: &UdpSocket, batch: &mut RecvBatch, timeout_ms: i32) -> io::Result<usize> {
    crate::win::recv_batch(sock, batch, timeout_ms)
}

#[cfg(windows)]
pub fn recv_one(
    sock: &UdpSocket,
    buf: &mut [u8; MAX_RECV],
) -> io::Result<Option<(SocketAddrV4, usize)>> {
    crate::win::recv_one(sock, buf)
}

/// Portable fallback: one `send_to` per datagram.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn send_batch(sock: &UdpSocket, out: &[Outgoing]) -> SendBatch {
    let mut sent = 0;
    let mut at = 0;
    let mut failures = Vec::new();
    if let Err(error) = sock.set_nonblocking(true) {
        if let Some(first) = out.first() {
            failures.push(SendFailure {
                to: first.to,
                error,
            });
        }
        return SendBatch { sent, failures };
    }
    while at < out.len() {
        match sock.send_to(&out[at].data, out[at].to) {
            Ok(_) => {
                sent += 1;
                at += 1;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                failures.push(SendFailure {
                    to: out[at].to,
                    error,
                });
                at = split_message_end(out, at);
            }
        }
    }
    SendBatch { sent, failures }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_lag_read_keeps_the_bulk_reader_timed() {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut one = [0; MAX_RECV];
        assert!(portable::recv_one(&socket, &mut one).unwrap().is_none());

        let mut batch = RecvBatch::new(1);
        let start = std::time::Instant::now();
        assert_eq!(portable::recv_batch(&socket, &mut batch, 10).unwrap(), 0);
        assert!(
            start.elapsed() >= std::time::Duration::from_millis(5),
            "the batch reader returned immediately after a portable lag read"
        );
    }

    #[test]
    fn the_server_port_follows_the_three_port_cvars() {
        let mut cvars = Cvars::engine();
        let hostport = CvarRef::Name("hostport");
        // An invalid hostport falls through to the `port` cvar.
        cvars.set_float(hostport, 70000.0);
        assert_eq!(server_port(&mut cvars), 27015);
        assert_eq!(cvars.float(hostport), 27015.0);
        cvars.set_float(hostport, 27116.0);
        assert_eq!(server_port(&mut cvars), 27116);
        cvars.set_float(CvarRef::Name("ip_hostport"), 27117.0);
        assert_eq!(server_port(&mut cvars), 27117);
    }

    /// NET_OpenIP copies the fallback only into cvar_t::value.  NET_IPSocket then gives -1
    /// PORT_ANY its special meaning and otherwise hands htons the low u_short, while the console still sees the original cvar string.
    #[test]
    fn fallback_port_keeps_the_cvar_text_and_the_c_socket_integer() {
        let mut cvars = Cvars::engine();
        let hostport = CvarRef::Name("hostport");
        cvars.set_string(CvarRef::Name("port"), "-1");
        assert_eq!(server_port(&mut cvars), -1);
        assert_eq!(cvars.float(hostport), -1.0);
        assert_eq!(cvars.string(hostport), "0");

        cvars.set_string(CvarRef::Name("port"), "70000");
        cvars.write_value(hostport, 0.0);
        assert_eq!(server_port(&mut cvars), 70000);
        assert_eq!(server_port(&mut cvars) as u16, 4464);
        assert_eq!(cvars.string(hostport), "0");
    }

    #[test]
    fn socket_open_failures_keep_their_cxx_diagnostic_site() {
        let error = || io::Error::from_raw_os_error(codes::EACCES);
        let cases = [
            (ServerSocketError::Socket(error()), "socket"),
            (ServerSocketError::Nonblocking(error()), "ioctl FIONBIO"),
            (
                ServerSocketError::Broadcast(error()),
                "setsockopt SO_BROADCAST",
            ),
            (
                ServerSocketError::ReuseAddr(error()),
                "setsockopt SO_REUSEADDR",
            ),
            (ServerSocketError::Tos(error()), "setsockopt IP_TOS"),
            (ServerSocketError::Bind(error()), "bind"),
        ];
        for (error, text) in cases {
            assert_eq!(error.diagnostic(), text);
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        }
    }

    #[test]
    fn only_reuse_lets_two_servers_share_a_port() {
        let any = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0);
        let addr_of = |s: &UdpSocket| match s.local_addr().unwrap() {
            std::net::SocketAddr::V4(a) => a,
            other => panic!("{other}"),
        };
        let first = open_server_socket(any, false, true).unwrap();
        let err = open_server_socket(addr_of(&first), false, false).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse);
        // `-reuse` does nothing on Windows: std cannot set the option before the bind.
        if cfg!(unix) {
            let shared = open_server_socket(any, true, false).unwrap();
            open_server_socket(addr_of(&shared), true, false).unwrap();
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn loopback_switch_enables_udp_multicast_loopback() {
        use std::os::fd::AsRawFd;

        let sock = open_server_socket_with_options(
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0),
            false,
            false,
            true,
        )
        .expect("opens a UDP socket")
        .socket;
        let mut loopback: libc::c_uchar = 0;
        let mut len = std::mem::size_of_val(&loopback) as libc::socklen_t;
        // SAFETY: loopback and len are valid writable buffers for this one-byte socket option.
        let result = unsafe {
            libc::getsockopt(
                sock.as_raw_fd(),
                libc::IPPROTO_IP,
                libc::IP_MULTICAST_LOOP,
                std::ptr::addr_of_mut!(loopback).cast(),
                std::ptr::addr_of_mut!(len),
            )
        };
        assert_eq!(result, 0, "reads IP_MULTICAST_LOOP");
        assert_eq!(loopback, 1, "-loopback is present");
    }

    /// NET_IPSocket makes the descriptor non-blocking before it sets broadcast, and leaves
    /// multicast loopback off unless `-loopback` named it.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn server_socket_is_nonblocking_and_disables_multicast_loopback_by_default() {
        use std::os::fd::AsRawFd;

        let sock = open_server_socket(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0), false, false)
            .expect("opens a UDP socket");
        // SAFETY: fcntl reads only the descriptor flags and does not change the descriptor.
        let flags = unsafe { libc::fcntl(sock.as_raw_fd(), libc::F_GETFL) };
        assert_ne!(flags & libc::O_NONBLOCK, 0, "NET_IPSocket uses FIONBIO");

        let mut loopback: libc::c_uchar = 1;
        let mut len = std::mem::size_of_val(&loopback) as libc::socklen_t;
        // SAFETY: loopback and len are valid writable buffers for this one-byte socket option.
        let result = unsafe {
            libc::getsockopt(
                sock.as_raw_fd(),
                libc::IPPROTO_IP,
                libc::IP_MULTICAST_LOOP,
                std::ptr::addr_of_mut!(loopback).cast(),
                std::ptr::addr_of_mut!(len),
            )
        };
        assert_eq!(result, 0, "reads IP_MULTICAST_LOOP");
        assert_eq!(loopback, 0, "-loopback is absent");

        let mut pmtu: libc::c_int = -1;
        let mut len = std::mem::size_of_val(&pmtu) as libc::socklen_t;
        // SAFETY: pmtu and len are valid writable buffers for this socket option.
        let result = unsafe {
            libc::getsockopt(
                sock.as_raw_fd(),
                libc::IPPROTO_IP,
                libc::IP_MTU_DISCOVER,
                std::ptr::addr_of_mut!(pmtu).cast(),
                std::ptr::addr_of_mut!(len),
            )
        };
        assert_eq!(result, 0, "reads IP_MTU_DISCOVER");
        assert_eq!(
            pmtu,
            libc::IP_PMTUDISC_DONT,
            "NET_IPSocket disables PMTU discovery"
        );
    }

    fn to() -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27015)
    }

    #[test]
    fn short_message_is_not_split() {
        let mut seq = SplitSeq::default();
        let mut out = Vec::new();
        frame(&mut seq, to(), &[1; 1400], &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].data.len(), 1400);
    }

    #[test]
    fn long_message_splits_with_engine_header() {
        let mut seq = SplitSeq::default();
        let mut out = Vec::new();
        let msg = vec![7u8; 1401];
        frame(&mut seq, to(), &msg, &mut out);
        assert_eq!(out.len(), 2);
        // First piece: full size, header -2, sequence 2, packetID (0<<4)+2.
        assert_eq!(out[0].data.len(), 1400);
        assert_eq!(&out[0].data[..4], &(-2i32).to_le_bytes());
        assert_eq!(&out[0].data[4..8], &2i32.to_le_bytes());
        assert_eq!(out[0].data[8], 0x02);
        // Second piece: packetID (1<<4)+2 and the 10-byte tail (1401 - 1391).
        assert_eq!(out[1].data[8], 0x12);
        assert_eq!(out[1].data.len(), SPLIT_HEADER_LEN + 10);
        let mut joined = Vec::new();
        joined.extend_from_slice(&out[0].data[SPLIT_HEADER_LEN..]);
        joined.extend_from_slice(&out[1].data[SPLIT_HEADER_LEN..]);
        assert_eq!(joined, msg);
    }

    #[test]
    fn net_showpackets_four_prints_each_split_piece_only_when_enabled() {
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = std::sync::Arc::clone(&lines);
        let log: Sink = std::sync::Arc::new(move |level, text| {
            captured.lock().unwrap().push((level, text.to_owned()));
        });
        let mut seq = SplitSeq::default();
        let mut out = Vec::new();
        let message = vec![0; 1401];
        frame_with_log(&mut seq, to(), &message, &mut out, false, &log);
        assert!(lines.lock().unwrap().is_empty());

        out.clear();
        frame_with_log(&mut seq, to(), &message, &mut out, true, &log);
        assert_eq!(
            *lines.lock().unwrap(),
            vec![
                (
                    Level::Redirected,
                    "Sending split 1 of 2 with 1391 bytes and seq 3 to 127.0.0.1:27015".to_owned(),
                ),
                (
                    Level::Redirected,
                    "Sending split 2 of 2 with 10 bytes and seq 3 to 127.0.0.1:27015".to_owned(),
                ),
            ]
        );
    }

    #[test]
    fn receive_errors_continue_and_only_show_emsgsize_to_developer() {
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = std::sync::Arc::clone(&lines);
        let log: Sink = std::sync::Arc::new(move |level, text| {
            captured.lock().unwrap().push((level, text.to_owned()));
        });
        let too_large = io::Error::from_raw_os_error(codes::EMSGSIZE);
        report_receive_error(&log, false, &too_large);
        report_receive_error(&log, true, &too_large);
        report_receive_error(&log, false, &io::Error::from_raw_os_error(codes::ENETDOWN));
        assert_eq!(
            *lines.lock().unwrap(),
            vec![
                (
                    Level::Redirected,
                    "NET_QueuePacket: Ignoring oversized network message".to_owned(),
                ),
                (
                    Level::Info,
                    format!("NET_QueuePacket: {}", error_string(codes::ENETDOWN)),
                ),
            ]
        );
    }

    #[test]
    fn send_packet_error_table_keeps_only_the_cxx_silent_errors_silent() {
        let unicast = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), 27015);
        let broadcast = SocketAddrV4::new(Ipv4Addr::BROADCAST, 27015);
        for (code, to, expected) in [
            (codes::EWOULDBLOCK, unicast, None),
            (codes::ECONNREFUSED, unicast, None),
            (codes::ECONNRESET, unicast, None),
            (codes::EADDRNOTAVAIL, broadcast, None),
            (
                codes::EADDRNOTAVAIL,
                unicast,
                Some(format!(
                    "NET_SendPacket: ERROR: {}",
                    error_string(codes::EADDRNOTAVAIL)
                )),
            ),
            (
                codes::ENETDOWN,
                unicast,
                Some(format!(
                    "NET_SendPacket: ERROR: {}",
                    error_string(codes::ENETDOWN)
                )),
            ),
        ] {
            assert_eq!(
                send_packet_error(&io::Error::from_raw_os_error(code), to),
                expected,
                "error {code} to {to}"
            );
        }
    }

    #[test]
    fn report_send_errors_table_prints_each_non_silent_message_once() {
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = std::sync::Arc::clone(&lines);
        let log: Sink = std::sync::Arc::new(move |level, text| {
            captured.lock().unwrap().push((level, text.to_owned()));
        });
        let to = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), 27015);
        report_send_errors(
            &log,
            &SendBatch {
                sent: 0,
                failures: vec![
                    SendFailure {
                        to,
                        error: io::Error::from_raw_os_error(codes::EWOULDBLOCK),
                    },
                    SendFailure {
                        to,
                        error: io::Error::from_raw_os_error(codes::ENETDOWN),
                    },
                    SendFailure {
                        to,
                        error: io::Error::from_raw_os_error(codes::ECONNRESET),
                    },
                ],
            },
        );
        assert_eq!(
            *lines.lock().unwrap(),
            vec![(
                Level::Info,
                format!("NET_SendPacket: ERROR: {}", error_string(codes::ENETDOWN))
            )]
        );
    }

    #[test]
    fn receive_error_table_checks_each_silent_error_independently() {
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = std::sync::Arc::clone(&lines);
        let log: Sink = std::sync::Arc::new(move |level, text| {
            captured.lock().unwrap().push((level, text.to_owned()));
        });
        for code in [codes::EWOULDBLOCK, codes::ECONNREFUSED, codes::ECONNRESET] {
            report_receive_error(&log, true, &io::Error::from_raw_os_error(code));
            assert!(
                lines.lock().unwrap().is_empty(),
                "error {code} must stay silent"
            );
        }
        report_receive_error(&log, false, &io::Error::from_raw_os_error(codes::ENETDOWN));
        assert_eq!(
            *lines.lock().unwrap(),
            vec![(
                Level::Info,
                format!("NET_QueuePacket: {}", error_string(codes::ENETDOWN))
            )]
        );
    }

    #[test]
    fn server_split_header_table_distinguishes_eight_and_nine_bytes() {
        let mut header = NET_HEADER_FLAG_SPLITPACKET.to_le_bytes().to_vec();
        header.resize(SPLIT_HEADER_LEN, 0);
        for (data, expected) in [
            (
                &header[..SPLIT_HEADER_LEN - 1],
                Some(DropReason::ShortSplit { len: 8 }),
            ),
            (&header[..], Some(DropReason::ServerSplit)),
        ] {
            assert_eq!(server_refuses_datagram(data), expected);
        }
    }

    #[test]
    fn split_message_end_table_keeps_only_the_failed_message_together() {
        let first = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27015);
        let second = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27016);
        let split = |to: SocketAddrV4, sequence: i32| {
            let mut data = NET_HEADER_FLAG_SPLITPACKET.to_le_bytes().to_vec();
            data.extend_from_slice(&sequence.to_le_bytes());
            data.push(2);
            Outgoing { to, data }
        };
        let out = vec![
            Outgoing {
                to: first,
                data: b"short".to_vec(),
            },
            split(first, 7_i32),
            split(first, 7_i32),
            split(first, 8_i32),
            split(second, 7_i32),
            Outgoing {
                to: first,
                data: NET_HEADER_FLAG_SPLITPACKET.to_le_bytes().to_vec(),
            },
        ];
        for (at, end) in [(0, 1), (1, 3), (2, 3), (3, 4), (4, 5), (5, 6)] {
            assert_eq!(split_message_end(&out, at), end, "packet {at}");
        }
    }

    #[test]
    fn sequence_skips_zero_and_restarts_on_wrap() {
        let mut seq = SplitSeq(i32::MAX);
        assert_eq!(seq.next(), 1);
        assert_eq!(seq.next(), 2);
    }

    #[test]
    fn packet_worker_cvar_snapshot_keeps_developer_and_net_showpackets_separate() {
        let cvars = LagCvars::default();
        assert!(!cvars.developer());
        assert!(!cvars.show_packets());
        cvars.set_developer(true);
        assert!(cvars.developer());
        assert!(!cvars.show_packets());
        cvars.set_show_packets(true);
        assert!(cvars.developer());
        assert!(cvars.show_packets());
        cvars.set_developer(false);
        cvars.set_show_packets(false);
        assert!(!cvars.developer());
        assert!(!cvars.show_packets());
    }

    /// A destination that the system refuses to send to: port 0 on Linux. Windows takes
    /// that one, and refuses a broadcast from a socket that did not ask for it.
    fn unreachable_destination() -> SocketAddrV4 {
        if cfg!(windows) {
            SocketAddrV4::new(Ipv4Addr::BROADCAST, 9)
        } else {
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)
        }
    }

    #[test]
    fn a_bad_destination_does_not_drop_later_datagrams() {
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        let first = UdpSocket::bind("127.0.0.1:0").unwrap();
        let second = UdpSocket::bind("127.0.0.1:0").unwrap();
        let third = UdpSocket::bind("127.0.0.1:0").unwrap();
        for socket in [&first, &second, &third] {
            socket
                .set_read_timeout(Some(std::time::Duration::from_millis(100)))
                .unwrap();
        }
        let address = |socket: &UdpSocket| match socket.local_addr().unwrap() {
            SocketAddr::V4(address) => address,
            SocketAddr::V6(_) => unreachable!(),
        };
        let packet = |to, data: &[u8]| Outgoing {
            to,
            data: data.to_vec(),
        };
        let out = [
            packet(address(&first), b"first"),
            packet(unreachable_destination(), b"bad"),
            packet(address(&second), b"second"),
            packet(address(&third), b"third"),
        ];

        let sent = send_batch(&sender, &out);
        assert_eq!(sent.sent(), 3);
        assert_eq!(
            sent.failures().len(),
            1,
            "one failed original message prints once"
        );
        let mut buf = [0; 16];
        assert_eq!(first.recv(&mut buf).unwrap(), 5);
        assert_eq!(second.recv(&mut buf).unwrap(), 6);
        assert_eq!(third.recv(&mut buf).unwrap(), 5);
    }

    #[test]
    fn a_bad_split_reply_skips_only_its_own_pieces() {
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        let good = UdpSocket::bind("127.0.0.1:0").unwrap();
        good.set_read_timeout(Some(std::time::Duration::from_millis(100)))
            .unwrap();
        let good_address = match good.local_addr().unwrap() {
            SocketAddr::V4(address) => address,
            SocketAddr::V6(_) => unreachable!(),
        };
        let bad = unreachable_destination();
        let mut seq = SplitSeq::default();
        let mut out = Vec::new();
        frame(&mut seq, bad, &vec![1; SPLIT_SIZE * 2], &mut out);
        frame(&mut seq, good_address, &vec![2; SPLIT_SIZE * 2], &mut out);

        let sent = send_batch(&sender, &out);
        assert_eq!(sent.sent(), 2);
        assert_eq!(
            sent.failures().len(),
            1,
            "a split reply fails once, not once per piece"
        );
        let mut pieces = Vec::new();
        let mut buf = [0; MAX_ROUTEABLE_PACKET];
        for _ in 0..2 {
            let len = good.recv(&mut buf).unwrap();
            pieces.push(buf[..len].to_vec());
        }
        pieces.sort_by_key(|piece| piece[8]);
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0][8] >> 4, 0);
        assert_eq!(pieces[1][8] >> 4, 1);
        assert!(pieces
            .iter()
            .all(|piece| piece[SPLIT_HEADER_LEN..].iter().all(|&byte| byte == 2)));
    }

    #[test]
    fn cxx_sends_pieces_after_the_packet_id_count_wraps() {
        let mut seq = SplitSeq::default();
        let mut out = Vec::new();
        let msg = vec![0u8; SPLIT_SIZE * 16];
        frame(&mut seq, to(), &msg, &mut out);
        assert_eq!(out.len(), 16);
        // `packetID` is an unsigned char, so its low four-bit count wraps to zero.
        assert_eq!(out[0].data[8], 0x10);
        assert_eq!(out[15].data[8], 0);
    }

    #[test]
    fn addresses_compare_and_print_like_net_ws() {
        let a = NetAdr::Ip(SocketAddrV4::new(Ipv4Addr::new(192, 168, 4, 9), 27005));
        let same_ip_other_port =
            NetAdr::Ip(SocketAddrV4::new(Ipv4Addr::new(192, 168, 4, 9), 27015));
        let same_class_b = NetAdr::Ip(SocketAddrV4::new(Ipv4Addr::new(192, 168, 99, 1), 1));
        let other_class_b = NetAdr::Ip(SocketAddrV4::new(Ipv4Addr::new(192, 169, 4, 9), 27005));
        assert!(compare_adr(a, a));
        assert!(!compare_adr(a, same_ip_other_port));
        assert!(compare_adr(NetAdr::Loopback, NetAdr::Loopback));
        assert!(!compare_adr(NetAdr::Unused, NetAdr::Unused));
        assert!(compare_class_b_adr(a, same_class_b));
        assert!(!compare_class_b_adr(a, other_class_b));
        assert!(compare_base_adr(a, same_ip_other_port));
        assert_eq!(adr_to_string(NetAdr::Unused), "");
        assert_eq!(adr_to_string(NetAdr::Loopback), "loopback");
        assert_eq!(adr_to_string(a), "192.168.4.9:27005");
        assert_eq!(base_adr_to_string(a), "192.168.4.9");
        assert!(is_local_address(NetAdr::Loopback));
        assert!(!is_local_address(a));
    }

    #[test]
    fn address_parser_keeps_the_c_buffer_and_atoi_rules() {
        assert_eq!(string_to_netadr("localhost"), Some(NetAdr::Loopback));
        assert_eq!(
            string_to_adr("localhost"),
            Some(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
        );
        assert_eq!(
            string_to_sockaddr("127.1:27005"),
            Some(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27005))
        );
        assert_eq!(
            string_to_sockaddr("192.0.2.7:65537junk"),
            Some(SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), 1))
        );
        assert_eq!(
            string_to_sockaddr("192.0.2.7\0:27015"),
            Some(SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), 0))
        );
        let long = format!("192.0.2.7:{}", "9".repeat(200));
        assert_eq!(
            string_to_sockaddr(&long),
            Some(SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), u16::MAX))
        );
        assert_eq!(string_to_sockaddr("no such host.invalid:3"), None);
    }

    #[test]
    fn socket_conversions_and_error_text_follow_linux_net_ws() {
        let ip = SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 9), 27015);
        assert_eq!(NetAdr::from_socket(ip).socket(), Some(ip));
        assert_eq!(
            NetAdr::Broadcast { port: 27015 }.socket(),
            Some(SocketAddrV4::new(Ipv4Addr::BROADCAST, 27015))
        );
        assert_eq!(NetAdr::Loopback.socket(), None);
        assert_eq!(q_ntohs(host_to_net_short(27015)), 27015);
        // Windows words the errors of its sockets itself.
        #[cfg(unix)]
        assert_eq!(error_string(libc::ENOENT), "No such file or directory");
    }

    #[test]
    fn loopback_keeps_the_last_four_packets_and_flips_the_source() {
        let mut loops = Loopbacks::default();
        for n in 0..5 {
            loops.send(0, &[n]).unwrap();
        }
        let mut out = Vec::new();
        for n in 1..5 {
            assert!(loops.get(1, &mut out));
            assert_eq!(out, [n]);
        }
        assert!(!loops.get(1, &mut out));
        assert_eq!(loops.send(2, &[1]), Err(LoopPacketTooLarge));
        assert_eq!(
            loops.send(0, &[0; MAX_LOOPBACK_MESSAGE + 1]),
            Err(LoopPacketTooLarge)
        );
    }

    #[test]
    fn transfer_raw_data_replaces_the_message_or_reports_the_c_check() {
        let mut message = b"old".to_vec();
        assert_eq!(
            transfer_raw_data(&mut message, 3, b"next"),
            Err(TransferTooLarge)
        );
        assert_eq!(message, b"old");
        transfer_raw_data(&mut message, 4, b"next").unwrap();
        assert_eq!(message, b"next");
    }

    #[test]
    fn fake_lag_orders_packets_and_applies_fixed_loss_before_queueing() {
        let controls = LagCvars::default();
        controls.set(100.0, -2.0, true);
        let mut lag = FakeLag::new(7);
        lag.adjust(0.0, &controls);
        lag.adjust(0.5, &controls);
        let from = SocketAddrV4::new(Ipv4Addr::new(192, 0, 2, 7), 27005);
        assert!(lag
            .packet(1, 1.0, Some((from, b"one")), &controls)
            .is_none());
        // The second new packet is dropped before the old one is considered for delivery.
        assert!(lag
            .packet(1, 1.2, Some((from, b"two")), &controls)
            .is_none());
        let packet = lag.packet(1, 1.2, None, &controls).unwrap();
        assert_eq!(packet.data, b"one");
        assert!(lag.packet(1, 1.2, None, &controls).is_none());
    }

    #[test]
    fn clearing_lag_for_a_map_change_discards_the_held_packet() {
        let controls = LagCvars::default();
        controls.set(100.0, 0.0, true);
        let mut lag = FakeLag::new(1);
        let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27005);
        lag.adjust(0.0, &controls);
        lag.adjust(0.5, &controls);
        assert!(lag
            .packet(1, 1.0, Some((from, b"old map")), &controls)
            .is_none());

        controls.request_clear();
        assert!(lag.packet(1, 1.1, None, &controls).is_none());
        assert!(!lag.has_packets());
    }

    #[test]
    fn fake_lag_rejects_loss_while_it_ramps_down_after_fakelag_zero() {
        let controls = LagCvars::default();
        controls.set(100.0, 1.0, true);
        let mut lag = FakeLag::new(1);
        lag.adjust(0.0, &controls);
        for frame in 1..=5 {
            lag.adjust(f64::from(frame) / 10.0, &controls);
        }
        controls.set(0.0, 1.0, false);
        lag.adjust(0.55, &controls);
        assert!(lag.active());
        let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27005);
        assert!(lag.packet(1, 1.0, Some((from, b"x")), &controls).is_none());
        assert!(controls.take_rejected_loss());
    }

    #[test]
    fn fake_lag_uses_the_c_float_arrival_timestamp() {
        let controls = LagCvars::default();
        controls.set(1.0, 0.0, true);
        let mut lag = FakeLag::new(1);
        lag.adjust(0.0, &controls);
        lag.adjust(0.1, &controls);
        let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27005);
        // This is not exactly representable in an `f32` either.
        let at = 16_777_217.0;
        assert!(lag.packet(1, at, Some((from, b"x")), &controls).is_none());
        assert_eq!(lag.packets[1].front().unwrap().received, at as f32);
    }

    #[test]
    fn fake_lag_ramps_from_its_first_frame_and_converges_without_overshooting() {
        let controls = LagCvars::default();
        controls.set(100.0, 0.0, true);
        let mut lag = FakeLag::new(1);
        let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27005);

        // `lasttime` starts at the first realtime, so server.cfg cannot add lag at once.
        lag.adjust(5.0, &controls);
        assert!(!lag.active());
        lag.adjust(5.05, &controls);
        assert!(lag
            .packet(1, 5.05, Some((from, b"ten ms")), &controls)
            .is_none());
        assert!(lag.packet(1, 5.059, None, &controls).is_none());
        assert_eq!(
            lag.packet(1, 5.061, None, &controls).unwrap().data,
            b"ten ms"
        );

        // A long frame contributes at most 20 ms, and a short remaining distance clamps.
        controls.set(15.0, 0.0, true);
        lag.adjust(6.05, &controls);
        assert!(lag
            .packet(1, 6.06, Some((from, b"clamped")), &controls)
            .is_none());
        assert_eq!(
            lag.packet(1, 6.076, None, &controls).unwrap().data,
            b"clamped"
        );

        controls.set(100.0, 0.0, true);
        lag.adjust(7.05, &controls);
        assert!(lag
            .packet(1, 7.05, Some((from, b"long frame")), &controls)
            .is_none());
        assert_eq!(
            lag.packet(1, 7.1, None, &controls).unwrap().data,
            b"long frame"
        );
    }

    #[test]
    fn fake_lag_ramps_down_with_cheats_off_and_drops_the_old_queue_at_zero() {
        let controls = LagCvars::default();
        controls.set(100.0, 0.0, true);
        let mut lag = FakeLag::new(1);
        let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27005);
        lag.adjust(0.0, &controls);
        lag.adjust(0.1, &controls);
        assert!(lag
            .packet(1, 1.0, Some((from, b"old")), &controls)
            .is_none());

        // `fakelag 0` is allowed to converge even after sv_cheats is disabled.
        controls.set(0.0, 0.0, false);
        lag.adjust(0.15, &controls);
        assert!(lag.active());
        lag.adjust(0.2, &controls);
        assert!(!lag.active());
        assert!(lag.packet(1, 1.0, None, &controls).is_none());

        controls.set(10.0, 0.0, true);
        lag.adjust(0.25, &controls);
        assert!(lag.packet(1, 1.02, None, &controls).is_none());
    }

    #[test]
    fn fake_lag_releases_a_packet_at_its_deadline() {
        let controls = LagCvars::default();
        controls.set(1000.0, 0.0, true);
        let mut lag = FakeLag::new(1);
        let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27005);
        lag.adjust(0.0, &controls);
        for time in 1..=50 {
            lag.adjust(f64::from(time), &controls);
        }
        assert!(lag
            .packet(1, 100.0, Some((from, b"deadline")), &controls)
            .is_none());
        assert_eq!(
            lag.packet(1, 101.0, None, &controls).unwrap().data,
            b"deadline"
        );
    }

    #[test]
    fn fake_lag_negative_loss_including_huge_values_drops_every_second_packet() {
        let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27005);

        let every_second = LagCvars::default();
        every_second.set(10.0, -1.0, true);
        let mut lag = FakeLag::new(1);
        lag.adjust(0.0, &every_second);
        lag.adjust(0.05, &every_second);
        assert!(lag
            .packet(1, 1.0, Some((from, b"first")), &every_second)
            .is_none());
        assert!(lag
            .packet(1, 1.0, Some((from, b"second")), &every_second)
            .is_none());
        assert_eq!(
            lag.packet(1, 1.02, None, &every_second).unwrap().data,
            b"first"
        );
        assert!(lag.packet(1, 1.02, None, &every_second).is_none());

        let controls = LagCvars::default();
        controls.set(10.0, -1.0e10, true);
        let mut lag = FakeLag::new(1);
        lag.adjust(0.0, &controls);
        lag.adjust(0.05, &controls);
        assert!(lag
            .packet(1, 1.0, Some((from, b"first")), &controls)
            .is_none());
        assert!(lag
            .packet(1, 1.0, Some((from, b"second")), &controls)
            .is_none());
        assert_eq!(lag.packet(1, 1.02, None, &controls).unwrap().data, b"first");
        assert!(lag.packet(1, 1.02, None, &controls).is_none());
    }

    #[test]
    fn fake_lag_positive_loss_uses_the_inclusive_random_threshold() {
        let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27005);

        let all = LagCvars::default();
        all.set(10.0, 100.0, true);
        let mut lag = FakeLag::new(1);
        lag.adjust(0.0, &all);
        lag.adjust(0.05, &all);
        assert!(lag.packet(1, 1.0, Some((from, b"all")), &all).is_none());
        assert!(lag.packet(1, 1.02, None, &all).is_none());

        // Seed 98's first `below(101)` result is exactly 1.
        let one = LagCvars::default();
        one.set(10.0, 1.0, true);
        let mut lag = FakeLag::new(98);
        lag.adjust(0.0, &one);
        lag.adjust(0.05, &one);
        assert!(lag
            .packet(1, 1.0, Some((from, b"inclusive")), &one)
            .is_none());
        assert!(lag.packet(1, 1.02, None, &one).is_none());

        // Seed 81's first result is zero, the only result at or below 0.5.
        let half = LagCvars::default();
        half.set(10.0, 0.5, true);
        let mut lag = FakeLag::new(81);
        lag.adjust(0.0, &half);
        lag.adjust(0.05, &half);
        assert!(lag.packet(1, 1.0, Some((from, b"zero")), &half).is_none());
        assert!(lag.packet(1, 1.02, None, &half).is_none());
    }

    #[test]
    fn fake_lag_clear_request_discards_delayed_packets_before_the_next_packet() {
        let controls = LagCvars::default();
        controls.set(10.0, 0.0, true);
        let mut lag = FakeLag::new(1);
        let from = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27005);
        lag.adjust(0.0, &controls);
        lag.adjust(0.05, &controls);
        assert!(lag
            .packet(1, 1.0, Some((from, b"shutdown")), &controls)
            .is_none());

        controls.request_clear();
        assert!(lag.packet(1, 1.02, None, &controls).is_none());
    }
}
