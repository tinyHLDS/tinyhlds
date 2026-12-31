//! EV_Playback: which clients an event reaches, the lag-compensated host skip, the
//! invoker-only flag, the reliable stream, FEV_UPDATE, and the per-client queue limit.

use gs_bsp::{point_leafnum, Bsp};
use gs_engine::edict::EdictTable;
use gs_engine::events::{
    self, EventInfo, EventState, Playback, FEV_CLIENT, FEV_GLOBAL, FEV_HOSTONLY, FEV_NOTHOST,
    FEV_RELIABLE, FEV_UPDATE, MAX_EVENT_QUEUE, SVC_EVENT_RELIABLE,
};
use gs_engine::messages::MsgQueues;
use gs_engine::multicast::Audience;
use gs_hooks::surface::EventArgs;
use gs_proto::delta::{lst, Delta};

/// Player slots; slot `i` is edict `i + 1`.
const CLIENTS: usize = 3;
/// The edict that plays the event, past the player slots.
const SOURCE: usize = 10;
const EVENT: u16 = 1;

fn event_table() -> Delta {
    let text = include_str!("../../../testdata/delta.lst");
    lst::load(text, "event_t").expect("event_t in testdata/delta.lst")
}

fn load(name: &str) -> Bsp {
    let path = format!(
        "{}/../../testdata/maps/{name}.bsp",
        env!("CARGO_MANIFEST_DIR")
    );
    Bsp::parse(&std::fs::read(&path).expect("testdata map")).expect("map parses")
}

/// Points on a grid over the world model, each with its leaf.
fn grid(bsp: &Bsp) -> Vec<([f32; 3], usize)> {
    let m = &bsp.models[0];
    let step = 64.0_f32;
    let mut out = Vec::new();
    let heights = [
        m.mins[2] + 32.0,
        (m.mins[2] + m.maxs[2]) * 0.5,
        m.maxs[2] - 32.0,
    ];
    for z in heights {
        let mut x = m.mins[0] + step * 0.5;
        while x < m.maxs[0] {
            let mut y = m.mins[1] + step * 0.5;
            while y < m.maxs[1] {
                let p = [x, y, z];
                out.push((p, point_leafnum(bsp, p).unwrap_or(0)));
                y += step;
            }
            x += step;
        }
    }
    out
}

/// Bit `leaf - 1` of a leaf row, as the BSP lays out PVS and PAS rows.
fn in_row(row: &[u8], leaf: usize) -> bool {
    let bit = leaf - 1;
    row.get(bit >> 3)
        .is_some_and(|byte| byte & (1 << (bit & 7)) != 0)
}

/// An origin O, a point B its PAS hears and a point C it does not.
fn pas_split() -> (Bsp, [f32; 3], [f32; 3], [f32; 3]) {
    for name in ["testroom", "wedge", "laddertest", "watertest"] {
        let bsp = load(name);
        let pts = grid(&bsp);
        for &(o, a) in pts.iter().filter(|p| p.1 != 0) {
            let Ok(pas) = bsp.leaf_pas(a) else { continue };
            let heard = pts.iter().find(|p| p.1 != 0 && in_row(pas, p.1));
            let unheard = pts.iter().find(|p| p.1 != 0 && !in_row(pas, p.1));
            if let (Some(b), Some(c)) = (heard, unheard) {
                let (b, c) = (b.0, c.0);
                return (bsp, o, b, c);
            }
        }
    }
    panic!("no testdata map has a PAS split on the grid");
}

/// Player slots at `origins`, and the source edict at `source`.
fn table(origins: &[[f32; 3]], source: [f32; 3]) -> EdictTable {
    let mut t = EdictTable::new(CLIENTS, 64);
    for (i, o) in origins.iter().enumerate() {
        t.edicts[i + 1].v.origin = *o;
    }
    t.edicts[SOURCE].v.origin = source;
    t
}

/// Event state with every player slot ready, as a spawned and connected server has.
fn ready_state() -> EventState {
    let mut es = EventState::new(CLIENTS, Some(event_table()));
    es.ready = vec![true; CLIENTS];
    es
}

fn play(flags: i32, invoker: Option<u16>, index: u16, delay: f32) -> Playback {
    Playback {
        flags,
        invoker,
        index,
        delay,
        args: EventArgs::default(),
    }
}

