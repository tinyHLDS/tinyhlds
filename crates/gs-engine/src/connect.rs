//! Admits a connecting client, and routes its later packets.
//!
//! The net thread hands every `connect` datagram to the sim thread in a [`ConnectPacket`]. The
//! sim thread runs SV_ConnectClient against its clients and the cvars of its frame
//! (`SignonServer::connect`), sends the reply, and gives the net thread the producer end of an
//! admitted client's inbox in a [`RouteEvent::Admit`]. A protocol 3 client needs a ticket of a
//! sane length. Without a session with Steam the ticket is not validated, and the id is
//! `STEAM_ID_LAN` with `sv_lan` on, else `STEAM_ID_PENDING`. With one (`steam.toml`) Steam is
//! asked first, and the id is the one it approves.

use gs_proto::text::Text as _;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender};
use std::sync::{Mutex, MutexGuard, PoisonError};

use gs_proto::bits::PAD;
use gs_proto::info::{info_is_valid, info_value_for_key};
use gs_proto::strtools::atoi;

use crate::cmd::Args;
use crate::connectionless::PROTOCOL_VERSION;
use crate::net::{self, NetAdr};
use crate::signon::SlotInfo;
use crate::unlag::MAX_CLIENTS;

/// Packets one client may have queued between the net thread and the sim thread.
pub const INBOX_CAPACITY: usize = 256;
/// Connect datagrams the net thread may have queued for the sim thread. More are dropped, as a
/// full socket buffer drops them.
pub const CONNECT_QUEUE: usize = 64;
/// Largest userinfo string accepted (MAX_INFO_STRING - 1, as the engine fixes checks it).
pub(crate) const MAX_USERINFO: usize = 255;
/// `szSteamAuthBuf`: a ticket must be shorter.
pub(crate) const STEAM_AUTH_BUF: usize = 1024;
const OOB_HEADER: [u8; 4] = [0xff; 4];
pub(crate) const S2C_CONNECTION: u8 = b'B';
const S2C_REJECT: u8 = b'9';
/// S2C_BADPASSWORD.
const S2C_PASSWORD: u8 = b'8';

/// What the sim thread needs to start serving a newly admitted client.
pub struct Join {
    pub slot: usize,
    /// Tells the sim thread's [`RouteEvent::Freed`] apart from a later client in the same slot.
    pub gen: u32,
    pub addr: SocketAddrV4,
    pub userid: u32,
    /// The client's userinfo string, as SV_CheckUserInfo leaves it.
    pub userinfo: Vec<u8>,
    /// MD5 of the 64-byte `hashedcdkey` field, sent in every `svc_updateuserinfo`.
    pub hashed_cdkey: [u8; 16],
    pub idtype: IdType,
    /// `network_userid.m_SteamID`.
    pub steam_id: u64,
    pub inbox: rtrb::Consumer<Vec<u8>>,
}

/// `network_userid.idtype` (AUTH_IDTYPE_* of).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdType {
    /// A slot that no client has held since SV_ClearClient.
    #[default]
    Unknown,
    /// A player. Every one of them is a Steam client.
    Steam,
    /// Any id that is written without `STEAM_`. No client has one.
    Valve,
    /// An HLTV proxy, which comes without a Steam ticket.
    Local,
}

/// The first id that Steam gives an unauthenticated user of a server: the public universe, an
/// anonymous game server, instance 1 and account 0. The account number goes up by one with each.
const ANONYMOUS_STEAM_ID: u64 = 0x0140_0001_0000_0000;

/// A `connect` datagram, on its way from the net thread to the sim thread.
pub struct ConnectPacket {
    pub from: SocketAddrV4,
    pub data: Vec<u8>,
}

/// What the sim thread tells the net thread about its routes.
pub enum RouteEvent {
    /// A client was admitted in `slot`: its datagrams from `addr` go to `inbox`.
    Admit {
        slot: usize,
        gen: u32,
        addr: SocketAddrV4,
        inbox: rtrb::Producer<Vec<u8>>,
    },
    /// The sim thread has dropped the client of `slot`.
    Freed { slot: usize, gen: u32 },
}

