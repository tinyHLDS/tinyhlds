use std::path::PathBuf;
use std::sync::Arc;

use gs_bsp::Bsp;
use gs_studio::testmodel::{HitboxSpec, ModelBuilder};
use gs_studio::SeqDesc;

use super::*;
use crate::cvars::Cvars;
use crate::edict::{EdictTable, FL_CLIENT};
use crate::studio_trace::{trace_pose, trace_studio};
use crate::unlag::{LagCvars, LagInput, ScreenClock, SentFrames, Unlag};

const AIM: i32 = 0;
const RELOAD: i32 = 1;
const RUN: i32 = 4;

/// A model with a looping sequence 0 whose frames move the only bone along X, and six more of
/// 11 frames at 10 a second. The gaits from 3 on go 100 units in a round.
fn model(bone: &'static str) -> Model {
    let mut b = ModelBuilder::new().bone(bone, None).hitbox(HitboxSpec {
        bone: 0,
        group: 1,
        bbmin: [-1.0; 3],
        bbmax: [1.0; 3],
    });
    for i in 0..7 {
        b = b.sequence(SeqDesc {
            numframes: 11,
            numblends: 1,
            fps: 10.0,
            flags: if i == RELOAD { 0 } else { LOOPING },
            linearmovement: [if i >= 3 { 100.0 } else { 0.0 }, 0.0, 0.0],
            bbmin: [-20.0; 3],
            bbmax: [20.0; 3],
            ..SeqDesc::default()
        });
    }
    let track: Vec<i16> = (0..11).map(|i| i * 10).collect();
    Model::parse(&b.x_track(&track).build()).expect("testmodel parses")
}

fn state(sequence: i32, gaitsequence: i32) -> EntityState {
    EntityState {
        number: 2,
        modelindex: 1,
        health: 100,
        sequence,
        gaitsequence,
        framerate: 1.0,
        animtime: 1.0,
        ..EntityState::default()
    }
}

fn close(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-3, "{a} is not {b}");
}

/// The frame of `figure` in frames of a sequence of 11.
fn frame(figure: &Figure) -> f32 {
    figure.frame * 10.0 / 256.0
}

/// The frame runs on from the packet's: a loop starts over, another sequence stops at its end.
#[test]
fn the_frame_runs_on_from_the_packet() {
    let m = model("root");
    let mut figure = Figure::default();
    let mut draw = |sequence, packet: f32, time| {
        let state = EntityState {
            frame: packet,
            ..state(sequence, 0)
        };
        assert!(figure.draw(&m, &state, [0.0; 3], [0.0; 3], time, 0.01, true));
        frame(&figure)
    };
    close(draw(AIM, 128.9, 1.0), 5.0);
    close(draw(AIM, 128.0, 1.25), 7.5);
    close(draw(AIM, 128.0, 1.75), 2.5);
    close(draw(AIM, 128.0, 0.5), 5.0);
    close(draw(RELOAD, 128.0, 9.0), 9.999);
    assert!(!figure.draw(&m, &state(99, 0), [0.0; 3], [0.0; 3], 1.0, 0.01, true));
}

/// The gait goes with the distance: backwards when the player faces the other way, and a jump
/// starts its own at the first frame.
#[test]
fn the_legs_go_with_the_distance() {
    let m = model("root");
    let mut figure = Figure::default();
    let mut step = |x: f32, yaw, gait| {
        figure.draw(
            &m,
            &state(AIM, gait),
            [x, 0.0, 0.0],
            [0.0, yaw, 0.0],
            1.0,
            0.1,
            false,
        );
        (figure.gaitframe, figure.gaityaw, figure.yaw)
    };
    let (gaitframe, gaityaw, yaw) = step(20.0, 0.0, RUN);
    close(gaitframe, 2.2);
    close(gaityaw, 0.0);
    close(yaw, 128.0);
    let (gaitframe, _, yaw) = step(40.0, 0.0, GAIT_WALK);
    close(gaitframe, 4.4);
    close(yaw, 128.0 - WALK_YAW);
    let (gaitframe, gaityaw, yaw) = step(60.0, 180.0, RUN);
    close(gaitframe, 2.2);
    close(gaityaw.abs(), 180.0);
    close(yaw, 128.0);
    let (gaitframe, ..) = step(80.0, 0.0, GAIT_JUMP);
    close(gaitframe, 0.0);
}

