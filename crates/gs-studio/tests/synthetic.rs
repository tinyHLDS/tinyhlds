//! Always-run tests on an in-memory model: parsing errors, bone setup, and the
//! hitbox trace. No game files are needed.

mod common;

use common::zero_pose;
use gs_bsp::Trace;
use gs_studio::testmodel::{tiny_mdl, HitboxSpec, ModelBuilder};
use gs_studio::{
    player_blend, BoneMatrix, Drawn, Hull, LastSequence, Model, Pose, SeqDesc, Stance, StudioError,
};

fn close(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

/// The bone transforms of `pose`, into a fresh buffer.
fn pose_bones(m: &Model, pose: &Pose) -> Result<Vec<BoneMatrix>, StudioError> {
    let mut out = Vec::new();
    m.bone_transforms_into(pose, &mut out)?;
    Ok(out)
}

/// The hitbox hulls of `pose`, into a fresh buffer.
fn pose_hulls(
    m: &Model,
    pose: &Pose,
    size: [f32; 3],
    skip_shield: bool,
) -> Result<Vec<Hull>, StudioError> {
    let mut out = Vec::new();
    m.hitboxes_into(pose, size, skip_shield, &mut Stance::default(), &mut out)?;
    Ok(out)
}

/// The group and the trace of a segment through every hull of `pose`.
fn trace_all(
    m: &Model,
    pose: &Pose,
    size: [f32; 3],
    start: [f32; 3],
    end: [f32; 3],
) -> Vec<(i32, Trace)> {
    pose_hulls(m, pose, size, false)
        .expect("hulls")
        .iter()
        .map(|hull| (hull.group, hull.trace(start, end)))
        .collect()
}

#[test]
fn parses_the_tiny_model() {
    let m = Model::parse(&tiny_mdl(1, None)).expect("parse");
    assert_eq!(m.num_bones(), 1);
    assert_eq!(m.num_hitboxes(), 1);
    assert_eq!(m.num_sequences(), 1);
}

#[test]
fn truncated_sequence_table_is_an_error() {
    let file = tiny_mdl(1, None);
    let err = Model::parse(&file[..387]).expect_err("short file");
    assert!(matches!(err, StudioError::Truncated { .. }), "{err:?}");
}

#[test]
fn truncated_animation_block_fails_in_the_pose() {
    // 575 bytes end inside the last offset of the animation block (at 574),
    // so the header parses and the pose reads past the end.
    let file = tiny_mdl(1, None);
    let m = Model::parse(&file[..575]).expect("tables are all present");
    let err = pose_bones(&m, &zero_pose()).expect_err("short animation");
    assert!(matches!(err, StudioError::Truncated { .. }), "{err:?}");
}

#[test]
fn bad_magic_is_refused() {
    let mut file = tiny_mdl(1, None);
    file[0] = b'X';
    assert_eq!(Model::parse(&file).unwrap_err(), StudioError::BadMagic);
}

#[test]
fn bad_version_is_refused() {
    let mut file = tiny_mdl(1, None);
    file[4] = 9;
    assert_eq!(
        Model::parse(&file).unwrap_err(),
        StudioError::BadVersion { found: 9 }
    );
}

/// `tiny_mdl(257, None)` with the animations of its sequence in the file `models\\tiny01.mdl`.
fn mdl_with_a_group() -> Vec<u8> {
    let mut file = tiny_mdl(257, None);
    let groups = file.len();
    let seq = usize::from(file[168]) + 256 * usize::from(file[169]);
    file[172] = 2;
    file[176..180].copy_from_slice(&u32::try_from(groups).expect("offset").to_le_bytes());
    file[seq + 156] = 1;
    file.resize(groups + 2 * 104, 0);
    let name = b"models\\tiny01.mdl";
    file[groups + 104 + 32..][..name.len()].copy_from_slice(name);
    file
}

#[test]
fn a_sequence_group_holds_its_sequences_animations() {
    let m = Model::parse_with_groups(&mdl_with_a_group(), |name| {
        assert_eq!(name, "models\\tiny01.mdl");
        // The animations are at the same place of both files.
        Some(tiny_mdl(257, Some(&[0, 8])))
    })
    .expect("parse");
    let mut pose = zero_pose();
    pose.frame = 1.0;
    let x = pose_bones(&m, &pose).expect("pose")[0][0][3];
    assert!(close(x, 8.0, 1e-5), "{x}");
}

#[test]
fn a_sequence_of_a_missing_group_cannot_be_posed() {
    let m = Model::parse(&mdl_with_a_group()).expect("parse");
    assert_eq!(m.num_sequences(), 1);
    let err = pose_bones(&m, &zero_pose()).expect_err("no animations");
    assert!(matches!(err, StudioError::Truncated { .. }), "{err:?}");
}

#[test]
fn zero_pose_is_the_identity() {
    let m = Model::parse(&tiny_mdl(1, None)).expect("parse");
    let bones = pose_bones(&m, &zero_pose()).expect("pose");
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    for (row, want) in bones[0].iter().zip(identity.iter()) {
        for (a, b) in row.iter().zip(want.iter()) {
            assert!(close(*a, *b, 1e-6), "{:?} vs {:?}", bones[0], identity);
        }
    }
}

#[test]
fn origin_is_the_translation_of_the_root() {
    let m = Model::parse(&tiny_mdl(1, None)).expect("parse");
    let mut pose = zero_pose();
    pose.origin = [10.0, 20.0, 30.0];
    let bones = pose_bones(&m, &pose).expect("pose");
    let t = [bones[0][0][3], bones[0][1][3], bones[0][2][3]];
    assert_eq!(t, [10.0, 20.0, 30.0]);
}

#[test]
fn x_track_interpolates_between_frames() {
    // Track values [0, 8] over 257 frames: frame f maps to f, so frame 1 is
    // the second value and frame 0.5 is halfway between the two.
    let m = Model::parse(&tiny_mdl(257, Some(&[0, 8]))).expect("parse");
    let mut pose = zero_pose();
    pose.frame = 1.0;
    let at_one = pose_bones(&m, &pose).expect("pose")[0][0][3];
    assert!(close(at_one, 8.0, 1e-5), "frame 1: {at_one}");
    pose.frame = 0.5;
    let at_half = pose_bones(&m, &pose).expect("pose")[0][0][3];
    assert!(close(at_half, 4.0, 1e-5), "frame 0.5: {at_half}");
}

#[test]
fn hull_planes_are_the_box_faces() {
    let m = Model::parse(&tiny_mdl(1, None)).expect("parse");
    let hulls = pose_hulls(&m, &zero_pose(), [0.0; 3], false).expect("hulls");
    assert_eq!(hulls.len(), 1);
    assert_eq!(hulls[0].group, 2);
    // The max face of x at 1, the min face of x at -1, and so on.
    assert_eq!(hulls[0].planes[0].normal, [1.0, 0.0, 0.0]);
    assert!(close(hulls[0].planes[0].dist, 1.0, 1e-6));
    assert_eq!(hulls[0].planes[1].normal, [1.0, 0.0, 0.0]);
    assert!(close(hulls[0].planes[1].dist, -1.0, 1e-6));
}

#[test]
fn hull_size_expands_each_face() {
    let m = Model::parse(&tiny_mdl(1, None)).expect("parse");
    let hulls = pose_hulls(&m, &zero_pose(), [0.5, 0.0, 0.0], false).expect("hulls");
    assert!(close(hulls[0].planes[0].dist, 1.5, 1e-6));
    assert!(close(hulls[0].planes[1].dist, -1.5, 1e-6));
}

#[test]
fn segment_hits_the_near_face() {
    let m = Model::parse(&tiny_mdl(1, None)).expect("parse");
    let hits = trace_all(
        &m,
        &zero_pose(),
        [0.0; 3],
        [-5.0, 0.0, 0.0],
        [5.0, 0.0, 0.0],
    );
    let (group, tr) = hits[0];
    assert_eq!(group, 2);
    assert!(!tr.all_solid && !tr.start_solid);
    assert!(
        close(tr.fraction, 0.396_875, 0.01),
        "fraction {}",
        tr.fraction
    );
    assert!(close(tr.plane_normal[0], -1.0, 1e-5), "{tr:?}");
    assert!(close(tr.plane_dist, 1.0, 1e-5), "{tr:?}");
}

#[test]
fn segment_that_misses_has_fraction_one() {
    let m = Model::parse(&tiny_mdl(1, None)).expect("parse");
    let hits = trace_all(
        &m,
        &zero_pose(),
        [0.0; 3],
        [-5.0, 5.0, 0.0],
        [5.0, 5.0, 0.0],
    );
    let (_, tr) = hits[0];
    assert!(close(tr.fraction, 1.0, 1e-6));
    assert!(!tr.all_solid);
}

#[test]
fn segment_starting_inside_is_start_solid() {
    let m = Model::parse(&tiny_mdl(1, None)).expect("parse");
    let hits = trace_all(&m, &zero_pose(), [0.0; 3], [0.0; 3], [0.5, 0.0, 0.0]);
    let (_, tr) = hits[0];
    assert!(tr.start_solid);
    assert!(tr.all_solid);
    assert!(close(tr.fraction, 1.0, 1e-6));
}

/// A header with two bodyparts holding 3 and 4 models: 12 body variations.
fn two_bodypart_header() -> Vec<u8> {
    let mut f = vec![0u8; 208 + 2 * 76];
    f[0..4].copy_from_slice(&0x5453_4449i32.to_le_bytes());
    f[4..8].copy_from_slice(&10i32.to_le_bytes());
    f[204..208].copy_from_slice(&2i32.to_le_bytes());
    f[208..212].copy_from_slice(&208i32.to_le_bytes());
    f[208 + 64..208 + 68].copy_from_slice(&3i32.to_le_bytes());
    f[208 + 76 + 64..208 + 76 + 68].copy_from_slice(&4i32.to_le_bytes());
    f
}

#[test]
fn body_variations_is_the_product_of_the_bodypart_model_counts() {
    assert_eq!(gs_studio::body_variations(&two_bodypart_header()), Some(12));
}

#[test]
fn body_variations_of_a_header_without_bodyparts_is_one() {
    let file = tiny_mdl(1, None);
    assert_eq!(gs_studio::body_variations(&file), Some(1));
}

#[test]
fn body_variations_refuses_a_bad_magic_and_an_out_of_bounds_table() {
    let mut bad_magic = two_bodypart_header();
    bad_magic[0] = b'X';
    assert_eq!(gs_studio::body_variations(&bad_magic), None);

    let mut past_end = two_bodypart_header();
    past_end[208..212].copy_from_slice(&1000i32.to_le_bytes());
    assert_eq!(gs_studio::body_variations(&past_end), None);
}

/// R_StudioBodyVariations multiplies ints, and its loop does not run for a count below zero. A
/// table in front of the file is read as far as its numbers are inside.
#[test]
fn body_variations_takes_every_number_as_the_original_does() {
    let with = |numbers: &[(usize, i32)]| {
        let mut file = two_bodypart_header();
        for &(at, v) in numbers {
            file[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        gs_studio::body_variations(&file)
    };
    assert_eq!(with(&[(204, -1)]), Some(1));
    assert_eq!(with(&[(208 + 64, 1 << 30)]), Some(0), "4 << 30");
    assert_eq!(with(&[(208 + 64, -3)]), Some(-12));
    // The numbers of the two parts at 4, which is the version, and at 80.
    assert_eq!(with(&[(208, -60), (80, 5)]), Some(50));
}

/// The game reads a table with a pointer and a loop, and does not look at its place or at the
/// blends before it needs them.
#[test]
fn a_model_with_numbers_below_zero_is_read() {
    let whole = tiny_mdl(1, None);
    let at = |i: usize| i32::from_le_bytes(whole[i..i + 4].try_into().expect("four bytes"));
    let seq = at(168) as usize;
    let with = |i: usize, v: i32| {
        let mut file = whole.clone();
        file[i..i + 4].copy_from_slice(&v.to_le_bytes());
        Model::parse(&file).expect("parse")
    };
    // The counts of the controllers, the hitboxes and the sequences.
    assert_eq!(with(148, -1).num_bones(), 1);
    assert_eq!(with(156, -1).num_hitboxes(), 0);
    assert_eq!(with(164, -1).num_sequences(), 0);
    // The place of a table without entries: the bone controllers.
    assert_eq!(with(152, -1).num_bones(), 1);
    // The blends, and the place of the animations: only a pose needs it.
    assert_eq!(with(seq + 120, -1).num_sequences(), 1);
    let nowhere = with(seq + 124, -1);
    assert_eq!(nowhere.num_sequences(), 1);
    pose_bones(&nowhere, &zero_pose()).expect_err("no animations");
}

/// A sequence with the given blend ranges and one blend, the rest default.
fn seq_with(label: &str, numframes: i32, numblends: i32, start: f32, end: f32) -> SeqDesc {
    let mut name = [0u8; 32];
    name[..label.len()].copy_from_slice(label.as_bytes());
    SeqDesc {
        label: name,
        fps: 30.0,
        numframes,
        numblends,
        blendstart: [start, 0.0],
        blendend: [end, 0.0],
        ..SeqDesc::default()
    }
}

#[test]
fn sequence_table_round_trips_through_the_builder() {
    // The file layout: header 244, one bone (244..356), one hitbox (356..388),
    // then the sequences at 388, 176 bytes each. The animation blocks follow the
    // table: 2 blends x 1 bone x 12 bytes, then 1 x 12, then 1 x 12.
    let mut walk = seq_with("walk", 20, 2, 10.0, 100.0);
    walk.fps = 15.5;
    walk.flags = 1;
    walk.activity = 3;
    walk.actweight = 2;
    walk.numevents = 4;
    walk.motiontype = 9;
    walk.motionbone = 1;
    walk.linearmovement = [1.0, 2.0, 3.0];
    walk.blendtype = [7, 0];
    walk.entrynode = 5;
    walk.exitnode = 6;
    walk.nodeflags = 8;
    walk.nextseq = 12;
    walk.bbmin = [-16.0, -16.0, -36.0];
    walk.bbmax = [16.0, 16.0, 36.0];
    let die = seq_with("die", 5, 1, 0.0, 0.0);
    let idle = seq_with("idle", 1, 1, 12.0, 12.05);
    let file = ModelBuilder::new()
        .bone("root", None)
        .hitbox(HitboxSpec {
            bone: 0,
            group: 2,
            bbmin: [-1.0; 3],
            bbmax: [1.0; 3],
        })
        .sequence(walk)
        .sequence(die)
        .sequence(idle)
        .build();
    let m = Model::parse(&file).expect("parse");
    let got = m.sequences();
    assert_eq!(got.len(), 3);
    assert_eq!(got[0].label(), "walk");
    assert_eq!(got[1].label(), "die");
    assert_eq!(got[2].label(), "idle");
    assert_eq!(
        got.iter().map(|s| s.animindex).collect::<Vec<_>>(),
        vec![916, 940, 952]
    );
    for (g, want) in got.iter().zip([walk, die, idle]) {
        let mut want = want;
        want.animindex = g.animindex;
        assert_eq!(*g, want);
    }
    assert!(m.bone_controllers().is_empty());
}

#[test]
fn player_blend_inside_the_range_scales_the_pitch() {
    // The original R_StudioPlayerBlend, with blendstart 10 and blendend 100 (diff 90). pitch 20:
    // (int)(20 * 3) = 60 is in range, so the blend is (int)((60 - 10) * 255 / 90) = 141 and the
    // pitch is 0.
    let seq = seq_with("blend", 1, 1, 10.0, 100.0);
    assert_eq!(player_blend(&seq, 20.0), (141, 0.0));
}

#[test]
fn player_blend_below_and_above_the_range_keeps_the_rest_of_the_pitch() {
    // Pitch 1: 3 < 10, so blend 0 and the pitch becomes 1 - (float)(10 / 3.0). pitch 50: 150 > 100,
    // so blend 255 and the pitch becomes 50 - 100 / 3.0.
    let seq = seq_with("blend", 1, 1, 10.0, 100.0);
    let (b, p) = player_blend(&seq, 1.0);
    assert_eq!(b, 0);
    assert!(close(p, 1.0 - 10.0 / 3.0, 1e-5), "{p}");
    let (b, p) = player_blend(&seq, 50.0);
    assert_eq!(b, 255);
    assert!(close(p, 50.0 - 100.0 / 3.0, 1e-4), "{p}");
}

#[test]
fn player_blend_of_a_narrow_range_is_127() {
    // A range narrower than 0.1 (here 0.05) gives blend 127 and pitch 0 for any pitch whose product
    // lies inside it.
    let seq = seq_with("narrow", 1, 1, 12.0, 12.05);
    assert_eq!(player_blend(&seq, 4.0), (127, 0.0));
}

#[test]
fn shield_hitbox_is_skipped_with_21_or_more_hitboxes() {
    // R_StudioHull: the hitbox at index 20 is not built, and the count is numhitboxes - 1. Group =
    // index here.
    let mut b = ModelBuilder::new().bone("root", None);
    for i in 0..21 {
        b = b.hitbox(HitboxSpec {
            bone: 0,
            group: i,
            bbmin: [-1.0; 3],
            bbmax: [1.0; 3],
        });
    }
    let m = Model::parse(&b.sequence(seq_with("s", 1, 1, 0.0, 0.0)).build()).expect("parse");
    let all = pose_hulls(&m, &zero_pose(), [0.0; 3], false).expect("hulls");
    assert_eq!(all.len(), 21);
    let skipped = pose_hulls(&m, &zero_pose(), [0.0; 3], true).expect("hulls");
    let groups: Vec<i32> = skipped.iter().map(|h| h.group).collect();
    assert_eq!(groups, (0..20).collect::<Vec<i32>>());
}

#[test]
fn shield_skip_leaves_out_the_last_hull_of_a_model_with_more_hitboxes() {
    // With numhitboxes 24: the count is 23, so the last hull (group 23) is not traced, and the one
    // at index 20 is not built.
    let mut b = ModelBuilder::new().bone("root", None);
    for i in 0..24 {
        b = b.hitbox(HitboxSpec {
            bone: 0,
            group: i,
            bbmin: [-1.0; 3],
            bbmax: [1.0; 3],
        });
    }
    let m = Model::parse(&b.sequence(seq_with("s", 1, 1, 0.0, 0.0)).build()).expect("parse");
    let skipped = pose_hulls(&m, &zero_pose(), [0.0; 3], true).expect("hulls");
    let groups: Vec<i32> = skipped.iter().map(|h| h.group).collect();
    assert_eq!(groups, (0..20).chain(21..23).collect::<Vec<i32>>());
}

#[test]
fn shield_skip_drops_the_last_hull_with_fewer_than_21_hitboxes() {
    // With numhitboxes 3: nothing is at index 20, so the count is 3 - 1 and the last built hull
    // (group 2) is dropped.
    let mut b = ModelBuilder::new().bone("root", None);
    for i in 0..3 {
        b = b.hitbox(HitboxSpec {
            bone: 0,
            group: i,
            bbmin: [-1.0; 3],
            bbmax: [1.0; 3],
        });
    }
    let m = Model::parse(&b.sequence(seq_with("s", 1, 1, 0.0, 0.0)).build()).expect("parse");
    let skipped = pose_hulls(&m, &zero_pose(), [0.0; 3], true).expect("hulls");
    let groups: Vec<i32> = skipped.iter().map(|h| h.group).collect();
    assert_eq!(groups, vec![0, 1]);
    // A one-hitbox model skips to no hulls at all (numhitboxes - 1 = 0).
    let one = Model::parse(&tiny_mdl(1, None)).expect("parse");
    assert!(pose_hulls(&one, &zero_pose(), [0.0; 3], true)
        .expect("hulls")
        .is_empty());
}

#[test]
fn hitboxes_into_reuses_the_callers_buffer() {
    // The original R_StudioHull writes into its static studio_hull array; tinyhlds writes into the
    // caller's Vec, which must not grow on the second call.
    let mut b = ModelBuilder::new().bone("root", None);
    for i in 0..3 {
        b = b.hitbox(HitboxSpec {
            bone: 0,
            group: i,
            bbmin: [-1.0; 3],
            bbmax: [1.0; 3],
        });
    }
    let m = Model::parse(&b.sequence(seq_with("s", 1, 1, 0.0, 0.0)).build()).expect("parse");
    let mut out: Vec<Hull> = Vec::new();
    let mut stance = Stance::default();
    assert_eq!(
        m.hitboxes_into(&zero_pose(), [0.0; 3], false, &mut stance, &mut out),
        Ok(3)
    );
    let cap = out.capacity();
    assert_eq!(
        m.hitboxes_into(&zero_pose(), [0.0; 3], true, &mut stance, &mut out),
        Ok(2)
    );
    assert_eq!(
        m.hitboxes_into(&zero_pose(), [0.0; 3], false, &mut stance, &mut out),
        Ok(3)
    );
    assert_eq!(out.capacity(), cap);
}

#[test]
fn a_sequence_is_labelled_in_any_case_and_only_by_its_whole_label() {
    let mut seq = seq_with("Aim_1", 1, 1, 0.0, 0.0);
    for label in ["aim_1", "AIM_1", "Aim_1", "aim_", "aim_12", "", "aim_1\0"] {
        assert_eq!(
            seq.is_labelled(label),
            seq.label().eq_ignore_ascii_case(label),
            "{label:?}"
        );
    }
    // A label that is not UTF-8 counts as empty.
    seq.label[0] = 0xff;
    assert!(seq.is_labelled("") && !seq.is_labelled("im_1"));
}

/// A player as the game client draws it: the legs take the gait sequence at its own frame, also
/// in a sequence without nine blends, and the rest blends with the sequence before.
#[test]
fn a_drawn_player_moves_its_legs_and_blends_from_its_last_sequence() {
    let build = |bone| {
        let b = ModelBuilder::new()
            .bone(bone, None)
            .sequence(seq_with("gait", 5, 1, 0.0, 0.0))
            .sequence(seq_with("reload", 5, 1, 0.0, 0.0))
            .x_track(&[0, 10, 20, 30, 40]);
        Model::parse(&b.build()).expect("parse")
    };
    let x = |model: &Model, drawn| {
        let pose = Pose {
            sequence: 1,
            drawn,
            ..zero_pose()
        };
        let mut bones = Vec::new();
        model
            .bone_transforms_into(&pose, &mut bones)
            .expect("bones");
        bones[0][0][3]
    };
    let at = |gaitframe, last| Some(Drawn { gaitframe, last });
    let last = Some(LastSequence {
        sequence: 0,
        frame: 128.0,
        weight: 0.25,
    });
    let legs = build("Bip01 Pelvis");
    assert_eq!(x(&legs, None), 0.0);
    assert_eq!(x(&legs, at(2.5, None)), 25.0);
    assert_eq!(x(&legs, at(2.5, last)), 25.0);
    // Past the last frame, the client takes the first.
    assert_eq!(x(&legs, at(4.5, None)), 0.0);
    let body = build("Bip01 Spine");
    assert_eq!(x(&body, at(2.5, None)), 0.0);
    assert_eq!(x(&body, at(2.5, last)), 5.0);
}
