//! `hl.socket` and `hl.http`: connections that go out. The owner allows them per plugin in
//! `plugins.toml`, and the address that is connected to is the one that was checked. Every
//! wait is on a thread of the connection.

use gs_proto::text::Text as _;
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{c_int, CStr};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use luajit_sys::*;

use crate::api::{arg_bytes, guarded_raw};
use crate::cfg::Val;
use crate::hub::Feed;
use crate::saving::{failed, push_bytes};
use crate::vm::HostState;

/// The sockets and requests of one plugin, and of all, that may be alive.
const MAX_OWN: usize = 16;
const MAX_ALL: usize = 64;
/// The bytes a socket may hold that are not sent yet.
const MAX_QUEUED: usize = 256 * 1024;
/// The pieces a socket reads before the script has taken them, and their size. A UDP
/// datagram is one piece, whole.
const MAX_UNREAD: usize = 16;
const PIECE: usize = 8 * 1024;
const DATAGRAM: usize = 64 * 1024;
const MAX_BODY: u64 = 1 << 20;
const MAX_WAIT: f64 = 30.0;
const MAX_REDIRECTS: u32 = 5;
/// How long a closed socket may go on sending what was queued.
const LINGER: Duration = Duration::from_secs(5);

pub(crate) const CONNECTED: usize = 0;
pub(crate) const DATA: usize = 1;
pub(crate) const CLOSED: usize = 2;

/// An entry of a host list: a name, `*.name`, `*`, an address or a network.
#[derive(Debug, PartialEq)]
enum Allowed {
    Any,
    Name(String),
    Net(IpAddr, u32),
}

/// Where a plugin may connect to.
#[derive(Debug)]
pub(crate) struct Rules(Vec<Allowed>);

impl Rules {
    /// `network` of `plugins.toml`: true or a list. None when it is neither or is off.
    pub(crate) fn read(value: Option<&Val>) -> Option<Rules> {
        match value? {
            Val::Bool(true) => Some(Rules(vec![Allowed::Any])),
            Val::List(list) => Some(Rules(
                list.iter()
                    .filter_map(|v| match v {
                        Val::Str(s) => Some(Allowed::read(s)),
                        _ => None,
                    })
                    .collect(),
            )),
            _ => None,
        }
    }

    fn name(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let address: Option<IpAddr> = host.parse::<IpAddr>().ok().map(|a| a.to_canonical());
        self.0.iter().any(|entry| match entry {
            Allowed::Any => true,
            Allowed::Name(name) => match name.strip_prefix('*') {
                Some(end) => host.ends_with(end),
                None => host == *name,
            },
            Allowed::Net(net, bits) => address.is_some_and(|a| within(a, *net, *bits)),
        })
    }

    /// Whether `address`, canonical, may be connected to. One that is not of the open
    /// internet has to be in the list itself.
    fn address(&self, address: IpAddr) -> bool {
        public(address)
            || self
                .0
                .iter()
                .any(|e| matches!(e, Allowed::Net(net, bits) if within(address, *net, *bits)))
    }
}

impl Allowed {
    fn read(text: &str) -> Allowed {
        let (address, bits) = match text.split_once('/') {
            Some((a, b)) => (a, b.parse::<u32>().ok()),
            None => (text, None),
        };
        match address.trim_matches(['[', ']']).parse::<IpAddr>() {
            Ok(a) => {
                let a = a.to_canonical();
                let all = if a.is_ipv4() { 32 } else { 128 };
                // A network that does not read as one allows one address.
                Allowed::Net(a, bits.filter(|b| *b <= all).unwrap_or(all))
            }
            Err(_) if text == "*" => Allowed::Any,
            Err(_) => Allowed::Name(text.trim_end_matches('.').to_ascii_lowercase()),
        }
    }
}