/// A player that stands turns its legs after a while, as the client's StudioEstimateGait does.
#[test]
fn standing_legs_follow_a_far_turn() {
    let mut figure = Figure::default();
    for _ in 0..100 {
        figure.estimate_gait([0.0; 3], 4.0, 0.01);
    }
    close(figure.gaityaw, 0.0);
    for _ in 0..200 {
        figure.estimate_gait([0.0; 3], 100.0, 0.01);
    }
    assert!((90.0..=100.0).contains(&figure.gaityaw), "{figure:?}");
}

/// A new sequence comes in over 0.2 s, from the frame the old one was drawn at.
#[test]
fn a_new_sequence_blends_in() {
    let m = model("Bip01 Spine");
    let mut figure = Figure::default();
    let mut draw = |sequence, packet, time, fresh| {
        let state = EntityState {
            frame: packet,
            ..state(sequence, 0)
        };
        figure.draw(&m, &state, [0.0; 3], [0.0; 3], time, 0.01, fresh);
        let mut bones = Vec::new();
        m.bone_transforms_into(&figure.pose([0.0; 3]), &mut bones)
            .expect("posed");
        (figure.last, bones[0][0][3])
    };
    assert_eq!(draw(AIM, 128.0, 1.0, true).0, None);
    // Sequence 1 keeps the bone at 0; the frame 5 of sequence 0 has it at 50.
    for (time, weight) in [(1.01, 1.0), (1.11, 0.5), (1.16, 0.25)] {
        let (last, x) = draw(RELOAD, 0.0, time, false);
        let last = last.expect("two sequences blend");
        assert_eq!(last.sequence, AIM);
        close(last.weight, weight);
        close(x, 50.0 * weight);
    }
    assert_eq!(draw(RELOAD, 0.0, 1.22, false), (None, 0.0));
    assert_eq!(draw(AIM, 0.0, 1.01, true).0, None, "a player just come up");
}

/// A sent-frame ring: (sequence, senttime, entities).
struct Frames(Vec<(u32, f64, Vec<EntityState>)>);

impl SentFrames for Frames {
    fn frame(&self, seq: u32) -> SentFrame<'_> {
        let frame = self.0.iter().find(|f| f.0 == seq);
        SentFrame {
            senttime: frame.map_or(0.0, |f| f.1),
            ping_time: -1.0,
            entities: frame.map_or(&[], |f| &f.2),
        }
    }
}

fn lag<'a>(frames: &'a Frames, acked: u32, realtime: f64, latency: f32) -> LagInput<'a> {
    LagInput {
        slot: 0,
        lw: true,
        lc: true,
        active: true,
        latency,
        next_messageinterval: 0.0,
        lerp_msec: 0,
        outgoing_sequence: frames.0.last().map_or(0, |f| f.0) + 1,
        slots_active: [true, true].into_iter().collect(),
        frames,
        cvars: LagCvars::default(),
        realtime,
        time: realtime,
        acked,
    }
}

fn testroom() -> Bsp {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/maps/testroom.bsp"
    );
    Bsp::parse(&std::fs::read(path).expect("testroom.bsp")).expect("parses")
}

/// A shooter in slot 0 and its target, edict 2.
fn table(model: Arc<Model>) -> EdictTable {
    let mut t = EdictTable::new(2, 8);
    t.studio.set_model(1, model);
    t.studio.pictures.on = true;
    for ent in &mut t.edicts[1..=2] {
        ent.free = false;
        ent.v.flags = FL_CLIENT;
        ent.v.modelindex = 1;
        ent.v.framerate = 1.0;
    }
    t
}

