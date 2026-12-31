//! The engine's message buffers, filled by `EngineApi::message` and drained into
//! each client's netchan when the frame is sent.
//!
//! The buffers `MESSAGE_BEGIN` writes to in the original engine: `sv.datagram` (MSG_BROADCAST),
//! `sv.signon` (MSG_INIT), and each client's `datagram` (MSG_ONE_UNRELIABLE) and netchan `message`
//! (MSG_ONE, and MSG_ALL, which is a MSG_ONE to each client). `sv.reliable_datagram` takes only the
//! engine's own `svc_setpause`. The multicast destinations (MSG_PVS, MSG_PAS and their `_R` forms)
//! go through `multicast::multicast` into the same per-client buffers.

use gs_proto::text::Text as _;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

use gs_hooks::surface::{AlertType, MsgDest};
use gs_proto::bits::BitError;
use gs_proto::netchan::NET_MAX_PAYLOAD;

use crate::cvars::Cvars;
use crate::multicast::{self, Audience, Call, Reach};
use crate::precache::PrecacheList;
use crate::sound::SVC_SPAWNSTATICSOUND;
use crate::spawn::UserMsg;
use crate::unlag::Slots;

/// First id a user message can take. Ids below it are the engine's own `svc_*`.
pub const USER_MSG_MIN: u8 = 64;

const FL_FAKECLIENT: u32 = 1 << 13;

/// Capacity of the sign-on buffer, `sv.signon`'s `buf`.
pub const SIGNON_CAP: usize = NET_MAX_PAYLOAD;
/// Capacity of `sv.datagram` and each `client->datagram`: `MAX_DATAGRAM`.
pub const DATAGRAM_CAP: usize = 4000;
/// Capacity of `sv.reliable_datagram`.
pub const RELIABLE_ALL_CAP: usize = NET_MAX_PAYLOAD;
/// Capacity of a client's MSG_ONE bytes, its netchan `message`.
pub const RELIABLE_CAP: usize = NET_MAX_PAYLOAD;
/// `MAX_USER_MSG_DATA`: the longest body of a user message.
const USER_MSG_MAX: usize = 192;
/// The most texts that `MsgQueues::first_time` keeps.
const SAID_MAX: usize = 64;
/// Where [`MsgQueues::mark`] was taken.
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    signon: usize,
    fatal: bool,
}

/// What fills up a fixed-size user message that the game wrote too few bytes of.
static PADDING: [u8; USER_MSG_MAX] = [0; USER_MSG_MAX];

/// The first non-returning error wins when Rust must carry it to a frame boundary. Event and
/// MSG_INIT writers share this counter, so their order stays that of the writes.
static FATAL_ORDER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug)]
pub(crate) struct PendingFatal {
    order: u64,
    error: BitError,
}

impl PendingFatal {
    pub(crate) fn new(error: BitError) -> Self {
        Self {
            order: FATAL_ORDER.fetch_add(1, Ordering::Relaxed),
            error,
        }
    }

    pub(crate) fn comes_before(self, other: Self) -> bool {
        self.order < other.order
    }

    pub(crate) fn error(self) -> BitError {
        self.error
    }
}

/// A fixed-size user message that was padded with zeros: its id, and the bytes the game wrote.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Padded {
    pub kind: u8,
    pub have: usize,
}

/// What the console is told of a message that was not written.
#[derive(Clone, Debug)]
enum Refused {
    /// The text with which the original stops the server.
    Stop(String),
    /// A user message id that was never registered.
    Unknown(u8),
}

/// The texts of Mesage_CheckUserMessageLength for a body that is too long.
fn length_error(user: &UserMsg, have: usize) -> String {
    let UserMsg { name, size, .. } = user;
    if *size < 0 {
        format!(
            "Host_Error: Mesage_CheckUserMessageLength: Refusing to send user message {name} of {have} bytes to client, user message size limit is {USER_MSG_MAX} bytes\n\n"
        )
    } else {
        format!(
            "Mesage_CheckUserMessageLength: User Msg '{name}': {have} bytes written, expected {size}\n"
        )
    }
}

/// What happened to a message that was not written.
#[derive(Clone, Debug, PartialEq)]
pub enum Dropped {
    /// A user message id that no `pfnRegUserMsg` returned.
    UnknownUserMsg(u8),
    /// A user message with more bytes than its registered size, or than any may have. The
    /// original stops here: Sys_Error for a fixed size, Host_Error for a variable one.
    SizeMismatch { kind: u8, have: usize, want: i8 },
    /// The message type 0.
    BadType,
    /// A user message to a slot with no spawned client.
    NoClient(usize),
    /// The buffer is full. The original stops the server here (`Sys_Error`).
    Overflow(MsgDest),
    /// A sound argument out of range, or an unknown sample. The original stops the server here
    /// (`Sys_Error`) for PF_sound_I, and prints and returns for an ambient sample it cannot place.
    SoundArg(&'static str),
}

/// `g_psv.datagram` or `g_psv.spectator`: bytes for the datagrams of several clients. A
/// message that overflows it takes the whole frame with it (SIZEBUF_ALLOW_OVERFLOW).
#[derive(Clone, Debug)]
struct FrameBuffer {
    bytes: Vec<u8>,
    overflowed: bool,
}

impl FrameBuffer {
    fn new() -> Self {
        Self {
            bytes: Vec::with_capacity(DATAGRAM_CAP),
            overflowed: false,
        }
    }

    fn write(&mut self, dest: MsgDest, parts: &[&[u8]]) -> Result<(), Dropped> {
        if self.overflowed {
            return Err(Dropped::Overflow(dest));
        }
        let written = append(&mut self.bytes, DATAGRAM_CAP, dest, parts);
        if written.is_err() {
            self.bytes.clear();
            self.overflowed = true;
        }
        written
    }

    /// Appends the bytes to a client's datagram, unless they would fill it. False when they are
    /// left out.
    fn add_to(&self, datagram: &mut Vec<u8>) -> bool {
        let fits = self.bytes.len() + datagram.len() < DATAGRAM_CAP;
        if fits {
            datagram.extend_from_slice(&self.bytes);
        }
        fits
    }

