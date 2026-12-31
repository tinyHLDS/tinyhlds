//! Client events: the `event_t` image the delta writer reads, and the
//! `svc_event_reliable` message built from it.

use gs_hooks::surface::{EntityState, EventArgs};
use gs_proto::bits::{BitError, BitWriter, SizeBuf, PAD};
use gs_proto::delta::{self, Delta};

use crate::messages::{MsgQueues, PendingFatal};
use crate::multicast::{visit_reach, Audience, Call, Reach};

/// `svc_event` (the datagram form).
pub const SVC_EVENT: u8 = 3;
/// `svc_event_reliable`.
pub const SVC_EVENT_RELIABLE: u8 = 21;
/// The reliable message's buffer, EV_PlayReliableEvent_internal's `data[1024]`.
const RELIABLE_MAX: usize = 1024;
/// The most events one svc_event carries: its count is 5 bits, and SV_EmitEvents caps it at 31.
const MAX_EVENTS_PER_MESSAGE: usize = 31;
/// The size of an `event_t` in the i386 layout.
const EVENT_IMAGE_MAX: usize = 72;
/// The zeroed `event_t` that every event is a delta from.
const NULL_EVENT: [u8; EVENT_IMAGE_MAX] = [0; EVENT_IMAGE_MAX];

/// What the `event_t` delta carries for one event: the engine fills `entindex`
/// and `ducking`, the game gives the rest through `EventArgs`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EventRecord {
    pub entindex: i32,
    pub ducking: i32,
    pub args: EventArgs,
}

impl EventRecord {
    /// The i386 image of the `event_t`: every field at its offset. Those the event does not
    /// carry are zero.
    fn image(&self) -> [u8; EVENT_IMAGE_MAX] {
        let a = &self.args;
        let mut img = [0u8; EVENT_IMAGE_MAX];
        let mut put = |at: usize, v: [u8; 4]| img[at..at + 4].copy_from_slice(&v);
        put(4, self.entindex.to_le_bytes());
        for (i, v) in a.origin.iter().chain(&a.angles).enumerate() {
            put(8 + 4 * i, v.to_le_bytes());
        }
        put(44, self.ducking.to_le_bytes());
        put(48, a.fparam1.to_le_bytes());
        put(52, a.fparam2.to_le_bytes());
        put(56, a.iparam1.to_le_bytes());
        put(60, a.iparam2.to_le_bytes());
        put(64, a.bparam1.to_le_bytes());
        put(68, a.bparam2.to_le_bytes());
        img
    }
}

/// Writes the bits of an `svc_event_reliable` after its svc byte.
///
/// The body has the event index in
/// 10 bits, the event_t delta against a zeroed event (forced), then the delay:
/// one bit, and 16 bits of `(int)(delay * 100)` when it is not zero.
/// [`MsgQueues::add_reliable_event`] puts it in the client's message, or has it fragmented.
pub fn write_reliable_bits(
    bw: &mut BitWriter<'_>,
    index: u16,
    rec: &EventRecord,
    delay: f32,
    table: &Delta,
) {
    bw.write_bits(u32::from(index), 10);
    delta::write_delta(&NULL_EVENT, &rec.image(), true, table, 0.0, bw);
    if delay == 0.0 {
        bw.write_one_bit(0);
    } else {
        bw.write_one_bit(1);
        bw.write_bits((f64::from(delay) * 100.0) as i32 as u32, 16);
    }
}

/// The whole `svc_event_reliable` message: the svc byte, then its bits.
pub fn reliable_message(
    index: u16,
    rec: &EventRecord,
    delay: f32,
    table: &Delta,
) -> Result<Vec<u8>, BitError> {
    let mut sb = SizeBuf::named(
        vec![0u8; RELIABLE_MAX + PAD],
        RELIABLE_MAX,
        0,
        0,
        "Reliable Event",
    );
    // EV_PlayReliableEvent_internal writes this into `msg` before it starts the bit stream, so
    // SZ_GetSpace counts it too.
    sb.write_byte(SVC_EVENT_RELIABLE);
    let error = {
        let mut bw = BitWriter::start(&mut sb);
        write_reliable_bits(&mut bw, index, rec, delay, table);
        bw.end()
    };
    if let Some(error) = error {
        return Err(error);
    }
    Ok(sb.bytes().to_vec())
}