/// A shot finds the target in the sequence that the shooter saw, and everything is as before
/// when the command ends. With the setting off the target has its present sequence.
#[test]
fn a_command_sees_the_target_as_drawn() {
    let bsp = testroom();
    let m = Arc::new(model("root"));
    let mut t = table(m.clone());
    let mut cvars = Cvars::new();
    let old = state(RELOAD, RUN);
    let new = EntityState {
        animtime: 1.2,
        ..state(AIM, RUN)
    };
    let frames = Frames(vec![(10, 1.0, vec![old]), (11, 1.2, vec![new])]);
    t.edicts[2].v.sequence = AIM;
    let sequence = |t: &EdictTable| {
        let pose = trace_pose(&t.studio, 2, &t.edicts[2], &m).expect("posed");
        (pose.sequence, pose.drawn.is_some())
    };
    let mut unlag = Unlag::default();
    let cl = lag(&frames, 10, 1.25, 0.2);
    unlag.setup_move(&cl, &mut t, &mut cvars, &bsp);
    assert_eq!(sequence(&t), (RELOAD, true));
    unlag.restore_move(&cl, &mut t, &bsp);
    assert_eq!(sequence(&t), (AIM, true));

    // A latency over sv_maxunlag: the entities of the time that the targets are moved back to.
    let mut cl = lag(&frames, 10, 1.25, 0.2);
    cl.cvars.maxunlag = 0.01;
    unlag.setup_move(&cl, &mut t, &mut cvars, &bsp);
    assert_eq!(sequence(&t), (AIM, true));
    unlag.restore_move(&cl, &mut t, &bsp);

    t.studio.pictures.on = false;
    let cl = lag(&frames, 10, 1.25, 0.2);
    unlag.setup_move(&cl, &mut t, &mut cvars, &bsp);
    assert_eq!(sequence(&t), (AIM, false));
    unlag.restore_move(&cl, &mut t, &bsp);
}

/// Two commands that saw the same picture do not move the legs twice, and a new client starts
/// a picture of its own.
#[test]
fn one_picture_moves_the_legs_once() {
    let mut t = table(Arc::new(model("root")));
    let show = |t: &mut EdictTable, time, x| {
        let latest = [EntityState {
            origin: [x, 0.0, 0.0],
            ..state(AIM, RUN)
        }];
        let frame = SentFrame {
            senttime: time,
            ping_time: -1.0,
            entities: &latest,
        };
        t.studio.show(&View {
            viewer: 0,
            time,
            placed: [false, true].into_iter().collect(),
            older: frame,
            newer: frame,
            frac: 0.0,
            latest: &latest,
        });
        let pose = t.studio.shown_pose(2, [0.0; 3]).expect("drawn");
        pose.drawn.expect("as a client draws it").gaitframe
    };
    close(show(&mut t, 5.0, 20.0), 2.2);
    close(show(&mut t, 5.0, 20.0), 2.2);
    close(show(&mut t, 4.99, 20.0), 2.2);
    close(show(&mut t, 5.1, 40.0), 4.4);
    t.studio.forget_picture(0);
    close(show(&mut t, 5.1, 20.0), 2.2);
}

/// The hulls of the cache are not those of another gait frame.
#[test]
fn the_cache_knows_the_legs() {
    let mut t = table(Arc::new(model("root")));
    let hit = |t: &EdictTable, x: f32| {
        let (start, end) = ([x, 0.0, 50.0], [x, 0.0, -50.0]);
        let trace = trace_studio(t, 2, start, end, [0.0; 3], [0.0; 3]).expect("hulls");
        trace.fraction < 1.0
    };
    assert!(hit(&t, 0.0) && !hit(&t, 50.0));
    let record = PlayerBlend {
        gaitframe: 5.0,
        ..PlayerBlend::default()
    };
    t.studio.set_blend(2, record);
    assert!(!hit(&t, 0.0) && hit(&t, 50.0));
}

/// A `gign.mdl` or another player model of `TINYHLDS_PLAYER_MODELS`.
fn player_model() -> Option<Arc<Model>> {
    let dir = PathBuf::from(std::env::var_os("TINYHLDS_PLAYER_MODELS")?);
    let bytes = std::fs::read(dir.join("player.mdl")).ok()?;
    Model::parse(&bytes).ok().map(Arc::new)
}