    fn clear(&mut self) {
        self.bytes.clear();
        self.overflowed = false;
    }
}

/// The buffers, sized as the engine sizes them.
#[derive(Clone, Debug)]
pub struct MsgQueues {
    /// What the engine calls of the plugins read and ask.
    pub(crate) plugin: crate::signon::PluginShare,
    /// Per player slot: the netchan's reliable `message`.
    reliable: Vec<Vec<u8>>,
    /// Per player slot: `SIZEBUF_OVERFLOWED` on `reliable`, for which the client is dropped.
    reliable_overflowed: Vec<bool>,
    /// Per player slot: each reliable event that found no room, with what was in the message
    /// before it, in order. The netchan fragments both (EV_PlayReliableEvent_internal).
    full: Vec<Vec<(Vec<u8>, Vec<u8>)>>,
    /// Per player slot: the bytes that were in the netchan `message` already, before those of
    /// `reliable`.
    waiting: Vec<usize>,
    /// Per player slot: `!hasusrmsgs`, a client that has not been sent the list of the user
    /// messages and so cannot read one.
    untold: Vec<bool>,
    /// The slots whose `client->proxy` is set: an HLTV proxy, which a multicast reaches wherever
    /// it is and which alone gets MSG_SPEC.
    pub(crate) proxies: Slots,
    /// Who speaks which kind of voice. It outlives the map.
    pub(crate) voice: crate::voice::Voice,
    /// Per player slot: the client's unreliable `datagram`.
    datagram: Vec<Vec<u8>>,
    /// Per player slot: `SIZEBUF_OVERFLOWED` on `datagram`. The original clears the buffer on
    /// overflow and sends none of it this frame (SZ_GetSpace).
    datagram_overflowed: Vec<bool>,
    /// `g_psv.reliable_datagram`: copied to every spawned client's reliable stream at the send.
    reliable_all: Vec<u8>,
    /// MSG_BROADCAST: copied to every client's datagram at the send.
    broadcast: FrameBuffer,
    /// MSG_SPEC: copied to the datagram of each HLTV proxy at the send.
    spectator: FrameBuffer,
    /// MSG_INIT: sent to a client as it connects.
    signon: Vec<u8>,
    /// A MSG_INIT write that reached g_psv.signon's Sys_Error.
    fatal_error: Option<PendingFatal>,
    /// The first precache that came too late since the last [`MsgQueues::mark`].
    pub(crate) late_precache: Option<String>,
    /// `g_groupop`, the group filter of SV_Multicast. It starts at the original's default, 0
    /// (`GROUP_OP_AND`); PF_SetGroupMask changes it.
    pub groupop: i32,
    /// `g_groupmask`, the mask PF_SetGroupMask sets and the physics contents probes
    /// replace with the probing entity's groupinfo.
    pub groupmask: i32,
    /// `gPacketSuppressed`: the bytes of multicasts that a client was not sent.
    pub suppressed: u64,
    /// PF_newcheckclient's last selected client, time, and that client's PVS row.
    pub(crate) check_client: u16,
    pub(crate) check_time: f64,
    pub(crate) check_pvs: Vec<u8>,
    /// The last message that was not written, and how many were not since the start.
    pub last_drop: Option<Dropped>,
    pub drops: u64,
    /// The last message that was padded with zeros, until the warning is printed.
    pub(crate) padded: Option<Padded>,
    /// The console line for the last message that was not written, until it is printed.
    refused: Option<Refused>,
    /// The texts of `first_time`.
    said: Vec<String>,
    /// Names that `model_index` did not find. It cannot print, so the next tick does.
    unknown_models: RefCell<Vec<String>>,
    /// `sv_gpNewUserMsgs`: the messages registered after the map load, which no client knows
    /// yet. The first `announced` of them are in the streams of the clients already.
    pub(crate) new_users: Vec<UserMsg>,
    announced: usize,
}

impl MsgQueues {
    /// One reliable and one datagram buffer per player slot.
    pub fn new(max_clients: usize) -> Self {
        MsgQueues {
            plugin: Default::default(),
            reliable: (0..max_clients)
                .map(|_| Vec::with_capacity(DATAGRAM_CAP))
                .collect(),
            reliable_overflowed: vec![false; max_clients],
            full: vec![Vec::new(); max_clients],
            waiting: vec![0; max_clients],
            untold: vec![false; max_clients],
            proxies: Slots::default(),
            voice: Default::default(),
            datagram: vec![Vec::with_capacity(DATAGRAM_CAP); max_clients],
            datagram_overflowed: vec![false; max_clients],
            reliable_all: Vec::with_capacity(DATAGRAM_CAP),
            broadcast: FrameBuffer::new(),
            spectator: FrameBuffer::new(),
            signon: Vec::with_capacity(32 * 1024),
            fatal_error: None,
            late_precache: None,
            groupop: 0,
            groupmask: 0,
            suppressed: 0,
            check_client: 0,
            check_time: 0.0,
            check_pvs: Vec::new(),
            last_drop: None,
            drops: 0,
            padded: None,
            refused: None,
            said: Vec::new(),
            unknown_models: RefCell::default(),
            new_users: Vec::new(),
            announced: 0,
        }
    }