fn queued(es: &EventState, slot: usize) -> Vec<EventInfo> {
    es.queues[slot]
        .iter()
        .filter(|e| e.index != 0)
        .copied()
        .collect()
}

fn aud<'a>(t: &'a EdictTable, active: &'a [bool], world: Option<&'a Bsp>) -> Audience<'a> {
    Audience {
        edicts: t,
        active,
        world,
    }
}

#[test]
fn an_event_reaches_the_invokers_pas_and_nobody_else() {
    let (bsp, o, b, c) = pas_split();
    let t = table(&[b, c], o);
    let active = [true; CLIENTS];
    let mut es = ready_state();
    let mut msgs = MsgQueues::new(CLIENTS);
    let p = play(0, Some(SOURCE as u16), EVENT, 0.0);
    events::playback(&mut es, &aud(&t, &active, Some(&bsp)), &mut msgs, &p, true);

    assert_eq!(queued(&es, 0).len(), 1, "inside the invoker's PAS");
    assert!(queued(&es, 1).is_empty(), "outside the invoker's PAS");
    let got = queued(&es, 0)[0];
    assert_eq!(got.entity_index, SOURCE as i32);
    assert_eq!(got.packet_index, -1);
    assert_eq!(
        got.args.origin, o,
        "origin from the invoker when the game gave none"
    );
}

/// EV_Playback asks SV_ValidClientMulticast too, which lets a proxy through.
#[test]
fn an_event_reaches_a_proxy_outside_the_invokers_pas() {
    let (bsp, o, _, c) = pas_split();
    let t = table(&[c, c], o);
    let active = [true; CLIENTS];
    let mut es = ready_state();
    let mut msgs = MsgQueues::new(CLIENTS);
    msgs.set_proxy(1, true);
    let p = play(0, Some(SOURCE as u16), EVENT, 0.0);
    events::playback(&mut es, &aud(&t, &active, Some(&bsp)), &mut msgs, &p, true);
    assert_eq!((queued(&es, 0).len(), queued(&es, 1).len()), (0, 1));
}

#[test]
fn global_reaches_every_ready_client_without_a_leaf_test() {
    let (bsp, o, _b, c) = pas_split();
    let t = table(&[c, c], o);
    let active = [true; CLIENTS];
    let mut es = ready_state();
    let mut msgs = MsgQueues::new(CLIENTS);
    let p = play(FEV_GLOBAL, Some(SOURCE as u16), EVENT, 0.0);
    events::playback(&mut es, &aud(&t, &active, Some(&bsp)), &mut msgs, &p, true);

    assert_eq!(queued(&es, 0).len(), 1);
    assert_eq!(queued(&es, 1).len(), 1);
    assert_eq!(
        queued(&es, 2).len(),
        1,
        "slot 2 has no edict position: still reached"
    );
}

#[test]
fn nothost_skips_the_host_only_when_it_is_lag_compensated() {
    let t = table(&[[0.0; 3]; CLIENTS], [0.0; 3]);
    let active = [true; CLIENTS];
    let mut msgs = MsgQueues::new(CLIENTS);
    let p = play(FEV_GLOBAL | FEV_NOTHOST, Some(SOURCE as u16), EVENT, 0.0);

    let mut es = ready_state();
    es.host = Some(0);
    es.lw = vec![true, false, false];
    events::playback(&mut es, &aud(&t, &active, None), &mut msgs, &p, true);
    assert!(queued(&es, 0).is_empty(), "the lw host is skipped");
    assert_eq!(queued(&es, 1).len(), 1);

    let mut es = ready_state();
    es.host = Some(0);
    es.lw = vec![false; CLIENTS];
    events::playback(&mut es, &aud(&t, &active, None), &mut msgs, &p, true);
    assert_eq!(queued(&es, 0).len(), 1, "without lw the host still gets it");
}

#[test]
fn hostonly_reaches_only_the_invokers_own_client() {
    let t = table(&[[0.0; 3]; CLIENTS], [0.0; 3]);
    let active = [true; CLIENTS];
    let mut es = ready_state();
    let mut msgs = MsgQueues::new(CLIENTS);
    // Edict 1 is slot 0.
    let p = play(FEV_GLOBAL | FEV_HOSTONLY, Some(1), EVENT, 0.0);
    events::playback(&mut es, &aud(&t, &active, None), &mut msgs, &p, true);
    assert_eq!(queued(&es, 0).len(), 1);
    assert!(queued(&es, 1).is_empty());
    assert!(queued(&es, 2).is_empty());
}

