//! Compares player movement with recorded results of the original engine: traces along seeded random
//! segments (`pm`) and the pure movement helpers on seeded inputs (`pmmove`). Every result must match
//! bit for bit (f32 `to_bits`). The de_dust2 map
//! is read from `$TINYHLDS_DE_DUST2` and skipped when that variable is unset.

use gs_bsp::Bsp;
use gs_pm::Physents;

mod common;
use gs_pm::{MoveVars, PlayerMove, UserCmd};
use serde_json::Value;
use std::path::Path;

use recorded::{maps, on_map, recorded, repo_root};

const TRACE_COUNT: u32 = 150;

/// Whether a line of the recording is of this kind, without a parse of the whole line.
fn is_kind(line: &str, kind: &str) -> bool {
    let rest = line.strip_prefix("{\"kind\":\"");
    rest.and_then(|rest| rest.strip_prefix(kind))
        .is_some_and(|rest| rest.starts_with('"'))
}

fn vec3(v: &Value) -> [f32; 3] {
    let a = v.as_array().expect("vec3 array");
    // the recording prints %.9g, which round-trips a float; parsing f64 then casting back to f32
    // recovers the same value.
    [0, 1, 2].map(|i| a[i].as_f64().expect("number") as f32)
}

fn flag(v: &Value) -> bool {
    v.as_i64().expect("flag") != 0
}

/// A float the pmmove module prints as its IEEE bit pattern.
fn bits1(v: &Value, key: &str) -> f32 {
    f32::from_bits(v[key].as_u64().expect(key) as u32)
}

fn bits3(v: &Value, key: &str) -> [f32; 3] {
    let a = v[key].as_array().expect(key);
    [0, 1, 2].map(|i| f32::from_bits(a[i].as_u64().expect(key) as u32))
}

fn move_vars(gravity: f32, maxvelocity: f32) -> MoveVars {
    MoveVars {
        gravity,
        stopspeed: 0.0,
        maxspeed: 0.0,
        accelerate: 0.0,
        airaccelerate: 0.0,
        friction: 0.0,
        edgefriction: 0.0,
        bounce: 0.0,
        stepsize: 0.0,
        maxvelocity,
        rollangle: 0.0,
        rollspeed: 0.0,
        footsteps: true,
        spectatormaxspeed: 0.0,
    }
}

/// Compares one float vector bit for bit.
fn same(what: &str, got: [f32; 3], want: [f32; 3]) -> Result<(), String> {
    if (0..3).all(|k| got[k].to_bits() == want[k].to_bits()) {
        Ok(())
    } else {
        Err(format!("{what}: got {got:?}, want {want:?}"))
    }
}

/// Runs the Rust function a pmmove line describes and compares its outputs.
fn check_movement_case(v: &Value) -> Result<(), String> {
    match v["kind"].as_str().expect("kind") {
        "clip_velocity" => {
            let got =
                gs_pm::clip_velocity(bits3(v, "in"), bits3(v, "normal"), bits1(v, "overbounce"));
            same("out", got, bits3(v, "out"))
        }
        "accelerate" => {
            let mut pm = PlayerMove {
                velocity: bits3(v, "velocity_in"),
                frametime: bits1(v, "frametime"),
                ..PlayerMove::default()
            };
            gs_pm::accelerate(
                &mut pm,
                bits3(v, "wishdir"),
                bits1(v, "wishspeed"),
                bits1(v, "accel"),
            );
            same("velocity", pm.velocity, bits3(v, "velocity_out"))
        }
        "check_velocity" => {
            let mut pm = PlayerMove {
                velocity: bits3(v, "velocity_in"),
                origin: bits3(v, "origin_in"),
                ..PlayerMove::default()
            };
            gs_pm::check_velocity(&mut pm, &move_vars(0.0, bits1(v, "maxvelocity")));
            same("velocity", pm.velocity, bits3(v, "velocity_out"))?;
            same("origin", pm.origin, bits3(v, "origin_out"))
        }
        "add_correct_gravity" => {
            let mut pm = PlayerMove {
                velocity: bits3(v, "velocity_in"),
                basevelocity: bits3(v, "basevelocity_in"),
                origin: bits3(v, "origin_in"),
                frametime: bits1(v, "frametime"),
                gravity: bits1(v, "ent_gravity"),
                ..PlayerMove::default()
            };
            let mv = move_vars(bits1(v, "gravity"), bits1(v, "maxvelocity"));
            gs_pm::add_correct_gravity(&mut pm, &mv);
            same("velocity", pm.velocity, bits3(v, "velocity_out"))?;
            same(
                "basevelocity",
                pm.basevelocity,
                bits3(v, "basevelocity_out"),
            )?;
            same("origin", pm.origin, bits3(v, "origin_out"))
        }
        "fixup_gravity_velocity" => {
            let mut pm = PlayerMove {
                velocity: bits3(v, "velocity_in"),
                origin: bits3(v, "origin_in"),
                frametime: bits1(v, "frametime"),
                gravity: bits1(v, "ent_gravity"),
                ..PlayerMove::default()
            };
            let mv = move_vars(bits1(v, "gravity"), bits1(v, "maxvelocity"));
            gs_pm::fixup_gravity_velocity(&mut pm, &mv);
            same("velocity", pm.velocity, bits3(v, "velocity_out"))?;
            same("origin", pm.origin, bits3(v, "origin_out"))
        }
        other => Err(format!("unknown kind {other}")),
    }
}

#[test]
fn movement_matches_the_recording() {
    const KINDS: [&str; 5] = [
        "clip_velocity",
        "accelerate",
        "check_velocity",
        "add_correct_gravity",
        "fixup_gravity_velocity",
    ];
    let text = recorded("pmmove");
    let mut total = [0usize; 5];
    let mut exact = [0usize; 5];
    let mut first: [Option<String>; 5] = Default::default();
    for line in text.lines() {
        let v: Value = serde_json::from_str(line).expect("recorded JSON line");
        let k = KINDS
            .iter()
            .position(|&kind| kind == v["kind"])
            .expect("known pmmove kind");
        total[k] += 1;
        match check_movement_case(&v) {
            Ok(()) => exact[k] += 1,
            Err(why) => {
                first[k].get_or_insert_with(|| format!("{why} in {line}"));
            }
        }
    }
    for (k, kind) in KINDS.iter().enumerate() {
        eprintln!("pmmove {kind}: {} cases, {} bit-exact", total[k], exact[k]);
        assert_eq!(total[k], 1000, "{kind}: case count");
        assert!(first[k].is_none(), "{kind}: first mismatch: {:?}", first[k]);
    }
}

#[test]
fn world_traces_match_the_recording() {
    // The fields of the pmtrace_t the world trace sets, in the order the
    // mismatch table prints them.
    let fields = [
        "fraction",
        "endpos",
        "plane_normal",
        "plane_dist",
        "all_solid",
        "start_solid",
    ];
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        // usehull 0 walks BSP hull 1 and usehull 1 walks BSP hull 3 (PM_HullForBsp).
        let hulls = common::map_physents(&bsp);
        let text = on_map("pm", &path);
        let mut per_field = [0usize; 6];
        let mut bit_exact = 0usize;
        let mut hits = 0usize;
        let mut ducked = 0usize;
        let mut first = None;
        let mut lines = 0usize;
        for line in text.lines() {
            if !is_kind(line, "pm_trace") {
                continue;
            }
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            lines += 1;
            let usehull = v["usehull"].as_u64().expect("usehull") as usize;
            ducked += usize::from(usehull == 1);
            let start = vec3(&v["start"]);
            let end = vec3(&v["end"]);
            let got = gs_pm::World::trace(&hulls, usehull, start, end);

            let want_frac = v["fraction"].as_f64().expect("fraction") as f32;
            let want_end = vec3(&v["endpos"]);
            let want_normal = vec3(&v["plane_normal"]);
            let want_dist = v["plane_dist"].as_f64().expect("plane_dist") as f32;
            if want_frac < 1.0 {
                hits += 1;
            }
            let bad = [
                got.fraction.to_bits() != want_frac.to_bits(),
                (0..3).any(|k| got.end_pos[k].to_bits() != want_end[k].to_bits()),
                (0..3).any(|k| got.plane_normal[k].to_bits() != want_normal[k].to_bits()),
                got.plane_dist.to_bits() != want_dist.to_bits(),
                got.all_solid != flag(&v["all_solid"]),
                got.start_solid != flag(&v["start_solid"]),
            ];
            if bad.iter().any(|&b| b) {
                for (f, &b) in bad.iter().enumerate() {
                    per_field[f] += usize::from(b);
                }
                first.get_or_insert_with(|| line.to_string());
            } else {
                bit_exact += 1;
            }
        }
        eprintln!(
            "{name}: {lines} traces ({ducked} ducked), {hits} with a hit, {bit_exact} bit-exact"
        );
        assert!(
            ducked > 0,
            "{name}: no ducked-hull trace in the the recording output"
        );
        for (f, n) in fields.iter().zip(per_field) {
            eprintln!("  {name}: mismatches {f}={n}");
        }
        assert!(first.is_none(), "{name}: first mismatch: {:?}", first);
        assert_eq!(lines, TRACE_COUNT as usize);
    }
}

/// PM_PointContents and PM_TruePointContents at 10,000 points per map: the
/// value returned, the true contents it writes, and the raw world contents.
#[test]
fn point_contents_match_the_recording() {
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let hulls = common::map_physents(&bsp);
        let text = on_map("pm", &path);
        let mut lines = 0usize;
        let mut water = 0usize;
        let mut solid = 0usize;
        let mut mismatches = 0usize;
        let mut first = None;
        for line in text.lines() {
            if !is_kind(line, "pm_point_contents") {
                continue;
            }
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            lines += 1;
            let p = vec3(&v["point"]);
            let want_ret = v["ret"].as_i64().expect("ret") as i32;
            let want_true = v["truecont"].as_i64().expect("truecont") as i32;
            let want_raw = v["true_only"].as_i64().expect("true_only") as i32;
            let (ret, truecont) = gs_pm::World::point_contents(&hulls, p);
            let raw = gs_pm::World::true_point_contents(&hulls, p);
            water += usize::from(ret == gs_bsp::CONTENTS_WATER);
            solid += usize::from(ret == gs_bsp::CONTENTS_SOLID);
            if (ret, truecont, raw) != (want_ret, want_true, want_raw) {
                mismatches += 1;
                first.get_or_insert_with(|| line.to_string());
            }
        }
        eprintln!("{name}: {lines} points, {water} water, {solid} solid, {mismatches} mismatches");
        assert_eq!(lines, TRACE_COUNT as usize);
        assert!(first.is_none(), "{name}: first mismatch: {:?}", first);
        if name == "watertest" {
            assert!(water > 0, "watertest: no point in the water");
        }
    }
}