/// The target of `a_simulated_client` at `time`: it runs in turns, looks around, and shoots or
/// reloads now and then.
fn target(m: &Model, time: f64) -> EntityState {
    let leg = (time / 0.7) as i32;
    let into = time - f64::from(leg) * 0.7;
    let (mut origin, mut gaitsequence) = ([0.0f64; 3], RUN);
    for i in 0..=leg {
        let way = f64::from((i * 97) % 360).to_radians();
        let run = if i == leg { into } else { 0.7 };
        if i % 5 == 4 {
            gaitsequence = if i == leg { 1 } else { RUN };
            continue;
        }
        origin[0] += 220.0 * run * way.cos();
        origin[1] += 220.0 * run * way.sin();
    }
    let round = time % 4.0;
    let label = match round {
        r if r < 1.0 => "ref_reload_ak47",
        r if r < 3.0 => "ref_aim_ak47",
        _ => "ref_shoot_ak47",
    };
    let began = match round {
        r if r < 1.0 => r,
        r if r < 3.0 => r - 1.0,
        r => (r - 3.0) % 0.1,
    };
    let at = m.sequences().iter().position(|s| s.is_labelled(label));
    let sequence = at.expect("the sequence of a player");
    let seq = &m.sequences()[sequence];
    let top = f64::from(seq.numframes - 1);
    let mut frame = began * f64::from(seq.fps) * 256.0 / top;
    if seq.flags & LOOPING != 0 {
        frame %= 256.0;
    }
    EntityState {
        origin: origin.map(|v| v as f32),
        angles: [
            (8.0 * (time * 1.3).sin()) as f32,
            (120.0 * (time * 0.9).sin()) as f32,
            0.0,
        ],
        frame: frame.min(255.0) as f32,
        animtime: time as f32,
        ..state(sequence as i32, gaitsequence)
    }
}

/// The mean and the largest distance between the bones of two poses.
fn apart(m: &Model, a: &Pose, b: &Pose) -> (f64, f64) {
    let bones = |pose: &Pose| {
        let mut out = Vec::new();
        m.bone_transforms_into(pose, &mut out).expect("posed");
        out
    };
    let (a, b) = (bones(a), bones(b));
    let far = a.iter().zip(&b).map(|(a, b)| {
        let d = (0..3).map(|r| f64::from(a[r][3]) - f64::from(b[r][3]));
        d.map(|d| d * d).sum::<f64>().sqrt()
    });
    let far: Vec<f64> = far.collect();
    (
        far.iter().sum::<f64>() / far.len() as f64,
        far.iter().copied().fold(0.0, f64::max),
    )
}

/// What `simulate` measured of the shots with the setting off and on.
#[derive(Debug, Default)]
struct Measured {
    shots: [usize; 2],
    /// The sums of the distances between the bones and between the places, and the shots with a
    /// bone over 4 units off.
    bones: [f64; 2],
    places: [f64; 2],
    far: [usize; 2],
}

impl Measured {
    fn mean(&self, sums: [f64; 2]) -> [f64; 2] {
        std::array::from_fn(|i| sums[i] / self.shots[i] as f64)
    }
}