#[test]
fn reliable_goes_on_the_reliable_stream_and_not_the_queue() {
    let t = table(&[[0.0; 3]; CLIENTS], [0.0; 3]);
    let active = [true; CLIENTS];
    let mut es = ready_state();
    let mut msgs = MsgQueues::new(CLIENTS);
    let p = play(FEV_GLOBAL | FEV_RELIABLE, Some(SOURCE as u16), EVENT, 0.25);
    events::playback(&mut es, &aud(&t, &active, None), &mut msgs, &p, true);

    for slot in 0..CLIENTS {
        assert_eq!(
            msgs.one(slot).first(),
            Some(&SVC_EVENT_RELIABLE),
            "slot {slot}"
        );
        assert!(queued(&es, slot).is_empty(), "slot {slot}: not queued");
        assert!(
            msgs.unreliable(slot).is_some_and(<[u8]>::is_empty),
            "slot {slot}: not a datagram"
        );
    }
}

#[test]
fn a_full_queue_keeps_the_first_sixty_four_in_order() {
    let t = table(&[[0.0; 3]; CLIENTS], [0.0; 3]);
    let active = [true; CLIENTS];
    let mut es = ready_state();
    let mut msgs = MsgQueues::new(CLIENTS);
    for i in 0..=MAX_EVENT_QUEUE {
        let p = play(FEV_GLOBAL, None, EVENT, i as f32);
        events::playback(&mut es, &aud(&t, &active, None), &mut msgs, &p, true);
    }
    let times: Vec<usize> = queued(&es, 0)
        .iter()
        .map(|e| e.fire_time as usize)
        .collect();
    assert_eq!(times, (0..MAX_EVENT_QUEUE).collect::<Vec<_>>());
}

#[test]
fn update_replaces_the_queued_event_from_the_same_entity_only() {
    let t = table(&[[0.0; 3]; CLIENTS], [0.0; 3]);
    let active = [true; CLIENTS];
    let mut es = ready_state();
    let mut msgs = MsgQueues::new(CLIENTS);
    let first = play(FEV_GLOBAL, Some(SOURCE as u16), 2, 0.1);
    events::playback(&mut es, &aud(&t, &active, None), &mut msgs, &first, true);

    let mut again = play(FEV_GLOBAL | FEV_UPDATE, Some(SOURCE as u16), 2, 0.5);
    again.args.fparam1 = 3.0;
    events::playback(&mut es, &aud(&t, &active, None), &mut msgs, &again, true);
    let q = queued(&es, 0);
    assert_eq!(q.len(), 1, "replaced, not appended");
    assert_eq!(q[0].fire_time, 0.5);
    assert_eq!(q[0].args.fparam1, 3.0);

    // From no entity there is nothing to match, so the event is appended.
    let other = play(FEV_GLOBAL | FEV_UPDATE, None, 2, 0.9);
    events::playback(&mut es, &aud(&t, &active, None), &mut msgs, &other, true);
    assert_eq!(queued(&es, 0).len(), 2);
}

#[test]
fn an_unprecached_index_or_a_client_only_event_plays_nothing() {
    let t = table(&[[0.0; 3]; CLIENTS], [0.0; 3]);
    let active = [true; CLIENTS];
    let mut es = ready_state();
    let mut msgs = MsgQueues::new(CLIENTS);
    let a = aud(&t, &active, None);
    events::playback(
        &mut es,
        &a,
        &mut msgs,
        &play(FEV_GLOBAL, None, EVENT, 0.0),
        false,
    );
    events::playback(
        &mut es,
        &a,
        &mut msgs,
        &play(FEV_GLOBAL | FEV_CLIENT, None, EVENT, 0.0),
        true,
    );
    events::playback(
        &mut es,
        &a,
        &mut msgs,
        &play(FEV_GLOBAL, None, 0, 0.0),
        true,
    );
    for slot in 0..CLIENTS {
        assert!(queued(&es, slot).is_empty(), "slot {slot}");
    }
}