/// PM_CheckWater at 10,000 cases per map, on the standing or the ducked hull:
/// the water level and type it writes, and the base velocity it may change.
#[test]
fn check_water_matches_the_recording() {
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let hulls = common::map_physents(&bsp);
        let text = on_map("pm", &path);
        let mut lines = 0usize;
        let mut levels = [0usize; 4];
        let mut mismatches = 0usize;
        let mut first = None;
        for line in text.lines() {
            if !is_kind(line, "pm_check_water") {
                continue;
            }
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            lines += 1;
            let mut pm = PlayerMove {
                origin: bits3(&v, "origin_in"),
                velocity: bits3(&v, "velocity_in"),
                basevelocity: bits3(&v, "basevelocity_in"),
                view_ofs: bits3(&v, "view_ofs"),
                usehull: int_field(&v, "usehull") as usize,
                ..PlayerMove::default()
            };
            gs_pm::check_water(&mut pm, &hulls);
            let want_level = int_field(&v, "waterlevel");
            let want_type = int_field(&v, "watertype");
            let want_base = bits3(&v, "basevelocity_out");
            levels[(pm.waterlevel as usize).min(3)] += 1;
            let same_base = pm.basevelocity.map(f32::to_bits) == want_base.map(f32::to_bits);
            if pm.waterlevel != want_level || pm.watertype != want_type || !same_base {
                mismatches += 1;
                first.get_or_insert_with(|| line.to_string());
            }
        }
        eprintln!(
            "{name} pm_check_water: {lines} cases, levels 0/1/2/3 = {:?}, {mismatches} mismatches",
            levels
        );
        assert_eq!(
            lines, TRACE_COUNT as usize,
            "{name} pm_check_water: case count"
        );
        assert!(first.is_none(), "{name}: first mismatch: {:?}", first);
        if name == "watertest" {
            assert!(
                levels[1] + levels[2] + levels[3] > 0,
                "watertest: no water case"
            );
        }
    }
}

/// PM_WaterMove at 10,000 cases per map: the origin and velocity it leaves.
#[test]
fn water_move_matches_the_recording() {
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let hull = common::map_physents(&bsp);
        let text = on_map("pm", &path);
        let mv = cs_move_vars();
        let mut total = 0usize;
        let mut exact = 0usize;
        let mut first = None;
        for line in text.lines() {
            if !is_kind(line, "pm_water_move") {
                continue;
            }
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            total += 1;
            let mut pm = PlayerMove {
                origin: bits3(&v, "origin_in"),
                velocity: bits3(&v, "velocity_in"),
                basevelocity: bits3(&v, "basevelocity_in"),
                frametime: bits1(&v, "frametime"),
                maxspeed: bits1(&v, "maxspeed"),
                // The walk floor rule in PM_FlyMove reads these two, so the
                // driver's values go in as they are.
                onground: v["onground_in"].as_i64().expect("onground_in") as i32,
                movetype: v["movetype"].as_u64().expect("movetype") as u8,
                ..PlayerMove::default()
            };
            let cmd = UserCmd {
                forwardmove: bits1(&v, "forwardmove"),
                sidemove: bits1(&v, "sidemove"),
                upmove: bits1(&v, "upmove"),
                ..UserCmd::default()
            };
            gs_pm::water_move(
                &mut pm,
                &cmd,
                &mv,
                &hull,
                bits3(&v, "forward"),
                bits3(&v, "right"),
            );
            let check = same("origin", pm.origin, bits3(&v, "origin_out"))
                .and_then(|()| same("velocity", pm.velocity, bits3(&v, "velocity_out")));
            match check {
                Ok(()) => exact += 1,
                Err(why) => {
                    first.get_or_insert_with(|| format!("{why} in {line}"));
                }
            }
        }
        eprintln!("{name} pm_water_move: {total} cases, {exact} bit-exact");
        assert_eq!(
            total, TRACE_COUNT as usize,
            "{name} pm_water_move: case count"
        );
        assert!(
            first.is_none(),
            "{name} pm_water_move: first mismatch: {:?}",
            first
        );
    }
}

/// PM_CheckWaterJump at 10,000 cases per map: the velocity, the timer, the old
/// buttons, the flags and movedir it leaves, on either hull.
#[test]
fn check_water_jump_matches_the_recording() {
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let hull = common::map_physents(&bsp);
        let text = on_map("pm", &path);
        let mut total = 0usize;
        let mut starts = 0usize;
        let mut exact = 0usize;
        let mut first = None;
        for line in text.lines() {
            if !is_kind(line, "pm_check_water_jump") {
                continue;
            }
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            total += 1;
            let mut pm = PlayerMove {
                origin: bits3(&v, "origin"),
                velocity: bits3(&v, "velocity_in"),
                usehull: int_field(&v, "usehull") as usize,
                waterjumptime: bits1(&v, "waterjumptime_in"),
                oldbuttons: int_field(&v, "oldbuttons_in"),
                flags: int_field(&v, "flags_in"),
                ..PlayerMove::default()
            };
            gs_pm::check_water_jump(&mut pm, &hull, bits3(&v, "forward"));
            let want_wj = bits1(&v, "waterjumptime_out");
            let check = same("velocity", pm.velocity, bits3(&v, "velocity_out"))
                .and_then(|()| same("movedir", pm.movedir, bits3(&v, "movedir_out")))
                .and_then(|()| {
                    if pm.waterjumptime.to_bits() != want_wj.to_bits() {
                        return Err(format!(
                            "waterjumptime: got {:?}, want {want_wj:?}",
                            pm.waterjumptime
                        ));
                    }
                    let want = int_field(&v, "oldbuttons_out");
                    if pm.oldbuttons != want {
                        return Err(format!("oldbuttons: got {}, want {want}", pm.oldbuttons));
                    }
                    let want = int_field(&v, "flags_out");
                    if pm.flags != want {
                        return Err(format!("flags: got {}, want {want}", pm.flags));
                    }
                    Ok(())
                });
            starts += usize::from(
                pm.flags & gs_pm::FL_WATERJUMP != 0
                    && int_field(&v, "flags_in") & gs_pm::FL_WATERJUMP == 0,
            );
            match check {
                Ok(()) => exact += 1,
                Err(why) => {
                    first.get_or_insert_with(|| format!("{why} in {line}"));
                }
            }
        }
        eprintln!(
            "{name} pm_check_water_jump: {total} cases, {starts} jumps started, {exact} bit-exact"
        );
        assert_eq!(
            total, TRACE_COUNT as usize,
            "{name} pm_check_water_jump: case count"
        );
        assert!(
            first.is_none(),
            "{name} pm_check_water_jump: first mismatch: {:?}",
            first
        );
    }
}

/// PM_WaterJump at 10,000 cases per map: the velocity, the timer and the flags
/// it leaves. The timer is capped at 10000 and ends when it runs out.
#[test]
fn water_jump_matches_the_recording() {
    for (name, path) in maps() {
        let text = on_map("pm", &path);
        let mut total = 0usize;
        let mut exact = 0usize;
        let mut first = None;
        for line in text.lines() {
            if !is_kind(line, "pm_water_jump") {
                continue;
            }
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            total += 1;
            let mut pm = PlayerMove {
                velocity: bits3(&v, "velocity_in"),
                movedir: bits3(&v, "movedir"),
                waterjumptime: bits1(&v, "waterjumptime_in"),
                waterlevel: int_field(&v, "waterlevel_in"),
                flags: int_field(&v, "flags_in"),
                ..PlayerMove::default()
            };
            let cmd = UserCmd {
                msec: int_field(&v, "msec") as u8,
                ..UserCmd::default()
            };
            gs_pm::water_jump(&mut pm, &cmd);
            let want_wj = bits1(&v, "waterjumptime_out");
            let check = same("velocity", pm.velocity, bits3(&v, "velocity_out")).and_then(|()| {
                if pm.waterjumptime.to_bits() != want_wj.to_bits() {
                    return Err(format!(
                        "waterjumptime: got {:?}, want {want_wj:?}",
                        pm.waterjumptime
                    ));
                }
                let want = int_field(&v, "flags_out");
                if pm.flags != want {
                    return Err(format!("flags: got {}, want {want}", pm.flags));
                }
                Ok(())
            });
            match check {
                Ok(()) => exact += 1,
                Err(why) => {
                    first.get_or_insert_with(|| format!("{why} in {line}"));
                }
            }
        }
        eprintln!("{name} pm_water_jump: {total} cases, {exact} bit-exact");
        assert_eq!(
            total, TRACE_COUNT as usize,
            "{name} pm_water_jump: case count"
        );
        assert!(
            first.is_none(),
            "{name} pm_water_jump: first mismatch: {:?}",
            first
        );
    }
}

/// The CS movevars the recording driver sets. The game's movement settings of a case: the console
/// variables, the freeze time, the long jump module and the movement version, as the driver prints
/// them (`settings_out`). The defaults when the case has none.
fn settings(v: &Value) -> gs_pm::PmoveSettings {
    let Some(list) = v["settings"].as_array() else {
        return gs_pm::PmoveSettings::default();
    };
    let raw = |i: usize| list[i].as_u64().expect("a setting") as u32;
    let float = |i: usize| f32::from_bits(raw(i));
    gs_pm::PmoveSettings {
        flymove_method: float(0),
        stamina_restore_rate: float(1),
        unduck_method: float(2),
        freezetime_duck: float(3),
        freezetime_jump: float(4),
        jump_height: float(5),
        autobunnyhopping: float(6),
        enablebunnyhopping: float(7),
        longjump_cooldown: float(8),
        freeze_period: raw(9) != 0,
        longjump: raw(10) != 0,
        movement_version: {
            let [_, major, minor, patch] = raw(11).to_be_bytes();
            gs_pm::MovementVersion::parse(&format!("{major}.{minor}.{patch}"))
        },
    }
}

