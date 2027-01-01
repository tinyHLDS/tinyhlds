//! Compares gs-studio bit for bit with recorded results of the original: R_StudioHull and
//! SV_RecursiveHullCheck with the game's bone setup, over random poses and rays.
//! This test poses the same model and expects the same floats. It reads `player.mdl` from
//! `$TINYHLDS_PLAYER_MODELS` and the models of players and hostages from `$TINYHLDS_GAME_DIR`; it
//! is skipped when neither is set.

mod common;

use gs_studio::{player_blend, Model, Pose, Stance};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// The models to compare, from the folders named by the environment.
fn models() -> Vec<PathBuf> {
    let mut models = common::player_models_dir().map_or_else(Vec::new, |d| common::find_mdls(&d));
    if let Some(game) = std::env::var_os("TINYHLDS_GAME_DIR").map(PathBuf::from) {
        models.extend(common::find_mdls(&game.join("models/player")));
        let hostages = common::find_mdls(&game.join("models"));
        models.extend(hostages.into_iter().filter(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            name == "hostage.mdl"
        }));
    }
    models
}

/// The floats as the recording prints them: their bits, or `nan`.
fn bits(v: &[f32]) -> String {
    let one = |f: &f32| match f.is_nan() {
        true => "nan".to_string(),
        false => format!("{:08x}", f.to_bits()),
    };
    v.iter().map(one).collect::<Vec<_>>().join(",")
}

/// The floats of a field, from their bits.
fn floats<const N: usize>(text: &str) -> [f32; N] {
    let mut words = text.split(',').map(|w| match w {
        "nan" => f32::NAN,
        _ => f32::from_bits(u32::from_str_radix(w, 16).expect("a float's bits")),
    });
    let v = std::array::from_fn(|_| words.next().expect("enough floats"));
    assert!(words.next().is_none(), "more than {N} floats: {text}");
    v
}

fn bytes<const N: usize>(text: &str) -> [u8; N] {
    let mut words = text.split(',').map(|w| w.parse().expect("a byte"));
    std::array::from_fn(|_| words.next().expect("enough bytes"))
}

/// The `name=value` words of a line.
fn fields(line: &str) -> HashMap<&str, &str> {
    line.split(' ').filter_map(|w| w.split_once('=')).collect()
}

fn pose(f: &HashMap<&str, &str>) -> Pose {
    let pose = Pose {
        frame: floats::<1>(f["frame"])[0],
        sequence: f["sequence"].parse().expect("sequence"),
        angles: floats(f["angles"]),
        origin: floats(f["origin"]),
        controller: bytes(f["controller"]),
        blending: bytes(f["blending"]),
        yaw: 0.0,
        pitch: 0.0,
        gaitsequence: 1,
        gaityaw: None,
        drawn: None,
    };
    if f["player"] == "0" {
        return pose;
    }
    Pose {
        yaw: floats::<1>(f["yaw"])[0],
        pitch: floats::<1>(f["pitch"])[0],
        gaitsequence: f["gaitsequence"].parse().expect("gait sequence"),
        gaityaw: Some(floats::<1>(f["gaityaw"])[0]),
        ..pose
    }
}

/// How many records of each kind were compared, how many differ, and the first differences.
#[derive(Default)]
struct Tally {
    kinds: BTreeMap<&'static str, (usize, usize)>,
    first: Vec<String>,
}

impl Tally {
    fn check(&mut self, kind: &'static str, at: &str, got: &str, want: &str) {
        let (all, wrong) = self.kinds.entry(kind).or_default();
        *all += 1;
        if got != want {
            *wrong += 1;
            if self.first.len() < 10 {
                self.first.push(format!(
                    "{at}: {kind}\n  got    {got}\n  the recording {want}"
                ));
            }
        }
    }
}

