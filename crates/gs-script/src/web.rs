//! The small web server behind `hl.web`: pages of plugins for the window of the message of
//! the day. Off until the owner names an address in `configs/web.toml`. A page is a text that
//! a plugin left here under a random name, for one player and for some minutes. The threads
//! here never touch the game: what a player sends waits in a queue until the plugin's clock
//! takes it.

use std::collections::{HashMap, VecDeque};
use std::ffi::{c_int, c_void, CStr};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use luajit_sys::*;

use crate::api::{arg_bytes, guarded_raw};
use crate::cfg::{Doc, Val};
use crate::hub::lock;
use crate::vm::HostState;

pub(crate) const CONFIG: &str = "configs/web.toml";

const MAX_PAGE: usize = 128 * 1024;
/// The open pages of one plugin, and the bytes of all.
const MAX_PAGES: usize = 256;
const MAX_BYTES: usize = 32 << 20;
const MAX_CONNECTIONS: usize = 32;
/// Of one address. The machine itself has no such limit: a proxy may run there.
const MAX_OF_ONE: usize = 8;
/// New connections in a second; more wait.
const MAX_ACCEPTS: u32 = 200;
/// How often one page is loaded or sent back in a minute.
const MAX_LOADS: u32 = 120;
const MAX_HEAD: usize = 8 * 1024;
const MAX_FORM: usize = 16 * 1024;
const MAX_FIELDS: usize = 64;
/// How long a request may take to come, the plugin to answer, and the answer to go out.
const READ_LIMIT: Duration = Duration::from_secs(5);
const ANSWER_LIMIT: Duration = Duration::from_secs(5);
const WRITE_LIMIT: Duration = Duration::from_secs(15);

struct Page {
    /// The plugin state, its number of the page, and for whom.
    serial: u64,
    id: u32,
    player: u16,
    user: i32,
    html: Arc<[u8]>,
    scripts: bool,
    until: Instant,
    loads: u32,
    minute: Instant,
}

type Form = Vec<(String, String)>;

/// What a player sent. Its thread waits for `done`.
struct Post {
    token: String,
    form: Form,
    until: Instant,
    done: SyncSender<()>,
}

#[derive(Default)]
struct Pages {
    open: HashMap<String, Page>,
    bytes: usize,
    posts: VecDeque<Post>,
}

impl Pages {
    fn add(&mut self, token: String, page: Page) {
        self.bytes += page.html.len();
        self.open.insert(token, page);
    }

    fn remove_where(&mut self, gone: impl Fn(&Page) -> bool) {
        let bytes = &mut self.bytes;
        self.open.retain(|_, page| {
            let stays = !gone(page);
            if !stays {
                *bytes -= page.html.len();
            }
            stays
        });
    }

    fn fits(&self, serial: u64, more: usize) -> Result<(), String> {
        if more > MAX_PAGE {
            return Err(format!("a page holds at most {MAX_PAGE} bytes"));
        }
        let own = self.open.values().filter(|p| p.serial == serial).count();
        if own >= MAX_PAGES || self.bytes + more > MAX_BYTES {
            return Err("too many pages are open".to_string());
        }
        Ok(())
    }

    /// The page of a request, unless it is gone or asked for too often.
    fn visit(&mut self, token: &str, now: Instant) -> Result<&Page, u16> {
        let page = (self.open.get_mut(token).filter(|p| p.until > now)).ok_or(404u16)?;
        if now.duration_since(page.minute) >= Duration::from_secs(60) {
            (page.minute, page.loads) = (now, 0);
        }
        page.loads += 1;
        if page.loads > MAX_LOADS {
            return Err(429);
        }
        Ok(page)
    }
}

/// The pages of every plugin and, once one is shown, the server for them.
#[derive(Default)]
pub(crate) struct Web {
    pages: Arc<Mutex<Pages>>,
    running: Mutex<Option<Running>>,
}

struct Running {
    asked: SocketAddr,
    /// With the port the system chose, if the owner asked for 0.
    at: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, SeqCst);
        // The thread waits for a connection: give it one.
        let mut to = self.at;
        if to.ip().is_unspecified() {
            to.set_ip(match to {
                SocketAddr::V4(_) => Ipv4Addr::LOCALHOST.into(),
                SocketAddr::V6(_) => Ipv6Addr::LOCALHOST.into(),
            });
        }
        let woken = TcpStream::connect_timeout(&to, Duration::from_millis(500)).is_ok();
        if let Some(thread) = self.thread.take().filter(|_| woken) {
            let _ = thread.join();
        }
    }
}