fn cs_move_vars() -> MoveVars {
    MoveVars {
        gravity: 800.0,
        stopspeed: 75.0,
        maxspeed: 320.0,
        accelerate: 5.0,
        airaccelerate: 10.0,
        friction: 4.0,
        edgefriction: 2.0,
        bounce: 1.0,
        stepsize: 18.0,
        maxvelocity: 2000.0,
        rollangle: 0.0,
        rollspeed: 0.0,
        footsteps: true,
        spectatormaxspeed: 500.0,
    }
}

/// Runs the Rust ground-walk function a pm line describes, and compares the
/// values the original function writes. Fields a function does not write are
/// not compared: the driver prints only the ones it writes.
fn check_ground_case(hull: &Physents, v: &Value) -> Result<(), String> {
    let mv = cs_move_vars();
    let mut pm = PlayerMove {
        origin: bits3(v, "origin_in"),
        velocity: bits3(v, "velocity_in"),
        onground: v
            .get("onground_in")
            .map_or(-1, |o| o.as_i64().expect("onground") as i32),
        frametime: v.get("frametime").map_or(0.0, |_| bits1(v, "frametime")),
        maxspeed: mv.maxspeed,
        movetype: gs_pm::MOVETYPE_WALK,
        settings: settings(v),
        ..PlayerMove::default()
    };
    match v["kind"].as_str().expect("kind") {
        "pm_categorize" => {
            // The standing hull's eye height, as the driver sets it (set_view).
            pm.view_ofs = [0.0, 0.0, 17.0];
            pm.movetype = int_field(v, "movetype") as u8;
            gs_pm::categorize_position(&mut pm, hull);
            same("origin", pm.origin, bits3(v, "origin_out"))?;
            same("velocity", pm.velocity, bits3(v, "velocity_out"))?;
            same(
                "basevelocity",
                pm.basevelocity,
                bits3(v, "basevelocity_out"),
            )?;
            let want = v["onground_out"].as_i64().expect("onground_out") as i32;
            if pm.onground != want {
                return Err(format!("onground: got {}, want {want}", pm.onground));
            }
            let want_level = int_field(v, "waterlevel_out");
            if pm.waterlevel != want_level {
                return Err(format!(
                    "waterlevel: got {}, want {want_level}",
                    pm.waterlevel
                ));
            }
            let want_type = int_field(v, "watertype_out");
            if pm.watertype != want_type {
                return Err(format!("watertype: got {}, want {want_type}", pm.watertype));
            }
            Ok(())
        }
        "pm_friction" => {
            gs_pm::friction(&mut pm, &mv, hull);
            same("velocity", pm.velocity, bits3(v, "velocity_out"))
        }
        "pm_fly_move" => {
            gs_pm::fly_move(&mut pm, &mv, hull);
            same("origin", pm.origin, bits3(v, "origin_out"))?;
            same("velocity", pm.velocity, bits3(v, "velocity_out"))
        }
        "pm_walk_move" => {
            let cmd = UserCmd {
                forwardmove: bits1(v, "forwardmove"),
                sidemove: bits1(v, "sidemove"),
                buttons: int_field(v, "buttons") as u16,
                ..UserCmd::default()
            };
            pm.fuser2 = bits1(v, "fuser2");
            pm.fuser3 = bits1(v, "fuser3");
            gs_pm::walk_move(
                &mut pm,
                &cmd,
                &mv,
                hull,
                bits3(v, "forward"),
                bits3(v, "right"),
            );
            same("origin", pm.origin, bits3(v, "origin_out"))?;
            same("velocity", pm.velocity, bits3(v, "velocity_out"))
        }
        other => Err(format!("unknown kind {other}")),
    }
}

/// The ground-walk functions against the original on each map. The traces the driver prints for the
/// same map are checked by `world_traces_match_the_recording`.
#[test]
fn ground_walk_matches_the_recording() {
    const KINDS: [&str; 4] = [
        "pm_categorize",
        "pm_friction",
        "pm_fly_move",
        "pm_walk_move",
    ];
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let hull = common::map_physents(&bsp);
        let text = on_map("pm", &path);
        let mut total = [0usize; 4];
        let mut exact = [0usize; 4];
        let mut first: [Option<String>; 4] = Default::default();
        for line in text.lines() {
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            let Some(k) = KINDS.iter().position(|&kind| kind == v["kind"]) else {
                continue;
            };
            total[k] += 1;
            match check_ground_case(&hull, &v) {
                Ok(()) => exact[k] += 1,
                Err(why) => {
                    first[k].get_or_insert_with(|| format!("{why} in {line}"));
                }
            }
        }
        for (k, kind) in KINDS.iter().enumerate() {
            eprintln!("{name} {kind}: {} cases, {} bit-exact", total[k], exact[k]);
            assert_eq!(total[k], TRACE_COUNT as usize, "{name} {kind}: case count");
            assert!(
                first[k].is_none(),
                "{name} {kind}: first mismatch: {:?}",
                first[k]
            );
        }
    }
}

/// Runs the Rust air move a pm_air_move line describes, and compares the origin,
/// the velocity and onground that the original leaves. The move does not write
/// onground, so it must come back as the -1 it went in with.
fn check_air_case(hull: &Physents, v: &Value) -> Result<(), String> {
    let mv = cs_move_vars();
    let mut pm = PlayerMove {
        origin: bits3(v, "origin_in"),
        velocity: bits3(v, "velocity_in"),
        onground: v["onground_in"].as_i64().expect("onground_in") as i32,
        frametime: bits1(v, "frametime"),
        maxspeed: mv.maxspeed,
        settings: settings(v),
        movetype: gs_pm::MOVETYPE_WALK,
        ..PlayerMove::default()
    };
    let cmd = UserCmd {
        forwardmove: bits1(v, "forwardmove"),
        sidemove: bits1(v, "sidemove"),
        ..UserCmd::default()
    };
    gs_pm::air_move(
        None,
        &mut pm,
        &cmd,
        &mv,
        hull,
        bits3(v, "forward"),
        bits3(v, "right"),
        &mut gs_pm::Silent::default(),
    );
    same("origin", pm.origin, bits3(v, "origin_out"))?;
    same("velocity", pm.velocity, bits3(v, "velocity_out"))?;
    let want = v["onground_out"].as_i64().expect("onground_out") as i32;
    if pm.onground == want {
        Ok(())
    } else {
        Err(format!("onground: got {}, want {want}", pm.onground))
    }
}

/// The air move against the original PM_AirMove on each map: 10,000 airborne cases
/// per map, each compared bit for bit.
#[test]
fn air_move_matches_the_recording() {
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let hull = common::map_physents(&bsp);
        let text = on_map("pm", &path);
        let mut total = 0usize;
        let mut exact = 0usize;
        let mut first = None;
        for line in text.lines() {
            if !is_kind(line, "pm_air_move") {
                continue;
            }
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            total += 1;
            match check_air_case(&hull, &v) {
                Ok(()) => exact += 1,
                Err(why) => {
                    first.get_or_insert_with(|| format!("{why} in {line}"));
                }
            }
        }
        eprintln!("{name} pm_air_move: {total} cases, {exact} bit-exact");
        assert_eq!(
            total, TRACE_COUNT as usize,
            "{name} pm_air_move: case count"
        );
        assert!(
            first.is_none(),
            "{name} pm_air_move: first mismatch: {:?}",
            first
        );
    }
}

fn int_field(v: &Value, key: &str) -> i32 {
    v[key]
        .as_i64()
        .unwrap_or_else(|| panic!("{key} is not an integer")) as i32
}

/// PM_Jump, with the inputs of the case, against the velocity, the
/// ground flag, the held jump and the stamina penalty it writes.
fn check_jump_case(v: &Value) -> Result<(), String> {
    let mv = cs_move_vars();
    let mut pm = PlayerMove {
        velocity: bits3(v, "velocity_in"),
        onground: int_field(v, "onground_in"),
        oldbuttons: int_field(v, "oldbuttons_in"),
        fuser2: bits1(v, "fuser2_in"),
        maxspeed: bits1(v, "maxspeed"),
        frametime: bits1(v, "frametime"),
        movetype: gs_pm::MOVETYPE_WALK,
        settings: settings(v),
        flags: int_field(v, "flags"),
        in_duck: int_field(v, "in_duck") != 0,
        fl_duck_time: bits1(v, "fl_duck_time"),
        fuser4: bits1(v, "fuser4_in"),
        iuser3: int_field(v, "iuser3"),
        dead: int_field(v, "dead") != 0,
        angles: bits3(v, "angles"),
        ..PlayerMove::default()
    };
    gs_pm::jump(
        None,
        &mut pm,
        &UserCmd {
            buttons: int_field(v, "buttons") as u16,
            ..UserCmd::default()
        },
        &mv,
        &mut gs_pm::Silent::default(),
    );
    same("velocity", pm.velocity, bits3(v, "velocity_out"))?;
    for (name, got, key) in [
        ("fuser4", pm.fuser4, "fuser4_out"),
        ("punchangle", pm.punchangle[0], "punch_out"),
    ] {
        let want = bits1(v, key);
        if got.to_bits() != want.to_bits() {
            return Err(format!("{name}: got {got:?}, want {want:?}"));
        }
    }
    let want = int_field(v, "onground_out");
    if pm.onground != want {
        return Err(format!("onground: got {}, want {want}", pm.onground));
    }
    let want = int_field(v, "oldbuttons_out");
    if pm.oldbuttons != want {
        return Err(format!("oldbuttons: got {}, want {want}", pm.oldbuttons));
    }
    let want = bits1(v, "fuser2_out");
    if pm.fuser2.to_bits() != want.to_bits() {
        return Err(format!("fuser2: got {:?}, want {want:?}", pm.fuser2));
    }
    Ok(())
}