    /// Routes one message. `kind` is the message id; `body` the bytes after it. `aud.active[i]`
    /// says whether player slot `i` (edict `i + 1`) holds a spawned client, which the original's
    /// `cl->active || cl->spawned` gate tests. A message that the engine stops the server for is
    /// dropped and noted in `last_drop`. A body over 512 bytes overflows the buffer of the
    /// original, which then ends with Sys_Error. Here such a message of the engine's numbers is
    /// written.
    pub fn write(
        &mut self,
        users: &[UserMsg],
        aud: &Audience<'_>,
        dest: MsgDest,
        kind: u8,
        body: &[u8],
    ) {
        // The id, then the length byte of a variable-size user message.
        let mut head = [kind, 0];
        let mut head_len = 1;
        let mut pad: &[u8] = &[];
        if kind == 0 {
            let text =
                "PF_MessageBegin_I: Tried to create a message with a bogus message type ( 0 )\n";
            self.refused = Some(Refused::Stop(text.to_string()));
            return self.note_drop(Dropped::BadType);
        }
        // A message to a bot ends here, before any check of it.
        if let MsgDest::One(e) | MsgDest::OneUnreliable(e) = dest {
            let edict = aud.edicts.edicts.get(usize::from(e));
            if edict.is_some_and(|edict| edict.v.flags & FL_FAKECLIENT != 0) {
                return;
            }
        }
        if kind >= USER_MSG_MIN {
            // Only the sign-on takes a message that no client was told of.
            let new = match dest {
                MsgDest::Init => &self.new_users[..],
                _ => &self.new_users[..self.announced],
            };
            let Some(user) = users.iter().chain(new).find(|u| u.id == kind) else {
                self.refused = Some(Refused::Unknown(kind));
                return self.note_drop(Dropped::UnknownUserMsg(kind));
            };
            let have = body.len();
            let most = usize::try_from(user.size).unwrap_or(USER_MSG_MAX);
            if have > most {
                let want = user.size as i8;
                self.refused = Some(Refused::Stop(length_error(user, have)));
                return self.note_drop(Dropped::SizeMismatch { kind, have, want });
            }
            if user.size >= 0 && have < most {
                pad = &PADDING[..(most - have).min(USER_MSG_MAX)];
                self.padded = Some(Padded { kind, have });
            }
            if user.size < 0 {
                head[1] = body.len() as u8;
                head_len = 2;
            }
            self.announce_new_users();
        }
        let parts: &[&[u8]] = &[&head[..head_len], body, pad];

        let multi = match dest {
            MsgDest::Pvs(origin) => Some((origin, Reach::Pvs, false)),
            MsgDest::Pas(origin) => Some((origin, Reach::Pas, false)),
            // MSG_PVS_R and MSG_PAS_R both take the PAS set, as the original's SV_Multicast call
            // does.
            MsgDest::PvsReliable(origin) | MsgDest::PasReliable(origin) => {
                Some((origin, Reach::Pas, true))
            }
            _ => None,
        };
        if let Some((origin, reach, reliable)) = multi {
            let call = Call {
                source: None,
                origin,
                reach,
                one: false,
                reliable,
            };
            return multicast::multicast(self, aud, call, parts);
        }

        let res = match dest {
            // A message of the game whose body has no room is lost alone. Its one or two bytes of
            // head are not counted, and the sound of the engine does not ask. WriteMessageToBuffer
            MsgDest::Broadcast
                if kind != SVC_SPAWNSTATICSOUND
                    && self.broadcast.bytes.len() + body.len() + pad.len() > DATAGRAM_CAP =>
            {
                Err(Dropped::Overflow(dest))
            }
            MsgDest::Broadcast => self.broadcast.write(dest, parts),
            MsgDest::All => {
                for slot in 0..self.reliable.len() {
                    let e = slot as u16 + 1;
                    let fake = (aud.edicts.edicts.get(slot + 1))
                        .is_some_and(|edict| edict.v.flags & FL_FAKECLIENT != 0);
                    if !fake && self.client_slot(aud, e, kind).is_some() {
                        self.push_one(slot, parts);
                    }
                }
                Ok(())
            }
            MsgDest::Init => match self.append_signon(parts) {
                Ok(()) => Ok(()),
                Err(error) => {
                    self.fatal_error
                        .get_or_insert_with(|| PendingFatal::new(error));
                    return;
                }
            },
            MsgDest::One(e) => match self.client_slot(aud, e, kind) {
                Some(slot) => {
                    self.push_one(slot, parts);
                    Ok(())
                }
                None => {
                    self.not_a_client(e);
                    Err(Dropped::NoClient(client_index(e)))
                }
            },
            MsgDest::OneUnreliable(e) => match self.client_slot(aud, e, kind) {
                Some(slot) => {
                    let r = append(&mut self.datagram[slot], DATAGRAM_CAP, dest, parts);
                    if r.is_err() {
                        self.datagram[slot].clear();
                        self.datagram_overflowed[slot] = true;
                    }
                    r
                }
                None => {
                    self.not_a_client(e);
                    Err(Dropped::NoClient(client_index(e)))
                }
            },
            MsgDest::Spec => self.spectator.write(dest, parts),
            MsgDest::Pvs(_)
            | MsgDest::Pas(_)
            | MsgDest::PvsReliable(_)
            | MsgDest::PasReliable(_) => {
                unreachable!("multicast destinations are written above")
            }
        };
        if let Err(why) = res {
            self.note_drop(why);
        }
    }

    /// A message to an edict that is no player slot stops the original. One to a slot without a
    /// player is dropped there too, without a word.
    // WriteDest_Parm; the same test in WriteMessageToBuffer comes after it.
    fn not_a_client(&mut self, e: u16) {
        if client_index(e) >= self.reliable.len() {
            self.refused = Some(Refused::Stop(
                "Host_Error: WriteDest_Parm: not a client\n".to_string(),
            ));
        }
    }

    /// Whether the server has not printed `text` yet. The original stops the server with such a
    /// text; this one goes on, and a game that repeats its mistake each frame must not flood the
    /// console. After `SAID_MAX` texts nothing is new.
    pub(crate) fn first_time(&mut self, text: &str) -> bool {
        let new = self.said.len() < SAID_MAX && !self.said.iter().any(|said| said == text);
        if new {
            self.said.push(text.to_string());
        }
        new
    }

    /// Prints `text`, with which the original stops the server, the first time.
    pub(crate) fn print_stop(&mut self, cvars: &mut Cvars, text: &str) {
        if self.first_time(text) {
            cvars.log_mut().print(text);
        }
    }

    /// The precache slot of a model, and 0 for an empty name.
    ///
    /// The original stops the server at a name that was not precached. This one answers 0, and
    /// `print_unknown_models` prints the text.
    pub(crate) fn model_index(&self, models: &PrecacheList, name: &str) -> i32 {
        if let Some(i) = models.find(name) {
            return i32::try_from(i).unwrap_or(0);
        }
        if !name.is_empty() {
            let mut unknown = self.unknown_models.borrow_mut();
            if unknown.len() < SAID_MAX && !unknown.iter().any(|known| known == name) {
                unknown.push(name.to_string());
            }
        }
        0
    }

    pub(crate) fn print_unknown_models(&mut self, cvars: &mut Cvars) {
        for name in std::mem::take(self.unknown_models.get_mut()) {
            let text = format!("SV_ModelIndex: SV_ModelIndex: model {name} not precached\n");
            self.print_stop(cvars, &text);
        }
    }

