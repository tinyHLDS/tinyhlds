//! Compares monster movement with recorded results of the original engine over random scenes. The
//! recording has every call, the state it starts from, the touches and the result. This test makes
//! the same calls and expects the same text, the random draws included.

use std::collections::HashMap;
use std::fmt::Write as _;

use super::*;
use crate::precache::Precache;
use crate::world::link_edict;

/// The words `key=value` of a line.
fn words(line: &str) -> HashMap<&str, &str> {
    line.split(' ').filter_map(|w| w.split_once('=')).collect()
}

fn int(w: &HashMap<&str, &str>, key: &str) -> i32 {
    w[key].parse().expect("a number")
}

fn float(text: &str) -> f32 {
    f32::from_bits(u32::from_str_radix(text, 16).expect("the bits of a float"))
}

fn point(text: &str) -> [f32; 3] {
    let mut parts = text.split(',').map(float);
    std::array::from_fn(|_| parts.next().expect("three parts"))
}

fn bits(f: f32) -> String {
    if f.is_nan() {
        "nan".into()
    } else {
        format!("{:08x}", f.to_bits())
    }
}

fn vec(v: [f32; 3]) -> String {
    v.map(bits).join(",")
}

fn num(e: Option<u16>) -> i32 {
    e.map_or(-1, i32::from)
}

/// The calls of one kind of thing that the scenes reached.
#[derive(Default)]
struct Seen {
    ops: usize,
    moved: usize,
    touches: usize,
    partial: usize,
}

fn run_scene(
    bsp: &Bsp,
    precache: &Precache,
    cvars: &mut Cvars,
    lines: &[&str],
    seen: &mut Seen,
) -> Result<(), String> {
    let head = words(lines[0]);
    let count = int(&head, "edicts") as usize;
    let world = &bsp.models[0];
    let mut edicts = EdictTable::new(1, 40);
    edicts.clear_world(world.mins, world.maxs);
    edicts.num_edicts = count;
    for (n, line) in lines[1..=count].iter().enumerate() {
        let w = words(line);
        let e = &mut edicts.edicts[n];
        e.free = false;
        let v = &mut e.v;
        v.classname = format!("ent{n}");
        v.solid = int(&w, "solid") as u8;
        v.movetype = int(&w, "movetype") as u8;
        v.modelindex = int(&w, "modelindex") as u16;
        v.flags = int(&w, "flags") as u32;
        v.groupinfo = int(&w, "groupinfo");
        v.skin = int(&w, "skin");
        v.origin = point(w["origin"]);
        v.mins = point(w["mins"]);
        v.maxs = point(w["maxs"]);
        v.size = std::array::from_fn(|i| v.maxs[i] - v.mins[i]);
    }
    for n in 1..count {
        link_edict(n, &mut edicts, bsp);
    }
    let mut random = EngineRandom::from_idum(int(&head, "idum"));
    let group_op = int(&head, "group");
    let mut group_mask;

    let mut rest = &lines[1 + count..];
    while let Some((&op, after)) = rest.split_first() {
        let w = words(op);
        let ent = int(&w, "ent") as usize;
        let kind = int(&w, "kind");
        let (yaw, dist) = (float(w["yaw"]), float(w["dist"]));
        let v = &mut edicts.edicts[ent].v;
        v.flags = int(&w, "flags") as u32;
        v.ideal_yaw = float(w["ideal"]);
        v.origin = point(w["origin"]);
        v.groundentity = None;
        group_mask = v.groupinfo ^ 1;
        link_edict(ent, &mut edicts, bsp);

        let mut touched = Vec::new();
        let mut trace_ent = 0;
        let mut env = MoveEnv {
            bsp,
            models: precache.models.model_refs(),
            edicts: &mut edicts,
            cvars,
            random: &mut random,
            group_op,
            group_mask: &mut group_mask,
            trace_ent: &mut trace_ent,
            enemy: u16::try_from(int(&w, "enemy")).ok(),
            touched: &mut touched,
        };
        let mut result = false;
        let mut traced = None;
        match kind {
            0..=2 => result = env.walk_move(ent, yaw, dist, int(&w, "mode")),
            3..=7 => {
                env.move_to_origin(ent, point(w["goal"]), dist, kind == 7);
            }
            8 => result = check_bottom(&mut env, ent),
            _ => {
                let from = env.edicts.edicts[ent].v.origin;
                traced = Some(env.sv_move_no_ents(ent, from, point(w["to"])));
            }
        }
        seen.ops += 1;
        seen.moved += usize::from(edicts.edicts[ent].v.origin != point(w["origin"]));
        seen.touches += touched.len();
        seen.partial += usize::from(edicts.edicts[ent].v.flags & FL_PARTIALGROUND != 0);

        let mut got: Vec<String> = touched
            .iter()
            .map(|(a, b)| format!("touch {a} {b}"))
            .collect();
        let v = &edicts.edicts[ent].v;
        let mut res = format!(
            "res r={} flags={} ground={} group={group_mask} trace={trace_ent} origin={} ideal={} absmin={}",
            u8::from(result),
            v.flags as i32,
            num(v.groundentity),
            vec(v.origin),
            bits(v.ideal_yaw),
            vec(v.absmin),
        );
        if let Some(t) = traced {
            let _ = write!(
                res,
                " solid={}{} fraction={} end={} normal={} hit={}",
                u8::from(t.all_solid),
                u8::from(t.start_solid),
                bits(t.fraction),
                vec(t.end_pos),
                vec(t.plane_normal),
                num(t.ent),
            );
        }
        let _ = write!(res, " next={}", random.random_long(0, 0x7fff_ffff));
        got.push(res);

        let end = after.iter().position(|l| l.starts_with("res "));
        let end = end.unwrap_or_else(|| panic!("{}: the engine stopped at {op}", lines[0]));
        if after[..=end] != got[..] {
            return Err(format!(
                "{}\n  {op}\n  engine {:?}\n  port   {got:?}",
                lines[0],
                &after[..=end]
            ));
        }
        rest = &after[end + 1..];
    }
    Ok(())
}

