//! Compares hull traces with recorded results of the original engine. Every fraction, end point,
//! plane and flag must match bit for bit. The de_dust2 map
//! is read from `$TINYHLDS_DE_DUST2` and skipped when that variable is unset.

#![cfg(unix)]

mod common;

use common::{flag, hex_bytes, vec3};
use gs_bsp::Bsp;
use recorded::{maps, on_map};
use serde_json::Value;

const TRACE_COUNT: u32 = 4_000;

#[test]
fn traces_match_the_recording() {
    for (name, path) in maps() {
        let bytes = std::fs::read(&path).expect("read map");
        let bsp = Bsp::parse(&bytes).expect("parse map");
        let text = on_map("trace", &path);
        // Mismatches per hull and per field, printed as the mismatch table.
        let fields = [
            "fraction",
            "endpos",
            "plane_normal",
            "plane_dist",
            "all_solid",
            "start_solid",
            "in_open",
            "in_water",
        ];
        let mut per_field = [[0usize; 8]; 4];
        let mut hull_total = [0usize; 4];
        let mut first = None;
        let mut hits = 0usize;
        let mut lines = 0usize;
        for line in text.lines() {
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            lines += 1;
            let hull = v["hull"].as_u64().expect("hull") as usize;
            let start = vec3(&v["start"]);
            let end = vec3(&v["end"]);
            let got = bsp.hull(0, hull).expect("hull exists").trace(start, end);

            let want_frac = v["fraction"].as_f64().expect("fraction") as f32;
            let want_end = vec3(&v["endpos"]);
            let want_normal = vec3(&v["plane_normal"]);
            let want_dist = v["plane_dist"].as_f64().expect("plane_dist") as f32;
            if got.fraction < 1.0 {
                hits += 1;
            }
            let bad = [
                got.fraction.to_bits() != want_frac.to_bits(),
                (0..3).any(|k| got.end_pos[k].to_bits() != want_end[k].to_bits()),
                (0..3).any(|k| got.plane_normal[k].to_bits() != want_normal[k].to_bits()),
                got.plane_dist.to_bits() != want_dist.to_bits(),
                got.all_solid != flag(&v["all_solid"]),
                got.start_solid != flag(&v["start_solid"]),
                got.in_open != flag(&v["in_open"]),
                got.in_water != flag(&v["in_water"]),
            ];
            if bad.iter().any(|&b| b) {
                hull_total[hull] += 1;
                for (f, &b) in bad.iter().enumerate() {
                    per_field[hull][f] += usize::from(b);
                }
                first.get_or_insert_with(|| line.to_string());
            }
        }
        eprintln!("{name}: {lines} traces, {hits} with a hit");
        eprintln!("{name}: mismatches per hull (traces) and per field:");
        for hull in 0..4 {
            let cells: Vec<String> = fields
                .iter()
                .zip(per_field[hull])
                .map(|(f, n)| format!("{f}={n}"))
                .collect();
            eprintln!("  hull {hull}: {} [{}]", hull_total[hull], cells.join(" "));
        }
        assert!(first.is_none(), "{name}: first mismatch: {:?}", first);
        assert_eq!(lines, TRACE_COUNT as usize);
    }
}

#[test]
fn point_contents_match_the_recording() {
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let text = on_map("point", &path);
        let mut count = 0usize;
        for line in text.lines() {
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            let p = vec3(&v["point"]);
            let want = v["contents"].as_array().expect("contents");
            for (hull, w) in want.iter().enumerate() {
                let got = bsp.hull(0, hull).expect("hull exists").point_contents(p);
                assert_eq!(
                    i64::from(got),
                    w.as_i64().expect("int"),
                    "{name} hull {hull} at {p:?}"
                );
            }
            count += 1;
        }
        eprintln!("{name}: {count} points match");
        assert_eq!(count, 2000, "{name}: point count");
    }
}