fn within(address: IpAddr, net: IpAddr, bits: u32) -> bool {
    match (address, net) {
        (IpAddr::V4(a), IpAddr::V4(n)) => {
            let mask = u32::MAX.checked_shl(32 - bits).unwrap_or(0);
            u32::from(a) & mask == u32::from(n) & mask
        }
        (IpAddr::V6(a), IpAddr::V6(n)) => {
            let mask = u128::MAX.checked_shl(128 - bits).unwrap_or(0);
            u128::from(a) & mask == u128::from(n) & mask
        }
        _ => false,
    }
}

/// Whether a canonical address is one of the open internet: not loopback, private,
/// link-local, multicast or otherwise set aside.
fn public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(a) => {
            let [x, y, z, _] = a.octets();
            !(x == 0
                || x == 10
                || x == 127
                || x >= 224
                || (x == 100 && (64..128).contains(&y))
                || (x == 169 && y == 254)
                || (x == 172 && (16..32).contains(&y))
                || (x == 192 && y == 168)
                || (x == 192 && y == 0 && (z == 0 || z == 2))
                || (x == 192 && y == 88 && z == 99)
                || (x == 198 && (y == 18 || y == 19))
                || (x == 198 && y == 51 && z == 100)
                || (x == 203 && y == 0 && z == 113))
        }
        IpAddr::V6(a) => {
            let [x, y, ..] = a.segments();
            // Only 2000::/3 is open, without the tunnels that carry an IPv4 address and
            // the ranges for documents.
            (x & 0xe000) == 0x2000
                && x != 0x2002
                && !(x == 0x2001 && (y < 0x0200 || y == 0x0db8))
                && x != 0x3fff
        }
    }
}

/// The addresses of `host` that `rules` let through. `resolve` is asked once, and only
/// its answers that pass come back, so no later answer can change where one connects.
fn checked(
    rules: &Rules,
    host: &str,
    port: u16,
    resolve: impl FnOnce(&str, u16) -> std::io::Result<Vec<SocketAddr>>,
) -> Result<Vec<SocketAddr>, String> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if !rules.name(host) {
        return Err(format!("{host} is not in this plugin's network list"));
    }
    let found = resolve(host, port).map_err(|e| format!("{host}: {e}"))?;
    let allowed: Vec<_> = found
        .iter()
        .map(|a| SocketAddr::new(a.ip().to_canonical(), a.port()))
        .filter(|a| rules.address(a.ip()))
        .collect();
    match (allowed.is_empty(), found.first()) {
        (false, _) => Ok(allowed),
        (true, Some(first)) => Err(format!(
            "{host} is at {}, which is not allowed: a loopback or private address has to \
             be in the network list",
            first.ip()
        )),
        (true, None) => Err(format!("{host} has no address")),
    }
}

fn look_up(host: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
    Ok((host, port).to_socket_addrs()?.take(16).collect())
}

/// The count of the live threads of a plugin and of the server, taken while one runs.
struct Slot(Arc<AtomicUsize>, Arc<AtomicUsize>);

impl Slot {
    fn take(own: &Arc<AtomicUsize>, all: &Arc<AtomicUsize>) -> Result<Slot, String> {
        if own.load(SeqCst) >= MAX_OWN || all.load(SeqCst) >= MAX_ALL {
            return Err("too many connections are open".to_string());
        }
        own.fetch_add(1, SeqCst);
        all.fetch_add(1, SeqCst);
        Ok(Slot(Arc::clone(own), Arc::clone(all)))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
        self.1.fetch_sub(1, SeqCst);
    }
}

enum Command {
    Send(Vec<u8>),
    Close,
}

pub(crate) struct Socket {
    commands: Sender<Command>,
    queued: Arc<AtomicUsize>,
    /// The callbacks of [`CONNECTED`], [`DATA`] and [`CLOSED`].
    pub(crate) callbacks: [c_int; 3],
}