    /// Prints what the last `write` has to say: a message that was padded, or not written.
    pub(crate) fn print_notices(&mut self, users: &[UserMsg], cvars: &mut Cvars) {
        if let Some(Padded { kind, have }) = self.padded.take() {
            let mut known = users.iter().chain(self.announced_users());
            let (name, size) = known
                .find(|m| m.id == kind)
                .map_or(("", 0), |m| (m.name.as_str(), m.size));
            let line = format!(
                "Mesage_CheckUserMessageLength: User Msg '{name}' underflow ({have}/{size}). Auto-padding with zeros.\n"
            );
            cvars.alert_message(AlertType::Warning, &line.raw());
        }
        match self.refused.take() {
            Some(Refused::Stop(text)) => self.print_stop(cvars, &text),
            // PF_MessageEnd_I
            Some(Refused::Unknown(kind)) => {
                cvars.con_dprintf(&format!("PF_MessageEnd_I:  Unknown User Msg {kind}\n"));
            }
            None => {}
        }
    }

    /// The player slot a MSG_ONE or MSG_ONE_UNRELIABLE to edict `e` goes to, or None
    /// when that slot holds no spawned client. A user message needs the client to be
    /// active and to have the list of them; the engine's own messages go to any slot in range.
    fn client_slot(&self, aud: &Audience<'_>, e: u16, kind: u8) -> Option<usize> {
        let slot = client_index(e);
        if slot >= self.reliable.len() {
            return None;
        }
        let is_active = aud.active.get(slot).copied().unwrap_or(false);
        if kind >= USER_MSG_MIN && (!is_active || self.untold[slot]) {
            return None;
        }
        Some(slot)
    }

    /// SZ_Write into the netchan `message` of player slot `slot`. Too many bytes empty it and
    /// set its overflow flag, and nothing more is taken.
    pub(crate) fn push_one(&mut self, slot: usize, parts: &[&[u8]]) {
        if self.reliable_overflowed[slot] {
            return;
        }
        let dest = MsgDest::One(slot as u16 + 1);
        if let Err(why) = append(&mut self.reliable[slot], RELIABLE_CAP, dest, parts) {
            self.reliable[slot].clear();
            self.reliable_overflowed[slot] = true;
            self.note_drop(why);
        }
    }

    /// Appends one multicast's framed bytes to player slot `slot`: the netchan's reliable `message`
    /// when `reliable`, else the client's datagram (SV_Multicast). One that would not fit is
    /// skipped, silently.
    pub(crate) fn add_multicast(&mut self, slot: usize, reliable: bool, parts: &[&[u8]]) {
        let len: usize = parts.iter().map(|p| p.len()).sum();
        let (buf, room) = if reliable {
            let room = RELIABLE_CAP.saturating_sub(self.waiting[slot]);
            (&mut self.reliable[slot], room)
        } else {
            (&mut self.datagram[slot], DATAGRAM_CAP)
        };
        if buf.len() + len <= room {
            for p in parts {
                buf.extend_from_slice(p);
            }
        }
    }

    /// Appends one reliable event to the netchan message of player slot `slot`. Without room
    /// the message so far and the event are set aside to go out in fragments, and the message
    /// is empty again.
    pub(crate) fn add_reliable_event(&mut self, slot: usize, event: &[u8]) {
        let buf = &mut self.reliable[slot];
        if self.waiting[slot] + buf.len() + event.len() <= RELIABLE_CAP {
            buf.extend_from_slice(event);
        } else {
            self.full[slot].push((std::mem::take(buf), event.to_vec()));
            self.waiting[slot] = 0;
        }
    }

    /// The reliable events of player slot `slot` that found no room, each after the bytes
    /// that were written before it. [`MsgQueues::one`] comes after the last.
    pub(crate) fn take_full(&mut self, slot: usize) -> Vec<(Vec<u8>, Vec<u8>)> {
        std::mem::take(&mut self.full[slot])
    }

    /// Writes the voice `data` of the slot `sender` into the datagram of the slot `slot`, when
    /// more than its 6 bytes of room are left besides.
    pub(crate) fn add_voice(&mut self, slot: usize, sender: u8, data: &[u8]) {
        const SVC_VOICEDATA: u8 = 53;
        let buf = &mut self.datagram[slot];
        let len = data.len() as u16;
        if DATAGRAM_CAP - buf.len() <= 6 + data.len() {
            return;
        }
        buf.extend_from_slice(&[SVC_VOICEDATA, sender]);
        buf.extend_from_slice(&len.to_le_bytes());
        buf.extend_from_slice(data);
    }

    /// Tells each client the new user messages, the newest first, after what it was sent before.
    fn announce_new_users(&mut self) {
        let new = &mut self.new_users[self.announced..];
        if new.is_empty() {
            return;
        }
        new.reverse();
        let mut bytes = Vec::new();
        crate::signon::send_user_reg(&mut bytes, new);
        for slot in 0..self.reliable.len() {
            self.push_one(slot, &[&bytes]);
        }
        self.announced = self.new_users.len();
    }

    /// Tells the client of `slot` the new user messages that are not in its stream yet.
    /// [`Self::new_users_told`] follows once every client has had its turn.
    pub(crate) fn tell_new_users(&mut self, slot: usize) {
        if self.announced == self.new_users.len() {
            return;
        }
        let mut bytes = Vec::new();
        crate::signon::send_user_reg(&mut bytes, &self.untold_new_users());
        self.push_one(slot, &[&bytes]);
    }

    pub(crate) fn new_users_told(&mut self) {
        self.new_users[self.announced..].reverse();
        self.announced = self.new_users.len();
    }

    /// The new user messages that the clients have not been told yet, the newest first: the
    /// list of `sv_gpNewUserMsgs`.
    pub(crate) fn untold_new_users(&self) -> Vec<UserMsg> {
        self.new_users[self.announced..]
            .iter()
            .rev()
            .cloned()
            .collect()
    }

    /// The end of the frame (SV_UpdateToReliableMessages): the clients are told the rest of the new
    /// user messages, and all of them leave for the list of known ones (SV_LinkUserMessages).
    pub(crate) fn link_new_users(&mut self, known: &mut Vec<UserMsg>) {
        self.announce_new_users();
        known.append(&mut self.new_users);
        self.announced = 0;
    }