#[test]
fn pvs_and_pas_match_the_recording() {
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let leaves = bsp.vis_leaves();
        let text = on_map("pvs", &path);
        let mut rows = 0usize;
        for line in text.lines() {
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            let leaf = v["leaf"].as_u64().expect("leaf") as usize;
            let pas = hex_bytes(v["pas"].as_str().expect("pas"));
            assert_eq!(
                bsp.leaf_pas(leaf).expect("pas row"),
                pas.as_slice(),
                "{name} PAS leaf {leaf}"
            );
            // CM_LeafPVS: the whole table row, rounding bytes included.
            let table_pvs = hex_bytes(v["table_pvs"].as_str().expect("table_pvs"));
            assert_eq!(
                bsp.leaf_pvs_row(leaf).expect("table row"),
                table_pvs.as_slice(),
                "{name} PVS table row {leaf}"
            );
            if leaf < leaves {
                let pvs = hex_bytes(v["pvs"].as_str().expect("pvs"));
                assert_eq!(
                    bsp.leaf_pvs(leaf).expect("pvs row"),
                    pvs,
                    "{name} PVS leaf {leaf}"
                );
            }
            rows += 1;
        }
        // CM_CalcPAS builds numleafs + 1 rows, and numleafs is visleafs, one less than the leaf
        // lump count.
        assert_eq!(rows, leaves + 1, "{name}: PAS has numleafs + 1 rows");
        eprintln!("{name}: {rows} PAS rows and {leaves} PVS rows match");
    }
}

#[test]
fn maths_match_the_recording() {
    use gs_bsp::mathlib::*;
    let text = recorded::recorded("maths");
    let mut lines = std::collections::BTreeMap::<&str, usize>::new();
    for line in text.lines() {
        let (call, want) = line.split_once(" = ").expect("a result");
        let mut words = call.split(' ');
        let name = words.next().expect("a name");
        let bits = |w: &str| f32::from_bits(u32::from_str_radix(w, 16).expect("hex"));
        let v: Vec<f32> = words.map(bits).collect();
        let vec = |i: usize| [v[i], v[i + 1], v[i + 2]];
        let matrix = |i: usize| -> Matrix {
            std::array::from_fn(|r| std::array::from_fn(|c| v[i + 4 * r + c]))
        };
        let got = match name {
            "AngleVectors" => angle_vectors(vec(0)).concat(),
            "AngleVectorsTranspose" => angle_vectors_transpose(vec(0)).concat(),
            "AngleMatrix" => angle_matrix(vec(0)).concat(),
            "R_ConcatTransforms" => concat_transforms(&matrix(0), &matrix(12)).concat(),
            "VectorTransform" => vector_transform(vec(0), &matrix(3)).to_vec(),
            "_DotProduct" => vec![dot(vec(0), vec(3))],
            "CrossProduct" => cross(vec(0), vec(3)).to_vec(),
            "VectorMA" => vector_ma(vec(0), v[3], vec(4)).to_vec(),
            "Length" => vec![length(vec(0))],
            "Length2D" => vec![length_2d(vec(0))],
            "VectorAngles" => vector_angles(vec(0)).to_vec(),
            "VectorNormalize" => {
                let mut unit = vec(0);
                let length = vector_normalize(&mut unit);
                vec![length, unit[0], unit[1], unit[2]]
            }
            "BoxOnPlaneSide" => {
                let plane = gs_bsp::Plane {
                    normal: vec(6),
                    dist: v[9],
                    kind: 3,
                };
                let side = gs_bsp::box_on_plane_side(vec(0), vec(3), &plane);
                assert_eq!(side.to_string(), want, "{line}");
                *lines.entry(name).or_default() += 1;
                continue;
            }
            other => panic!("no such function: {other}"),
        };
        let got: Vec<String> = got.iter().map(|f| format!("{:08x}", f.to_bits())).collect();
        assert_eq!(got.join(" "), want, "{line}");
        *lines.entry(name).or_default() += 1;
    }
    assert_eq!(lines.len(), 13, "{lines:?}");
}