/// Who holds each client slot, and the userid counter: the part of `g_psvs.clients` that the
/// connect path and the fake clients share with the level loader. A slot is free, or held by
/// a player's connection (its `gen`), or by a fake client.
pub struct SlotPool {
    owners: [AtomicU32; MAX_CLIENTS],
    /// `g_userid`, the id the next client gets.
    next_userid: AtomicU32,
    /// The gen of the next connection.
    next_gen: AtomicU32,
    /// How many users have come without a Steam ticket since the last Host_ShutdownServer.
    anonymous: AtomicU32,
    /// The slots' idents while a level loads (`SignonServer::infos`): the settle frames of
    /// SV_ActivateServer run inside the load, and the game may create a fake client there.
    lent: Mutex<Vec<SlotInfo>>,
}

/// `SlotPool::owners` for a slot without a client. A `gen` starts at 1.
const SLOT_FREE: u32 = 0;
/// `SlotPool::owners` for a fake client.
const SLOT_FAKE: u32 = u32::MAX;

impl Default for SlotPool {
    fn default() -> Self {
        Self {
            owners: [const { AtomicU32::new(SLOT_FREE) }; MAX_CLIENTS],
            next_userid: AtomicU32::new(1),
            next_gen: AtomicU32::new(1),
            anonymous: AtomicU32::new(0),
            lent: Mutex::default(),
        }
    }
}

impl SlotPool {
    /// The slots' infos while a level loads. Only the sim thread takes the lock.
    pub(crate) fn lent(&self) -> MutexGuard<'_, Vec<SlotInfo>> {
        self.lent.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `g_userid++`.
    pub(crate) fn take_userid(&self) -> u32 {
        self.next_userid.fetch_add(1, Ordering::Relaxed)
    }

    /// `g_userid`, for Host_Stats_f's total-user column.  The load shares the same relaxed
    /// counter as `take_userid`: it is a diagnostic snapshot, not a reservation.
    pub fn next_userid(&self) -> u32 {
        self.next_userid.load(Ordering::Relaxed)
    }

    /// CreateUnauthenticatedUserConnection of the Steam library.
    pub(crate) fn take_anonymous_id(&self) -> u64 {
        ANONYMOUS_STEAM_ID + u64::from(self.anonymous.fetch_add(1, Ordering::Relaxed))
    }

    /// Steam_Shutdown: the next map logs on to Steam anew, and the ids start over.
    pub(crate) fn restart_anonymous_ids(&self) {
        self.anonymous.store(0, Ordering::Relaxed);
    }

    /// A gen for a new connection, clear of the two marks that are not one.
    pub(crate) fn take_gen(&self) -> u32 {
        let gen = self.next_gen.fetch_add(1, Ordering::Relaxed);
        if gen == SLOT_FREE || gen == SLOT_FAKE {
            self.next_gen.store(2, Ordering::Relaxed);
            return 1;
        }
        gen
    }