/// What a plugin has open. Dropping it closes everything.
#[derive(Default)]
pub(crate) struct Open {
    next: u32,
    pub(crate) sockets: BTreeMap<u32, Socket>,
    gone: Arc<AtomicBool>,
    live: Arc<AtomicUsize>,
}

impl Open {
    /// The plugin unloads: its connections end now.
    pub(crate) fn close(&mut self) {
        self.gone.store(true, SeqCst);
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.close();
    }
}

enum Stream {
    Tcp(TcpStream),
    Udp(UdpSocket),
}

impl Stream {
    fn connect(udp: bool, addresses: &[SocketAddr], wait: Duration) -> Result<Stream, String> {
        let end = Instant::now() + wait;
        let mut last = "no time is left".to_string();
        for address in addresses {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let made = if udp {
                let any: SocketAddr = match address {
                    SocketAddr::V4(_) => ([0u8; 4], 0).into(),
                    SocketAddr::V6(_) => ([0u16; 8], 0).into(),
                };
                UdpSocket::bind(any).and_then(|s| {
                    s.connect(address)?;
                    s.set_nonblocking(true)?;
                    Ok(Stream::Udp(s))
                })
            } else {
                TcpStream::connect_timeout(address, left).and_then(|s| {
                    s.set_nonblocking(true)?;
                    Ok(Stream::Tcp(s))
                })
            };
            match made {
                Ok(stream) => return Ok(stream),
                Err(e) => last = e.to_string(),
            }
        }
        Err(last)
    }

    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        match self {
            Stream::Tcp(s) => s.write(bytes),
            Stream::Udp(s) => s.send(bytes),
        }
    }

    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Stream::Tcp(s) => s.read(into),
            Stream::Udp(s) => s.recv(into),
        }
    }
}

struct Job {
    udp: bool,
    host: String,
    port: u16,
    wait: Duration,
    rules: Rules,
}

fn closed(feed: &Feed, why: Option<String>) {
    feed.send(
        CLOSED,
        Box::new(move |l| {
            // SAFETY: the callback's state is running.
            unsafe {
                match why {
                    Some(why) => push_bytes(l, &why.raw()),
                    None => lua_pushnil(l),
                }
            }
            1
        }),
    );
}