/// PM_Jump against the original on each map: 10,000 seeded jumps per map, from the
/// ground or the air, with the held jump and the stamina penalty set at random.
#[test]
fn jump_matches_the_recording() {
    for (name, path) in maps() {
        let text = on_map("pm", &path);
        let mut total = 0usize;
        let mut exact = 0usize;
        let mut first = None;
        for line in text.lines() {
            if !is_kind(line, "pm_jump") {
                continue;
            }
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            total += 1;
            match check_jump_case(&v) {
                Ok(()) => exact += 1,
                Err(why) => {
                    first.get_or_insert_with(|| format!("{why} in {line}"));
                }
            }
        }
        eprintln!("{name} pm_jump: {total} cases, {exact} bit-exact");
        assert_eq!(total, TRACE_COUNT as usize, "{name} pm_jump: case count");
        assert!(
            first.is_none(),
            "{name} pm_jump: first mismatch: {:?}",
            first
        );
    }
}

/// PM_CalcRoll against the original on each map: 10,000 seeded cases with a nonzero
/// rollangle and rollspeed, so both sides of the rollspeed cut-off are hit.
#[test]
fn calc_roll_matches_the_recording() {
    for (name, path) in maps() {
        let text = on_map("pm", &path);
        let mut total = 0usize;
        let mut exact = 0usize;
        let mut first = None;
        for line in text.lines() {
            if !is_kind(line, "pm_calc_roll") {
                continue;
            }
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            total += 1;
            let got = gs_pm::calc_roll(
                bits3(&v, "angles"),
                bits3(&v, "velocity"),
                bits1(&v, "rollangle"),
                bits1(&v, "rollspeed"),
            );
            let want = bits1(&v, "roll");
            if got.to_bits() == want.to_bits() {
                exact += 1;
            } else {
                first.get_or_insert_with(|| format!("got {got:?}, want {want:?} in {line}"));
            }
        }
        eprintln!("{name} pm_calc_roll: {total} cases, {exact} bit-exact");
        assert_eq!(
            total, TRACE_COUNT as usize,
            "{name} pm_calc_roll: case count"
        );
        assert!(
            first.is_none(),
            "{name} pm_calc_roll: first mismatch: {:?}",
            first
        );
    }
}

/// PM_Duck alone on each map: the button held or not, the duck state, and the
/// timer at any point of the duck. Every output is compared bit for bit.
#[test]
fn duck_matches_the_recording() {
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let hulls = common::map_physents(&bsp);
        let text = on_map("pm", &path);
        let mut total = 0usize;
        let mut exact = 0usize;
        let mut ducked = 0usize;
        let mut first = None;
        for line in text.lines() {
            if !is_kind(line, "pm_duck") {
                continue;
            }
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            total += 1;
            let flags = v["flags"].as_i64().expect("flags") as i32;
            let mut pm = gs_pm::PlayerMove {
                origin: bits3(&v, "origin"),
                velocity: bits3(&v, "velocity"),
                onground: v["onground"].as_i64().expect("onground") as i32,
                flags,
                in_duck: v["in_duck"].as_i64().expect("in_duck") != 0,
                movetype: gs_pm::MOVETYPE_WALK,
                oldbuttons: v["oldbuttons"].as_i64().expect("oldbuttons") as i32,
                fl_duck_time: bits1(&v, "fl_duck_time"),
                view_ofs: bits3(&v, "view_ofs"),
                settings: settings(&v),
                iuser3: int_field(&v, "iuser3"),
                dead: int_field(&v, "dead") != 0,
                usehull: usize::from(flags & gs_pm::FL_DUCKING == gs_pm::FL_DUCKING),
                ..gs_pm::PlayerMove::default()
            };
            let mut cmd = gs_pm::UserCmd {
                msec: 0,
                viewangles: [0.0; 3],
                forwardmove: bits1(&v, "forwardmove"),
                sidemove: bits1(&v, "sidemove"),
                upmove: bits1(&v, "upmove"),
                lightlevel: 0,
                buttons: v["buttons"].as_u64().expect("buttons") as u16,
                impulse: 0,
            };
            let mut host = gs_pm::Silent::default();
            gs_pm::duck(None, &mut pm, &mut cmd, &hulls, &mut host);
            if pm.usehull == 1 {
                ducked += 1;
            }

            let ok = pm.origin == bits3(&v, "origin_out")
                && pm.onground as i64 == v["onground_out"].as_i64().expect("onground_out")
                && pm.flags as i64 == v["flags_out"].as_i64().expect("flags_out")
                && pm.in_duck as i64 == v["in_duck_out"].as_i64().expect("in_duck_out")
                && pm.oldbuttons as i64 == v["oldbuttons_out"].as_i64().expect("oldbuttons_out")
                && pm.usehull as i64 == v["usehull_out"].as_i64().expect("usehull_out")
                && pm.view_ofs == bits3(&v, "view_ofs_out")
                && pm.fl_duck_time.to_bits() == bits1(&v, "fl_duck_time_out").to_bits()
                && cmd.forwardmove.to_bits() == bits1(&v, "forwardmove_out").to_bits()
                && cmd.sidemove.to_bits() == bits1(&v, "sidemove_out").to_bits()
                && cmd.upmove.to_bits() == bits1(&v, "upmove_out").to_bits();
            if ok {
                exact += 1;
            } else {
                first.get_or_insert_with(|| format!("{pm:?} {cmd:?} in {line}"));
            }
        }
        eprintln!("{name} pm_duck: {total} cases, {exact} bit-exact, {ducked} with usehull 1");
        assert_eq!(total, TRACE_COUNT as usize, "{name} pm_duck: case count");
        assert!(
            first.is_none(),
            "{name} pm_duck: first mismatch: {:?}",
            first
        );
    }
}

/// Frames per sequence, as the recording runs them.
const SEQ_FRAMES: usize = 200;
/// Sequences per func_ladder moveent in the ladder test.
const LADDER_SEQUENCES: u32 = 12;
/// `CONTENTS_LADDER`, the skin of a func_ladder moveent.
const CONTENTS_LADDER: i32 = -16;

/// What one run of sequences counted, beside the bit-exact check.
#[derive(Default)]
struct SeqStats {
    frames: usize,
    exact: usize,
    /// Frames where the ladder test held the player at the frame's start.
    ladder_frames: usize,
    /// Frames that end with the player flown on a ladder (movetype FLY).
    fly_frames: usize,
    /// Sequences that the original would have run on an unset trace, and the frames
    /// they did not run.
    stops: usize,
    skipped_frames: usize,
    ducked_frames: usize,
    transitions: usize,
    levels: [usize; 4],
    jump_frames: usize,
    jump_starts: usize,
    /// Frames by what the original PM_CheckStuck did (the driver's `stuck` field): free,
    /// held, nudged with the origin kept, nudged with the origin moved, forced out of
    /// a player.
    stuck: [usize; 5],
    /// The table indices of the nudges that moved the origin.
    moved_from: Vec<i32>,
    /// The samples PM_PlaySound played, by name, and the draws and texture traces of the frames
    /// (the recording's events).
    sounds: std::collections::BTreeMap<String, usize>,
    draws: usize,
    traces: usize,
    named_traces: usize,
    /// Frames run with a player gravity or friction other than 1.
    ent_factor_frames: usize,
    /// Frames that end with a dead player as MOVETYPE_TOSS, MOVETYPE_BOUNCE and
    /// MOVETYPE_NONE, and the frames a tossed or bouncing body landed in (onground
    /// from -1 to a physent).
    toss_frames: usize,
    bounce_frames: usize,
    none_frames: usize,
    landings: usize,
    /// Frames where a tossed or bouncing body moved, beside landing or resting.
    toss_moved: usize,
    /// Dead players that died halfway into a duck.
    dead_ducks: usize,
    first: Option<String>,
}

/// One engine call of a sequence frame, in the order the recording's move made it (the frame's
/// `events`).
#[derive(Debug)]
enum SeqEvent {
    Random {
        lo: i32,
        hi: i32,
        v: i32,
    },
    Sound(String, [u32; 5]),
    Texture {
        ground: i32,
        start: [u32; 3],
        end: [u32; 3],
        name: Option<Vec<u8>>,
    },
}

fn parse_events(v: &Value) -> Vec<SeqEvent> {
    let u3 = |e: &Value, k: &str| bits3(e, k).map(f32::to_bits);
    v["events"]
        .as_array()
        .expect("events")
        .iter()
        .map(|e| match e["e"].as_str() {
            Some("random") => SeqEvent::Random {
                lo: int_field(e, "lo"),
                hi: int_field(e, "hi"),
                v: int_field(e, "v"),
            },
            Some("sound") => SeqEvent::Sound(
                e["sample"].as_str().expect("sample").to_owned(),
                [
                    int_field(e, "channel") as u32,
                    bits1(e, "volume").to_bits(),
                    bits1(e, "attenuation").to_bits(),
                    int_field(e, "flags") as u32,
                    int_field(e, "pitch") as u32,
                ],
            ),
            Some("texture") => SeqEvent::Texture {
                ground: int_field(e, "ground"),
                start: u3(e, "start"),
                end: u3(e, "end"),
                name: e["name"].as_str().map(|s| s.bytes().collect()),
            },
            other => panic!("unknown event {other:?}"),
        })
        .collect()
}

/// The engine services of a replayed frame: each call must be the next event the recording
/// recorded, with the same arguments bit for bit. A draw returns the original's value and a texture
/// trace the original's name, so the Rust move goes on from the same state. The statics (texture
/// table, iSkipStep, the texture type) live for the whole run, as the game library's do.
#[derive(Default)]
struct Replay {
    events: Vec<SeqEvent>,
    next: std::cell::Cell<usize>,
    bad: std::cell::RefCell<Option<String>>,
    statics: gs_pm::PmStatics,
}