    /// Moves `slot` from one holder to the next. False when `from` does not hold it.
    fn pass(&self, slot: usize, from: u32, to: u32) -> bool {
        self.owners[slot]
            .compare_exchange(from, to, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// Gives `gen` the first free one of `max_clients` slots.
    fn take_first(&self, max_clients: usize, gen: u32) -> Option<usize> {
        (0..max_clients.min(MAX_CLIENTS)).find(|&slot| self.pass(slot, SLOT_FREE, gen))
    }

    /// The first free slot, a new userid and the account of the Steam id, for a fake client.
    pub(crate) fn take_fake(&self, max_clients: usize) -> Option<(usize, u32, u32)> {
        let slot = self.take_first(max_clients, SLOT_FAKE)?;
        let account = self.take_anonymous_id() as u32;
        Some((slot, self.take_userid(), account))
    }

    /// Frees the slot of a dropped fake client.
    pub(crate) fn free_fake(&self, slot: usize) {
        self.pass(slot, SLOT_FAKE, SLOT_FREE);
    }

    /// Gives a player's connection `gen` the slot, which is free or held by `old`, the
    /// connection it takes over. False when a fake client holds it.
    pub(crate) fn hold(&self, slot: usize, old: Option<u32>, gen: u32) -> bool {
        self.pass(slot, old.unwrap_or(SLOT_FREE), gen) || self.pass(slot, SLOT_FREE, gen)
    }

    /// Whether a fake client holds `slot`.
    pub(crate) fn is_fake(&self, slot: usize) -> bool {
        self.owners[slot].load(Ordering::Acquire) == SLOT_FAKE
    }

    /// Frees the slot of a dropped player. A newer connection that has taken the slot over in
    /// the meantime keeps it.
    pub(crate) fn free(&self, slot: usize, gen: u32) {
        self.pass(slot, gen, SLOT_FREE);
    }
}

struct Route {
    addr: SocketAddrV4,
    gen: u32,
    inbox: rtrb::Producer<Vec<u8>>,
}

/// The net thread's address routes, and its end of the connect queue.
pub struct Lobby {
    routes: Vec<Option<Route>>,
    connects: SyncSender<ConnectPacket>,
    /// How many datagrams went into `connects`, so that the sim thread can run those and the
    /// rcon datagrams in the order they came.
    pub queued: u64,
    events: Receiver<RouteEvent>,
}

impl Lobby {
    /// Routes for `max_clients` slots, all empty. Connect datagrams go to `connects`, and the
    /// sim thread's admissions and drops come back on `events`.
    pub fn new(
        max_clients: usize,
        connects: SyncSender<ConnectPacket>,
        events: Receiver<RouteEvent>,
    ) -> Self {
        Self {
            routes: (0..max_clients).map(|_| None).collect(),
            connects,
            queued: 0,
            events,
        }
    }

    /// Queues a `connect` datagram for the sim thread. False when the queue is full.
    pub fn forward(&mut self, from: SocketAddrV4, packet: &[u8]) -> bool {
        let data = packet.to_vec();
        let queued = self.connects.try_send(ConnectPacket { from, data }).is_ok();
        self.queued += u64::from(queued);
        queued
    }

    /// Takes the sim thread's admissions and drops. A drop leaves a route that a newer client
    /// has taken in the meantime, which carries another generation. The sim thread sends an
    /// admission before its reply, so the route is in place before the client's first packet.
    pub fn reap(&mut self) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                RouteEvent::Admit {
                    slot,
                    gen,
                    addr,
                    inbox,
                } => {
                    for route in &mut self.routes {
                        if route
                            .as_ref()
                            .is_some_and(|r| crate::net::compare_socket_adr(r.addr, addr))
                        {
                            *route = None;
                        }
                    }
                    if let Some(route) = self.routes.get_mut(slot) {
                        *route = Some(Route { addr, gen, inbox });
                    }
                }
                RouteEvent::Freed { slot, gen } => {
                    if let Some(route) = self.routes.get_mut(slot) {
                        if route.as_ref().is_some_and(|r| r.gen == gen) {
                            *route = None;
                        }
                    }
                }
            }
        }
    }

    /// Hands an in-band packet to the client it came from. False when no client
    /// has that address, or its inbox is full.
    pub fn route(&mut self, from: SocketAddrV4, packet: &[u8]) -> bool {
        for route in self.routes.iter_mut().flatten() {
            if crate::net::compare_socket_adr(route.addr, from) {
                // With the room `read_move` wants behind the bytes, so it copies nothing.
                let mut held = Vec::with_capacity(packet.len() + PAD);
                held.extend_from_slice(packet);
                return route.inbox.push(held).is_ok();
            }
        }
        false
    }
}

/// A `connect` datagram as SV_ConnectionlessPacket reads it: the arguments of its first line,
/// and the length of the Steam ticket after the line.
pub(crate) struct ConnectLine {
    pub args: Args,
    pub ticket_len: usize,
}

/// over the datagram after its header, then Cmd_TokenizeString. The line ends at a NUL or a
/// newline, which it uses up, or at the end. Its 2048th byte is used up and lost.
pub(crate) fn read_connect(packet: &[u8]) -> ConnectLine {
    let body = packet.get(OOB_HEADER.len()..).unwrap_or(&[]);
    let mut used = 0;
    let mut len = 0;
    while let Some(&c) = body.get(used) {
        used += 1;
        if matches!(c, 0 | b'\n') || len == 2047 {
            break;
        }
        len += 1;
    }
    let mut args = Args::default();
    args.tokenize(&body[..len]);
    ConnectLine {
        args,
        ticket_len: body.len() - used,
    }
}