/// `FEV_*` flags of `pfnPlaybackEvent`.
pub const FEV_NOTHOST: i32 = 1;
pub const FEV_RELIABLE: i32 = 2;
pub const FEV_GLOBAL: i32 = 4;
pub const FEV_UPDATE: i32 = 8;
pub const FEV_HOSTONLY: i32 = 16;
pub const FEV_CLIENT: i32 = 64;
/// `FEVENT_ORIGIN` and `FEVENT_ANGLES`, the event_args_t flags the game's origin and angles set.
pub const FEVENT_ORIGIN: u8 = 1;
pub const FEVENT_ANGLES: u8 = 2;
/// `MAX_EVENT_QUEUE`: queued events per client per frame.
pub const MAX_EVENT_QUEUE: usize = 64;

/// One queued event (`event_info_t`). `index` 0 marks an unused slot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EventInfo {
    pub index: u16,
    /// The invoker's edict, or -1 for none.
    pub entity_index: i32,
    /// The packet entity the event is sent against, -1 for a separate event.
    pub packet_index: i32,
    pub fire_time: f32,
    /// `FEVENT_*` flags: which of origin and angles the game gave.
    pub flags: u8,
    pub ducking: i32,
    pub args: EventArgs,
}

/// The event state the sign-on server keeps for every player slot.
pub struct EventState {
    /// `client->events`: one fixed queue per player slot.
    pub queues: Vec<[EventInfo; MAX_EVENT_QUEUE]>,
    /// Clients that get events: spawned and fully connected, the test EV_Playback makes.
    pub ready: Vec<bool>,
    /// `cl->lw` per slot: the client wants lag-compensated hostflags.
    pub lw: Vec<bool>,
    /// The client whose usercmd is being run, the original's `host_client`. Set by the read phase,
    /// so FEV_NOTHOST skips it only while its own packets are read.
    pub host: Option<usize>,
    /// The other uses of `host_client`: the last client a packet was read from, or the last
    /// slot once the send loop has run.
    pub host_client: usize,
    /// The `event_t` delta table, for svc_event_reliable.
    pub table: Option<Delta>,
    /// A write failure from a reliable event. Queued events return theirs to the packet writer
    /// because that phase can run in parallel.
    bit_error: Option<PendingFatal>,
}

impl EventState {
    pub fn new(max_clients: usize, table: Option<Delta>) -> Self {
        EventState {
            queues: (0..max_clients)
                .map(|_| std::array::from_fn(|_| EventInfo::default()))
                .collect(),
            ready: vec![false; max_clients],
            lw: vec![false; max_clients],
            host: None,
            host_client: 0,
            table,
            bit_error: None,
        }
    }

    /// The simulation thread is the only reliable-event writer, so no synchronization is needed for
    /// its terminal error.
    pub fn take_bit_error(&mut self) -> Option<BitError> {
        self.take_pending_bit_error().map(PendingFatal::error)
    }

    pub(crate) fn has_bit_error(&self) -> bool {
        self.bit_error.is_some()
    }

    pub(crate) fn take_pending_bit_error(&mut self) -> Option<PendingFatal> {
        self.bit_error.take()
    }
}

/// One `pfnPlaybackEvent` call as the game makes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Playback {
    pub flags: i32,
    /// The invoking edict, or None for the original's NULL pInvoker.
    pub invoker: Option<u16>,
    pub index: u16,
    pub delay: f32,
    pub args: EventArgs,
}

/// `known` is whether `index` has an event script, the `g_psv.event_precache[index].pszScript`
/// test. Each client the event
/// reaches gets it queued, or on the reliable stream for FEV_RELIABLE.
pub fn playback(
    es: &mut EventState,
    aud: &Audience<'_>,
    msgs: &mut MsgQueues,
    p: &Playback,
    known: bool,
) {
    playback_or_collect(es, aud, msgs, p, known, None);
}

/// The reliable event of one `playback` for the clients that it reaches, not yet sent.
#[derive(Default)]
pub(crate) struct ReliableSends {
    pub(crate) slots: Vec<usize>,
    pub(crate) record: Option<EventRecord>,
}