/// What `web.toml` says: where to listen, and what the links begin with.
#[derive(Debug, PartialEq)]
struct Settings {
    listen: SocketAddr,
    url: Option<String>,
}

impl Settings {
    /// None when the owner set no address.
    fn read(doc: &Doc) -> Result<Option<Settings>, String> {
        let text = |key: &str| match doc.get(key).map(|i| &i.value) {
            None => Ok(None),
            Some(Val::Str(s)) => Ok(Some(s.trim()).filter(|s| !s.is_empty())),
            Some(_) => Err(format!("{CONFIG}: {key} is a text")),
        };
        let Some(listen) = text("listen")? else {
            return Ok(None);
        };
        let listen: SocketAddr = (listen.parse())
            .map_err(|_| format!("{CONFIG}: listen is an address and a port, as 192.0.2.1:8080"))?;
        let url = text("url")?.map(|u| u.trim_end_matches('/').to_string());
        if let Some(url) = &url {
            let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~:/[]%".contains(&b);
            let host = (url.strip_prefix("http://")).or_else(|| url.strip_prefix("https://"));
            if url.len() > 200 || host.is_none_or(str::is_empty) || !url.bytes().all(plain) {
                return Err(format!("{CONFIG}: url begins with http:// or https://"));
            }
        } else if listen.ip().is_unspecified() {
            return Err(format!("{CONFIG}: {listen} needs url, what players open"));
        }
        Ok(Some(Settings { listen, url }))
    }
}

/// 128 random bits of the system, as a name.
fn token() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("the system gives no random numbers: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl Web {
    /// Starts the server, or moves it to a new address. Returns what links begin with.
    fn start(&self, settings: Settings) -> Result<String, String> {
        let mut running = lock(&self.running);
        if running.as_ref().is_none_or(|r| r.asked != settings.listen) {
            *running = None;
            *running = Some(listen(settings.listen, Arc::clone(&self.pages))?);
        }
        let at = running.as_ref().map_or(settings.listen, |r| r.at);
        Ok(settings.url.unwrap_or_else(|| format!("http://{at}")))
    }

    pub(crate) fn stop(&self) {
        *lock(&self.running) = None;
        *lock(&self.pages) = Pages::default();
    }
}

fn listen(asked: SocketAddr, pages: Arc<Mutex<Pages>>) -> Result<Running, String> {
    let failed = |e: std::io::Error| format!("cannot listen on {asked}: {e}");
    let listener = TcpListener::bind(asked).map_err(failed)?;
    let at = listener.local_addr().map_err(failed)?;
    let stop = Arc::new(AtomicBool::new(false));
    let ending = Arc::clone(&stop);
    let thread = std::thread::Builder::new()
        .name("th-web".into())
        .spawn(move || accept(&listener, &pages, &ending))
        .map_err(failed)?;
    Ok(Running {
        asked,
        at,
        stop,
        thread: Some(thread),
    })
}

/// The open connections by address. A connection takes its place and gives it back.
struct Place(Arc<Mutex<Vec<IpAddr>>>, IpAddr);

impl Place {
    fn take(all: &Arc<Mutex<Vec<IpAddr>>>, ip: IpAddr) -> Option<Place> {
        let ip = ip.to_canonical();
        let mut list = lock(all);
        let own = list.iter().filter(|&&other| other == ip).count();
        if list.len() >= MAX_CONNECTIONS || (own >= MAX_OF_ONE && !ip.is_loopback()) {
            return None;
        }
        list.push(ip);
        Some(Place(Arc::clone(all), ip))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut list = lock(&self.0);
        if let Some(i) = list.iter().position(|&ip| ip == self.1) {
            list.swap_remove(i);
        }
    }
}