/// The `9` reply with the text.
pub(crate) fn reject(text: &str) -> Vec<u8> {
    let mut out = OOB_HEADER.to_vec();
    out.push(S2C_REJECT);
    // SV_RejectConnection formats into `char text[1024]`, which keeps 1023 bytes.
    let text = text.raw();
    out.extend_from_slice(&text[..text.len().min(1023)]);
    out.push(0);
    out
}

/// The packet SV_CheckChallenge sends for a wrong challenge.
pub(crate) fn no_challenge() -> Vec<u8> {
    reject("No challenge for your address.\n")
}

pub(crate) fn reject_password() -> Vec<u8> {
    let mut out = OOB_HEADER.to_vec();
    out.push(S2C_PASSWORD);
    out.extend_from_slice(b"BADPASSWORD\0");
    out
}

/// The `B` reply, with the NUL that Netchan_OutOfBandPrint sends.
pub(crate) fn accept(userid: u32, addr: SocketAddrV4, secure: bool, build: u32) -> Vec<u8> {
    let mut out = OOB_HEADER.to_vec();
    out.push(S2C_CONNECTION);
    let secure = u8::from(secure);
    let text = format!(" {} \"{addr}\" {secure} {build}\0", userid as i32);
    out.extend_from_slice(&text.raw());
    out
}

/// `contact` is sv_contact.
pub(crate) fn protocol_mismatch(proto: i32, contact: &str) -> Option<String> {
    let server = i32::from(PROTOCOL_VERSION);
    if proto == server {
        return None;
    }
    if proto < server {
        Some(format!(
            "This server is using a newer protocol ( {server} ) than your client ( {proto} ).  You should check for updates to your client.\n"
        ))
    } else {
        let contact = if contact.is_empty() {
            "(no email address specified)"
        } else {
            contact
        };
        Some(format!(
            "This server is using an older protocol ( {server} ) than your client ( {proto} ).  If you believe this server is outdated, you can contact the server administrator at {contact}.\n"
        ))
    }
}

/// The auth protocol and the raw certificate of a protinfo string.
pub(crate) struct KeyInfo<'a> {
    pub prot: i32,
    pub raw: &'a [u8],
}

/// The protinfo checks of SV_ConnectClient_internal, then
pub(crate) fn check_key_info(protinfo: &[u8]) -> Result<KeyInfo<'_>, &'static str> {
    let key = read_key_info(protinfo)?;
    if key.raw.is_empty() || (key.prot == 2 && key.raw.len() != 32) {
        return Err("Invalid authentication certificate length.\n");
    }
    if key.prot != 2 && info_value_for_key(protinfo, b"cdkey").len() != 32 {
        return Err("Invalid hashed CD key.\n");
    }
    Ok(key)
}

/// The protinfo without the checks of the certificate and the CD key, which `identity.toml`
/// drops: clients without real Steam send what they like there, and nothing reads it.
pub(crate) fn read_key_info(protinfo: &[u8]) -> Result<KeyInfo<'_>, &'static str> {
    if !info_is_valid(protinfo) {
        return Err("Invalid protinfo in connect command\n");
    }
    let prot = atoi(info_value_for_key(protinfo, b"prot"));
    if !(1..=4).contains(&prot) {
        return Err("Invalid connection.\n");
    }
    let raw = info_value_for_key(protinfo, b"raw");
    Ok(KeyInfo { prot, raw })
}

/// `local` is net_local_adr's address, when the server knows it.
pub(crate) fn ip_allowed(prot: i32, lan: bool, from: Ipv4Addr, local: Option<Ipv4Addr>) -> bool {
    if !lan && prot == 3 {
        return true;
    }
    if prot == 2 {
        return true;
    }
    lan && (local.is_some_and(|local| {
        net::compare_class_b_adr(
            NetAdr::Ip(SocketAddrV4::new(local, 0)),
            NetAdr::Ip(SocketAddrV4::new(from, 0)),
        )
    }) || is_reserved(from))
}