fn compare_model(path: &Path, t: &mut Tally) {
    let name = path.file_name().expect("a file").to_string_lossy();
    let file = std::fs::read(path).expect("read model");
    // A sequence group is a file beside the model, named `models\\NAME`.
    let group = |name: &str| std::fs::read(path.with_file_name(name.rsplit('\\').next()?)).ok();
    let model =
        Model::parse_with_groups(&file, group).unwrap_or_else(|e| panic!("parse {name}: {e}"));
    let Some(text) = recorded::on_model("studio", &file) else {
        return;
    };
    let (mut bones, mut hulls) = (Vec::new(), Vec::new());
    let mut stance = Stance::default();
    let (mut next_bone, mut next_hit) = (0, 0);
    let mut ray = ([0.0; 3], [0.0; 3]);
    let mut at = String::new();

    for line in text.lines() {
        let (kind, rest) = line.split_once(' ').expect("a record");
        let words: Vec<&str> = rest.split(' ').collect();
        match kind {
            "model" => {}
            "blend" => {
                let seq: usize = words[0].parse().expect("sequence");
                let pitch = floats::<1>(words[1])[0];
                let (blend, rest) = player_blend(&model.sequences()[seq], pitch);
                let got = format!("{blend} {}", bits(&[rest]));
                let at = format!("{name} sequence {seq} pitch {pitch}");
                t.check("blend", &at, &got, &words[2..].join(" "));
            }
            "pose" => {
                at = format!("{name} {line}");
                assert_eq!((next_bone, next_hit), (bones.len(), hulls.len()), "{at}");
                let f = fields(rest);
                let mut pose = pose(&f);
                let (size, skip) = (floats(f["size"]), f["shield"] == "1");
                // One stance for all poses, as the engine keeps it: first left somewhere else
                // by the same inputs, then used again where the pose stands.
                let away = Pose {
                    origin: [0.0; 3],
                    angles: [0.0; 3],
                    ..pose
                };
                for pose in [&away, &pose] {
                    model
                        .hitboxes_into(pose, size, skip, &mut stance, &mut hulls)
                        .unwrap_or_else(|e| panic!("{at}: {e}"));
                }
                // R_StudioHull poses the bones with the pitch negated.
                pose.angles[0] = -pose.angles[0];
                model
                    .bone_transforms_into(&pose, &mut bones)
                    .unwrap_or_else(|e| panic!("{at}: {e}"));
                (next_bone, next_hit) = (0, hulls.len());
            }
            "bone" => {
                t.check("bone", &at, &bits(bones[next_bone].as_flattened()), rest);
                next_bone += 1;
            }
            "hull" => {
                let i: usize = words[0].parse().expect("hull number");
                let planes: Vec<f32> = hulls[i]
                    .planes
                    .iter()
                    .flat_map(|p| [p.normal[0], p.normal[1], p.normal[2], p.dist])
                    .collect();
                let got = format!("{i} group={} planes={}", hulls[i].group, bits(&planes));
                t.check("hull", &at, &got, rest);
            }
            "ray" => {
                assert_eq!(next_hit, hulls.len(), "{at}: hull count");
                (ray, next_hit) = ((floats(words[0]), floats(words[1])), 0);
            }
            "hit" => {
                let tr = hulls[next_hit].trace(ray.0, ray.1);
                let flags = [tr.all_solid, tr.start_solid, tr.in_open, tr.in_water];
                let got = format!(
                    "{} {} {} {}",
                    flags
                        .map(|b| if b { '1' } else { '0' })
                        .iter()
                        .collect::<String>(),
                    bits(&[tr.fraction]),
                    bits(&tr.plane_normal),
                    bits(&[tr.plane_dist])
                );
                let at = format!("{at} hull {next_hit} ray {ray:?}");
                t.check("hit", &at, &got, rest);
                next_hit += 1;
            }
            // The entities are for the engine's own test (studio_trace/replay.rs).
            "ent" => break,
            _ => panic!("{name}: an unknown record: {line}"),
        }
    }
}

#[test]
fn studio_matches_the_recording() {
    let models = models();
    if models.is_empty() {
        eprintln!("skipping: no models under TINYHLDS_PLAYER_MODELS or TINYHLDS_GAME_DIR");
        return;
    }
    let mut t = Tally::default();
    for path in &models {
        compare_model(path, &mut t);
    }
    eprintln!(
        "{} models, (compared, different): {:?}",
        models.len(),
        t.kinds
    );
    assert!(t.first.is_empty(), "{:?}\n{}", t.kinds, t.first.join("\n"));
}
