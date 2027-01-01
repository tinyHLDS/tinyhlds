//! Traces of studio entities against recorded results, bit for bit. The recording puts an entity
//! with random fields, plus fixed rotated SOLID_BSP cases, in the server and has what
//! SV_CheckSphereIntersection and SV_SingleClipMoveToEntity find. This test makes the same entity
//! and expects the same traces. The same for PM_PlayerTrace and PM_TestPlayerPosition, where a
//! physent has the hitboxes of its model. It reads the player models of `$TINYHLDS_GAME_DIR` and is
//! skipped without it.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gs_bsp::Bsp;
use gs_hooks::surface::PlayerBlend;
use gs_pm::{Physents, World as _};
use gs_studio::Model;

use crate::edict::{set_min_max_size, EdictTable, FL_CLIENT, SOLID_BBOX};
use crate::pm_links;
use crate::studio_trace::sphere_hit;
use crate::unlag::Unlag;
use crate::world::{link_edict, ModelRef, TraceVars, World};

/// `player_mins[0]` and `player_maxs[0]` of the engine, the box of the entity.
const PLAYER_BOX: ([f32; 3], [f32; 3]) = ([-16.0, -16.0, -36.0], [16.0, 16.0, 36.0]);

fn bits(v: &[f32]) -> String {
    let one = |f: &f32| match f.is_nan() {
        true => "nan".to_string(),
        false => format!("{:08x}", f.to_bits()),
    };
    v.iter().map(one).collect::<Vec<_>>().join(",")
}

fn floats<const N: usize>(text: &str) -> [f32; N] {
    let mut words = text
        .split(',')
        .map(|w| f32::from_bits(u32::from_str_radix(w, 16).expect("a float's bits")));
    std::array::from_fn(|_| words.next().expect("enough floats"))
}

fn bytes<const N: usize>(text: &str) -> [u8; N] {
    let mut words = text.split(',').map(|w| w.parse().expect("a byte"));
    std::array::from_fn(|_| words.next().expect("enough bytes"))
}

/// Puts the entity of an `ent` record in edict 1. Returns the box of the traces.
fn set_entity(edicts: &mut EdictTable, record: &str) -> ([f32; 3], [f32; 3]) {
    let f: HashMap<&str, &str> = record
        .split(' ')
        .filter_map(|w| w.split_once('='))
        .collect();
    let float = |name: &str| floats::<1>(f[name])[0];
    let v = &mut edicts.edicts[1].v;
    v.modelindex = 2;
    v.solid = f["solid"].parse().expect("solid");
    v.flags = f["flags"].parse().expect("flags");
    v.gamestate = f["gamestate"].parse().expect("gamestate");
    v.movetype = f
        .get("movetype")
        .map_or(0, |movetype| movetype.parse().expect("movetype"));
    v.frame = float("frame");
    v.sequence = f["sequence"].parse().expect("sequence");
    v.angles = floats(f["angles"]);
    v.origin = floats(f["origin"]);
    (v.mins, v.maxs) = PLAYER_BOX;
    v.controller = bytes(f["controller"]);
    v.blending = bytes(f["blending"]);
    if v.flags & FL_CLIENT != 0 {
        let blend = PlayerBlend {
            yaw: float("yaw"),
            pitch: float("pitch"),
            gaitsequence: f["gaitsequence"].parse().expect("gait sequence"),
            gaityaw: float("gaityaw"),
            gaitframe: 0.0,
        };
        edicts.studio.set_blend(1, blend);
    }
    edicts.studio.client_trace = float("sv_clienttrace");
    (floats(f["mins"]), floats(f["maxs"]))
}

