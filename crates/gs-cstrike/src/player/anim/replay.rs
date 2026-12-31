//! The gait of a player against recorded results, bit for bit. The recording has what
//! CBasePlayer::StudioProcessGait reads and leaves for a player who runs, stands and turns. The test
//! needs the player model of `$TINYHLDS_GAME_DIR` and is skipped without it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gs_hooks::surface::EngineApi;
use gs_studio::Model;

use super::{studio_process_gait, Anim};
use crate::double::Double;

const MODEL: &str = "models/player/leet/leet.mdl";

type Record<'a> = HashMap<&'a str, &'a str>;

fn floats<const N: usize>(text: &str) -> [f32; N] {
    let mut words = text
        .split(',')
        .map(|w| f32::from_bits(u32::from_str_radix(w, 16).expect("a float's bits")));
    std::array::from_fn(|_| words.next().expect("enough floats"))
}

/// Runs one frame from where the game's own frame before it ended. `seen` is the origin
/// that the gait last measured from.
fn frame(eng: &mut Double, seen: [f32; 3], last: Option<&Record>, now: &Record) -> Anim {
    let mut anim = Anim {
        prev_gait_origin: seen,
        ..Anim::default()
    };
    if let Some(last) = last {
        [anim.gait_frame] = floats(last["gaitframe"]);
        [anim.gait_yaw] = floats(last["gaityaw"]);
        [anim.yaw_modifier] = floats(last["yawmodifier"]);
    }
    [eng.frametime] = floats(now["frametime"]);
    let v = eng.ent_mut(1).expect("edict 1");
    v.angles = floats(now["angles"]);
    v.origin = floats(now["origin"]);
    [v.framerate] = floats(now["framerate"]);
    v.gaitsequence = now["gaitsequence"].parse().expect("gait sequence");
    studio_process_gait(eng, &mut anim, 1);
    anim
}

#[test]
fn the_gait_matches_the_recording() {
    let Some(game) = std::env::var_os("TINYHLDS_GAME_DIR").map(PathBuf::from) else {
        eprintln!("skipping: TINYHLDS_GAME_DIR is unset");
        return;
    };
    let path = game.join(MODEL);
    let file = std::fs::read(&path).expect("read model");
    let model = Model::parse(&file).expect("parse model");
    let Some(text) = recorded::on_model("gait", &file) else {
        return;
    };

    let mut eng = Double::new(4);
    eng.precache_model(MODEL);
    eng.studio.insert(MODEL.to_string(), Arc::new(model));
    eng.set_model(1, MODEL);
    let (mut all, mut wrong) = (0, Vec::new());
    let (mut seen, mut last) = ([0.0; 3], None);
    for line in text.lines().filter_map(|l| l.strip_prefix("gait ")) {
        let now: Record = line.split(' ').filter_map(|w| w.split_once('=')).collect();
        let anim = frame(&mut eng, seen, last.as_ref(), &now);
        let blending = eng.ent(1).expect("edict 1").blending;
        let got = [
            ("gaitframe", format!("{:08x}", anim.gait_frame.to_bits())),
            ("gaityaw", format!("{:08x}", anim.gait_yaw.to_bits())),
            ("pitch", format!("{:08x}", anim.pitch.to_bits())),
            ("yaw", format!("{:08x}", anim.yaw.to_bits())),
            (
                "gaitmovement",
                format!("{:08x}", anim.gait_movement.to_bits()),
            ),
            (
                "yawmodifier",
                format!("{:08x}", anim.yaw_modifier.to_bits()),
            ),
            ("blending", format!("{},{}", blending[0], blending[1])),
        ];
        all += 1;
        let differ: Vec<_> = got.iter().filter(|(k, v)| now[k] != v).collect();
        if !differ.is_empty() {
            wrong.push(format!("{line}\n  got {differ:?}"));
        }
        // A frame without time measures nothing.
        if eng.frametime > 0.0 {
            seen = floats(now["origin"]);
        }
        last = Some(now);
    }
    assert!(all > 0, "the recording printed no gait");
    assert!(
        wrong.is_empty(),
        "{} of {all} frames differ:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(3)].join("\n")
    );
}