#[test]
fn the_monster_movement_matches_the_engine() {
    let mut failures = String::new();
    for (name, path) in recorded::maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("a map")).expect("the map parses");
        let text = recorded::on_map("walk", &path);
        let lines: Vec<&str> = text.lines().collect();
        let mut precache = Precache::default();
        for n in 1..=bsp.models.len() {
            let model = if n == 1 {
                "maps/test.bsp".into()
            } else {
                format!("*{}", n - 1)
            };
            if precache.models.push_raw(model, 0).is_err() {
                break;
            }
        }
        let mut cvars = Cvars::engine();
        let (mut seen, mut wrong, mut scenes) = (Seen::default(), Vec::new(), 0);
        for scene in lines.chunk_by(|_, next| !next.starts_with("scene ")) {
            scenes += 1;
            if let Err(err) = run_scene(&bsp, &precache, &mut cvars, scene, &mut seen) {
                wrong.push(err);
            }
        }
        eprintln!(
            "{name}: {} calls, {} moved, {} touches, {} left on partial ground, {} of {scenes} scenes differ",
            seen.ops,
            seen.moved,
            seen.touches,
            seen.partial,
            wrong.len()
        );
        assert_eq!(scenes, 8, "{name}");
        assert!(seen.moved > seen.ops / 10, "{name}: too few calls move");
        if !wrong.is_empty() {
            let shown: Vec<_> = wrong.iter().take(3).cloned().collect();
            let _ = write!(
                failures,
                "\n{name}: {} scenes differ\n{}\n",
                wrong.len(),
                shown.join("\n")
            );
        }
    }
    assert!(failures.is_empty(), "{failures}");
}