impl EventState {
    /// Keeps a write failure of a reliable event for the simulation thread.
    pub(crate) fn record_bit_error(&mut self, error: BitError) {
        self.bit_error
            .get_or_insert_with(|| PendingFatal::new(error));
    }
}

/// `playback`, which with `sends` leaves each EV_PlayReliableEvent to the caller.
pub(crate) fn playback_or_collect(
    es: &mut EventState,
    aud: &Audience<'_>,
    msgs: &mut MsgQueues,
    p: &Playback,
    known: bool,
    mut sends: Option<&mut ReliableSends>,
) {
    if p.flags & FEV_CLIENT != 0 {
        return;
    }
    if p.index == 0 || usize::from(p.index) >= crate::precache::MAX_EVENTS || !known {
        return;
    }

    let mut args = p.args;
    let mut fl = 0u8;
    if args.origin != [0.0; 3] {
        fl |= FEVENT_ORIGIN;
    }
    if args.angles != [0.0; 3] {
        fl |= FEVENT_ANGLES;
    }
    let mut ducking = 0;
    let event_origin = match p.invoker {
        Some(e) => {
            let inv = aud.edicts.edicts.get(usize::from(e));
            let (origin, angles) = inv.map_or(([0.0; 3], [0.0; 3]), |x| (x.v.origin, x.v.angles));
            if let Some(x) = inv {
                if (1..=es.queues.len()).contains(&usize::from(e))
                    && x.v.flags & crate::edict::FL_DUCKING != 0
                {
                    ducking = 1;
                }
            }
            if fl & FEVENT_ORIGIN == 0 {
                args.origin = origin;
            }
            if fl & FEVENT_ANGLES == 0 {
                args.angles = angles;
            }
            origin
        }
        None => args.origin,
    };

    let invoker = p.invoker.map(usize::from);
    // A call with an invoker and no FEV_GLOBAL is limited to the invoker's PAS. The
    // rest reach every ready client.
    let reach = if invoker.is_some() && p.flags & FEV_GLOBAL == 0 {
        Reach::Pas
    } else {
        Reach::All
    };
    let call = Call {
        source: invoker,
        origin: event_origin,
        reach,
        one: false,
        reliable: false,
    };
    // FEV_HOSTONLY keeps only the invoker's own client; with no invoker, none.
    let only = invoker.and_then(|e| (1..=es.queues.len()).contains(&e).then(|| e - 1));
    let info = EventInfo {
        index: p.index,
        entity_index: invoker.map_or(-1, |e| e as i32),
        packet_index: -1,
        fire_time: p.delay,
        flags: fl,
        ducking,
        args,
    };
    let EventState {
        queues,
        ready,
        lw,
        host,
        table,
        bit_error,
        ..
    } = es;
    // EV_PlayReliableEvent is below every recipient filter in EV_Playback.  Keep its single
    // encoded copy lazy so a bad field cannot stop an empty or wholly filtered server.
    let reliable = (p.flags & FEV_RELIABLE != 0)
        .then(|| {
            table.as_ref().map(|table| {
                (
                    EventRecord {
                        entindex: invoker.map_or(0, |e| e as i32),
                        ducking,
                        args,
                    },
                    table,
                )
            })
        })
        .flatten();
    let mut reliable_bytes = None;
    let mut failed = None;
    let (groupop, proxies) = (msgs.groupop, msgs.proxies);
    visit_reach(
        aud,
        ready.as_slice(),
        groupop,
        proxies,
        &call,
        |slot, reached| {
            if failed.is_some() {
                return;
            }
            if !reached {
                return;
            }
            if p.flags & FEV_NOTHOST != 0 && lw[slot] && *host == Some(slot) {
                return;
            }
            if p.flags & FEV_HOSTONLY != 0 && only != Some(slot) {
                return;
            }
            if let Some((record, table)) = reliable {
                if let Some(sends) = sends.as_deref_mut() {
                    sends.record = Some(record);
                    sends.slots.push(slot);
                    return;
                }
                if reliable_bytes.is_none() {
                    match reliable_message(p.index, &record, p.delay, table) {
                        Ok(bytes) => reliable_bytes = Some(bytes),
                        Err(error) => {
                            failed = Some(error);
                            return;
                        }
                    }
                }
                let bytes = reliable_bytes
                    .as_ref()
                    .expect("a successful reliable event has bytes");
                msgs.add_reliable_event(slot, bytes);
                return;
            }
            let q = &mut queues[slot];
            if p.flags & FEV_UPDATE != 0 {
                if let Some(inv) = invoker {
                    if let Some(ei) = q
                        .iter_mut()
                        .find(|e| e.index == p.index && e.entity_index == inv as i32)
                    {
                        *ei = info;
                        return;
                    }
                }
            }
            // A full queue drops the event, as the original does.
            if let Some(ei) = q.iter_mut().find(|e| e.index == 0) {
                *ei = info;
            }
        },
    );
    if let Some(error) = failed {
        bit_error.get_or_insert_with(|| PendingFatal::new(error));
    }
}