impl Replay {
    fn take(&self, what: &str) -> Option<&SeqEvent> {
        let i = self.next.get();
        self.next.set(i + 1);
        let e = self.events.get(i);
        if e.is_none() {
            self.fail(format!("{what}: no event {i} in the original"));
        }
        e
    }

    fn fail(&self, why: String) {
        self.bad.borrow_mut().get_or_insert(why);
    }
}

impl gs_pm::PmHost for Replay {
    fn random_long(&mut self, low: i32, high: i32) -> i32 {
        match self.take("RandomLong") {
            Some(&SeqEvent::Random { lo, hi, v }) if (lo, hi) == (low, high) => v,
            e => {
                let e = format!("{e:?}");
                self.fail(format!("RandomLong({low}, {high}), the original {e}"));
                low
            }
        }
    }

    fn play_sound(
        &mut self,
        channel: i32,
        sample: &'static str,
        volume: f32,
        attenuation: f32,
        flags: i32,
        pitch: i32,
    ) {
        let got = [
            channel as u32,
            volume.to_bits(),
            attenuation.to_bits(),
            flags as u32,
            pitch as u32,
        ];
        match self.take("PM_PlaySound") {
            Some(SeqEvent::Sound(s, args)) if s == sample && *args == got => {}
            e => {
                let e = format!("{e:?}");
                self.fail(format!(
                    "PM_PlaySound({channel}, {sample}, {volume}, {attenuation}, {flags}, {pitch}), the original {e}"
                ));
            }
        }
    }

    fn trace_texture(
        &self,
        ground: i32,
        start: [f32; 3],
        end: [f32; 3],
    ) -> Option<std::borrow::Cow<'_, [u8]>> {
        match self.take("PM_TraceTexture") {
            Some(SeqEvent::Texture {
                ground: g,
                start: s,
                end: e,
                name,
            }) if *g == ground && *s == start.map(f32::to_bits) && *e == end.map(f32::to_bits) => {
                name.as_deref().map(std::borrow::Cow::Borrowed)
            }
            e => {
                let e = format!("{e:?}");
                self.fail(format!(
                    "PM_TraceTexture({ground}, {start:?}, {end:?}), the original {e}"
                ));
                None
            }
        }
    }

    fn texture_type(&mut self, name: &[u8]) -> u8 {
        self.statics.textures.find(name)
    }

    fn skip_step(&mut self) -> &mut i32 {
        &mut self.statics.skip_step
    }

    fn engine(&mut self) -> Option<&mut dyn gs_hooks::surface::EngineApi> {
        None
    }

    fn player(&self) -> u16 {
        0
    }
}

/// FL_ONGROUND: PM_Move sets it from onground, and SV_FinishPMove writes it again on the edict. The
/// port writes it there only (`finish_pmove` of gs-engine).
const FL_ONGROUND: i32 = 1 << 9;

/// SOLID_SLIDEBOX, the solid SV_CopyEdictToPhysent gives a player.
const SOLID_SLIDEBOX: i32 = 3;

/// The physents of the map with the player box the recording's pm_stuck adds at `origin`: a
/// model-less physent with the standing hull, info 1 and the player flag.
fn with_player_box(bsp: &Bsp, origin: [f32; 3]) -> Physents<'_> {
    let mut list = common::map_physents(bsp);
    list.push(gs_pm::Physent {
        model: None,
        model_bsp: None,
        origin,
        angles: [0.0; 3],
        solid: SOLID_SLIDEBOX,
        skin: 0,
        info: 1,
        mins: gs_pm::PLAYER_MINS[0],
        maxs: gs_pm::PLAYER_MAXS[0],
        studio: false,
        player: true,
    })
    .expect("a box has no model");
    list
}