fn accept(listener: &TcpListener, pages: &Arc<Mutex<Pages>>, stop: &AtomicBool) {
    let all = Arc::default();
    let (mut second, mut count) = (Instant::now(), 0);
    loop {
        let came = listener.accept();
        if stop.load(SeqCst) {
            return;
        }
        if second.elapsed() >= Duration::from_secs(1) {
            (second, count) = (Instant::now(), 0);
        }
        count += 1;
        if count >= MAX_ACCEPTS {
            std::thread::sleep(Duration::from_secs(1).saturating_sub(second.elapsed()));
        }
        let Ok((stream, from)) = came else {
            // No file handle is left, or the client went away: neither comes at full speed.
            std::thread::sleep(Duration::from_millis(20));
            continue;
        };
        let Some(place) = Place::take(&all, from.ip()) else {
            continue;
        };
        let pages = Arc::clone(pages);
        // Without a thread the connection closes.
        let _ = std::thread::Builder::new()
            .name("th-web-page".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let _place = place;
                let _ = serve(stream, &pages);
            });
    }
}

/// Reads and writes that all end at one time, however slowly the other side goes.
struct Timed {
    stream: TcpStream,
    end: Instant,
}

impl Timed {
    fn left(&self) -> std::io::Result<Duration> {
        let left = self.end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        Ok(left)
    }

    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        self.stream.set_read_timeout(Some(self.left()?))?;
        self.stream.read(into)
    }

    fn write_all(&mut self, mut bytes: &[u8]) -> std::io::Result<()> {
        while !bytes.is_empty() {
            self.stream.set_write_timeout(Some(self.left()?))?;
            match self.stream.write(bytes)? {
                0 => return Err(std::io::ErrorKind::WriteZero.into()),
                n => bytes = &bytes[n..],
            }
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq)]
enum Method {
    Get,
    Head,
    Post,
}

#[derive(Debug, PartialEq)]
struct Head {
    method: Method,
    token: String,
    /// The bytes that follow the head.
    length: usize,
}

impl Head {
    /// Reads the lines before the empty one. An error is the status to answer.
    fn read(head: &[u8]) -> Result<Head, u16> {
        let head = std::str::from_utf8(head).map_err(|_| 400u16)?;
        let mut lines = head.split("\r\n");
        let mut first = lines.next().unwrap_or_default().split(' ');
        let (method, target, version) = (first.next(), first.next(), first.next());
        if first.next().is_some() || !matches!(version, Some("HTTP/1.1" | "HTTP/1.0")) {
            return Err(400);
        }
        let method = match method {
            Some("GET") => Method::Get,
            Some("HEAD") => Method::Head,
            Some("POST") => Method::Post,
            _ => return Err(405),
        };
        let (mut length, mut form) = (None, false);
        for line in lines {
            let (name, value) = line.split_once(':').ok_or(400u16)?;
            let value = value.trim();
            if name.eq_ignore_ascii_case("content-length") {
                let digits = !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit());
                if length.is_some() || !digits {
                    return Err(400);
                }
                length = Some(value.parse::<usize>().map_err(|_| 413u16)?);
            } else if name.eq_ignore_ascii_case("transfer-encoding") {
                return Err(411);
            } else if name.eq_ignore_ascii_case("content-type") {
                let kind = value.split(';').next().unwrap_or_default().trim();
                form = kind.eq_ignore_ascii_case("application/x-www-form-urlencoded");
            }
        }
        let length = match (&method, length) {
            (Method::Post, None) => return Err(411),
            (Method::Post, Some(n)) if n > MAX_FORM => return Err(413),
            (Method::Post, Some(_)) if !form => return Err(415),
            (Method::Post, Some(n)) => n,
            (_, None | Some(0)) => 0,
            _ => return Err(400),
        };
        // A proxy may put a path before the name.
        let path = target.unwrap_or_default().split('?').next();
        let token = path.unwrap_or_default().rsplit('/').next();
        let token = token.unwrap_or_default();
        let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        if token.len() != 32 || !token.bytes().all(hex) {
            return Err(404);
        }
        Ok(Head {
            method,
            token: token.to_string(),
            length,
        })
    }
}