/// One client's queue and the `event_t` table its delta is written with.
pub struct Outbox<'a> {
    pub queue: &'a mut [EventInfo; MAX_EVENT_QUEUE],
    pub table: Option<&'a Delta>,
}

/// An event slot as it rests between frames: unused, with no entity or packet index.
fn at_rest() -> EventInfo {
    EventInfo {
        entity_index: -1,
        packet_index: -1,
        ..EventInfo::default()
    }
}

/// Appends the svc_event message for the queued events to `buf`: the svc byte, then the bits.
/// `pack` is this frame's packet entities, sorted by number.
/// Writes nothing when no event is queued. Every queued event leaves the queue, sent or
/// not; the events past the 31st are dropped. A missing `table` drops the queue unsent,
/// since no delta can be written.
pub fn emit_events(out: Outbox<'_>, pack: &[EntityState], buf: &mut SizeBuf) -> Option<BitError> {
    let Outbox { queue, table } = out;
    let queued = queue.iter().filter(|e| e.index != 0).count();
    if queued == 0 {
        return None;
    }
    let Some(table) = table else {
        queue.iter_mut().for_each(|e| *e = at_rest());
        return None;
    };
    let count = queued.min(MAX_EVENTS_PER_MESSAGE);
    buf.write_byte(SVC_EVENT);
    let mut bw = BitWriter::start(buf);
    bw.write_bits(count as u32, 5);
    let mut written = 0;
    for info in queue.iter_mut() {
        if info.index == 0 {
            continue;
        }
        if written < count {
            write_queued(&mut bw, info, pack, table);
        }
        *info = at_rest();
        written += 1;
    }
    bw.end()
}

