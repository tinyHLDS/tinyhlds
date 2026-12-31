//! Who hears a multicast or a sound: PVS and PAS sets read straight from the BSP,
//! reliable against unreliable, the static and stop channels, the source exclusion,
//! and the datagram fill check. The perf test at the bottom is ignored by default.
//!
//!     TINYHLDS_DE_DUST2=<path>/maps/de_dust2.bsp \
//!         cargo test --release -p gs-engine --test multicast_routing -- --ignored --nocapture

use std::time::Instant;

use gs_bsp::{point_leafnum, Bsp};
use gs_engine::edict::EdictTable;
use gs_engine::messages::{MsgQueues, DATAGRAM_CAP};
use gs_engine::multicast::{multicast, Audience, Call, Reach};
use gs_engine::sound::{pf_sound, start_sound, PfSound, Sound, CHAN_STATIC, SND_FL_STOP};
use gs_hooks::surface::MsgDest;

/// Player slots in the routing tests; slot `i` is edict `i + 1`.
const CLIENTS: usize = 3;
/// The edict that emits the sound, past the player slots.
const SOURCE: usize = 10;
/// A message kind below the user range; the svc byte the framing writes first.
const KIND: u8 = 7;
const SAMPLE: &str = "ambience/x.wav";

fn lookup(name: &str) -> u16 {
    if name == SAMPLE {
        1
    } else {
        0
    }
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

/// An origin O with a client B that O's PVS sees and a client C that O's PAS does not.
fn find_split(bsp: &Bsp, pts: &[([f32; 3], usize)]) -> Option<([f32; 3], [f32; 3], [f32; 3])> {
    for &(o, a) in pts.iter().filter(|p| p.1 != 0) {
        let Ok(pvs) = bsp.leaf_pvs(a) else { continue };
        let Ok(pas) = bsp.leaf_pas(a) else { continue };
        let seen = pts.iter().find(|p| p.1 != 0 && in_row(&pvs, p.1));
        let unseen = pts.iter().find(|p| p.1 != 0 && !in_row(pas, p.1));
        if let (Some(b), Some(c)) = (seen, unseen) {
            return Some((o, b.0, c.0));
        }
    }
    None
}

/// The first testdata map with a PVS/PAS split, with the three positions.
fn split_map() -> (Bsp, [f32; 3], [f32; 3], [f32; 3]) {
    for name in ["testroom", "wedge", "laddertest", "watertest"] {
        let bsp = load(name);
        let pts = grid(&bsp);
        if let Some((o, b, c)) = find_split(&bsp, &pts) {
            return (bsp, o, b, c);
        }
    }
    panic!("no testdata map has a PVS/PAS split on the grid");
}

/// Player slots at `origins`, all active, and the source edict at `source`.
fn table(origins: &[[f32; 3]], source: [f32; 3], clients: usize) -> EdictTable {
    let mut t = EdictTable::new(clients, 64);
    for (i, o) in origins.iter().enumerate() {
        t.edicts[i + 1].v.origin = *o;
    }
    t.edicts[SOURCE].v.origin = source;
    t
}

fn drain(q: &mut MsgQueues, slot: usize) -> Vec<u8> {
    let bytes = q.unreliable(slot).unwrap_or_default().to_vec();
    q.clear_unreliable(slot);
    bytes
}

#[test]
fn pvs_reaches_its_set_unreliably_and_nobody_else() {
    let (bsp, o, b, c) = split_map();
    let t = table(&[b, c], o, CLIENTS);
    let active = [true; CLIENTS];
    let aud = Audience {
        edicts: &t,
        active: &active,
        world: Some(&bsp),
    };
    let mut q = MsgQueues::new(CLIENTS);
    q.write(&[], &aud, MsgDest::Pvs(o), KIND, &[1, 2, 3]);

    assert_eq!(
        drain(&mut q, 0),
        [KIND, 1, 2, 3],
        "in the PVS: unreliable datagram"
    );
    assert!(drain(&mut q, 1).is_empty(), "outside the PAS: nothing");
    assert!(
        q.one(0).is_empty(),
        "a Pvs message never touches the reliable stream"
    );
}

#[test]
fn pvs_reliable_reaches_its_set_on_the_reliable_stream() {
    let (bsp, o, b, c) = split_map();
    let t = table(&[b, c], o, CLIENTS);
    let active = [true; CLIENTS];
    let aud = Audience {
        edicts: &t,
        active: &active,
        world: Some(&bsp),
    };
    let mut q = MsgQueues::new(CLIENTS);
    q.write(&[], &aud, MsgDest::PvsReliable(o), KIND, &[1, 2, 3]);

    assert_eq!(q.one(0), [KIND, 1, 2, 3]);
    assert!(q.one(1).is_empty());
    assert!(drain(&mut q, 0).is_empty(), "reliable: not on the datagram");
}

#[test]
fn pas_reaches_the_audible_set_unreliably() {
    let (bsp, o, b, c) = split_map();
    let t = table(&[b, c], o, CLIENTS);
    let active = [true; CLIENTS];
    let aud = Audience {
        edicts: &t,
        active: &active,
        world: Some(&bsp),
    };
    let mut q = MsgQueues::new(CLIENTS);
    q.write(&[], &aud, MsgDest::Pas(o), KIND, &[1, 2, 3]);

    assert_eq!(drain(&mut q, 0), [KIND, 1, 2, 3]);
    assert!(drain(&mut q, 1).is_empty());
}

#[test]
fn a_static_or_stop_sound_reaches_every_active_client_reliably() {
    let (bsp, o, b, c) = split_map();
    // Slot 2 is an edict with no client, so it is inactive.
    let t = table(&[b, c, o], o, CLIENTS);
    let active = [true, true, false];
    let aud = Audience {
        edicts: &t,
        active: &active,
        world: Some(&bsp),
    };
    for (channel, flags) in [(CHAN_STATIC, 0_i32), (1, SND_FL_STOP as i32)] {
        let mut q = MsgQueues::new(CLIENTS);
        let p = PfSound {
            entity: SOURCE,
            channel,
            sample: SAMPLE,
            volume: 1.0,
            attenuation: 1.0,
            flags,
            pitch: 100,
        };
        pf_sound(&mut q, &aud, lookup, &p, |_| {});

        // Both active clients get svc_sound (6) on the reliable stream, the one outside
        // the PAS included. The inactive slot gets nothing.
        assert_eq!(
            q.one(0).first(),
            Some(&6),
            "channel {channel} flags {flags}"
        );
        assert_eq!(
            q.one(1).first(),
            Some(&6),
            "channel {channel} flags {flags}"
        );
        assert!(q.one(2).is_empty());
        assert!(drain(&mut q, 0).is_empty());
        assert!(drain(&mut q, 1).is_empty());
    }
}

#[test]
fn another_channel_goes_by_pas_unreliably() {
    let (bsp, o, b, c) = split_map();
    let t = table(&[b, c], o, CLIENTS);
    let active = [true; CLIENTS];
    let aud = Audience {
        edicts: &t,
        active: &active,
        world: Some(&bsp),
    };
    let mut q = MsgQueues::new(CLIENTS);
    let p = PfSound {
        entity: SOURCE,
        channel: 1,
        sample: SAMPLE,
        volume: 1.0,
        attenuation: 1.0,
        flags: 0,
        pitch: 100,
    };
    pf_sound(&mut q, &aud, lookup, &p, |_| {});

    assert_eq!(
        drain(&mut q, 0).first(),
        Some(&6),
        "in the PAS: unreliable svc_sound"
    );
    assert!(q.one(0).is_empty());
    assert!(drain(&mut q, 1).is_empty(), "outside the PAS: nothing");
    assert!(q.one(1).is_empty());
}

#[test]
fn one_recipient_excludes_the_source_client() {
    let (bsp, o, b, c) = split_map();
    // Slot 0 is the source edict, placed at the origin, so it is in its own PAS.
    let t = table(&[o, b, c], o, CLIENTS);
    let active = [true; CLIENTS];
    let aud = Audience {
        edicts: &t,
        active: &active,
        world: Some(&bsp),
    };
    let sound = Sound {
        ent: 1,
        channel: 1,
        sample: SAMPLE,
        volume: 255,
        attenuation: 1.0,
        flags: 0,
        pitch: 100,
        origin: [0.0; 3],
    };

    // Control: without the one-recipient flag the source client hears its own sound.
    let mut control = MsgQueues::new(CLIENTS);
    start_sound(&mut control, &aud, lookup, &sound, false);
    assert_eq!(
        drain(&mut control, 0).first(),
        Some(&6),
        "control: source hears it"
    );

    let mut q = MsgQueues::new(CLIENTS);
    start_sound(&mut q, &aud, lookup, &sound, true);
    assert!(
        drain(&mut q, 0).is_empty(),
        "MSG_ONE leaves out the source client"
    );
    assert_eq!(
        drain(&mut q, 1).first(),
        Some(&6),
        "the others still hear it"
    );
}

#[test]
fn a_datagram_that_exactly_fills_the_buffer_is_skipped() {
    let bsp = load("testroom");
    let t = table(&[], [0.0; 3], CLIENTS);
    let active = [true; CLIENTS];
    let aud = Audience {
        edicts: &t,
        active: &active,
        world: Some(&bsp),
    };
    let call = Call {
        source: None,
        origin: [0.0; 3],
        reach: Reach::All,
        one: false,
        reliable: false,
    };

    // `cursize + len <= maxsize`: a message that fills the buffer exactly is written, one
    // byte more is not.
    let full = vec![0u8; DATAGRAM_CAP + 1];
    let mut q = MsgQueues::new(CLIENTS);
    multicast(&mut q, &aud, call, &[&full]);
    assert!(drain(&mut q, 0).is_empty(), "one byte too many");

    let almost = vec![0u8; DATAGRAM_CAP];
    multicast(&mut q, &aud, call, &[&almost]);
    assert_eq!(drain(&mut q, 0).len(), DATAGRAM_CAP);
}

/// SV_ValidClientMulticast.
#[test]
fn a_proxy_hears_a_multicast_wherever_it_is() {
    let (bsp, o, _, c) = split_map();
    let t = table(&[c, c], o, CLIENTS);
    let aud = Audience {
        edicts: &t,
        active: &[true; CLIENTS],
        world: Some(&bsp),
    };
    let mut q = MsgQueues::new(CLIENTS);
    q.set_proxy(1, true);
    q.write(&[], &aud, MsgDest::Pvs(o), KIND, &[1]);
    assert!(drain(&mut q, 0).is_empty());
    assert_eq!(drain(&mut q, 1), [KIND, 1]);
}

/// With `-maxplayers 1` the one player hears everything, and no sound is reliable.
/// Host_IsSinglePlayerGame, asked.
#[test]
fn the_only_slot_of_a_server_hears_a_multicast_wherever_it_is() {
    let (bsp, o, _, c) = split_map();
    let t = table(&[c], o, 1);
    let aud = Audience {
        edicts: &t,
        active: &[true],
        world: Some(&bsp),
    };
    let mut q = MsgQueues::new(1);
    q.write(&[], &aud, MsgDest::Pvs(o), KIND, &[1]);
    assert_eq!(drain(&mut q, 0), [KIND, 1]);

    let sound = Sound {
        ent: SOURCE,
        channel: CHAN_STATIC,
        sample: SAMPLE,
        volume: 255,
        attenuation: 0.8,
        flags: 0,
        pitch: 100,
        origin: [0.0; 3],
    };
    start_sound(&mut q, &aud, lookup, &sound, false);
    assert!(q.one(0).is_empty());
    assert!(!drain(&mut q, 0).is_empty());
}

#[test]
fn a_client_in_leaf_zero_hears_no_pvs_message() {
    // Leaf 0 is solid, outside every leaf's row. Find a grid point in it.
    let bsp = load("testroom");
    let pts = grid(&bsp);
    let Some(&(solid, _)) = pts.iter().find(|p| p.1 == 0) else {
        panic!("testroom has no solid grid point to test leaf 0 with");
    };
    let open = pts.iter().find(|p| p.1 != 0).expect("an open point").0;
    let t = table(&[solid], open, CLIENTS);
    let active = [true, false, false];
    let aud = Audience {
        edicts: &t,
        active: &active,
        world: Some(&bsp),
    };
    let mut q = MsgQueues::new(CLIENTS);
    q.write(&[], &aud, MsgDest::Pvs(open), KIND, &[1, 2, 3]);
    assert!(
        drain(&mut q, 0).is_empty(),
        "leaf 0 has no bit, so nothing is sent"
    );
}

#[test]
fn a_pvs_message_from_leaf_zero_reaches_the_row_that_leaf_zero_carries() {
    // SV_ValidClientMulticast reads CM_LeafPVS, the row CM_CalcPAS decompressed for leaf 0, not the
    // all-visible row Mod_LeafPVS gives leaf 0. Give leaf 0 the visibility row of an open leaf A,
    // and send from a solid point.
    let (name, mut bytes, solid, a, b, c) = ["testroom", "wedge", "laddertest", "watertest"]
        .into_iter()
        .find_map(|name| {
            let path = format!(
                "{}/../../testdata/maps/{name}.bsp",
                env!("CARGO_MANIFEST_DIR")
            );
            let bytes = std::fs::read(&path).expect("testdata map");
            let bsp = Bsp::parse(&bytes).expect("map parses");
            let pts = grid(&bsp);
            let &(solid, _) = pts.iter().find(|p| p.1 == 0)?;
            let (o, b, c) = find_split(&bsp, &pts)?;
            let a = point_leafnum(&bsp, o).expect("leaf of the split origin");
            Some((name, bytes, solid, a, b, c))
        })
        .expect("a testdata map with a solid grid point and a PVS/PAS split");
    // The leaf lump is lump 10 (header entry at 4 + 8 * 10); 28-byte records with
    // visofs at byte 4.
    let leaves = u32::from_le_bytes(bytes[84..88].try_into().expect("4 bytes")) as usize;
    let visofs = |leaf: usize| leaves + 28 * leaf + 4;
    let a_ofs: [u8; 4] = bytes[visofs(a)..visofs(a) + 4].try_into().expect("4 bytes");
    bytes[visofs(0)..visofs(0) + 4].copy_from_slice(&a_ofs);
    let bsp = Bsp::parse(&bytes).expect("patched map parses");

    let t = table(&[b, c], solid, CLIENTS);
    let active = [true, true, false];
    let aud = Audience {
        edicts: &t,
        active: &active,
        world: Some(&bsp),
    };
    let mut q = MsgQueues::new(CLIENTS);
    q.write(&[], &aud, MsgDest::Pvs(solid), KIND, &[1, 2, 3]);
    assert_eq!(drain(&mut q, 0), [KIND, 1, 2, 3], "{name}: in leaf A's row");
    assert!(
        drain(&mut q, 1).is_empty(),
        "{name}: outside leaf A's row, so outside leaf 0's"
    );
}

/// Median of `samples`, which is sorted in place.
fn median(samples: &mut [f64]) -> f64 {
    samples.sort_by(|a, b| a.partial_cmp(b).expect("finite"));
    samples[samples.len() / 2]
}

/// Cost of one PAS multicast to 32 clients on de_dust2, and of the per-client leaf
/// lookups inside it, so the limiter can be named from the numbers.
#[test]
#[ignore = "perf: run in release with TINYHLDS_DE_DUST2 set"]
fn multicast_pas_cost_on_de_dust2() {
    let Some(path) = std::env::var_os("TINYHLDS_DE_DUST2") else {
        eprintln!("skipped: TINYHLDS_DE_DUST2 is not set");
        return;
    };
    let bsp = Bsp::parse(&std::fs::read(path).expect("read de_dust2.bsp")).expect("parses");
    let pts = grid(&bsp);
    let open: Vec<_> = pts.iter().filter(|p| p.1 != 0).copied().collect();

    // The origin with the widest PAS: the worst fan-out the map gives.
    let origin = open
        .iter()
        .max_by_key(|(_, leaf)| {
            bsp.leaf_pas(*leaf)
                .map(|r| r.iter().map(|b| b.count_ones()).sum::<u32>())
                .unwrap_or(0)
        })
        .expect("an open grid point")
        .0;

    const N: usize = 32;
    let step = (open.len() / N).max(1);
    let client_at: Vec<[f32; 3]> = open.iter().step_by(step).take(N).map(|p| p.0).collect();
    let t = table(&client_at, origin, N);
    let active = [true; N];
    let aud = Audience {
        edicts: &t,
        active: &active,
        world: Some(&bsp),
    };
    let call = Call {
        source: None,
        origin,
        reach: Reach::Pas,
        one: false,
        reliable: false,
    };
    let body: &[u8] = &[KIND, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

    // 200 calls of 12 bytes fill no client's 4000-byte datagram; the buffers are
    // drained between batches, outside the timer.
    const BATCH: usize = 200;
    let mut q = MsgQueues::new(N);
    let run = |q: &mut MsgQueues| -> f64 {
        let mut samples = Vec::new();
        for _ in 0..6 {
            let t0 = Instant::now();
            for _ in 0..BATCH {
                multicast(q, &aud, call, &[body]);
            }
            samples.push(t0.elapsed().as_nanos() as f64 / BATCH as f64);
            for s in 0..N {
                q.clear_unreliable(s);
            }
        }
        samples.remove(0); // warm-up
        median(&mut samples)
    };
    let total = run(&mut q);

    // The same N leaf lookups a multicast makes, without the rest of the work.
    let mut lookups = Vec::new();
    for _ in 0..6 {
        let t0 = Instant::now();
        for _ in 0..BATCH {
            for p in &client_at {
                std::hint::black_box(point_leafnum(&bsp, *p).unwrap_or(0));
            }
        }
        lookups.push(t0.elapsed().as_nanos() as f64 / BATCH as f64);
    }
    lookups.remove(0);
    let lookup_ns = median(&mut lookups);

    println!("multicast PAS to {N} clients on de_dust2, median of 5: {total:.0} ns per call");
    println!("of which {N} point_leafnum client lookups: {lookup_ns:.0} ns per call");
}