/// 10/8, 127/8, 172.16/12 and 192.168/16 as the original engine tests them.
fn is_reserved(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 10 || a == 127 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b >= 168)
}

/// A UDP address is never NA_LOOPBACK.
pub(crate) fn finish_certificate_check(
    prot: i32,
    raw: &[u8],
    userinfo: &[u8],
) -> Result<(), &'static str> {
    if prot != 2 {
        if !raw.eq_ignore_ascii_case(b"steam") {
            return Err("Expecting STEAM authentication USERID ticket!\n");
        }
        return Ok(());
    }
    if raw.len() != 32 {
        return Err("Invalid CD Key.\n");
    }
    let hltv = info_value_for_key(userinfo, b"*hltv");
    if hltv.is_empty() || atoi(hltv) != HLTV_PROXY {
        return Err("Invalid CD Key.\n");
    }
    Ok(())
}

/// TYPE_CLIENT: the `*hltv` value of a player.
pub(crate) const HLTV_CLIENT: i32 = 0;
/// TYPE_PROXY: the `*hltv` value of an HLTV proxy.
pub(crate) const HLTV_PROXY: i32 = 1;
/// TYPE_COMMENTATOR.
pub(crate) const HLTV_COMMENTATOR: i32 = 3;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn from() -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, 40000)
    }

    #[test]
    fn a_reject_text_keeps_1023_bytes() {
        let long = "x".repeat(1100);
        let reply = reject(&long);
        assert_eq!(reply.len(), OOB_HEADER.len() + 1 + 1023 + 1);
        assert_eq!(reply.last(), Some(&0));
    }

    fn lobby(
        max: usize,
    ) -> (
        Lobby,
        mpsc::Receiver<ConnectPacket>,
        mpsc::Sender<RouteEvent>,
    ) {
        let (connect_tx, connect_rx) = mpsc::sync_channel(2);
        let (event_tx, event_rx) = mpsc::channel();
        (Lobby::new(max, connect_tx, event_rx), connect_rx, event_tx)
    }

    /// The line ends at its newline or NUL, which is used up; the rest is the ticket.
    #[test]
    fn the_ticket_is_what_follows_the_line() {
        let line = read_connect(b"\xff\xff\xff\xffconnect 48 5 \"a\" \"\\name\\x\"\n\x01\x02\x03");
        assert_eq!(line.args.argc(), 5);
        assert_eq!(line.args.argv(3), b"a");
        assert_eq!(line.ticket_len, 3);
        let cut = read_connect(b"\xff\xff\xff\xffconnect 48 5 \"a\" \"\\name\\a\x00xx\"\n");
        assert_eq!(cut.args.argv(4), b"\\name\\a");
        assert_eq!(cut.ticket_len, 4);
        assert_eq!(read_connect(b"\xff\xff\xff\xffconnect 48").ticket_len, 0);
        // MSG_ReadChar reads unsigned bytes, so a 0xff is part of the line.
        let cut = read_connect(b"\xff\xff\xff\xffconnect 48\xff5\nabc");
        assert_eq!((cut.args.argv(1), cut.ticket_len), (&b"48\xff5"[..], 3));
    }

    #[test]
    fn protinfo_refusals_follow_the_reference_order() {
        let key = "d".repeat(32);
        for (protinfo, want) in [
            (
                "\\prot".to_string(),
                "Invalid protinfo in connect command\n",
            ),
            (
                format!("\\prot\\5\\raw\\steam\\cdkey\\{key}"),
                "Invalid connection.\n",
            ),
            (
                format!("\\prot\\3\\cdkey\\{key}"),
                "Invalid authentication certificate length.\n",
            ),
            (
                "\\prot\\2\\raw\\short".to_string(),
                "Invalid authentication certificate length.\n",
            ),
            (
                "\\prot\\3\\raw\\steam\\cdkey\\abc".to_string(),
                "Invalid hashed CD key.\n",
            ),
        ] {
            assert_eq!(
                check_key_info(protinfo.as_bytes()).err(),
                Some(want),
                "{protinfo}"
            );
        }
        let ok = format!("\\prot\\3\\raw\\steam\\cdkey\\{key}");
        let info = check_key_info(ok.as_bytes()).expect("valid");
        assert_eq!((info.prot, info.raw), (3, &b"steam"[..]));
    }

    /// sv_contact names the administrator in the refusal of a newer client.
    #[test]
    fn a_newer_client_is_told_the_contact() {
        let text = protocol_mismatch(49, "admin@example.org").expect("refused");
        assert!(
            text.ends_with("administrator at admin@example.org.\n"),
            "{text}"
        );
        let text = protocol_mismatch(49, "").expect("refused");
        assert!(
            text.ends_with("at (no email address specified).\n"),
            "{text}"
        );
        assert!(protocol_mismatch(48, "").is_none());
    }

    /// A LAN server takes reserved and class B neighbours; an Internet server any Steam
    /// client, and an HLTV proxy always.
    #[test]
    fn lan_servers_take_local_addresses() {
        let public = Ipv4Addr::new(8, 8, 4, 4);
        let local = Some(Ipv4Addr::new(8, 8, 1, 1));
        assert!(ip_allowed(3, false, public, None));
        assert!(!ip_allowed(1, false, Ipv4Addr::new(10, 0, 0, 1), None));
        assert!(ip_allowed(2, true, public, None));
        assert!(!ip_allowed(3, true, public, None));
        assert!(ip_allowed(3, true, public, local));
        for ip in [
            [10, 9, 9, 9],
            [127, 0, 0, 2],
            [172, 31, 0, 1],
            [192, 200, 0, 1],
        ] {
            assert!(ip_allowed(3, true, Ipv4Addr::from(ip), None), "{ip:?}");
        }
        assert!(!ip_allowed(3, true, Ipv4Addr::new(172, 32, 0, 1), None));
    }

    #[test]
    fn certificates_are_checked_by_protocol() {
        let fine = b"\\name\\x";
        assert_eq!(
            finish_certificate_check(3, b"valve", fine),
            Err("Expecting STEAM authentication USERID ticket!\n")
        );
        assert_eq!(finish_certificate_check(3, b"STEAM", fine), Ok(()));
        let key = [b'e'; 32];
        assert_eq!(
            finish_certificate_check(2, &key, fine),
            Err("Invalid CD Key.\n")
        );
        assert_eq!(finish_certificate_check(2, &key, b"\\*hltv\\1"), Ok(()));
    }

    #[test]
    fn replies_end_with_a_nul() {
        assert_eq!(reject_password(), b"\xff\xff\xff\xff8BADPASSWORD\0");
        let b = accept(3, from(), false, 16181);
        assert_eq!(b, b"\xff\xff\xff\xffB 3 \"127.0.0.1:40000\" 0 16181\0");
    }

    #[test]
    fn a_full_connect_queue_drops_the_packet() {
        let (mut l, connects, _events) = lobby(1);
        assert!(l.forward(from(), b"a"));
        assert!(l.forward(from(), b"b"));
        assert!(!l.forward(from(), b"c"));
        assert_eq!(connects.try_recv().expect("queued").data, b"a");
    }

    /// An admission routes the address; a drop of an older gen leaves a newer route alone.
    #[test]
    fn routes_follow_the_sim_threads_events() {
        let (mut l, _connects, events) = lobby(2);
        assert!(!l.route(from(), b"abcd"));
        let (producer, mut inbox) = rtrb::RingBuffer::new(4);
        let admit = |gen, inbox| RouteEvent::Admit {
            slot: 1,
            gen,
            addr: from(),
            inbox,
        };
        events.send(admit(1, producer)).expect("send");
        l.reap();
        assert!(l.route(from(), b"abcd"));
        assert_eq!(inbox.pop().expect("routed"), b"abcd");
        let (producer, _inbox) = rtrb::RingBuffer::new(4);
        events.send(admit(2, producer)).expect("send");
        events
            .send(RouteEvent::Freed { slot: 1, gen: 1 })
            .expect("send");
        l.reap();
        assert!(l.route(from(), b"x"), "the newer client keeps its route");
        events
            .send(RouteEvent::Freed { slot: 1, gen: 2 })
            .expect("send");
        l.reap();
        assert!(!l.route(from(), b"x"));
    }
}