/// The fields of a form, in their order.
fn fields(body: &[u8]) -> Result<Form, u16> {
    fn plain(text: &[u8]) -> String {
        let digit = |at: usize| text.get(at).and_then(|b| (*b as char).to_digit(16));
        let mut out = Vec::with_capacity(text.len());
        let mut at = 0;
        while at < text.len() {
            match (text[at], digit(at + 1), digit(at + 2)) {
                (b'%', Some(high), Some(low)) => {
                    out.push((high * 16 + low) as u8);
                    at += 2;
                }
                (b'+', ..) => out.push(b' '),
                (b, ..) => out.push(b),
            }
            at += 1;
        }
        // lossy: a browser sends UTF-8, and a plugin gets nothing else
        String::from_utf8_lossy(&out).replace('\0', "")
    }
    let mut form = Form::new();
    for field in body.split(|&b| b == b'&').filter(|f| !f.is_empty()) {
        if form.len() == MAX_FIELDS {
            return Err(413);
        }
        let split = field.iter().position(|&b| b == b'=');
        let (name, value) = match split {
            Some(i) => (&field[..i], &field[i + 1..]),
            None => (field, &b""[..]),
        };
        form.push((plain(name), plain(value)));
    }
    Ok(form)
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        303 => "See Other",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        _ => "Service Unavailable",
    }
}

enum Answer {
    Page {
        html: Arc<[u8]>,
        scripts: bool,
    },
    /// Load the page again, as it is now.
    Again(String),
}

/// Reads one request and answers it. An error ends the connection without a word.
fn serve(stream: TcpStream, pages: &Mutex<Pages>) -> std::io::Result<()> {
    let end = Instant::now() + READ_LIMIT;
    let mut net = Timed { stream, end };
    let mut got = Vec::new();
    let mut piece = [0u8; 2048];
    let body = loop {
        let n = net.read(&mut piece)?;
        if n == 0 {
            return Ok(());
        }
        // The end may lie across two pieces.
        let from = got.len().saturating_sub(3);
        got.extend_from_slice(&piece[..n]);
        if let Some(i) = got[from..].windows(4).position(|w| w == b"\r\n\r\n") {
            break from + i + 4;
        }
        if got.len() > MAX_HEAD {
            return answer(&mut net, Err(431), false);
        }
    };
    let head = match Head::read(&got[..body - 4]) {
        Ok(head) => head,
        Err(status) => return answer(&mut net, Err(status), false),
    };
    while got.len() < body + head.length {
        let n = net.read(&mut piece)?;
        if n == 0 {
            return Ok(());
        }
        got.extend_from_slice(&piece[..n]);
    }
    let result = match head.method {
        Method::Post => post(pages, head.token, &got[body..body + head.length]),
        _ => lock(pages)
            .visit(&head.token, Instant::now())
            .map(|page| Answer::Page {
                html: Arc::clone(&page.html),
                scripts: page.scripts,
            }),
    };
    answer(&mut net, result, head.method == Method::Head)
}

/// Hands what a player sent to the plugin, and waits until it was taken.
fn post(pages: &Mutex<Pages>, token: String, body: &[u8]) -> Result<Answer, u16> {
    let form = fields(body)?;
    let (done, wait): (_, Receiver<()>) = sync_channel(1);
    {
        let now = Instant::now();
        let mut pages = lock(pages);
        pages.visit(&token, now)?;
        pages.posts.push_back(Post {
            token: token.clone(),
            form,
            until: now + ANSWER_LIMIT,
            done,
        });
    }
    match wait.recv_timeout(ANSWER_LIMIT) {
        Ok(()) => Ok(Answer::Again(token)),
        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => Err(503),
    }
}