/// Replays the sequences of the recording's `module` on `path`. Each sequence starts from the
/// recording state. The Rust side runs the frames itself and carries onground, oldbuttons, fuser2
/// and movetype into the next frame, as SV_SetupPMove and SV_FinishPMove do (oldbuttons is the
/// command's buttons). Every frame's result must match the original bit for bit.
fn replay_sequences(module: &str, path: &Path) -> SeqStats {
    let bsp = Bsp::parse(&std::fs::read(path).expect("read map")).expect("parse map");
    let hull = common::map_physents(&bsp);
    let text = on_map(module, path);
    let mut mv = cs_move_vars();
    let mut state: Option<PlayerMove> = None;
    let mut st = SeqStats::default();
    let mut host = Replay::default();
    let mut frame_index = 0usize;
    let mut prev_ducked = false;
    let mut prev_jump = false;
    // The sequence's v.gravity and v.friction.
    let mut ent_gravity = 1.0f32;
    let mut ent_friction = 1.0f32;
    // The push on the player, the same in each frame.
    let mut ent_base = [0.0f32; 3];
    // The sequence's pmove->dead (pm_toss; the other modules walk alive).
    let mut ent_dead = false;
    // The sequence's settings, and the edict's iuser3 and fuser3.
    let mut ent_settings = gs_pm::PmoveSettings::default();
    let (mut ent_iuser3, mut ent_fuser3) = (0, 0.0f32);
    // The player box of the next sequence (pm_stuck), and the list with it.
    let mut next_box: Option<[f32; 3]> = None;
    let mut boxed: Option<Physents> = None;
    for line in text.lines() {
        let v: Value = serde_json::from_str(line).expect("recorded JSON line");
        match v["kind"].as_str() {
            Some("pm_stuck_box") => next_box = Some(bits3(&v, "origin")),
            // The test's materials.txt, loaded as PM_InitTextureTypes loads it.
            Some("pm_materials") => {
                let hex = v["hex"].as_str().expect("hex");
                let file: Vec<u8> = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex byte"))
                    .collect();
                host.statics.textures = gs_pm::TextureTypes::parse(&file);
                assert_eq!(
                    host.statics.textures.len(),
                    int_field(&v, "textures") as usize,
                    "materials.txt: texture count"
                );
            }
            Some("pm_sequence_start") => {
                boxed = next_box.take().map(|o| with_player_box(&bsp, o));
                ent_gravity = bits1(&v, "gravity");
                ent_friction = bits1(&v, "friction");
                ent_dead = int_field(&v, "dead") != 0;
                ent_base = bits3(&v, "basevelocity");
                let vars = v["movevars"].as_array().expect("movevars");
                let var = |i: usize| f32::from_bits(vars[i].as_u64().expect("bits") as u32);
                mv = MoveVars {
                    gravity: var(0),
                    stopspeed: var(1),
                    maxspeed: var(2),
                    accelerate: var(3),
                    airaccelerate: var(4),
                    friction: var(5),
                    edgefriction: var(6),
                    stepsize: var(7),
                    rollangle: var(8),
                    rollspeed: var(9),
                    ..cs_move_vars()
                };
                ent_settings = settings(&v);
                ent_iuser3 = int_field(&v, "iuser3");
                ent_fuser3 = bits1(&v, "fuser3");
                state = Some(PlayerMove {
                    origin: bits3(&v, "origin"),
                    velocity: bits3(&v, "velocity"),
                    onground: int_field(&v, "onground"),
                    movetype: int_field(&v, "movetype") as u8,
                    in_duck: int_field(&v, "in_duck") != 0,
                    fl_duck_time: int_field(&v, "fl_duck_time") as f32,
                    clientmaxspeed: mv.maxspeed,
                    ..PlayerMove::default()
                });
                st.dead_ducks += usize::from(ent_dead && int_field(&v, "in_duck") != 0);
                mv.footsteps = int_field(&v, "footsteps") != 0;
                frame_index = 0;
                prev_ducked = false;
                prev_jump = false;
            }
            Some("pm_sequence") => {
                st.frames += 1;
                let mut pm = state.expect("a frame before its sequence start");
                // SV_SetupPMove: the edict's gravity and friction each frame. The ladder's zeroed
                // gravity is not kept.
                pm.gravity = ent_gravity;
                pm.basevelocity = ent_base;
                pm.friction = gs_pm::EntFriction(ent_friction);
                pm.dead = ent_dead;
                pm.settings = ent_settings;
                pm.iuser3 = ent_iuser3;
                pm.fuser3 = ent_fuser3;
                if ent_gravity != 1.0 || ent_friction != 1.0 {
                    st.ent_factor_frames += 1;
                }
                // SV_SetupPMove: the hull follows the ducked flag.
                pm.usehull = if pm.flags & gs_pm::FL_DUCKING != 0 {
                    1
                } else {
                    0
                };
                let cmd = UserCmd {
                    msec: int_field(&v, "msec") as u8,
                    viewangles: bits3(&v, "viewangles"),
                    forwardmove: bits1(&v, "forwardmove"),
                    sidemove: bits1(&v, "sidemove"),
                    upmove: bits1(&v, "upmove"),
                    buttons: int_field(&v, "buttons") as u16,
                    ..UserCmd::default()
                };
                // The engine's clock for this frame, as the driver printed it.
                pm.realtime = f64::from_bits(
                    v["realtime_bits"]
                        .as_u64()
                        .expect("realtime_bits in a frame"),
                );
                let last_in = pm.stuck.last;
                let (origin_in, onground_in) = (pm.origin, pm.onground);
                // A multiplayer server, and the frame's engine calls.
                pm.multiplayer = true;
                host.events = parse_events(&v);
                host.next.set(0);
                *host.bad.borrow_mut() = None;
                gs_pm::player_move(
                    &mut pm,
                    cmd,
                    &mv,
                    boxed.as_ref().unwrap_or(&hull),
                    &mut host,
                );
                for e in &host.events {
                    match e {
                        SeqEvent::Random { .. } => st.draws += 1,
                        SeqEvent::Sound(sample, _) => {
                            *st.sounds.entry(sample.clone()).or_default() += 1;
                        }
                        SeqEvent::Texture { name, .. } => {
                            st.traces += 1;
                            st.named_traces += usize::from(name.is_some());
                        }
                    }
                }
                let check: Result<(), String> = (|| {
                    if let Some(why) = host.bad.borrow_mut().take() {
                        return Err(why);
                    }
                    if host.next.get() != host.events.len() {
                        return Err(format!(
                            "engine calls: got {}, the original made {}",
                            host.next.get(),
                            host.events.len()
                        ));
                    }
                    let want = int_field(&v, "step_time_out");
                    if pm.fl_time_step_sound != want {
                        return Err(format!(
                            "flTimeStepSound: got {}, want {want}",
                            pm.fl_time_step_sound
                        ));
                    }
                    let want = int_field(&v, "step_left_out");
                    if pm.i_step_left != want {
                        return Err(format!("iStepLeft: got {}, want {want}", pm.i_step_left));
                    }
                    // The edict keeps flSwimTime as an int.
                    let want = int_field(&v, "swim_time_out");
                    if pm.fl_swim_time as i32 != want {
                        return Err(format!("flSwimTime: got {}, want {want}", pm.fl_swim_time));
                    }
                    let want = bits1(&v, "fall_out");
                    if pm.fl_fall_velocity.to_bits() != want.to_bits() {
                        return Err(format!(
                            "flFallVelocity: got {:?}, want {want:?}",
                            pm.fl_fall_velocity
                        ));
                    }
                    same("punchangle", pm.punchangle, bits3(&v, "punch_out"))?;
                    // The type of the frame's last texture trace; a frame with none
                    // leaves the type of an earlier move, which no one reads.
                    let traced = host
                        .events
                        .iter()
                        .any(|e| matches!(e, SeqEvent::Texture { .. }));
                    let want = int_field(&v, "texture_type_out");
                    if traced && i32::from(pm.chtexturetype) != want {
                        return Err(format!(
                            "chtexturetype: got {}, want {want}",
                            pm.chtexturetype
                        ));
                    }
                    same("origin", pm.origin, bits3(&v, "origin_out"))?;
                    same("velocity", pm.velocity, bits3(&v, "velocity_out"))?;
                    let want = int_field(&v, "onground_out");
                    if pm.onground != want {
                        return Err(format!("onground: got {}, want {want}", pm.onground));
                    }
                    let want = int_field(&v, "oldbuttons_out");
                    if i32::from(cmd.buttons) != want {
                        return Err(format!("oldbuttons: got {}, want {want}", cmd.buttons));
                    }
                    let want = int_field(&v, "movetype_out");
                    if i32::from(pm.movetype) != want {
                        return Err(format!("movetype: got {}, want {want}", pm.movetype));
                    }
                    let want = int_field(&v, "waterlevel_out");
                    if pm.waterlevel != want {
                        return Err(format!("waterlevel: got {}, want {want}", pm.waterlevel));
                    }
                    let want = bits1(&v, "waterjumptime_out");
                    if pm.waterjumptime.to_bits() != want.to_bits() {
                        return Err(format!(
                            "waterjumptime: got {:?}, want {want:?}",
                            pm.waterjumptime
                        ));
                    }
                    let want = bits3(&v, "movedir_out");
                    if (0..3).any(|k| pm.movedir[k].to_bits() != want[k].to_bits()) {
                        return Err(format!("movedir: got {:?}, want {want:?}", pm.movedir));
                    }
                    let want = bits1(&v, "fuser2_out");
                    if pm.fuser2.to_bits() != want.to_bits() {
                        return Err(format!("fuser2: got {:?}, want {want:?}", pm.fuser2));
                    }
                    let want = bits1(&v, "fuser4_out");
                    if pm.fuser4.to_bits() != want.to_bits() {
                        return Err(format!("fuser4: got {:?}, want {want:?}", pm.fuser4));
                    }
                    let want = int_field(&v, "flags_out") & !FL_ONGROUND;
                    if pm.flags != want {
                        return Err(format!("flags: got {}, want {want}", pm.flags));
                    }
                    let want = int_field(&v, "in_duck_out") != 0;
                    if pm.in_duck != want {
                        return Err(format!("in_duck: got {}, want {want}", pm.in_duck));
                    }
                    // The edict keeps flDuckTime as an int.
                    let want = int_field(&v, "fl_duck_time_out");
                    if pm.fl_duck_time as i32 != want {
                        return Err(format!(
                            "fl_duck_time: got {}, want {want}",
                            pm.fl_duck_time
                        ));
                    }
                    same("view_ofs", pm.view_ofs, bits3(&v, "view_ofs_out"))?;
                    same("angles", pm.angles, bits3(&v, "angles_out"))?;
                    let want = int_field(&v, "stuck_last_out");
                    if pm.stuck.last != want {
                        return Err(format!("stuck cursor: got {}, want {want}", pm.stuck.last));
                    }
                    Ok(())
                })();
                match check {
                    Ok(()) => st.exact += 1,
                    Err(why) => {
                        st.first
                            .get_or_insert_with(|| format!("frame {frame_index}: {why} in {line}"));
                    }
                }
                st.ladder_frames += usize::from(int_field(&v, "ladder") != 0);
                st.fly_frames += usize::from(pm.movetype == gs_pm::MOVETYPE_FLY);
                if pm.dead {
                    let tossed =
                        matches!(pm.movetype, gs_pm::MOVETYPE_TOSS | gs_pm::MOVETYPE_BOUNCE);
                    st.toss_frames += usize::from(pm.movetype == gs_pm::MOVETYPE_TOSS);
                    st.bounce_frames += usize::from(pm.movetype == gs_pm::MOVETYPE_BOUNCE);
                    st.none_frames += usize::from(pm.movetype == gs_pm::MOVETYPE_NONE);
                    st.landings += usize::from(tossed && onground_in == -1 && pm.onground != -1);
                    st.toss_moved += usize::from(tossed && pm.origin != origin_in);
                }
                let ducked = pm.flags & gs_pm::FL_DUCKING != 0;
                st.ducked_frames += usize::from(ducked);
                st.transitions += usize::from(ducked != prev_ducked);
                prev_ducked = ducked;
                st.levels[(pm.waterlevel as usize).min(3)] += 1;
                let jumping = pm.flags & gs_pm::FL_WATERJUMP != 0;
                st.jump_frames += usize::from(jumping);
                st.jump_starts += usize::from(jumping && !prev_jump);
                prev_jump = jumping;
                let stuck = int_field(&v, "stuck");
                if let Ok(k) = usize::try_from(stuck) {
                    st.stuck[k] += 1;
                }
                if stuck == 3 {
                    st.moved_from.push(last_in);
                }
                // The carry into the next frame, as the engine does it: flDuckTime
                // is written back as an int.
                state = Some(PlayerMove {
                    origin: pm.origin,
                    velocity: pm.velocity,
                    onground: pm.onground,
                    oldbuttons: i32::from(cmd.buttons),
                    fuser2: pm.fuser2,
                    fuser4: pm.fuser4,
                    waterjumptime: pm.waterjumptime,
                    movedir: pm.movedir,
                    flags: pm.flags,
                    in_duck: pm.in_duck,
                    fl_duck_time: (pm.fl_duck_time as i32) as f32,
                    view_ofs: pm.view_ofs,
                    movetype: pm.movetype,
                    // The stuck state is the player's, and the water level and type are carried by
                    // the edict, as the driver carries them.
                    stuck: pm.stuck,
                    waterlevel: pm.waterlevel,
                    watertype: pm.watertype,
                    // The sound timers, the foot, the fall speed and the punch; flSwimTime goes
                    // back as an int.
                    fl_time_step_sound: pm.fl_time_step_sound,
                    i_step_left: pm.i_step_left,
                    fl_swim_time: (pm.fl_swim_time as i32) as f32,
                    fl_fall_velocity: pm.fl_fall_velocity,
                    punchangle: pm.punchangle,
                    clientmaxspeed: mv.maxspeed,
                    ..PlayerMove::default()
                });
                frame_index += 1;
            }
            Some("pm_sequence_stop") => {
                st.stops += 1;
                st.skipped_frames += SEQ_FRAMES - int_field(&v, "frame") as usize;
                state = None;
            }
            _ => {}
        }
    }
    st
}

/// The walk path on each map: 50 sequences of 200 frames of random commands, with random buttons
/// (IN_JUMP among them). The ladder test and the ladder move run on every frame, so a walk that
/// reaches a func_ladder is checked too. Each frame's PM_PlaySound calls, RandomLong draws and
/// texture traces must come in the original's order with the original's values (PM_UpdateStepSound;
/// PM_CheckFalling; PM_PlayWaterSounds), and flTimeStepSound, iStepLeft, flSwimTime, flFallVelocity
/// and punchangle must match after it. A third of the sequences run under player gravity 0.5 and
/// friction 0.25, a third under gravity 0 (read as 1) and friction 1.5.
#[test]
fn walk_sequence_matches_the_recording() {
    for (name, path) in maps() {
        let st = replay_sequences("pm", &path);
        eprintln!(
            "{name} walk sequence: {} frames, {} bit-exact",
            st.frames, st.exact
        );
        eprintln!(
            "{name} walk sequence: {} ducked frames, {} duck/unduck transitions",
            st.ducked_frames, st.transitions
        );
        eprintln!(
            "{name} walk sequence: waterlevel 0/1/2/3 frames = {:?}, {} water-jump frames, {} water jumps started",
            st.levels, st.jump_frames, st.jump_starts
        );
        eprintln!(
            "{name} walk sequence: {} frames on a ladder test, {} flown (FLY)",
            st.ladder_frames, st.fly_frames
        );
        eprintln!(
            "{name} walk sequence: {} draws, {} texture traces ({} named), sounds {:?}",
            st.draws, st.traces, st.named_traces, st.sounds
        );
        eprintln!(
            "{name} walk sequence: {} frames under a player gravity or friction not 1",
            st.ent_factor_frames
        );
        assert!(
            st.ent_factor_frames > 0,
            "{name} walk sequence: no frame ran with a player gravity or friction"
        );
        assert!(
            st.draws > 0 && st.named_traces > 0 && !st.sounds.is_empty(),
            "{name} walk sequence: no step sound was checked"
        );
        let heard = |prefix: &str| st.sounds.keys().any(|s| s.starts_with(prefix));
        if name == "testroom" {
            assert!(heard("player/pl_metal"), "testroom: no metal step");
        }
        if name == "watertest" {
            assert!(
                st.levels[1] + st.levels[2] + st.levels[3] > 0,
                "watertest: no water frame"
            );
            assert!(heard("player/pl_wade"), "watertest: no wade sound");
        }
        assert_eq!(
            st.frames + st.skipped_frames,
            15 * SEQ_FRAMES,
            "{name} walk sequence: frame count"
        );
        assert!(
            st.first.is_none(),
            "{name} walk sequence: first mismatch: {:?}",
            st.first
        );
    }
}