/// The thread of one socket: looks up, connects, then sends and reads until one side
/// closes or the plugin is gone.
fn serve(
    job: Job,
    feed: Feed,
    commands: Receiver<Command>,
    queued: &AtomicUsize,
    gone: &AtomicBool,
) {
    let stream = checked(&job.rules, &job.host, job.port, look_up).and_then(|found| {
        match gone.load(SeqCst) {
            true => Err("the plugin is gone".to_string()),
            false => Stream::connect(job.udp, &found, job.wait),
        }
    });
    let mut stream = match stream {
        Ok(stream) => stream,
        Err(e) => return closed(&feed, Some(e)),
    };
    feed.send(CONNECTED, Box::new(|_| 0));
    let udp = job.udp;
    let mut out: VecDeque<Vec<u8>> = VecDeque::new();
    let mut at = 0;
    let mut closing: Option<Instant> = None;
    let mut piece = vec![0; if udp { DATAGRAM } else { PIECE }];
    let take = |command, out: &mut VecDeque<_>, closing: &mut Option<Instant>| match command {
        Command::Send(bytes) => out.push_back(bytes),
        Command::Close => *closing = Some(Instant::now() + LINGER),
    };
    while !gone.load(SeqCst) {
        while let Ok(command) = commands.try_recv() {
            take(command, &mut out, &mut closing);
        }
        let mut worked = false;
        while let Some(front) = out.front() {
            match stream.write(&front[at..]) {
                Ok(n) => {
                    worked = true;
                    at += n;
                    if udp || at >= front.len() {
                        queued.fetch_sub(front.len(), SeqCst);
                        out.pop_front();
                        at = 0;
                    }
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                    break
                }
                Err(e) => return closed(&feed, Some(e.to_string())),
            }
        }
        if let Some(end) = closing {
            if out.is_empty() || Instant::now() > end {
                return;
            }
        } else if feed.waiting() < MAX_UNREAD {
            match stream.read(&mut piece) {
                Ok(0) if !udp => return closed(&feed, None),
                Ok(n) => {
                    worked = true;
                    let bytes = piece[..n].to_vec();
                    feed.send(
                        DATA,
                        Box::new(move |l| {
                            // SAFETY: the callback's state is running.
                            unsafe { push_bytes(l, &bytes) };
                            1
                        }),
                    );
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                Err(e) => return closed(&feed, Some(e.to_string())),
            }
        }
        if !worked {
            match commands.recv_timeout(Duration::from_millis(5)) {
                Ok(command) => take(command, &mut out, &mut closing),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// What `plugins.toml` allows the plugin now.
fn rules(host: &HostState, what: &str) -> Result<Rules, String> {
    let data = crate::life::managed(host, what)?;
    let doc = data.addon.doc("configs/plugins.toml").unwrap_or_default();
    let network = match doc.get(data.name).map(|i| &i.value) {
        Some(Val::Table(t)) => t.get("network").map(|i| &i.value),
        _ => None,
    };
    Rules::read(network).ok_or_else(|| {
        format!(
            "the network is off for {name}: the owner sets network under [{name}] in \
             configs/plugins.toml",
            name = data.name
        )
    })
}

unsafe fn seconds(l: *mut lua_State, idx: c_int) -> Duration {
    let n = match lua_type(l, idx) {
        LUA_TNUMBER => lua_tonumberx(l, idx, std::ptr::null_mut()),
        _ => 10.0,
    };
    Duration::from_secs_f64(if n.is_finite() {
        n.clamp(0.1, MAX_WAIT)
    } else {
        10.0
    })
}

unsafe fn port_at(l: *mut lua_State, idx: c_int) -> Result<u16, String> {
    let n = lua_tonumberx(l, idx, std::ptr::null_mut());
    if n.fract() != 0.0 || !(1.0..=65535.0).contains(&n) {
        return Err("hl.socket: the port is 1 to 65535".to_string());
    }
    Ok(n as u16)
}

/// `socket(type, host, port, timeout, on_connect, on_data, on_close)`: the socket's
/// number.
unsafe extern "C-unwind" fn socket(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        lua_settop(l, 7);
        let udp = match arg_bytes(l, 1)? {
            b"tcp" => false,
            b"udp" => true,
            _ => return Err("hl.socket: the type is tcp or udp".to_string()),
        };
        let data = crate::life::managed(host, "socket")?;
        let (addon, name) = (Arc::clone(&data.addon), data.name);
        let to = gs_proto::text::decode(arg_bytes(l, 2)?).into_owned();
        if to.is_empty() || to.len() > 255 {
            return Err("hl.socket needs a host".to_string());
        }
        let (port, wait) = (port_at(l, 3)?, seconds(l, 4));
        if (5..=7).any(|i| !lua_isfunction(l, i)) {
            return Err("hl.socket needs its callbacks".to_string());
        }
        let rules = match rules(host, "socket") {
            Ok(rules) => rules,
            Err(e) => return Ok(failed(l, &e)),
        };
        let slot = match Slot::take(&host.net.live, &addon.hub.connections) {
            Ok(slot) if host.net.sockets.len() < MAX_OWN => slot,
            Ok(_) => return Ok(failed(l, "too many connections are open")),
            Err(e) => return Ok(failed(l, &e)),
        };
        host.net.next += 1;
        let id = host.net.next;
        let feed = addon.hub.feed(
            host.serial,
            id,
            format!("{name}: the socket to {to}:{port}"),
        );
        let (commands, take) = channel();
        let queued: Arc<AtomicUsize> = Arc::default();
        let (count, gone) = (Arc::clone(&queued), Arc::clone(&host.net.gone));
        let job = Job {
            udp,
            host: to,
            port,
            wait,
            rules,
        };
        std::thread::Builder::new()
            .name("th-socket".into())
            .spawn(move || {
                serve(job, feed, take, &count, &gone);
                drop(slot);
            })
            .map_err(|e| format!("hl.socket: cannot start a thread: {e}"))?;
        let mut callbacks = [0; 3];
        for (i, rf) in callbacks.iter_mut().enumerate() {
            lua_pushvalue(l, 5 + i as c_int);
            *rf = luaL_ref(l, LUA_REGISTRYINDEX);
        }
        host.net.sockets.insert(
            id,
            Socket {
                commands,
                queued,
                callbacks,
            },
        );
        lua_pushnumber(l, f64::from(id));
        Ok(1)
    })
}

unsafe fn number_at(l: *mut lua_State, idx: c_int) -> u32 {
    lua_tonumberx(l, idx, std::ptr::null_mut()) as u32
}

/// `send(socket, bytes)`.
unsafe extern "C-unwind" fn send(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        let id = number_at(l, 1);
        let bytes = arg_bytes(l, 2)?;
        let Some(socket) = host.net.sockets.get(&id) else {
            return Ok(failed(l, "the socket is closed"));
        };
        if socket.queued.load(SeqCst) + bytes.len() > MAX_QUEUED {
            return Ok(failed(l, "too much waits to be sent"));
        }
        if !bytes.is_empty() {
            socket.queued.fetch_add(bytes.len(), SeqCst);
            // A thread that ended says so through on_close.
            let _ = socket.commands.send(Command::Send(bytes.to_vec()));
        }
        lua_pushboolean(l, 1);
        Ok(1)
    })
}

/// Forgets a socket and frees its callbacks.
///
/// SAFETY: `l` is the state that `host` belongs to.
pub(crate) unsafe fn forget(host: &mut HostState, l: *mut lua_State, id: u32) {
    if let Some(socket) = host.net.sockets.remove(&id) {
        let _ = socket.commands.send(Command::Close);
        for rf in socket.callbacks {
            luaL_unref(l, LUA_REGISTRYINDEX, rf);
        }
    }
}

/// `close(socket)`: what was sent before still goes out.
unsafe extern "C-unwind" fn close(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        let id = number_at(l, 1);
        forget(host, l, id);
        Ok(0)
    })
}