fn answer(net: &mut Timed, what: Result<Answer, u16>, head_only: bool) -> std::io::Result<()> {
    let mut extra = String::new();
    let (status, html): (u16, Arc<[u8]>) = match what {
        Ok(Answer::Page { html, scripts }) => {
            // Without `scripts`, nothing in a page runs: not even what a player's name holds.
            let run = if scripts { "'unsafe-inline'" } else { "'none'" };
            extra = format!(
                "Content-Security-Policy: default-src 'none'; img-src http: https: data:; \
                 media-src http: https:; style-src 'unsafe-inline'; form-action 'self'; \
                 base-uri 'none'; script-src {run}\r\n"
            );
            (200, html)
        }
        Ok(Answer::Again(token)) => {
            extra = format!("Location: {token}\r\n");
            (303, Arc::default())
        }
        Err(status) => {
            let text = match status {
                404 => "This page is closed.",
                429 => "Too often. Wait a minute.",
                503 => "The server is busy. Go back and try again.",
                _ => reason(status),
            };
            let html = format!("<!DOCTYPE html><title>{status}</title><p>{text}</p>");
            (status, html.into_bytes().into())
        }
    };
    net.end = Instant::now() + WRITE_LIMIT;
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
         X-Content-Type-Options: nosniff\r\n{extra}Connection: close\r\n\r\n",
        reason(status),
        html.len()
    );
    net.write_all(head.as_bytes())?;
    if !head_only {
        net.write_all(&html)?;
    }
    net.stream.shutdown(Shutdown::Write)?;
    // What is still unread would cut the answer off: read a little of it.
    net.end = Instant::now() + Duration::from_secs(1);
    let mut piece = [0u8; 2048];
    for _ in 0..32 {
        if net.read(&mut piece)? == 0 {
            break;
        }
    }
    Ok(())
}

/// The pages of one plugin state. They close with it.
#[derive(Default)]
pub(crate) struct Own {
    /// What the plugin's function works on. Dropped without an answer, its player reads that
    /// the server is busy.
    current: Option<Post>,
    /// The web server and the state's serial, once a page was shown.
    shown: Option<(Arc<Mutex<Pages>>, u64)>,
}

impl Drop for Own {
    fn drop(&mut self) {
        if let Some((pages, serial)) = &self.shown {
            lock(pages).remove_where(|p| p.serial == *serial);
        }
    }
}

unsafe fn failed(l: *mut lua_State, why: &str) -> c_int {
    lua_pushnil(l);
    lua_pushlstring(l, why.as_ptr().cast(), why.len());
    2
}

unsafe fn whole(l: *mut lua_State, idx: c_int) -> f64 {
    lua_tonumberx(l, idx, std::ptr::null_mut())
}

fn settings(host: &HostState) -> Result<Settings, String> {
    let data = crate::life::managed(host, "web")?;
    let doc = data.addon.doc(CONFIG).unwrap_or_default();
    Settings::read(&doc)?
        .ok_or_else(|| format!("web pages are off: the owner sets listen in {CONFIG}"))
}

/// `is_on()`: true, or nil and why not.
unsafe extern "C-unwind" fn is_on(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| match settings(host) {
        Ok(_) => {
            lua_pushboolean(l, 1);
            Ok(1)
        }
        Err(e) => Ok(failed(l, &e)),
    })
}

/// `open(id, player, userid, html, seconds, scripts)`: the link, or nil and why not. The
/// player's last link to the same page closes.
unsafe extern "C-unwind" fn open(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        let (id, player) = (whole(l, 1) as u32, whole(l, 2) as u16);
        let html: Arc<[u8]> = arg_bytes(l, 4)?.into();
        let now = Instant::now();
        let seconds = whole(l, 5).clamp(1.0, 86400.0);
        let (user, scripts) = (whole(l, 3) as i32, lua_toboolean(l, 6) != 0);
        let serial = host.serial;
        let opened = settings(host).and_then(|settings| {
            let addon = Arc::clone(&crate::life::managed(host, "web")?.addon);
            let url = addon.hub.web.start(settings)?;
            let token = token()?;
            let mut pages = lock(&addon.hub.web.pages);
            pages.remove_where(|p| {
                p.until <= now || (p.serial, p.id, p.player) == (serial, id, player)
            });
            pages.fits(serial, html.len())?;
            pages.add(
                token.clone(),
                Page {
                    serial,
                    id,
                    player,
                    user,
                    html,
                    scripts,
                    until: now + Duration::from_secs_f64(seconds),
                    loads: 0,
                    minute: now,
                },
            );
            drop(pages);
            let pages = Arc::clone(&addon.hub.web.pages);
            host.web.shown.get_or_insert((pages, serial));
            Ok(format!("{url}/{token}"))
        });
        match opened {
            Ok(link) => {
                lua_pushlstring(l, link.as_ptr().cast(), link.len());
                Ok(1)
            }
            Err(e) => Ok(failed(l, &e)),
        }
    })
}