    pub(crate) fn note_drop(&mut self, why: Dropped) {
        self.last_drop = Some(why);
        self.drops += 1;
    }

    /// The Sys_Error from a MSG_INIT write, once the server reaches its recovery boundary. No
    /// `Dropped` event is recorded: `WriteMessageToBuffer` never returns in the original.
    pub(crate) fn take_fatal_error(&mut self) -> Option<BitError> {
        self.take_pending_fatal_error().map(PendingFatal::error)
    }

    /// Reads the pending MSG_INIT error without consuming it. Map activation is built once, so
    /// it can carry a post-activation plugin write while the original queue remains in place.
    pub(crate) fn fatal_error(&self) -> Option<BitError> {
        self.fatal_error.map(PendingFatal::error)
    }

    pub(crate) fn take_pending_fatal_error(&mut self) -> Option<PendingFatal> {
        self.fatal_error.take()
    }

    /// Starts to watch for what a plugin's action raises: a late precache, and a MSG_INIT
    /// write past the sign-on's end.
    pub(crate) fn mark(&mut self) -> Mark {
        self.late_precache = None;
        Mark {
            signon: self.signon.len(),
            fatal: self.fatal_error.is_some(),
        }
    }

    /// Takes back the MSG_INIT failure raised since `mark`, with what was written to the
    /// sign-on since then. None when there was none, or one was already pending.
    pub(crate) fn take_back(&mut self, mark: Mark) -> Option<PendingFatal> {
        let raised = self.fatal_error.take_if(|_| !mark.fatal)?;
        self.signon.truncate(mark.signon);
        Some(raised)
    }

    fn append_signon(&mut self, parts: &[&[u8]]) -> Result<(), BitError> {
        for part in parts {
            if self.signon.len().saturating_add(part.len()) > SIGNON_CAP {
                return Err(BitError::GetSpace {
                    length: i32::try_from(part.len()).unwrap_or(i32::MAX),
                    maxsize: SIGNON_CAP,
                    buffer_name: "Server Signon Buffer",
                });
            }
            self.signon.extend_from_slice(part);
        }
        Ok(())
    }

    /// The sign-on bytes, for a client that connects now.
    pub fn signon(&self) -> &[u8] {
        &self.signon
    }

    /// Appends prebuilt sign-on bytes, the baselines from `SV_CreateBaseline`.
    /// Not capped: the baselines are built once, before any message is routed.
    pub fn push_signon(&mut self, bytes: &[u8]) {
        self.signon.extend_from_slice(bytes);
    }

    /// Player slot `slot`'s MSG_ONE bytes, to append to its netchan message. The original writes
    /// these straight into `netchan.message` during the frame.
    pub fn one(&self, slot: usize) -> &[u8] {
        &self.reliable[slot]
    }

    /// Whether player slot `slot`'s MSG_ONE bytes were too many for its netchan message.
    pub(crate) fn one_overflowed(&self, slot: usize) -> bool {
        self.reliable_overflowed[slot]
    }

    /// Empties player slot `slot`'s MSG_ONE bytes once they are in its netchan.
    pub fn clear_one(&mut self, slot: usize) {
        self.reliable[slot].clear();
        self.reliable_overflowed[slot] = false;
        self.full[slot].clear();
    }

    /// Notes that the netchan message of player slot `slot` holds `len` bytes.
    pub(crate) fn set_waiting(&mut self, slot: usize, len: usize) {
        self.waiting[slot] = len;
    }

    /// `hasusrmsgs` of the client in player slot `slot`.
    pub(crate) fn set_told(&mut self, slot: usize, told: bool) {
        self.untold[slot] = !told;
    }

    /// `client->proxy` of the client in player slot `slot`.
    pub fn set_proxy(&mut self, slot: usize, proxy: bool) {
        self.proxies.set(slot, proxy);
    }

    /// The messages that have left for the clients already but are not in the list of the known
    /// ones before the end of the frame.
    pub(crate) fn announced_users(&self) -> &[UserMsg] {
        &self.new_users[..self.announced]
    }

    /// Adds engine bytes to `g_psv.reliable_datagram`. Too many of them empty it.
    #[cfg(test)]
    pub(crate) fn push_reliable_all(&mut self, bytes: &[u8]) {
        if self.reliable_all.len() + bytes.len() > RELIABLE_ALL_CAP {
            self.reliable_all.clear();
        } else {
            self.reliable_all.extend_from_slice(bytes);
        }
    }

    /// Empties player slot `slot`'s MSG_ONE_UNRELIABLE bytes and its overflow state.
    pub fn clear_unreliable(&mut self, slot: usize) {
        self.datagram[slot].clear();
        self.datagram_overflowed[slot] = false;
    }

    /// `g_psv.reliable_datagram` of this frame, for every spawned client's reliable stream.
    pub fn reliable_all(&self) -> &[u8] {
        &self.reliable_all
    }

    /// Appends this frame's MSG_BROADCAST bytes to player slot `slot`'s datagram, after the
    /// MSG_ONE_UNRELIABLE bytes already there. The original adds them only when they fit (`cursize +
    /// datagram.cursize < maxsize`), and skips them otherwise: then this is false.
    pub fn add_broadcast(&mut self, slot: usize) -> bool {
        self.broadcast.add_to(&mut self.datagram[slot])
    }

    /// Appends this frame's MSG_SPEC bytes to the datagram of player slot `slot`, if a proxy
    /// holds it. False when they did not fit.
    pub fn add_spectator(&mut self, slot: usize) -> bool {
        !self.proxies.has(slot) || self.spectator.add_to(&mut self.datagram[slot])
    }

    /// The two names of each frame buffer that had too many bytes.
    pub(crate) fn overflowed(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let buffers = [
            (&self.broadcast, ("Server Datagram", "datagram")),
            (&self.spectator, ("Server Spectator Buffer", "spectator")),
        ];
        buffers
            .map(|(buffer, name)| buffer.overflowed.then_some(name))
            .into_iter()
            .flatten()
    }

