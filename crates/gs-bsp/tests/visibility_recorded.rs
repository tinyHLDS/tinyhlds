//! Compares the visibility math in `pvs.rs` with recorded results: point leaves, fat PVS and PAS
//! sets, entity leaf lists and SV_CheckVisibility. Every value must match bit for bit. The de_dust2 map
//! is read from `$TINYHLDS_DE_DUST2` and skipped when that variable is unset.

#![cfg(unix)]

mod common;

use common::{hex_bytes, vec3};
use gs_bsp::{
    check_visibility, fat_pas, fat_pvs, link_leafs, point_in_leaf, point_leafnum, Bsp, EntLeafs,
    MAX_ENT_LEAFS,
};
use recorded::{maps, on_map};
use serde_json::Value;

const CASES: u32 = 1000;
/// The fat set buffer: the original's `fatpvs[MAX_MAP_LEAFS / 8]` with MAX_MAP_LEAFS 32767.
const FAT_BUF: usize = 32767 / 8;

#[derive(Default)]
struct Stats {
    cases: usize,
    points: usize,
    fat_sets: usize,
    fat_nonempty: usize,
    touches: usize,
    overflowed: usize,
    follow: usize,
    eye_checks: usize,
    visible: usize,
    headnode_hits: usize,
}

/// Decodes the `num_leafs`, `headnode` and `leafnums` fields of a the recording line.
fn leafs_of(v: &Value) -> EntLeafs {
    let list = v["leafnums"].as_array().expect("leafnums");
    assert_eq!(list.len(), MAX_ENT_LEAFS, "the recording has every slot");
    let mut leafnums = [0i16; MAX_ENT_LEAFS];
    for (dst, src) in leafnums.iter_mut().zip(list) {
        *dst = src.as_i64().expect("leaf number") as i16;
    }
    EntLeafs {
        num_leafs: v["num_leafs"].as_i64().expect("num_leafs") as i32,
        leafnums,
        headnode: v["headnode"].as_i64().expect("headnode") as i32,
    }
}

#[test]
fn leaves_fat_sets_and_visibility_match_the_recording() {
    let mut overflowed_total = 0;
    let mut headnode_total = 0;
    let mut ran_dust2 = false;
    for (name, path) in maps() {
        ran_dust2 |= name == "de_dust2";
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let text = on_map("leafs", &path);
        let mut buf = [0u8; FAT_BUF];
        let mut stats = Stats::default();
        // The entity of the current case, and the one the next follow case copies (the recording's
        // prev_follow): the state after the previous case's checks.
        let mut cur = EntLeafs {
            num_leafs: 0,
            leafnums: [0; MAX_ENT_LEAFS],
            headnode: -1,
        };
        let mut prev: Option<EntLeafs> = None;

        for line in text.lines() {
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            match v["kind"].as_str().expect("kind") {
                "point" => {
                    let p = vec3(&v["point"]);
                    let leaf = point_leafnum(&bsp, p).expect("leaf");
                    let mod_leaf = point_in_leaf(&bsp, p).expect("leaf");
                    assert_eq!(
                        leaf as i64,
                        v["leaf"].as_i64().expect("leaf"),
                        "{name} SV_PointLeafnum at {p:?}"
                    );
                    assert_eq!(
                        mod_leaf as i64,
                        v["mod_leaf"].as_i64().expect("mod_leaf"),
                        "{name} Mod_PointInLeaf at {p:?}"
                    );
                    stats.points += 1;
                }
                "fat" => {
                    let org = vec3(&v["org"]);
                    let n = fat_pvs(&bsp, org, &mut buf).expect("fat PVS");
                    let want = hex_bytes(v["pvs"].as_str().expect("pvs"));
                    assert_eq!(
                        n as i64,
                        v["pvs_bytes"].as_i64().expect("pvs_bytes"),
                        "{name} fat PVS size at {org:?}"
                    );
                    assert_eq!(&buf[..n], want.as_slice(), "{name} fat PVS at {org:?}");
                    if buf[..n].iter().any(|&b| b != 0) {
                        stats.fat_nonempty += 1;
                    }

                    let n = fat_pas(&bsp, org, &mut buf).expect("fat PAS");
                    let want = hex_bytes(v["pas"].as_str().expect("pas"));
                    assert_eq!(
                        n as i64,
                        v["pas_bytes"].as_i64().expect("pas_bytes"),
                        "{name} fat PAS size at {org:?}"
                    );
                    assert_eq!(&buf[..n], want.as_slice(), "{name} fat PAS at {org:?}");
                    stats.fat_sets += 1;
                }
                "touch" => {
                    let mins = vec3(&v["absmin"]);
                    let maxs = vec3(&v["absmax"]);
                    let follow = v["follow"].as_i64().expect("follow") != 0;
                    let aiment = if follow { prev.as_ref() } else { None };
                    cur = link_leafs(&bsp, mins, maxs, true, aiment);
                    let want = leafs_of(&v);
                    assert_eq!(
                        cur, want,
                        "{name} SV_LinkEdict leaf list for {mins:?}..{maxs:?} follow={follow}"
                    );
                    stats.touches += 1;
                    stats.overflowed += usize::from(want.headnode >= 0);
                    stats.follow += usize::from(follow);
                }
                "vis" => {
                    for e in 0..2 {
                        let eye = vec3(&v["eyes"][e]);
                        let n = fat_pvs(&bsp, eye, &mut buf).expect("fat PVS");
                        let ret = check_visibility(&bsp, &mut cur, &buf[..n]);
                        let want_ret = v["ret"][e].as_i64().expect("ret");
                        assert_eq!(
                            i64::from(ret),
                            want_ret,
                            "{name} SV_CheckVisibility for eye {eye:?}"
                        );
                        assert_eq!(
                            cur,
                            leafs_of(&v["after"][e]),
                            "{name} entity after eye {eye:?}"
                        );
                        stats.eye_checks += 1;
                        stats.visible += usize::from(ret != 0);
                        stats.headnode_hits += usize::from(ret == 2);
                    }
                    prev = Some(cur);
                    stats.cases += 1;
                }
                other => panic!("unknown recorded kind {other}"),
            }
        }

        eprintln!(
            "{name}: {} cases, {} points, {} fat sets ({} non-empty PVS), {} boxes ({} overflowed, {} follow), {} eye checks ({} visible, {} headnode hits)",
            stats.cases,
            stats.points,
            stats.fat_sets,
            stats.fat_nonempty,
            stats.touches,
            stats.overflowed,
            stats.follow,
            stats.eye_checks,
            stats.visible,
            stats.headnode_hits,
        );
        assert_eq!(stats.cases, CASES as usize, "{name}: one vis line per case");
        assert!(stats.visible > 0, "{name}: some eye sees some entity");
        overflowed_total += stats.overflowed;
        headnode_total += stats.headnode_hits;
    }
    // Only de_dust2 overflows the 48-leaf list; the committed maps are too
    // small. When it ran, the overflow and headnode paths must have run too.
    if ran_dust2 {
        assert!(overflowed_total > 0, "some box overflows the leaf list");
        assert!(headnode_total > 0, "the headnode path finds a visible leaf");
    }
}