/// Replays the records of one model. Returns how many traces differ, and the first.
fn replay(text: &str, model: &Arc<Model>, bsp: &Bsp) -> (usize, usize, Option<String>) {
    let models = [ModelRef::Other, ModelRef::Brush(0), ModelRef::Studio];
    let mut edicts = EdictTable::new(1, 2);
    edicts.studio.set_model(2, model.clone());
    let (mut all, mut wrong, mut first) = (0, 0, None);
    let (mut hull, mut entity) = (PLAYER_BOX, "");
    for line in text.lines() {
        if let Some(record) = line.strip_prefix("ent ") {
            hull = set_entity(&mut edicts, record);
            entity = record;
        }
        let Some(clip) = line.strip_prefix("clip ") else {
            continue;
        };
        let words: Vec<&str> = clip.split(' ').collect();
        let (start, end) = (floats(words[0]), floats(words[1]));
        let world = World {
            bsp,
            models: &models,
            edicts: &edicts,
            vars: TraceVars::default(),
        };
        let tr = world.clip_move_to_entity(1, start, hull.0, hull.1, end);
        let flags = [tr.all_solid, tr.start_solid, tr.in_open, tr.in_water].map(u8::from);
        let got = format!(
            "{} {}{}{}{} {} {} {} {} {} {}",
            u8::from(sphere_hit(&edicts, 1, start, end)),
            flags[0],
            flags[1],
            flags[2],
            flags[3],
            bits(&[tr.fraction]),
            bits(&tr.end_pos),
            bits(&tr.plane_normal),
            bits(&[tr.plane_dist]),
            tr.hitgroup,
            u8::from(tr.ent == Some(1)),
        );
        let want = words[2..].join(" ");
        all += 1;
        if got != want {
            wrong += 1;
            first.get_or_insert_with(|| {
                format!("{entity}\n  {clip}\n  got    {got}\n  the recording {want}")
            });
        }
    }
    (all, wrong, first)
}

fn testroom() -> Bsp {
    let map = recorded::repo_root().join("testdata/maps/testroom.bsp");
    Bsp::parse(&std::fs::read(map).expect("read testroom")).expect("parse testroom")
}

#[test]
fn traces_of_players_match_the_recording() {
    let bsp = testroom();
    let (mut all, mut wrong, mut differences) = (0, 0, Vec::new());
    for path in models().unwrap_or_default() {
        let file = std::fs::read(&path).expect("read model");
        let Some(text) = recorded::on_model("studio_trace", &file) else {
            continue;
        };
        let model = Arc::new(Model::parse(&file).expect("parse model"));
        let counts = replay(&text, &model, &bsp);
        all += counts.0;
        wrong += counts.1;
        differences.extend(counts.2);
    }
    assert_eq!(wrong, 0, "of {all} traces:\n{}", differences.join("\n"));
}

/// The lists of the player in slot 1 with the entity of a `phys` record in edict 2 and its
/// box in edict 3, as SV_AddLinksToPM gives them. Returns the player's hull too.
fn physents<'a>(edicts: &mut EdictTable, record: &str, bsp: &'a Bsp) -> (Physents<'a>, usize) {
    let f: HashMap<&str, &str> = record
        .split(' ')
        .filter_map(|w| w.split_once('='))
        .collect();
    // Every edict is on the far side of every node, so the list is in the order of the links.
    edicts.clear_world([-9e5; 3], [-8e5; 3]);
    let origin = floats(f["origin"]);
    let v = &mut edicts.edicts[2].v;
    v.modelindex = 2;
    v.frame = floats::<1>(f["frame"])[0];
    v.sequence = f["sequence"].parse().expect("sequence");
    v.angles = floats(f["angles"]);
    v.controller = bytes(f["controller"]);
    v.blending = bytes(f["blending"]);
    let (mins, maxs) = (floats(f["mins"]), floats(f["maxs"]));
    for (num, origin, mins, maxs) in [
        (1, origin, PLAYER_BOX.0, PLAYER_BOX.1),
        (2, origin, PLAYER_BOX.0, PLAYER_BOX.1),
        (3, floats(f["box"]), mins, maxs),
    ] {
        let v = &mut edicts.edicts[num].v;
        (v.solid, v.origin) = (SOLID_BBOX, origin);
        set_min_max_size(v, mins, maxs).expect("bounds");
        link_edict(num, edicts, bsp);
    }
    let models = [ModelRef::Other, ModelRef::Brush(0), ModelRef::Studio];
    let vars = TraceVars::default();
    let list = pm_links::build(edicts, &models, vars, 1, bsp, &Unlag::default(), None, &[]);
    let usehull = f["usehull"].parse().expect("usehull");
    (list.expect("the testroom has the player hulls").0, usehull)
}

