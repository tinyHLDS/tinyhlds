//! Compares the collision world with recorded results of the original engine. Each block of the
//! recording is one scene: edict 0 is the world, edicts 1..=40 are linked in index order, then every
//! SV_Move and SV_Move_Point of the block is compared field by field, bit for bit.

#![cfg(unix)]

#[path = "../../gs-bsp/tests/common/mod.rs"]
mod common;

use std::collections::BTreeMap;

use gs_bsp::Bsp;
use gs_engine::edict::{Edict, EdictTable, MOVETYPE_PUSH, SOLID_BSP};
use gs_engine::world::{self, ModelRef, TraceVars, World, WorldTrace};
use gs_hooks::surface::EntVars;
use serde_json::Value;

use common::{flag, vec3};
use recorded::{maps, on_map};

/// The recording block count: 10 blocks of 100 rays each.
const COUNT: usize = 1000;

fn bits3(a: [f32; 3]) -> [u32; 3] {
    a.map(f32::to_bits)
}

fn edict_from(ent: &Value) -> Edict {
    let owner = ent["owner"].as_i64().expect("owner");
    Edict {
        v: EntVars {
            modelindex: ent["modelindex"].as_u64().expect("modelindex") as u16,
            solid: ent["solid"].as_u64().expect("solid") as u8,
            movetype: ent["movetype"].as_u64().expect("movetype") as u8,
            flags: ent["flags"].as_u64().expect("flags") as u32,
            skin: ent["skin"].as_i64().expect("skin") as i32,
            rendermode: ent["rendermode"].as_i64().expect("rendermode") as i32,
            groupinfo: ent["groupinfo"].as_i64().expect("groupinfo") as i32,
            owner: (owner >= 0).then_some(owner as u16),
            origin: vec3(&ent["origin"]),
            mins: vec3(&ent["mins"]),
            maxs: vec3(&ent["maxs"]),
            size: vec3(&ent["size"]),
            absmin: vec3(&ent["absmin"]),
            absmax: vec3(&ent["absmax"]),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// The `ent` lines of one block, in edict order, plus the scene's submodel count.
#[derive(Default)]
struct Block {
    submodels: usize,
    ents: Vec<Value>,
    moves: Vec<Value>,
}

fn parse_blocks(output: &str) -> BTreeMap<u64, Block> {
    let mut blocks: BTreeMap<u64, Block> = BTreeMap::new();
    for line in output.lines() {
        let v: Value = serde_json::from_str(line).expect("the recording line is JSON");
        let block = v["block"].as_u64().expect("block");
        let b = blocks.entry(block).or_default();
        match v["kind"].as_str().expect("kind") {
            "scene" => b.submodels = v["submodels"].as_u64().expect("submodels") as usize,
            "ent" => b.ents.push(v),
            "move" => b.moves.push(v),
            other => panic!("unknown recorded kind {other}"),
        }
    }
    blocks
}

/// Compares one SV_Move result with its golden line. Returns a description of
/// every field that differs.
fn compare_move(trace: &WorldTrace, mv: &Value) -> Vec<String> {
    let mut diffs = Vec::new();
    let fraction = mv["fraction"].as_f64().expect("fraction") as f32;
    if trace.fraction.to_bits() != fraction.to_bits() {
        diffs.push(format!(
            "fraction {} != {} (ent {}, passedict {}, type {})",
            trace.fraction, fraction, mv["ent"], mv["passedict"], mv["type"]
        ));
    }
    if bits3(trace.end_pos) != bits3(vec3(&mv["endpos"])) {
        diffs.push(format!(
            "endpos {:?} != {:?} (fraction {fraction})",
            trace.end_pos,
            vec3(&mv["endpos"])
        ));
    }
    if bits3(trace.plane_normal) != bits3(vec3(&mv["plane_normal"])) {
        diffs.push(format!("plane_normal {:?}", trace.plane_normal));
    }
    let plane_dist = mv["plane_dist"].as_f64().expect("plane_dist") as f32;
    if trace.plane_dist.to_bits() != plane_dist.to_bits() {
        diffs.push(format!("plane_dist {} != {}", trace.plane_dist, plane_dist));
    }
    for (name, got, key) in [
        ("all_solid", trace.all_solid, "all_solid"),
        ("start_solid", trace.start_solid, "start_solid"),
        ("in_open", trace.in_open, "in_open"),
        ("in_water", trace.in_water, "in_water"),
    ] {
        if got != flag(&mv[key]) {
            diffs.push(format!("{name} {got}"));
        }
    }
    // Edict 0 is the world, and the recording prints a NULL trace.ent as -1.
    let ent = mv["ent"].as_i64().expect("ent");
    let want = (ent >= 0).then_some(ent as u16);
    if trace.ent != want {
        diffs.push(format!("ent {:?} != {:?}", trace.ent, want));
    }
    diffs
}

#[test]
fn sv_move_matches_the_engine_on_every_map() {
    let mut total_moves = 0usize;
    let mut total_blocks = 0usize;
    let mut map_names = Vec::new();

    for (name, path) in maps() {
        let file = std::fs::read(&path).expect("read map");
        let bsp = Bsp::parse(&file).expect("map parses");
        let output = on_map("collide", &path);
        let blocks = parse_blocks(&output);
        let world_mins = bsp.models[0].mins;
        let world_maxs = bsp.models[0].maxs;
        map_names.push(name);

        let mut failures: Vec<String> = Vec::new();

        for (&block_no, block) in &blocks {
            total_blocks += 1;

            // Model table: index 0 has no model, index 1 is the world (submodel 0), and index 1 + n
            // is submodel n, as the recording sets g_psv.models.
            let mut models = vec![ModelRef::Other, ModelRef::Brush(0)];
            models.extend((1..=block.submodels).map(ModelRef::Brush));

            // Edict 0 is the world; edicts 1..=40 come from the ent lines.
            let mut table = EdictTable::new(0, block.ents.len() + 1);
            table.edicts[0].v.modelindex = 1;
            table.edicts[0].v.solid = SOLID_BSP;
            table.edicts[0].v.movetype = MOVETYPE_PUSH;
            for ent in &block.ents {
                let num = ent["num"].as_u64().expect("num") as usize;
                table.edicts[num] = edict_from(ent);
            }
            table.num_edicts = block.ents.len() + 1;

            table.clear_world(world_mins, world_maxs);
            for ent in &block.ents {
                let num = ent["num"].as_u64().expect("num") as usize;
                world::link_edict(num, &mut table, &bsp);
                // Linking recomputes absmin/absmax from origin and the box; the recording's
                // SetAbsBox does the same, so the bits must agree.
                let e = &table.edicts[num].v;
                if bits3(e.absmin) != bits3(vec3(&ent["absmin"]))
                    || bits3(e.absmax) != bits3(vec3(&ent["absmax"]))
                {
                    failures.push(format!("block {block_no} ent {num}: absbox differs"));
                }
            }

            let w = World {
                bsp: &bsp,
                models: &models,
                edicts: &table,
                vars: TraceVars::default(),
            };

            for mv in &block.moves {
                total_moves += 1;
                let i = mv["i"].as_u64().expect("i");
                let typ = mv["type"].as_i64().expect("type") as i32;
                let passed = mv["passedict"].as_i64().expect("passedict");
                let (start, end) = (vec3(&mv["start"]), vec3(&mv["end"]));
                let passed = (passed >= 0).then_some(passed as usize);
                let trace = if flag(&mv["point"]) {
                    w.sv_move_point(start, end, typ, passed)
                } else {
                    let (mins, maxs) = (vec3(&mv["mins"]), vec3(&mv["maxs"]));
                    let monster_clip = flag(&mv["monster_clip"]);
                    w.sv_move(start, mins, maxs, end, typ, passed, monster_clip)
                };
                for d in compare_move(&trace, mv) {
                    failures.push(format!("{name} block {block_no} move {i}: {d}"));
                }
            }
        }

        assert!(
            failures.is_empty(),
            "{name}: {} mismatches, first:\n{}",
            failures.len(),
            failures
                .iter()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    assert_eq!(total_moves, COUNT * map_names.len(), "move count");
    eprintln!(
        "collide: {} maps ({}), {} blocks, {} move vectors, all bit-equal",
        map_names.len(),
        map_names.join(", "),
        total_blocks,
        total_moves
    );
}