struct Response {
    status: u16,
    headers: Vec<(String, Vec<u8>)>,
    body: Vec<u8>,
}

/// A method, and whether it sends a body.
#[derive(Clone, Copy)]
struct Method(&'static str, bool);

impl Method {
    fn named(name: &[u8]) -> Option<Method> {
        Some(match name {
            b"get" => Method("GET", false),
            b"head" => Method("HEAD", false),
            b"delete" => Method("DELETE", false),
            b"post" => Method("POST", true),
            b"put" => Method("PUT", true),
            b"patch" => Method("PATCH", true),
            _ => return None,
        })
    }
}

struct Request {
    method: Method,
    url: String,
    body: Vec<u8>,
    headers: Vec<(String, String)>,
    wait: Duration,
    rules: Rules,
}

/// The names of a request, checked as `hl.socket` checks them: every hop of a redirect
/// comes through here.
#[derive(Debug)]
struct Checked(Rules);

impl ureq::unversioned::resolver::Resolver for Checked {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        _timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let refused = |e: String| ureq::Error::Io(std::io::Error::other(e));
        let host = uri.host().ok_or_else(|| refused("no host".into()))?;
        let port = uri.port_u16().unwrap_or(match uri.scheme_str() {
            Some("https") => 443,
            _ => 80,
        });
        let found = checked(&self.0, host, port, look_up).map_err(refused)?;
        let mut out = self.empty();
        for address in found.into_iter().take(16) {
            out.push(address);
        }
        Ok(out)
    }
}