/// The ladder sequences on laddertest: each func_ladder gets LADDER_SEQUENCES
/// sequences of 200 frames, from points that the ladder test holds, facing the
/// ladder, with forward, back, jump, duck and strafe buttons at random. Every frame
/// must match the original bit for bit, and the players must be flown (FLY) on a ladder
/// in a real share of the commands.
#[test]
fn ladder_sequence_matches_the_recording() {
    let path = repo_root().join("testdata/maps/laddertest.bsp");
    let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
    let ladders = common::map_physents(&bsp)
        .moveents()
        .iter()
        .filter(|pe| pe.skin == CONTENTS_LADDER)
        .count();
    assert!(ladders > 0, "laddertest has no func_ladder moveent");
    let st = replay_sequences("pm_ladder", &path);
    let want = ladders * LADDER_SEQUENCES as usize * SEQ_FRAMES;
    eprintln!(
        "laddertest ladder sequences: {ladders} ladders, {} frames, {} bit-exact",
        st.frames, st.exact
    );
    eprintln!(
        "laddertest ladder sequences: {} frames on a ladder, {} flown (FLY) = {:.1}%",
        st.ladder_frames,
        st.fly_frames,
        100.0 * st.fly_frames as f64 / st.frames as f64
    );
    eprintln!(
        "laddertest ladder sequences: {} sequences stopped where the original reads an unset trace, {} frames not run",
        st.stops, st.skipped_frames
    );
    eprintln!(
        "laddertest ladder sequences: {} draws, sounds {:?}",
        st.draws, st.sounds
    );
    assert_eq!(
        st.frames + st.skipped_frames,
        want,
        "laddertest ladder sequences: frame count"
    );
    assert!(
        st.ladder_frames * 10 > st.frames,
        "laddertest: {} of {} frames on a ladder",
        st.ladder_frames,
        st.frames
    );
    assert!(st.fly_frames > 0, "laddertest: no command flew on a ladder");
    assert!(
        st.sounds.keys().any(|s| s.starts_with("player/pl_ladder")),
        "laddertest: no ladder step sound"
    );
    assert!(
        st.first.is_none(),
        "laddertest ladder sequences: first mismatch: {:?}",
        st.first
    );
}

/// rgv3tStuckTable as the original PM_CreateStuckTable builds it: all 54 offsets, bit for bit.
#[test]
fn stuck_table_matches_the_recording() {
    let text = recorded("pm_stuck_table-testroom");
    let mut n = 0;
    for line in text.lines() {
        if !is_kind(line, "pm_stuck_table") {
            continue;
        }
        let v: Value = serde_json::from_str(line).expect("recorded JSON line");
        let i = int_field(&v, "i") as usize;
        let want = bits3(&v, "offset");
        let got = gs_pm::STUCK_TABLE[i];
        assert!(
            (0..3).all(|k| got[k].to_bits() == want[k].to_bits()),
            "stuck table [{i}]: got {got:?}, want {want:?}"
        );
        n += 1;
    }
    assert_eq!(n, gs_pm::STUCK_TABLE.len(), "stuck table entries");
}

/// Stuck sequences per map: the recording's pm_stuck starts the player a little inside a brush,
/// inside a player box, or in an inside corner of two walls.
const STUCK_SEQUENCES: u32 = 12;

/// The sequences of pm_stuck on each map: every frame matches the original bit for bit,
/// the stuck cursor included, and the frames cover each thing PM_CheckStuck does:
/// hold the player, nudge it free with the origin kept (an offset in the first half of
/// the table) and with the origin moved (the second half, index 27 and over), and
/// force it out of a player while flailing.
#[test]
fn stuck_sequence_matches_the_recording() {
    for (name, path) in maps() {
        let st = replay_sequences("pm_stuck", &path);
        eprintln!(
            "{name} stuck sequences: {} frames, {} bit-exact, free/held/kept/moved/flail = {:?}, moved from {:?}",
            st.frames, st.exact, st.stuck, st.moved_from
        );
        assert_eq!(
            st.frames + st.skipped_frames,
            STUCK_SEQUENCES as usize * SEQ_FRAMES,
            "{name} stuck sequences: frame count"
        );
        assert!(
            st.first.is_none(),
            "{name} stuck sequences: first mismatch: {:?}",
            st.first
        );
        assert!(
            st.stuck.iter().all(|&n| n > 0),
            "{name}: a PM_CheckStuck outcome is never reached: {:?}",
            st.stuck
        );
        assert!(
            st.moved_from.iter().all(|&i| i >= 27),
            "{name}: an origin moved from index under 27: {:?}",
            st.moved_from
        );
    }
}

/// Dead and tossed sequences per map (the recording's pm_toss): a sixth each of a dead
/// MOVETYPE_TOSS, MOVETYPE_BOUNCE, MOVETYPE_NONE and MOVETYPE_WALK, and a living MOVETYPE_NONE and
/// MOVETYPE_NOCLIP, from open points and water points.
const TOSS_SEQUENCES: u32 = 12;

/// The sequences of pm_toss on each map: PM_Physics_Toss and the MOVETYPE_NONE arm of PM_PlayerMove
/// match the original bit for bit, frame by frame. A dead player keeps its movetype, so the frames
/// cover tossed and bouncing bodies that fly and land, and a dead NONE player that never moves; a
/// living NONE player is reset to WALK before the switch and walks.
#[test]
fn toss_sequence_matches_the_recording() {
    for (name, path) in maps() {
        let st = replay_sequences("pm_toss", &path);
        eprintln!(
            "{name} toss sequences: {} frames, {} bit-exact, toss/bounce/none = {}/{}/{}, {} landings, {} moved",
            st.frames, st.exact, st.toss_frames, st.bounce_frames, st.none_frames, st.landings, st.toss_moved
        );
        assert_eq!(
            st.frames + st.skipped_frames,
            TOSS_SEQUENCES as usize * SEQ_FRAMES,
            "{name} toss sequences: frame count"
        );
        assert!(
            st.first.is_none(),
            "{name} toss sequences: first mismatch: {:?}",
            st.first
        );
        assert!(
            st.toss_frames > 0 && st.bounce_frames > 0 && st.none_frames > 0,
            "{name}: a dead movetype is never run"
        );
        assert!(
            st.landings > 0 && st.toss_moved > 0,
            "{name}: no tossed body flew and landed"
        );
        assert!(st.dead_ducks > 0, "{name}: nobody died while ducking");
    }
}

/// Observer sequences per map (the recording's pm_spect): half roaming, a quarter in a tracking
/// mode, a quarter with `pmove->spectator` set.
const SPECT_SEQUENCES: u32 = 8;

/// A player physent as SV_CopyEdictToPhysent makes it, as the recording's pm_spect adds it.
fn spect_player_box(info: i32, origin: [f32; 3], angles: [f32; 3]) -> gs_pm::Physent {
    gs_pm::Physent {
        model: None,
        model_bsp: None,
        origin,
        angles,
        solid: SOLID_SLIDEBOX,
        skin: 0,
        info,
        mins: gs_pm::PLAYER_MINS[0],
        maxs: gs_pm::PLAYER_MAXS[0],
        studio: false,
        player: true,
    }
}