/// Replays the `phys` records of one model. Returns how many results there are, how many
/// differ, and the first that does.
fn replay_physents(text: &str, model: Model, mut bsp: Bsp) -> (usize, usize, Option<String>) {
    let mut edicts = EdictTable::new(1, 8);
    edicts.studio.set_model(2, Arc::new(model));
    // A world of nothing but air.
    bsp.models[0].headnode = [-1; 4];
    let (mut all, mut wrong, mut first) = (0, 0, None);
    for records in text
        .split(
            "
phys ",
        )
        .skip(1)
    {
        let mut lines = records.lines();
        let record = lines.next().expect("the fields");
        let (list, usehull) = physents(&mut edicts, record, &bsp);
        let infos: Vec<i32> = list.list().iter().map(|pe| pe.info).collect();
        assert_eq!(infos, [0, 2, 3], "{record}");
        for line in lines {
            let (kind, rest) = line.split_once(' ').expect("a record");
            let words: Vec<&str> = rest.split(' ').collect();
            // the recording has no world before the two.
            let (got, want) = if kind == "pmtrace" {
                let tr = list.trace(usehull, floats(words[0]), floats(words[1]));
                let flags = [tr.all_solid, tr.start_solid, tr.in_open, tr.in_water];
                let got = format!(
                    "{} {} {} {} {} {} {}",
                    flags.map(|b| if b { "1" } else { "0" }).concat(),
                    bits(&[tr.fraction]),
                    bits(&tr.end_pos),
                    bits(&tr.plane_normal),
                    bits(&[tr.plane_dist]),
                    if tr.ent < 0 { -1 } else { tr.ent - 1 },
                    tr.hitgroup,
                );
                (got, words[2..].join(" "))
            } else {
                let found = list.test_position(usehull, floats(words[0]));
                let got = found.map_or(-1, |i| i as i32 - 1);
                (got.to_string(), words[1].to_string())
            };
            all += 1;
            if got != want {
                wrong += 1;
                first.get_or_insert_with(|| {
                    format!(
                        "{record}
  {line}
  got    {got}
  the recording {want}"
                    )
                });
            }
        }
        edicts.physents = list.into_buffers();
    }
    (all, wrong, first)
}

/// The model files that the tests read, or None without the game's folder.
fn models() -> Option<Vec<PathBuf>> {
    let Some(game) = std::env::var_os("TINYHLDS_GAME_DIR").map(PathBuf::from) else {
        eprintln!("skipping: TINYHLDS_GAME_DIR is unset");
        return None;
    };
    let names = ["leet", "gign", "vip"];
    Some(
        names
            .map(|n| game.join(format!("models/player/{n}/{n}.mdl")))
            .to_vec(),
    )
}

#[test]
fn movement_is_stopped_by_hitboxes_as_recorded() {
    let (mut all, mut wrong, mut differences) = (0, 0, Vec::new());
    for path in models().unwrap_or_default() {
        let mut file = std::fs::read(&path).expect("read model");
        let Some(text) = recorded::on_model("studio_trace", &file) else {
            continue;
        };
        // `flags` of studiohdr_t, with STUDIO_TRACE_HITBOX.
        file[136..140].copy_from_slice(&0x200i32.to_le_bytes());
        let model = Model::parse(&file).expect("parse model");
        let counts = replay_physents(&text, model, testroom());
        all += counts.0;
        wrong += counts.1;
        differences.extend(counts.2);
    }
    assert_eq!(
        wrong,
        0,
        "of {all} results:
{}",
        differences.join(
            "
"
        )
    );
}
