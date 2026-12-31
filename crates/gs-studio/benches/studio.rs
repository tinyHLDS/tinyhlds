//! The cost of a pose, and hitbox traces per second.
//!
//! `pose/new` builds the hulls of a new pose, as for a player who moved since the last trace;
//! `pose/same_stance` those of a pose that only turned or stands elsewhere.
//!
//! For `hull_trace` each iteration runs one `Hull::trace`: one
//! segment against one hitbox hull, both precomputed outside the timed loop,
//! so the figure is the cost of the trace alone (`Throughput::Elements(1)`).
//! Segments are random, from a fixed xorshift seed, within 64 units of the
//! origin. The hulls are the hitboxes of the first player model under
//! `$TINYHLDS_PLAYER_MODELS` at the zero pose; with the variable unset or
//! missing, the in-memory test model is used so the bench always runs.

#[path = "../tests/common/mod.rs"]
mod common;

use criterion::{black_box, criterion_group, criterion_main, Criterion, Throughput};
use gs_studio::testmodel::tiny_mdl;
use gs_studio::{Hull, Model, Pose, Stance};

/// The model the hulls come from, with a label for the bench name.
fn bench_model() -> (String, Model) {
    if let Some(dir) = common::player_models_dir() {
        if let Some(path) = common::find_mdls(&dir).into_iter().next() {
            let bytes = std::fs::read(&path).expect("read model");
            let model =
                Model::parse(&bytes).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
            let label = path
                .file_stem()
                .map_or_else(|| "model".into(), |s| s.to_string_lossy().into_owned());
            return (label, model);
        }
    }
    eprintln!("bench: TINYHLDS_PLAYER_MODELS unset or has no .mdl, using the in-memory model");
    let model = Model::parse(&tiny_mdl(1, None)).expect("in-memory model");
    ("tiny".into(), model)
}

/// Random segments within 64 units of the origin, from a fixed xorshift seed.
fn segments(count: usize) -> Vec<([f32; 3], [f32; 3])> {
    let mut state: u32 = 0x9E37_79B9;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        f32::from(u16::try_from(state >> 16).unwrap_or(0)) / 65536.0
    };
    let mut point = || {
        let mut p = [0.0f32; 3];
        for v in &mut p {
            *v = -64.0 + 128.0 * next();
        }
        p
    };
    (0..count).map(|_| (point(), point())).collect()
}

fn bench_poses(c: &mut Criterion) {
    let (label, model) = bench_model();
    let sequences = model.num_sequences() as i32;
    let poses: Vec<Pose> = segments(1024)
        .into_iter()
        .enumerate()
        .map(|(i, (origin, v))| Pose {
            frame: (v[0] + 64.0) * 2.0,
            sequence: i as i32 % sequences,
            angles: [0.0, v[1], 0.0],
            origin,
            yaw: (v[1] + 64.0) * 2.0,
            pitch: (v[2] + 64.0) * 2.0,
            gaitsequence: i as i32 % 7,
            gaityaw: Some(v[1]),
            ..common::zero_pose()
        })
        .collect();
    let mut group = c.benchmark_group(format!("pose/{label}"));
    let (mut stance, mut hulls) = (Stance::default(), Vec::new());
    for (name, same) in [("new", false), ("same_stance", true)] {
        group.bench_function(name, |b| {
            let mut i = 0usize;
            b.iter(|| {
                let place = poses[i % poses.len()];
                let pose = Pose {
                    origin: place.origin,
                    angles: place.angles,
                    gaityaw: place.gaityaw,
                    ..poses[if same { 0 } else { i % poses.len() }]
                };
                i = i.wrapping_add(1);
                model.hitboxes_into(black_box(&pose), [0.5; 3], true, &mut stance, &mut hulls)
            });
        });
    }
    group.finish();
}

fn bench_hitbox_traces(c: &mut Criterion) {
    let (label, model) = bench_model();
    let mut hulls: Vec<Hull> = Vec::new();
    model
        .hitboxes_into(
            &common::zero_pose(),
            [0.0; 3],
            false,
            &mut Stance::default(),
            &mut hulls,
        )
        .expect("hitbox hulls");
    if hulls.is_empty() {
        eprintln!("skipping hitbox bench: {label} has no hitboxes");
        return;
    }
    let segs = segments(4096);
    let mut group = c.benchmark_group(format!("hitbox_trace/{label}"));
    group.throughput(Throughput::Elements(1));
    group.bench_function("hull_trace", |b| {
        let mut i = 0usize;
        b.iter(|| {
            let (s, e) = segs[i % segs.len()];
            let hull = &hulls[i % hulls.len()];
            i = i.wrapping_add(1);
            black_box(hull.trace(black_box(s), black_box(e)))
        });
    });
    group.finish();
}

criterion_group!(benches, bench_poses, bench_hitbox_traces);
criterion_main!(benches);