/// `update(id, player, html)`: what the player's next load shows. False without such a page.
unsafe extern "C-unwind" fn update(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        let (id, player) = (whole(l, 1) as u32, whole(l, 2) as u16);
        let html: Arc<[u8]> = arg_bytes(l, 3)?.into();
        if html.len() > MAX_PAGE {
            return Err(format!("hl.web: a page holds at most {MAX_PAGE} bytes"));
        }
        let mut found = false;
        if let Some((pages, serial)) = &host.web.shown {
            let pages = &mut *lock(pages);
            let own = |p: &&mut Page| (p.serial, p.id, p.player) == (*serial, id, player);
            if let Some(page) = pages.open.values_mut().find(own) {
                let bytes = pages.bytes - page.html.len() + html.len();
                if bytes > MAX_BYTES {
                    return Err("hl.web: too many pages are open".to_string());
                }
                (pages.bytes, page.html, found) = (bytes, html, true);
            }
        }
        lua_pushboolean(l, c_int::from(found));
        Ok(1)
    })
}

/// `close(id, player)`: closes the player's page; an id of 0 is every page of the plugin.
unsafe extern "C-unwind" fn close(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        let (id, player) = (whole(l, 1) as u32, whole(l, 2) as u16);
        if let Some((pages, serial)) = &host.web.shown {
            lock(pages).remove_where(|p| {
                p.serial == *serial && (id == 0 || (p.id, p.player) == (id, player))
            });
        }
        Ok(0)
    })
}

/// `next()`: the page, player, user id and fields of what a player sent, or nil.
unsafe extern "C-unwind" fn next(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        host.web.current = None;
        let Some((pages, serial)) = &host.web.shown else {
            return Ok(0);
        };
        let now = Instant::now();
        let found = {
            let pages = &mut *lock(pages);
            // A post whose page closed, or whose player waits no more, goes unheard.
            let open = &pages.open;
            (pages.posts).retain(|post| post.until > now && open.contains_key(&post.token));
            let own = |post: &Post| open.get(&post.token).filter(|p| p.serial == *serial);
            let at = pages.posts.iter().position(|post| own(post).is_some());
            at.and_then(|at| {
                let (id, player, user) = own(&pages.posts[at]).map(|p| (p.id, p.player, p.user))?;
                Some((pages.posts.remove(at)?, id, player, user))
            })
        };
        let Some((mut post, id, player, user)) = found else {
            return Ok(0);
        };
        lua_pushnumber(l, f64::from(id));
        lua_pushnumber(l, f64::from(player));
        lua_pushnumber(l, f64::from(user));
        lua_createtable(l, 0, post.form.len() as c_int);
        for (name, value) in std::mem::take(&mut post.form) {
            lua_pushlstring(l, name.as_ptr().cast(), name.len());
            lua_pushlstring(l, value.as_ptr().cast(), value.len());
            lua_rawset(l, -3);
        }
        host.web.current = Some(post);
        Ok(4)
    })
}

/// `done()`: the player's browser loads the page again.
unsafe extern "C-unwind" fn done(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, _| {
        if let Some(post) = host.web.current.take() {
            let _ = post.done.try_send(());
        }
        Ok(0)
    })
}

const FUNCTIONS: [(&CStr, lua_CFunction); 6] = [
    (c"is_on", is_on),
    (c"open", open),
    (c"update", update),
    (c"close", close),
    (c"next", next),
    (c"done", done),
];

/// Installs `web.lua`.
///
/// SAFETY: `l` is an open state with `hl`, and `host` its box.
pub(crate) unsafe fn prelude(l: *mut lua_State, host: *mut HostState) -> bool {
    if !crate::vm::load_built_in(l, include_str!("web.lua")) {
        return false;
    }
    lua_getglobal(l, c"hl".as_ptr());
    lua_createtable(l, 0, FUNCTIONS.len() as c_int);
    for (name, f) in FUNCTIONS {
        lua_pushlightuserdata(l, host as *mut c_void);
        lua_pushcclosure(l, f, 1);
        lua_setfield(l, -2, name.as_ptr());
    }
    if lua_pcall(l, 2, 1, 0) != 0 {
        return false;
    }
    (*host).web_end = luaL_ref(l, LUA_REGISTRYINDEX);
    true
}

#[cfg(test)]
#[path = "web_tests.rs"]
mod tests;