/// A client with a picture every `frame` seconds and 30 updates a second, 25 ms away each way, draws a
/// target and shoots in each frame. It sends `batch` commands in a packet, and the updates come
/// up to `jitter` seconds late. The place and the pose that the server gives each shot are
/// compared with those on the screen.
fn simulate(m: &Arc<Model>, frame: f64, batch: usize, jitter: f64) -> Measured {
    const TICK: f64 = 0.01;
    const WAY: f64 = 0.025;
    const UPDATE: f64 = 0.03;
    const INTERP: f64 = 0.05;
    // A command has whole milliseconds.
    let msec = (frame * 1000.0 + 1e-6).floor() / 1000.0;
    let bsp = testroom();
    let mut t = table(m.clone());
    let mut cvars = Cvars::new();
    let mut unlag = Unlag::default();
    let mut clock = ScreenClock::default();
    let (mut screen, mut game) = (Figure::default(), Figure::default());
    let mut frames = Frames(Vec::new());
    let mut commands = Vec::new();
    let mut out = Measured::default();
    let mut seen = 1.1;
    for tick in 100..3100 {
        let now = f64::from(tick) * TICK;
        // The game runs the target, and the server sends it.
        let present = target(m, now);
        let (origin, angles) = (present.origin, present.angles);
        game.draw(m, &present, origin, angles, now, TICK, false);
        if tick % 3 == 0 {
            frames.0.push((tick as u32 / 3, now, vec![present]));
            let old = frames.0.len().saturating_sub(64);
            frames.0.drain(..old);
        }

        // The client draws its next picture, and its command arrives now.
        while seen + frame + 2.0 * WAY <= now {
            seen += frame;
            let late = |seq: u32| f64::from(seq * 7 % 10) / 10.0 * jitter;
            let mut newest_first = frames.0.iter().rev();
            let latest = newest_first.find(|f| f.1 + late(f.0) <= seen);
            let older = newest_first.find(|f| f.1 <= seen - INTERP);
            let (Some(latest), Some(older)) = (latest, older) else {
                continue;
            };
            let newer = frames.0.iter().find(|f| f.0 == older.0 + 1);
            let (a, b) = (&older.2[0], &newer.expect("a later update").2[0]);
            let frac = ((seen - INTERP - older.1) / UPDATE) as f32;
            let place = between(a.origin, b.origin, frac);
            let angles = turned(a.angles, b.angles, frac);
            screen.draw(m, &latest.2[0], place, angles, seen, frame, false);
            commands.push((screen, place));
            if commands.len() < batch {
                continue;
            }

            // The packet arrives.
            let v = &mut t.edicts[2].v;
            v.origin = present.origin;
            v.angles = present.angles;
            v.sequence = present.sequence;
            v.frame = present.frame;
            let record = PlayerBlend {
                yaw: game.yaw,
                pitch: game.pitch,
                gaitsequence: present.gaitsequence,
                gaityaw: game.gaityaw,
                gaitframe: game.gaitframe,
            };
            t.studio.set_blend(2, record);
            let first = LagInput {
                next_messageinterval: UPDATE,
                lerp_msec: (INTERP * 1000.0) as i16,
                ..lag(&frames, latest.0, now, (now - latest.1 - UPDATE) as f32)
            };
            clock.packet(&first, msec * batch as f64);
            for (drawn, place) in commands.drain(..) {
                let latency = clock.command(&first, msec);
                for (i, cl) in [first, LagInput { latency, ..first }].iter().enumerate() {
                    t.studio.pictures.on = i == 1;
                    unlag.setup_move(cl, &mut t, &mut cvars, &bsp);
                    let mut pose = trace_pose(&t.studio, 2, &t.edicts[2], m).expect("posed");
                    unlag.restore_move(cl, &mut t, &bsp);
                    let off: [f32; 3] = std::array::from_fn(|k| place[k] - pose.origin[k]);
                    pose.origin = place;
                    let (mean, most) = apart(m, &pose, &drawn.pose(place));
                    if tick >= 200 {
                        out.shots[i] += 1;
                        out.bones[i] += mean;
                        out.places[i] += f64::from(off.iter().map(|d| d * d).sum::<f32>()).sqrt();
                        out.far[i] += usize::from(most > 4.0);
                    }
                }
            }
        }
    }
    out
}

/// With the setting on, the shots of a simulated client meet the target that was on its screen.
#[test]
fn a_simulated_client_hits_what_it_sees() {
    let Some(m) = player_model() else {
        eprintln!("skipping: TINYHLDS_PLAYER_MODELS has no player.mdl");
        return;
    };
    for (frame, batch, jitter) in [
        (0.009, 1, 0.0),
        (0.009, 1, 0.008),
        (0.009, 3, 0.0),
        (0.009, 3, 0.008),
        (1.0 / 144.0, 1, 0.0),
        (1.0 / 144.0, 5, 0.008),
    ] {
        let got = simulate(&m, frame, batch, jitter);
        let (bones, places) = (got.mean(got.bones), got.mean(got.places));
        eprintln!(
            "{frame:.4} s a picture, {batch} a packet, {jitter} s: bones {:.2} -> {:.2}, place {:.2} -> {:.2}, far {:?} of {:?}",
            bones[0], bones[1], places[0], places[1], got.far, got.shots
        );
        assert!(bones[1] < bones[0] / 3.0);
        assert!(places[1] < places[0] / 3.0);
    }
}