    /// Player slot `slot`'s datagram bytes, for the packet that is being built. None when they were
    /// too many: then nothing of them is sent.
    pub fn unreliable(&self, slot: usize) -> Option<&[u8]> {
        (!self.datagram_overflowed[slot]).then_some(&self.datagram[slot])
    }

    /// Empties the reliable datagram, MSG_BROADCAST and MSG_SPEC at the end of the frame.
    pub fn end_frame(&mut self) {
        self.reliable_all.clear();
        self.broadcast.clear();
        self.spectator.clear();
    }
}

/// Appends `parts` to `buf` if they fit in `cap`.
fn append(buf: &mut Vec<u8>, cap: usize, dest: MsgDest, parts: &[&[u8]]) -> Result<(), Dropped> {
    if buf.len() + parts.iter().map(|p| p.len()).sum::<usize>() > cap {
        return Err(Dropped::Overflow(dest));
    }
    for part in parts {
        buf.extend_from_slice(part);
    }
    Ok(())
}

/// The player slot of edict `e` (edict `i + 1` is slot `i`).
fn client_index(e: u16) -> usize {
    (e as usize).wrapping_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edict::EdictTable;

    fn user(id: u8, size: i8) -> UserMsg {
        UserMsg {
            id,
            size: i32::from(size),
            name: format!("msg{id}"),
        }
    }

    /// An audience with no map: the routing tests here do not read the edicts or the map.
    fn audience<'a>(edicts: &'a EdictTable, active: &'a [bool]) -> Audience<'a> {
        Audience {
            edicts,
            active,
            world: None,
        }
    }

    /// A user message that the clients know tells them the new ones first, so a later message of
    /// the same frame with a new id arrives. The sign-on takes a new id at any time
    /// (PF_MessageEnd_I).
    #[test]
    fn a_known_user_message_announces_the_new_ones() {
        let mut q = MsgQueues::new(1);
        let edicts = EdictTable::new(2, 1);
        let aud = audience(&edicts, &[true]);
        let mut known = vec![user(64, 1)];
        q.new_users = vec![user(65, 1), user(66, 1)];
        q.write(&known, &aud, MsgDest::One(1), 65, &[7]);
        assert_eq!(q.last_drop, Some(Dropped::UnknownUserMsg(65)));
        q.write(&known, &aud, MsgDest::One(1), 64, &[1]);
        q.write(&known, &aud, MsgDest::One(1), 65, &[8]);
        q.write(&known, &aud, MsgDest::Init, 65, &[6]);

        let mut want = Vec::new();
        crate::signon::send_user_reg(&mut want, &[user(66, 1), user(65, 1)]);
        want.extend_from_slice(&[64, 1, 65, 8]);
        assert_eq!((q.one(0), q.signon()), (&want[..], &[65, 6][..]));

        q.link_new_users(&mut known);
        assert_eq!(q.one(0), want);
        assert_eq!(known.iter().map(|m| m.id).collect::<Vec<_>>(), [64, 66, 65]);
    }

    #[test]
    fn one_reaches_only_its_client_until_cleared() {
        let mut q = MsgQueues::new(2);
        let edicts = EdictTable::new(2, 4);
        let active = [true, true];
        q.write(
            &[],
            &audience(&edicts, &active),
            MsgDest::One(2),
            7,
            &[1, 2],
        );
        assert!(q.one(0).is_empty());
        assert_eq!(q.one(1), [7, 1, 2]);
        q.clear_one(1);
        assert!(q.one(1).is_empty());
    }

    #[test]
    fn variable_size_user_msg_to_one_carries_its_length_byte() {
        let mut q = MsgQueues::new(1);
        let edicts = EdictTable::new(1, 2);
        let active = [true];
        let users = [user(64, -1)];
        q.write(
            &users,
            &audience(&edicts, &active),
            MsgDest::One(1),
            64,
            &[9, 9, 9],
        );
        assert_eq!(q.one(0), [64, 3, 9, 9, 9]);
    }

    /// MSG_ALL is a MSG_ONE to each client, in the order of the calls. A user message needs a
    /// spawned client that has the list of them, a bot gets nothing.
    #[test]
    fn all_goes_into_each_clients_message_in_call_order() {
        let mut q = MsgQueues::new(4);
        let mut edicts = EdictTable::new(4, 8);
        edicts.edicts[2].v.flags = FL_FAKECLIENT;
        let active = [true, true, false, true];
        let users = [user(64, 1)];
        q.set_told(3, false);
        let aud = audience(&edicts, &active);
        q.write(&users, &aud, MsgDest::All, 64, &[1]);
        q.write(&users, &aud, MsgDest::One(1), 64, &[2]);
        q.write(&users, &aud, MsgDest::All, 8, &[3]);
        assert_eq!(q.one(0), [64, 1, 64, 2, 8, 3]);
        assert!(q.one(1).is_empty(), "a bot reads nothing");
        assert_eq!(q.one(2), [8, 3], "an engine message needs no spawn");
        assert_eq!(q.one(3), [8, 3], "no list of the user messages yet");
        assert_eq!(q.drops, 0);
        q.set_told(3, true);
        q.write(&users, &aud, MsgDest::All, 64, &[4]);
        assert_eq!(q.one(3), [8, 3, 64, 4]);
    }

    /// PF_MessageEnd_I returns before every check for a message to a bot: no stop for its length,
    /// no line for an unknown number and no padding warning.
    #[test]
    fn a_message_to_a_bot_is_dropped_without_a_word() {
        let mut q = MsgQueues::new(1);
        let mut edicts = EdictTable::new(1, 2);
        edicts.edicts[1].v.flags = FL_FAKECLIENT;
        let aud = audience(&edicts, &[true]);
        let users = [user(64, 2)];
        for dest in [MsgDest::One(1), MsgDest::OneUnreliable(1)] {
            for (kind, body) in [(64, &[1][..]), (64, &[1, 2, 3]), (65, &[1])] {
                q.write(&users, &aud, dest, kind, body);
                assert!(q.refused.is_none() && q.padded.is_none(), "{dest:?} {kind}");
            }
        }
        assert!(q.one(0).is_empty());
        assert_eq!(q.drops, 0);
    }

    /// Mesage_CheckUserMessageLength.
    #[test]
    fn a_short_user_message_is_padded_and_a_long_one_refused() {
        let mut q = MsgQueues::new(1);
        let edicts = EdictTable::new(1, 2);
        let aud = audience(&edicts, &[true]);
        let users = [user(64, 4), user(65, -1)];
        q.write(&users, &aud, MsgDest::One(1), 64, &[7, 8]);
        assert_eq!(q.one(0), [64, 7, 8, 0, 0]);
        assert_eq!(q.padded, Some(Padded { kind: 64, have: 2 }));
        q.clear_one(0);
        q.write(&users, &aud, MsgDest::One(1), 64, &[0; 5]);
        q.write(&users, &aud, MsgDest::One(1), 65, &[0; 193]);
        assert_eq!((q.one(0).len(), q.drops), (0, 2));
        q.write(&users, &aud, MsgDest::One(1), 65, &[0; 192]);
        assert_eq!(q.one(0).len(), 194);
    }

    /// The netchan message holds NET_MAX_PAYLOAD bytes. One more and the client is dropped.
    #[test]
    fn too_many_reliable_bytes_overflow_the_message() {
        let mut q = MsgQueues::new(1);
        let edicts = EdictTable::new(1, 2);
        let aud = audience(&edicts, &[true]);
        q.write(&[], &aud, MsgDest::One(1), 8, &[0; RELIABLE_CAP - 1]);
        assert_eq!((q.one(0).len(), q.one_overflowed(0)), (65536, false));
        q.write(&[], &aud, MsgDest::All, 8, &[]);
        q.write(&[], &aud, MsgDest::All, 8, &[]);
        assert_eq!((q.one(0).len(), q.one_overflowed(0)), (0, true));
        q.clear_one(0);
        assert!(!q.one_overflowed(0));
    }

    /// A multicast leaves a client out when its bytes and the ones that wait in the client's
    /// netchan are too many together. It does not overflow the client.
    #[test]
    fn a_reliable_multicast_counts_the_bytes_that_wait_in_the_netchan() {
        let mut q = MsgQueues::new(1);
        q.set_waiting(0, RELIABLE_CAP - 3);
        q.add_multicast(0, true, &[&[1], &[2, 3, 4]]);
        assert!(q.one(0).is_empty() && !q.one_overflowed(0));
        q.add_multicast(0, true, &[&[1], &[2, 3]]);
        assert_eq!(q.one(0), [1, 2, 3]);
    }

    /// What the next packet of `slot` takes from its datagram.
    fn take(q: &mut MsgQueues, slot: usize) -> Vec<u8> {
        let bytes = q.unreliable(slot).unwrap_or_default().to_vec();
        q.clear_unreliable(slot);
        bytes
    }

    /// A voice packet needs one byte more than it takes (SV_ParseVoiceData).
    #[test]
    fn a_voice_packet_is_left_out_of_a_datagram_without_room() {
        let mut q = MsgQueues::new(1);
        q.add_voice(0, 3, &[0; DATAGRAM_CAP]);
        assert!(take(&mut q, 0).is_empty());
        q.add_voice(0, 3, &[0; DATAGRAM_CAP - 11]);
        q.add_voice(0, 3, &[0; 1]);
        assert_eq!(take(&mut q, 0).len(), DATAGRAM_CAP - 7);
        q.add_voice(0, 3, &[0; DATAGRAM_CAP - 13]);
        q.add_voice(0, 4, &[9; 2]);
        let sent = take(&mut q, 0);
        assert_eq!(sent[sent.len() - 6..], [53, 4, 2, 0, 9, 9]);
    }

    #[test]
    fn the_reliable_datagram_lasts_until_the_end_of_the_frame() {
        let mut q = MsgQueues::new(1);
        q.push_reliable_all(&[24, 1]);
        assert_eq!(q.reliable_all(), [24, 1]);
        q.end_frame();
        assert!(q.reliable_all().is_empty());
    }

    #[test]
    fn one_unreliable_only_reaches_its_clients_datagram() {
        let mut q = MsgQueues::new(2);
        let edicts = EdictTable::new(2, 4);
        let active = [true, true];
        q.write(
            &[],
            &audience(&edicts, &active),
            MsgDest::OneUnreliable(1),
            7,
            &[5],
        );
        assert!(take(&mut q, 1).is_empty());
        assert_eq!(take(&mut q, 0), [7, 5]);
        assert!(take(&mut q, 0).is_empty());
    }

    #[test]
    fn broadcast_joins_each_clients_datagram_after_its_unreliable_bytes() {
        let mut q = MsgQueues::new(2);
        let edicts = EdictTable::new(2, 4);
        let active = [true, true];
        q.write(
            &[],
            &audience(&edicts, &active),
            MsgDest::Broadcast,
            9,
            &[2],
        );
        q.write(
            &[],
            &audience(&edicts, &active),
            MsgDest::OneUnreliable(1),
            7,
            &[5],
        );
        q.add_broadcast(0);
        assert_eq!(take(&mut q, 0), [7, 5, 9, 2]);
        q.add_broadcast(1);
        assert_eq!(take(&mut q, 1), [9, 2]);
    }

    /// MSG_SPEC, which only a proxy gets, behind the broadcast of the frame
    /// (SV_UpdateToReliableMessages).
    #[test]
    fn a_spectator_message_goes_to_the_proxies_after_the_broadcast() {
        let mut q = MsgQueues::new(2);
        let edicts = EdictTable::new(2, 4);
        let aud = audience(&edicts, &[true, true]);
        q.set_proxy(1, true);
        q.write(&[], &aud, MsgDest::Spec, 51, &[1, 90]);
        q.write(&[], &aud, MsgDest::Broadcast, 9, &[2]);
        for slot in 0..2 {
            assert!(q.add_broadcast(slot) && q.add_spectator(slot));
        }
        assert_eq!(take(&mut q, 0), [9, 2]);
        assert_eq!(take(&mut q, 1), [9, 2, 51, 1, 90]);
        q.end_frame();
        q.add_spectator(1);
        assert!(take(&mut q, 1).is_empty());
        // A proxy without room for them gets the broadcast alone.
        q.write(&[], &aud, MsgDest::Spec, 51, &[0; DATAGRAM_CAP - 3]);
        q.write(&[], &aud, MsgDest::Broadcast, 9, &[2]);
        assert!(q.add_broadcast(1) && !q.add_spectator(1));
        assert_eq!(take(&mut q, 1), [9, 2]);
    }

    /// PF_MessageBegin_I.
    #[test]
    fn a_message_of_type_0_is_not_written() {
        let mut q = MsgQueues::new(1);
        let edicts = EdictTable::new(1, 4);
        let aud = audience(&edicts, &[true]);
        q.write(&[], &aud, MsgDest::Broadcast, 0, &[1]);
        assert_eq!(q.drops, 1);
        assert!(q.add_broadcast(0) && take(&mut q, 0).is_empty());
    }

    /// WriteMessageToBuffer.
    #[test]
    fn a_broadcast_body_without_room_is_lost_alone() {
        let mut q = MsgQueues::new(1);
        let edicts = EdictTable::new(1, 4);
        let aud = audience(&edicts, &[true]);
        q.write(&[], &aud, MsgDest::Broadcast, 9, &[0; 3950]);
        q.write(&[], &aud, MsgDest::Broadcast, 9, &[1; 60]);
        q.write(&[], &aud, MsgDest::Broadcast, 9, &[2; 10]);
        assert_eq!((q.drops, q.overflowed().count()), (1, 0));
        assert!(q.add_broadcast(0));
        assert_eq!(take(&mut q, 0)[3951..], [9, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2]);
    }

    /// SIZEBUF_ALLOW_OVERFLOW: the write that does not fit empties the buffer, and then the whole
    /// frame loses it. A broadcast gets there when its body has room but its head has not.
    #[test]
    fn too_many_broadcast_bytes_lose_the_frames_broadcast() {
        let mut q = MsgQueues::new(1);
        let edicts = EdictTable::new(1, 4);
        let aud = audience(&edicts, &[true]);
        q.set_proxy(0, true);
        for dest in [MsgDest::Broadcast, MsgDest::Spec] {
            q.write(&[], &aud, dest, 9, &[0; DATAGRAM_CAP - 3]);
            q.write(&[], &aud, dest, 9, &[1, 2]);
            q.write(&[], &aud, dest, 9, &[7]);
            assert_eq!(q.overflowed().count(), 1);
            assert!(q.add_broadcast(0) && q.add_spectator(0));
            assert!(take(&mut q, 0).is_empty(), "{dest:?}");
            q.end_frame();
            q.write(&[], &aud, dest, 9, &[8]);
            assert!(q.add_broadcast(0) && q.add_spectator(0));
            assert_eq!(take(&mut q, 0), [9, 8], "{dest:?}");
            q.end_frame();
        }
    }

    #[test]
    fn broadcast_is_skipped_when_the_datagram_would_not_fit() {
        let mut q = MsgQueues::new(1);
        let edicts = EdictTable::new(1, 2);
        let active = [true];
        q.write(
            &[],
            &audience(&edicts, &active),
            MsgDest::Broadcast,
            9,
            &vec![2; DATAGRAM_CAP - 11],
        );
        q.write(
            &[],
            &audience(&edicts, &active),
            MsgDest::OneUnreliable(1),
            7,
            &[5; 19],
        );
        q.add_broadcast(0);
        let sent = take(&mut q, 0);
        assert_eq!(sent.len(), 20);
        assert_eq!(sent[0], 7);
    }

    #[test]
    fn init_goes_to_the_signon_buffer_only() {
        let mut q = MsgQueues::new(1);
        let edicts = EdictTable::new(1, 2);
        let active = [true];
        q.write(&[], &audience(&edicts, &active), MsgDest::Init, 10, &[1, 2]);
        assert_eq!(q.signon(), [10, 1, 2]);
        assert!(q.one(0).is_empty());
        assert!(take(&mut q, 0).is_empty());
        assert!(q.reliable_all().is_empty());
    }

    /// MSG_INIT writes g_psv.signon through WriteMessageToBuffer and SZ_GetSpace, so its body after
    /// a full header is a server-fatal overflow, not a silently dropped message.
    #[test]
    fn a_full_msg_init_signon_buffer_reports_the_common_fatal_error() {
        let mut q = MsgQueues::new(1);
        q.signon.resize(SIGNON_CAP - 1, 0);
        let edicts = EdictTable::new(1, 2);
        let active = [true];
        q.write(&[], &audience(&edicts, &active), MsgDest::Init, 10, &[1]);
        assert_eq!(
            q.signon.len(),
            SIGNON_CAP,
            "the svc byte fits before its body"
        );
        assert_eq!(q.last_drop, None);
        assert_eq!(
            q.take_fatal_error().map(|error| error.message()),
            Some(
                "SZ_GetSpace: overflow without FSB_ALLOWOVERFLOW set on Server Signon Buffer"
                    .to_owned()
            )
        );
    }

    #[test]
    fn user_msg_to_an_empty_slot_is_dropped_not_queued() {
        let mut q = MsgQueues::new(2);
        let edicts = EdictTable::new(2, 4);
        let active = [true, false];
        let users = [user(64, 0)];
        q.write(
            &users,
            &audience(&edicts, &active),
            MsgDest::OneUnreliable(2),
            64,
            &[],
        );
        assert_eq!(q.last_drop, Some(Dropped::NoClient(1)));
        assert_eq!(q.drops, 1);
        assert!(take(&mut q, 1).is_empty());
    }

    #[test]
    fn an_overflowed_client_datagram_sends_nothing_this_frame() {
        let mut q = MsgQueues::new(1);
        let edicts = EdictTable::new(1, 2);
        let active = [true];
        q.write(
            &[],
            &audience(&edicts, &active),
            MsgDest::OneUnreliable(1),
            7,
            &[5; 10],
        );
        q.write(
            &[],
            &audience(&edicts, &active),
            MsgDest::OneUnreliable(1),
            7,
            &vec![5; DATAGRAM_CAP],
        );
        q.write(
            &[],
            &audience(&edicts, &active),
            MsgDest::OneUnreliable(1),
            7,
            &[6; 3],
        );
        assert!(take(&mut q, 0).is_empty());
        assert_eq!(q.drops, 1);
        q.write(
            &[],
            &audience(&edicts, &active),
            MsgDest::OneUnreliable(1),
            7,
            &[8],
        );
        assert_eq!(take(&mut q, 0), [7, 8]);
    }
}