fn fetch(request: Request) -> Result<Response, String> {
    use ureq::tls::{RootCerts, TlsConfig};
    // The newer provider of this crate needs a C library that is much larger.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(provider)
        .build();
    let config = ureq::Agent::config_builder()
        // A proxy of the environment would connect where nothing was checked.
        .proxy(None)
        .tls_config(tls)
        .max_redirects(MAX_REDIRECTS)
        .timeout_global(Some(request.wait))
        .http_status_as_error(false)
        .user_agent("tinyhlds")
        .build();
    let agent = ureq::Agent::with_parts(
        config,
        ureq::unversioned::transport::DefaultConnector::default(),
        Checked(request.rules),
    );
    let mut call = ureq::http::Request::builder()
        .method(request.method.0)
        .uri(&request.url);
    for (name, value) in &request.headers {
        call = call.header(name, value);
    }
    let response = if request.method.1 {
        agent.run(call.body(request.body).map_err(|e| e.to_string())?)
    } else {
        agent.run(call.body(()).map_err(|e| e.to_string())?)
    };
    let mut response = response.map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .take(64)
        // lossy: an HTTP header, not text of the game
        .map(|(n, v)| (n.as_str().to_string(), v.as_bytes().to_vec()))
        .collect();
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .map_err(|e| e.to_string())?;
    Ok(Response {
        status,
        headers,
        body,
    })
}

unsafe fn push_response(l: *mut lua_State, got: Result<Response, String>) -> c_int {
    match got {
        Ok(r) => {
            lua_createtable(l, 0, 3);
            lua_pushnumber(l, f64::from(r.status));
            lua_setfield(l, -2, c"status".as_ptr());
            push_bytes(l, &r.body);
            lua_setfield(l, -2, c"body".as_ptr());
            lua_createtable(l, 0, r.headers.len() as c_int);
            for (name, value) in &r.headers {
                push_bytes(l, &name.raw());
                push_bytes(l, value);
                lua_rawset(l, -3);
            }
            lua_setfield(l, -2, c"headers".as_ptr());
            1
        }
        Err(e) => failed(l, &e),
    }
}

/// `http(method, url, body, headers, timeout, done)`; `headers` is a list of names and
/// values in turn.
unsafe extern "C-unwind" fn http(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        lua_settop(l, 6);
        let method = Method::named(arg_bytes(l, 1)?).ok_or("hl.http: no such method")?;
        let data = crate::life::managed(host, "http")?;
        let (addon, name) = (Arc::clone(&data.addon), data.name);
        let url = gs_proto::text::decode(arg_bytes(l, 2)?).into_owned();
        let lower = url.to_ascii_lowercase();
        if url.len() > 4096 || !(lower.starts_with("http://") || lower.starts_with("https://")) {
            return Err("hl.http needs an http or https address".to_string());
        }
        let body = if lua_type(l, 3) != LUA_TNIL {
            arg_bytes(l, 3)?.to_vec()
        } else {
            Vec::new()
        };
        if body.len() as u64 > MAX_BODY {
            return Err("hl.http: the body is too large".to_string());
        }
        let mut headers = Vec::new();
        if lua_type(l, 4) == LUA_TTABLE {
            for i in 0..32 {
                lua_rawgeti(l, 4, 2 * i + 1);
                lua_rawgeti(l, 4, 2 * i + 2);
                if lua_type(l, -2) != LUA_TSTRING || lua_type(l, -1) != LUA_TSTRING {
                    lua_pop(l, 2);
                    break;
                }
                let top = lua_gettop(l);
                headers.push((
                    gs_proto::text::decode(arg_bytes(l, top - 1)?).into_owned(),
                    gs_proto::text::decode(arg_bytes(l, top)?).into_owned(),
                ));
                lua_pop(l, 2);
            }
        }
        let wait = seconds(l, 5);
        if !lua_isfunction(l, 6) {
            return Err("hl.http needs a callback".to_string());
        }
        let rules = match rules(host, "http") {
            Ok(rules) => rules,
            Err(e) => return Ok(failed(l, &e)),
        };
        let slot = match Slot::take(&host.net.live, &addon.hub.connections) {
            Ok(slot) => slot,
            Err(e) => return Ok(failed(l, &e)),
        };
        lua_pushvalue(l, 6);
        let rf = luaL_ref(l, LUA_REGISTRYINDEX);
        let what = format!("{name}: a request");
        let promise = match addon.hub.promise(host.serial, rf, what, &host.waiting) {
            Ok(promise) => promise,
            Err(e) => {
                luaL_unref(l, LUA_REGISTRYINDEX, rf);
                return Ok(failed(l, &e));
            }
        };
        let request = Request {
            method,
            url,
            body,
            headers,
            wait,
            rules,
        };
        std::thread::Builder::new()
            .name("th-http".into())
            .spawn(move || {
                let got = fetch(request);
                drop(slot);
                // SAFETY: the callback's state is running.
                promise.send(Box::new(move |l| unsafe { push_response(l, got) }));
            })
            .map_err(|e| format!("hl.http: cannot start a thread: {e}"))?;
        lua_pushboolean(l, 1);
        Ok(1)
    })
}

pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 4] = [
    (c"socket", socket),
    (c"send", send),
    (c"close", close),
    (c"http", http),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(list: &[&str]) -> Rules {
        Rules(list.iter().map(|s| Allowed::read(s)).collect())
    }

    fn answers(list: &[&str]) -> impl FnOnce(&str, u16) -> std::io::Result<Vec<SocketAddr>> {
        let list: Vec<SocketAddr> = list
            .iter()
            .map(|a| SocketAddr::new(a.parse().expect("an address"), 80))
            .collect();
        move |_, _| Ok(list)
    }

    #[test]
    fn private_addresses_need_their_own_entry_mapped_ones_too() {
        let inside = [
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.1",
            "172.31.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::127.0.0.1",
            "64:ff9b::7f00:1",
            "2002:7f00:1::",
            "2001::1",
        ];
        for address in inside {
            for open in [rules(&["*"]), rules(&["name.test"])] {
                let got = checked(&open, "name.test", 80, answers(&[address]));
                assert!(got.is_err(), "{address}: {got:?}");
            }
        }
        for address in ["1.1.1.1", "2606:4700::1111", "::ffff:8.8.8.8"] {
            assert!(checked(&rules(&["*"]), "name.test", 80, answers(&[address])).is_ok());
        }
        let owner = rules(&["name.test", "10.0.0.0/8", "::1"]);
        for address in ["10.200.0.1", "::ffff:10.0.0.1", "::1"] {
            assert!(checked(&owner, "name.test", 80, answers(&[address])).is_ok());
        }
    }

    #[test]
    fn the_checked_address_is_the_only_one_handed_on() {
        let list = rules(&["*.example.test"]);
        let mut asked = 0;
        let got = checked(&list, "A.Example.Test", 80, |_, _| {
            asked += 1;
            answers(&["127.0.0.1", "::ffff:1.2.3.4"])("", 0)
        });
        assert_eq!(got, Ok(vec!["1.2.3.4:80".parse().expect("an address")]));
        assert_eq!(asked, 1);
        for host in ["example.test", "evil.test", "a.example.test.evil.test"] {
            let got = checked(&list, host, 80, |_, _| {
                panic!("no look up for a refused name")
            });
            assert!(got.is_err(), "{host}");
        }
        // A listed address does not let another name in that resolves to it.
        let one = rules(&["127.0.0.1"]);
        assert!(checked(&one, "evil.test", 80, answers(&["127.0.0.1"])).is_err());
        assert!(checked(
            &one,
            "[::ffff:127.0.0.1]",
            80,
            answers(&["::ffff:127.0.0.1"])
        )
        .is_ok());
    }
}