/// One queued event's bits after the count: the index, the packet entity it is sent
/// against, the args delta when there is one, and the fire time.
fn write_queued(bw: &mut BitWriter<'_>, info: &EventInfo, pack: &[EntityState], table: &Delta) {
    // The invoker's place in this frame's packet entities. When it is not there, the
    // event carries the entity number and sits at the end of the list.
    let (entindex, ducking, args, packet_index) =
        match pack.binary_search_by_key(&info.entity_index, |s| s.number) {
            Ok(i) => {
                // The client already has the origin and angles of an entity in the packet,
                // so an event keeps only the ones the game set itself.
                let mut args = info.args;
                if info.flags & FEVENT_ORIGIN == 0 {
                    args.origin = [0.0; 3];
                }
                if info.flags & FEVENT_ANGLES == 0 {
                    args.angles = [0.0; 3];
                }
                (0, 0, args, i)
            }
            Err(_) => (info.entity_index, info.ducking, info.args, pack.len()),
        };
    let rec = EventRecord {
        entindex,
        ducking,
        args,
    };
    let img = rec.image();

    bw.write_bits(u32::from(info.index), 10);
    // Always set: the packet index is the entity's place, or the end of the list.
    bw.write_one_bit(1);
    bw.write_bits(packet_index as u32, 11);
    // The original writes the delta when event_args_t is not zero. The image holds all of it but
    // the flags, so the flags are checked on their own.
    if info.flags != 0 || img != NULL_EVENT {
        bw.write_one_bit(1);
        delta::write_delta(&NULL_EVENT, &img, true, table, 0.0, bw);
    } else {
        bw.write_one_bit(0);
    }
    if info.fire_time == 0.0 {
        bw.write_one_bit(0);
    } else {
        bw.write_one_bit(1);
        bw.write_bits((f64::from(info.fire_time) * 100.0) as i32 as u32, 16);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gs_proto::bits::BitReader;
    use gs_proto::delta::{layout, lst};

    /// The real `event_t` table from the repo's delta.lst.
    fn event_table() -> Delta {
        let text = include_str!("../../../testdata/delta.lst");
        lst::load(text, "event_t").expect("event_t in testdata/delta.lst")
    }

    fn extent() -> usize {
        layout::find("event_t").expect("event_t layout").extent
    }

    #[test]
    fn every_layout_field_lands_at_its_original_offset() {
        let mut rec = EventRecord {
            entindex: 0x1234,
            ducking: 1,
            args: EventArgs::default(),
        };
        rec.args.origin = [1.0, 2.0, 3.0];
        rec.args.angles = [4.0, 5.0, 6.0];
        rec.args.fparam1 = 7.5;
        rec.args.iparam2 = -9;
        rec.args.bparam1 = 1;
        let img = rec.image();
        let at = |off: usize| f32::from_le_bytes(img[off..off + 4].try_into().unwrap());
        let int = |off: usize| i32::from_le_bytes(img[off..off + 4].try_into().unwrap());
        assert_eq!(int(4), 0x1234, "entindex");
        assert_eq!(at(8), 1.0);
        assert_eq!(at(16), 3.0, "origin[2]");
        assert_eq!(at(20), 4.0, "angles[0]");
        assert_eq!(int(44), 1, "ducking");
        assert_eq!(at(48), 7.5, "fparam1");
        assert_eq!(int(60), -9, "iparam2");
        assert_eq!(int(64), 1, "bparam1");
        assert_eq!(img.len(), 72);
    }

    #[test]
    fn the_table_matches_the_layout_names_and_offsets() {
        let table = event_table();
        let layout = layout::find("event_t").expect("event_t layout");
        assert_eq!(table.fields().len(), layout.fields.len());
        for (name, offset) in layout.fields {
            let f = table
                .fields()
                .iter()
                .find(|f| f.name == *name)
                .unwrap_or_else(|| panic!("{name} missing from delta.lst"));
            assert_eq!(f.offset, *offset, "{name}");
        }
    }

    #[test]
    fn reliable_message_is_svc_byte_index_delta_then_delay_bit() {
        let table = event_table();
        let rec = EventRecord {
            entindex: 2,
            ducking: 0,
            args: EventArgs::default(),
        };
        let msg = reliable_message(5, &rec, 0.0, &table).unwrap();
        assert_eq!(msg[0], SVC_EVENT_RELIABLE, "svc_event_reliable is 21");

        // The original's order: 10 bits of index, the forced delta, one delay bit. The original is
        // spelled out here, step by step, from the same writer calls.
        let mut reference = SizeBuf::new(vec![0u8; RELIABLE_MAX + PAD], RELIABLE_MAX, 0, 0);
        reference.write_byte(SVC_EVENT_RELIABLE);
        {
            let mut bw = BitWriter::start(&mut reference);
            bw.write_bits(5, 10);
            delta::write_delta(
                &vec![0u8; extent()],
                &rec.image(),
                true,
                &table,
                0.0,
                &mut bw,
            );
            bw.write_one_bit(0);
            bw.end();
        }
        assert_eq!(&msg, reference.bytes(), "same bits as the original order");
    }

    #[test]
    fn the_index_is_the_first_ten_bits() {
        let table = event_table();
        let msg = reliable_message(0x3ff, &EventRecord::default(), 0.0, &table).unwrap();
        let mut data = msg[1..].to_vec();
        let n = data.len();
        data.resize(n + PAD, 0);
        let sb = SizeBuf::new(data, n, n, 0);
        let mut br = BitReader::start(&sb, 0);
        assert_eq!(br.read_bits(10), 0x3ff);
    }

    #[test]
    fn a_delay_is_sent_in_hundredths_after_a_flag_bit() {
        let table = event_table();
        let rec = EventRecord::default();
        let none = reliable_message(1, &rec, 0.0, &table).unwrap();
        let some = reliable_message(1, &rec, 0.25, &table).unwrap();
        assert!(some.len() >= none.len(), "a delay adds 16 bits");
        assert_ne!(none, some);
    }

    /// EV_PlayReliableEvent_internal reaches MSG_WriteBitAngle through event_t, so it must hand the
    /// stop to the server rather than emit a marked field with no payload.
    #[test]
    fn a_bad_event_angle_returns_the_common_bit_error() {
        let table = event_table();
        let mut fields = table.fields().to_vec();
        let angle = fields
            .iter_mut()
            .find(|field| field.name == "angles[0]")
            .unwrap();
        angle.field_type = delta::DT_ANGLE;
        angle.significant_bits = 23;
        let table = Delta::new(table.name.clone(), table.encoder.clone(), fields);
        let rec = EventRecord {
            args: EventArgs {
                angles: [1.0, 0.0, 0.0],
                ..EventArgs::default()
            },
            ..EventRecord::default()
        };
        assert_eq!(
            reliable_message(1, &rec, 0.0, &table),
            Err(BitError::WriteBitAngle(23))
        );
    }

    /// A delta.lst integer width reaches MSG_EndBitWriting's SZ_GetSpace. The reliable event buffer
    /// is not allowed to overflow, so the original takes Sys_Error with its buffer name.
    #[test]
    fn an_oversized_reliable_event_field_returns_the_sz_getspace_error() {
        let table = event_table();
        let mut fields = table.fields().to_vec();
        let field = fields
            .iter_mut()
            .find(|field| field.name == "iparam1")
            .expect("event integer");
        field.field_type = delta::DT_INTEGER;
        field.significant_bits = 9000;
        let table = Delta::new(table.name.clone(), table.encoder.clone(), fields);
        let rec = EventRecord {
            args: EventArgs {
                iparam1: 1,
                ..EventArgs::default()
            },
            ..EventRecord::default()
        };

        assert_eq!(
            reliable_message(1, &rec, 0.0, &table)
                .unwrap_err()
                .message(),
            "SZ_GetSpace: 1125 is > full buffer size on Reliable Event"
        );
    }

    /// EV_PlayReliableEvent_internal writes svc_event_reliable before MSG_StartBitWriting.
    /// Therefore exactly 1,024 bitstream bytes overflow the 1,024-byte `msg`, rather than fitting
    /// beside a Rust-only service-byte vector.
    #[test]
    fn a_full_reliable_event_counts_its_svc_byte_in_sz_getspace() {
        let table = event_table();
        let mut fields = table.fields().to_vec();
        let field = fields
            .iter_mut()
            .find(|field| field.name == "iparam1")
            .expect("event integer");
        field.field_type = delta::DT_INTEGER;
        field.significant_bits = 8160;
        let table = Delta::new(table.name.clone(), table.encoder.clone(), fields);
        let rec = EventRecord {
            args: EventArgs {
                iparam1: 1,
                ..EventArgs::default()
            },
            ..EventRecord::default()
        };

        assert_eq!(
            reliable_message(1, &rec, 0.0, &table)
                .unwrap_err()
                .message(),
            "SZ_GetSpace: overflow without FSB_ALLOWOVERFLOW set on Reliable Event"
        );
    }

    /// EV_Playback only enters EV_PlayReliableEvent after a recipient passes every filter. With no
    /// recipient, its bad delta must not reach the write check.
    #[test]
    fn an_unreachable_reliable_event_does_not_stop_the_server() {
        let table = event_table();
        let mut fields = table.fields().to_vec();
        let angle = fields
            .iter_mut()
            .find(|field| field.name == "angles[0]")
            .unwrap();
        angle.field_type = delta::DT_ANGLE;
        angle.significant_bits = 23;
        let table = Delta::new(table.name.clone(), table.encoder.clone(), fields);
        let mut events = EventState::new(0, Some(table));
        let edicts = crate::edict::EdictTable::new(0, 1);
        let audience = Audience {
            edicts: &edicts,
            active: &[],
            world: None,
        };
        let mut messages = MsgQueues::new(0);

        playback(
            &mut events,
            &audience,
            &mut messages,
            &Playback {
                flags: FEV_RELIABLE,
                invoker: None,
                index: 1,
                delay: 0.0,
                args: EventArgs {
                    angles: [1.0, 0.0, 0.0],
                    ..EventArgs::default()
                },
            },
            true,
        );

        assert_eq!(events.take_bit_error(), None);
    }

    fn pack_of(numbers: &[i32]) -> Vec<EntityState> {
        numbers
            .iter()
            .map(|&number| EntityState {
                number,
                ..EntityState::default()
            })
            .collect()
    }

    /// SV_EmitEvents_internal, against a two-entity frame. Event 7 comes from entity 5, the frame's
    /// entry 1: origin and angles are dropped, as the game did not set them. Event 9 has no
    /// invoker, so it carries entity -1 and the end of the list as its packet index, and its 0.02
    /// fire time, a float a little below 0.02, is 1 in 16 bits. Each event is index (10 bits), the
    /// packet index flag and index (1 and 11 bits), the args delta flag and delta, and the fire
    /// time flag.
    #[test]
    fn emit_writes_the_svc_event_bits_in_original_order() {
        let table = event_table();
        let pack = pack_of(&[1, 5]);
        let mut queue = [EventInfo::default(); MAX_EVENT_QUEUE];
        queue[0] = EventInfo {
            index: 7,
            entity_index: 5,
            packet_index: -1,
            args: EventArgs {
                origin: [1.0, 2.0, 3.0],
                fparam1: 2.0,
                ..EventArgs::default()
            },
            ..EventInfo::default()
        };
        queue[1] = EventInfo {
            index: 9,
            entity_index: -1,
            packet_index: -1,
            fire_time: 0.02,
            ..EventInfo::default()
        };
        let mut buf = SizeBuf::new(vec![0u8; 1200 + PAD], 1200, 0, 0);
        let out = Outbox {
            queue: &mut queue,
            table: Some(&table),
        };
        emit_events(out, &pack, &mut buf);

        let zero = vec![0u8; extent()];
        let first = EventRecord {
            entindex: 0,
            ducking: 0,
            args: EventArgs {
                fparam1: 2.0,
                ..EventArgs::default()
            },
        };
        let second = EventRecord {
            entindex: -1,
            ducking: 0,
            args: EventArgs::default(),
        };
        let mut expect = SizeBuf::new(vec![0u8; 1200 + PAD], 1200, 0, 0);
        expect.write_byte(SVC_EVENT);
        {
            let mut bw = BitWriter::start(&mut expect);
            bw.write_bits(2, 5);
            bw.write_bits(7, 10);
            bw.write_one_bit(1);
            bw.write_bits(1, 11);
            bw.write_one_bit(1);
            delta::write_delta(&zero, &first.image(), true, &table, 0.0, &mut bw);
            bw.write_one_bit(0);
            bw.write_bits(9, 10);
            bw.write_one_bit(1);
            bw.write_bits(2, 11);
            bw.write_one_bit(1);
            delta::write_delta(&zero, &second.image(), true, &table, 0.0, &mut bw);
            bw.write_one_bit(1);
            bw.write_bits(1, 16);
            bw.end();
        }
        assert_eq!(buf.bytes(), expect.bytes());
        assert!(
            queue.iter().all(|e| e.index == 0),
            "both events left the queue"
        );
    }

    /// SV_EmitEvents_internal: the count is 5 bits, capped at 31; the first 31 queued events are
    /// written in order and the rest are dropped; the queue is empty after, so a second emit sends
    /// nothing.
    #[test]
    fn emit_sends_the_first_31_events_and_then_nothing() {
        let table = event_table();
        let mut queue = [EventInfo::default(); MAX_EVENT_QUEUE];
        for (i, e) in queue.iter_mut().enumerate().take(40) {
            *e = EventInfo {
                index: i as u16 + 1,
                entity_index: -1,
                packet_index: -1,
                ..EventInfo::default()
            };
        }
        let mut buf = SizeBuf::new(vec![0u8; 1200 + PAD], 1200, 0, 0);
        let out = Outbox {
            queue: &mut queue,
            table: Some(&table),
        };
        emit_events(out, &[], &mut buf);
        let mut br = BitReader::start(&buf, 1);
        assert_eq!(br.read_bits(5), 31, "the count is capped at 31");
        assert_eq!(br.read_bits(10), 1, "the first queued event goes first");
        assert!(
            queue.iter().all(|e| e.index == 0),
            "the queue is empty after"
        );

        let out = Outbox {
            queue: &mut queue,
            table: Some(&table),
        };
        buf.clear();
        emit_events(out, &[], &mut buf);
        assert!(buf.bytes().is_empty(), "nothing is sent twice");
    }
}