/// The observer sequences of the recording's pm_spect on each map, run through `player_move`:
/// PM_PlayerMove's observer branch, with PM_SpectatorMove. A roaming observer (OBS_ROAMING) flies
/// from a point often inside a brush, with friction, acceleration and the spectator speed cap; a
/// tracking one takes its target's physent origin and angles each frame, and stays put when iuser2
/// names no physent. Origin, velocity, angles, onground and the water level and type match the
/// original bit for bit in every frame. PM_ReduceTimers runs before the observer branch: the step
/// and swim timers and the foot match too, and the branch makes the engine calls the original makes
/// (none: no draw, sound or texture trace).
#[test]
fn spectator_sequence_matches_the_recording() {
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let text = on_map("pm_spect", &path);
        let mut mv = cs_move_vars();
        let mut start: Option<Value> = None;
        let mut pm = PlayerMove::default();
        let mut host = Replay::default();
        let (mut frames, mut moved, mut tracked, mut held, mut clamped) = (0, 0, 0, 0, 0);
        let (mut step_ran_down, mut swim_ran_down, mut events) = (0, 0, 0);
        let mut first: Option<String> = None;
        for line in text.lines() {
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            match v["kind"].as_str() {
                Some("pm_spect_start") => {
                    mv.spectatormaxspeed = bits1(&v, "spectatormaxspeed");
                    clamped += usize::from(mv.spectatormaxspeed < 500.0);
                    pm = PlayerMove {
                        origin: bits3(&v, "origin"),
                        velocity: bits3(&v, "velocity"),
                        onground: int_field(&v, "onground"),
                        fl_time_step_sound: int_field(&v, "step_time"),
                        i_step_left: int_field(&v, "step_left"),
                        fl_swim_time: int_field(&v, "swim_time") as f32,
                        ..PlayerMove::default()
                    };
                    start = Some(v);
                }
                Some("pm_spect") => {
                    frames += 1;
                    let s = start.as_ref().expect("a frame before its sequence start");
                    let target = int_field(s, "target");
                    let mut list = common::map_physents(&bsp);
                    let angles = bits3(&v, "target_angles");
                    for (info, key) in [(target, "target_origin"), (target + 1, "other_origin")] {
                        list.push(spect_player_box(info, bits3(&v, key), angles))
                            .expect("a box has no model");
                    }
                    // SV_SetupPMove: the carry, and the observer state of the edict.
                    pm = PlayerMove {
                        origin: pm.origin,
                        velocity: pm.velocity,
                        onground: pm.onground,
                        fl_time_step_sound: pm.fl_time_step_sound,
                        i_step_left: pm.i_step_left,
                        fl_swim_time: pm.fl_swim_time,
                        movetype: gs_pm::MOVETYPE_NONE,
                        clientmaxspeed: mv.maxspeed,
                        spectator: int_field(s, "spectator") != 0,
                        deadflag: int_field(s, "deadflag"),
                        iuser1: int_field(s, "iuser1"),
                        iuser2: int_field(&v, "iuser2"),
                        iuser3: int_field(s, "iuser3"),
                        fuser3: bits1(s, "fuser3"),
                        settings: settings(s),
                        ..PlayerMove::default()
                    };
                    let before = pm.origin;
                    let timers_before = (pm.fl_time_step_sound, pm.fl_swim_time);
                    pm.multiplayer = true;
                    host.events = parse_events(&v);
                    host.next.set(0);
                    *host.bad.borrow_mut() = None;
                    events += host.events.len();
                    let cmd = UserCmd {
                        msec: int_field(&v, "msec") as u8,
                        viewangles: bits3(&v, "viewangles"),
                        forwardmove: bits1(&v, "forwardmove"),
                        sidemove: bits1(&v, "sidemove"),
                        upmove: bits1(&v, "upmove"),
                        buttons: int_field(&v, "buttons") as u16,
                        ..UserCmd::default()
                    };
                    gs_pm::player_move(&mut pm, cmd, &mv, &list, &mut host);
                    let check: Result<(), String> = (|| {
                        if let Some(why) = host.bad.borrow_mut().take() {
                            return Err(why);
                        }
                        if host.next.get() != host.events.len() {
                            return Err(format!(
                                "engine calls: got {}, the original made {}",
                                host.next.get(),
                                host.events.len()
                            ));
                        }
                        // The edict keeps flSwimTime as an int.
                        for (got, key) in [
                            (pm.fl_time_step_sound, "step_time_out"),
                            (pm.i_step_left, "step_left_out"),
                            (pm.fl_swim_time as i32, "swim_time_out"),
                        ] {
                            let want = int_field(&v, key);
                            if got != want {
                                return Err(format!("{key}: got {got}, want {want}"));
                            }
                        }
                        same("origin", pm.origin, bits3(&v, "origin_out"))?;
                        same("velocity", pm.velocity, bits3(&v, "velocity_out"))?;
                        same("angles", pm.angles, bits3(&v, "angles_out"))?;
                        for (got, key) in [
                            (pm.onground, "onground_out"),
                            (pm.waterlevel, "waterlevel_out"),
                            (pm.watertype, "watertype_out"),
                        ] {
                            let want = int_field(&v, key);
                            if got != want {
                                return Err(format!("{key}: got {got}, want {want}"));
                            }
                        }
                        Ok(())
                    })();
                    if let Err(why) = check {
                        first.get_or_insert_with(|| format!("{why} in {line}"));
                    }
                    step_ran_down += usize::from(pm.fl_time_step_sound < timers_before.0);
                    swim_ran_down += usize::from(pm.fl_swim_time < timers_before.1);
                    if pm.iuser1 == gs_pm::OBS_ROAMING {
                        moved += usize::from(pm.origin != before);
                    } else if pm.origin == bits3(&v, "target_origin") {
                        tracked += 1;
                    } else if pm.origin == before {
                        held += 1;
                    }
                }
                _ => {}
            }
        }
        eprintln!(
            "{name} observer sequences: {frames} frames, {moved} roaming moves, {tracked} tracked, {held} kept without a target, {clamped} sequences under the 500 cap, timers run down {step_ran_down} step / {swim_ran_down} swim, {events} engine calls"
        );
        assert_eq!(
            frames,
            SPECT_SEQUENCES as usize * SEQ_FRAMES,
            "{name}: frame count"
        );
        assert!(
            first.is_none(),
            "{name} observer: first mismatch: {first:?}"
        );
        assert!(
            moved > 0 && tracked > 0 && held > 0,
            "{name}: an observer branch is never reached"
        );
        assert!(
            step_ran_down > 0 && swim_ran_down > 0,
            "{name}: an observer's step or swim timer never runs down"
        );
    }
}

/// `CONTENTS_WATER`: the value of a point in a func_water brush.
const CONTENTS_WATER: i32 = -3;

/// pm_physent_trace: PM_PlayerTrace over the physent list of the map, with one
/// brush physent turned to random angles in half the cases (the `rot` field;
/// -1 for none). Every field and the hit index must match bit for bit.
#[test]
fn physent_trace_matches_the_recording() {
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let text = on_map("pm", &path);
        let mut lines = 0usize;
        let mut rotated = 0usize;
        let mut brush_hits = 0usize;
        let mut bit_exact = 0usize;
        let mut per_field = [0usize; 7];
        let mut first = None;
        for line in text.lines() {
            if !is_kind(line, "pm_physent_trace") {
                continue;
            }
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            lines += 1;
            let usehull = v["usehull"].as_u64().expect("usehull") as usize;
            let rot = v["rot"].as_i64().expect("rot");
            let turn = bits3(&v, "rot_angles");
            rotated += usize::from(rot >= 0);
            let list = common::map_physents_with(&bsp, |k, pe| {
                if k as i64 == rot {
                    pe.angles = turn;
                }
            });
            let start = bits3(&v, "start");
            let end = bits3(&v, "end");
            let got = gs_pm::World::trace(&list, usehull, start, end);

            let want_ent = v["ent"].as_i64().expect("ent") as i32;
            brush_hits += usize::from(want_ent > 0);
            let bad = [
                got.fraction.to_bits() != bits1(&v, "fraction").to_bits(),
                (0..3).any(|k| got.end_pos[k].to_bits() != bits3(&v, "endpos")[k].to_bits()),
                (0..3).any(|k| {
                    got.plane_normal[k].to_bits() != bits3(&v, "plane_normal")[k].to_bits()
                }),
                got.plane_dist.to_bits() != bits1(&v, "plane_dist").to_bits(),
                got.all_solid != flag(&v["all_solid"]),
                got.start_solid != flag(&v["start_solid"]),
                got.ent != want_ent,
            ];
            for (f, &b) in bad.iter().enumerate() {
                per_field[f] += usize::from(b);
            }
            if bad.iter().any(|&b| b) {
                first.get_or_insert_with(|| line.to_string());
            } else {
                bit_exact += 1;
            }
        }
        eprintln!(
            "{name}: {lines} physent traces ({rotated} with a rotated brush), {brush_hits} hit a brush physent, {bit_exact} bit-exact"
        );
        for (f, n) in [
            "fraction",
            "endpos",
            "plane_normal",
            "plane_dist",
            "all_solid",
            "start_solid",
            "ent",
        ]
        .iter()
        .zip(per_field)
        {
            eprintln!("  {name}: mismatches {f}={n}");
        }
        assert_eq!(lines, TRACE_COUNT as usize, "{name}: trace count");
        assert!(first.is_none(), "{name}: first mismatch: {:?}", first);
    }
}

/// pm_physent_contents: PM_PointContents and PM_TruePointContents over the
/// physent list, at random points and surface points. Counts the water points.
#[test]
fn physent_contents_match_the_recording() {
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let list = common::map_physents(&bsp);
        let text = on_map("pm", &path);
        let mut lines = 0usize;
        let mut water = 0usize;
        let mut first = None;
        for line in text.lines() {
            if !is_kind(line, "pm_physent_contents") {
                continue;
            }
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            lines += 1;
            let p = bits3(&v, "p");
            let (cont, truecont) = list.point_contents_at(p);
            let want_cont = v["contents"].as_i64().expect("contents") as i32;
            let want_true = v["truecontents"].as_i64().expect("truecontents") as i32;
            let want_true_only = v["true_only"].as_i64().expect("true_only") as i32;
            water += usize::from(want_cont == CONTENTS_WATER);
            let ok = cont == want_cont
                && truecont == want_true
                && gs_pm::World::true_point_contents(&list, p) == want_true_only;
            if !ok {
                first.get_or_insert_with(|| line.to_string());
            }
        }
        eprintln!("{name}: {lines} point contents, {water} in water");
        assert_eq!(lines, TRACE_COUNT as usize, "{name}: point count");
        assert!(first.is_none(), "{name}: first mismatch: {:?}", first);
    }
}

/// pm_test_position: PM_TestPlayerPosition at surface points. The physent index
/// it returns (-1 for none), and the trace it writes at the origin.
#[test]
fn test_position_matches_the_recording() {
    for (name, path) in maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read map")).expect("parse map");
        let list = common::map_physents(&bsp);
        let text = on_map("pm", &path);
        let mut lines = 0usize;
        let mut in_brush = 0usize;
        let mut first = None;
        for line in text.lines() {
            if !is_kind(line, "pm_test_position") {
                continue;
            }
            let v: Value = serde_json::from_str(line).expect("recorded JSON line");
            lines += 1;
            let p = bits3(&v, "p");
            let want_ret = v["ret"].as_i64().expect("ret") as i32;
            let got_ret = list.test_position(0, p).map_or(-1, |i| i as i32);
            let trace = list.trace_all(0, p, p);
            in_brush += usize::from(want_ret > 0);
            let ok = got_ret == want_ret
                && trace.ent == v["ent"].as_i64().expect("ent") as i32
                && trace.fraction.to_bits() == bits1(&v, "fraction").to_bits()
                && (0..3).all(|k| trace.end_pos[k].to_bits() == bits3(&v, "endpos")[k].to_bits())
                && trace.all_solid == flag(&v["all_solid"])
                && trace.start_solid == flag(&v["start_solid"]);
            if !ok {
                first.get_or_insert_with(|| line.to_string());
            }
        }
        eprintln!("{name}: {lines} test positions, {in_brush} in a brush physent");
        assert_eq!(lines, TRACE_COUNT as usize, "{name}: position count");
        assert!(first.is_none(), "{name}: first mismatch: {:?}", first);
    }
}
