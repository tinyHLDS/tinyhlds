//! Usercmds per second through `player_move` on one core.
//!
//! 32 players move through the brush physents of a map with a fixed-seed mix
//! of usercmds (walking, strafing, jumping and ducking, msec 10). The maps are
//! the arguments; without one, de_dust2 from `TINYHLDS_DE_DUST2`, and without
//! that, testdata/maps/wedge.bsp, and the output says so. Each timed run is
//! 1,048,576 commands on one thread. Then single commands are timed by kind
//! (`scenarios`): flat ground, stairs, a crouch jump and a crowded spot. Run with
//! `cargo bench -p gs-pm --bench pm_usercmds -- MAP.bsp...`.

#[path = "../tests/common/mod.rs"]
mod common;

use std::cell::Cell;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

use gs_bsp::Bsp;
use gs_pm::{
    player_move, MoveVars, Physent, Physents, PlayerMove, PmTrace, UserCmd, World, IN_DUCK,
    IN_JUMP, MOVETYPE_WALK,
};

const PLAYERS: usize = 32;
/// 32 players x 32,768 commands each.
const CMDS_PER_RUN: usize = PLAYERS * 32_768;
/// Timed runs per invocation; the median is reported.
const RUNS: usize = 5;
/// The random command table is cycled; a power of two keeps the index cheap.
const TABLE: usize = 1 << 16;
/// Offset between the command streams of neighbouring players in the table.
const PLAYER_STRIDE: usize = 2048;
const MSEC: u8 = 10;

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

/// A xorshift generator: the table is the same on every run and host.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A value in [-1, 1).
    fn unit(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }
}

/// Commands per segment. A segment holds one movement mode and one duck state,
/// as a player holds keys; the table is TABLE / SEGMENT segments long.
const SEGMENT: usize = 64;

/// The command table, in segments of SEGMENT commands. Each segment is walk
/// (forward only), strafe (side only) or both, chosen at random; one segment in
/// four is ducked. Every command has a random yaw, and jump is pressed on every
/// tenth command.
fn random_cmds() -> Vec<UserCmd> {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut cmds = Vec::with_capacity(TABLE);
    while cmds.len() < TABLE {
        let mode = rng.next_u64() % 3;
        let ducked = rng.next_u64().is_multiple_of(4);
        for _ in 0..SEGMENT {
            let mut buttons = 0u16;
            if cmds.len().is_multiple_of(10) {
                buttons |= IN_JUMP as u16;
            }
            if ducked {
                buttons |= IN_DUCK as u16;
            }
            let forward = rng.unit() * 400.0;
            let side = rng.unit() * 400.0;
            cmds.push(UserCmd {
                msec: MSEC,
                viewangles: [0.0, rng.unit() * 180.0, 0.0],
                forwardmove: if mode == 1 { 0.0 } else { forward },
                sidemove: if mode == 0 { 0.0 } else { side },
                upmove: 0.0,
                lightlevel: 0,
                buttons,
                impulse: 0,
            });
        }
    }
    cmds
}

/// The first info_player_start origin, or [0, 0, 64] when the map has none.
fn spawn_origin(bsp: &Bsp) -> [f32; 3] {
    let spawn = bsp
        .entities
        .iter()
        .find(|e| e.get("classname") == Some("info_player_start"));
    let Some(text) = spawn.and_then(|e| e.get("origin")) else {
        return [0.0, 0.0, 64.0];
    };
    let mut out = [0.0f32; 3];
    for (o, part) in out.iter_mut().zip(text.split_whitespace()) {
        *o = part.parse().unwrap_or(0.0);
    }
    out
}

fn spawn_players(spawn: [f32; 3]) -> Vec<PlayerMove> {
    (0..PLAYERS)
        .map(|_| PlayerMove {
            origin: spawn,
            movetype: MOVETYPE_WALK,
            maxspeed: 320.0,
            clientmaxspeed: 320.0,
            onground: -1,
            ..PlayerMove::default()
        })
        .collect()
}

/// Runs the command stream of every player, round-robin, through `world`.
fn run_all<W: World>(players: &mut [PlayerMove], cmds: &[UserCmd], mv: &MoveVars, world: &W) {
    for k in 0..CMDS_PER_RUN {
        let p = k % PLAYERS;
        let cmd = cmds[(k / PLAYERS + p * PLAYER_STRIDE) & (TABLE - 1)];
        player_move(
            &mut players[p],
            cmd,
            mv,
            world,
            &mut gs_pm::Silent::default(),
        );
    }
}

/// Counts the traces and point tests one run makes, to split the cost.
struct Counting<'a, 'b> {
    inner: &'a Physents<'b>,
    traces: Cell<u64>,
    point_tests: Cell<u64>,
}

impl World for Counting<'_, '_> {
    fn trace(&self, usehull: usize, start: [f32; 3], end: [f32; 3]) -> PmTrace {
        self.traces.set(self.traces.get() + 1);
        self.inner.trace(usehull, start, end)
    }

    fn point_solid(&self, usehull: usize, pos: [f32; 3]) -> bool {
        self.point_tests.set(self.point_tests.get() + 1);
        self.inner.point_solid(usehull, pos)
    }

    fn test_position(&self, usehull: usize, pos: [f32; 3]) -> Option<usize> {
        self.point_tests.set(self.point_tests.get() + 1);
        self.inner.test_position(usehull, pos)
    }

    fn is_player(&self, index: usize) -> bool {
        self.inner.is_player(index)
    }

    fn point_contents(&self, pos: [f32; 3]) -> (i32, i32) {
        self.point_tests.set(self.point_tests.get() + 1);
        self.inner.point_contents(pos)
    }

    fn true_point_contents(&self, pos: [f32; 3]) -> i32 {
        self.inner.true_point_contents(pos)
    }

    fn ladder(&self, usehull: usize, origin: [f32; 3]) -> Option<gs_pm::Physent> {
        self.inner.ladder(usehull, origin)
    }

    fn trace_model(&self, pe: &gs_pm::Physent, start: [f32; 3], end: [f32; 3]) -> gs_bsp::Trace {
        self.inner.trace_model(pe, start, end)
    }

    fn model_bounds(&self, model: usize) -> ([f32; 3], [f32; 3]) {
        self.inner.model_bounds(model)
    }

    fn physents(&self) -> &[gs_pm::Physent] {
        World::physents(self.inner)
    }
}

/// How many players left the spawn, and a checksum of the final origins.
fn summarize(players: &[PlayerMove], spawn: [f32; 3]) -> (usize, u64) {
    let moved = players.iter().filter(|pm| pm.origin != spawn).count();
    let sum = players
        .iter()
        .flat_map(|pm| pm.origin)
        .fold(0u64, |acc, c| acc.wrapping_add(u64::from(c.to_bits())));
    (moved, sum)
}

/// Commands kept per scenario, and how often the set is run in one timed run.
const KEPT: usize = 2048;
const ROUNDS: usize = 64;
/// Commands to record from before a scenario with too few commands is given up.
const RECORD_LIMIT: usize = 4_000_000;

/// A recorded command: the player as it was before, and the command.
type Recorded = (PlayerMove, UserCmd);

/// Records commands of players that run around the map from the spawn and keeps those
/// that `keep` accepts, given the player before the command, after it, and the command.
fn record(
    world: &Physents<'_>,
    spawn: [f32; 3],
    mv: &MoveVars,
    keep: impl Fn(&PlayerMove, &PlayerMove, &UserCmd) -> bool,
) -> Vec<Recorded> {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut players = spawn_players(spawn);
    let mut yaw = [0.0f32; PLAYERS];
    let mut buttons = [0i32; PLAYERS];
    let mut kept = Vec::with_capacity(KEPT);
    for k in 0..RECORD_LIMIT {
        let p = k % PLAYERS;
        // Every 32 commands a player picks a new direction and what it holds.
        if (k / PLAYERS).is_multiple_of(32) {
            yaw[p] += rng.unit() * 90.0;
            buttons[p] = match rng.next_u64() % 8 {
                0 => IN_JUMP,
                1 => IN_JUMP | IN_DUCK,
                _ => 0,
            };
        }
        // Every 4096 commands it starts again, so that a trapped player gets out.
        if (k / PLAYERS) % 4096 == 4095 {
            players[p] = spawn_players(spawn).swap_remove(p);
        }
        yaw[p] += rng.unit() * 2.0;
        let cmd = UserCmd {
            msec: MSEC,
            viewangles: [0.0, yaw[p], 0.0],
            forwardmove: 400.0,
            buttons: buttons[p] as u16,
            ..UserCmd::default()
        };
        let before = players[p].clone();
        player_move(
            &mut players[p],
            cmd,
            mv,
            world,
            &mut gs_pm::Silent::default(),
        );
        if keep(&before, &players[p], &cmd) {
            kept.push((before, cmd));
            if kept.len() == KEPT {
                break;
            }
        }
    }
    kept
}

fn speed2d(pm: &PlayerMove) -> f32 {
    (pm.velocity[0] * pm.velocity[0] + pm.velocity[1] * pm.velocity[1]).sqrt()
}

fn run_recorded(set: &[Recorded], mv: &MoveVars, world: &Physents<'_>) -> (u64, f64) {
    let mut work: Vec<Vec<PlayerMove>> = (0..ROUNDS)
        .map(|_| set.iter().map(|(pm, _)| pm.clone()).collect())
        .collect();
    let start = Instant::now();
    for round in &mut work {
        for (pm, (_, cmd)) in round.iter_mut().zip(set) {
            player_move(pm, *cmd, mv, world, &mut gs_pm::Silent::default());
        }
    }
    let secs = start.elapsed().as_secs_f64();
    let sum = work[ROUNDS - 1]
        .iter()
        .flat_map(|pm| pm.origin)
        .fold(0u64, |acc, c| acc.wrapping_add(u64::from(c.to_bits())));
    (sum, secs * 1e9 / (ROUNDS * set.len()) as f64)
}

/// One command, by kind: the nanoseconds of the fastest and the median of the runs.
fn scenarios(name: &str, bsp: &Bsp, physents: &Physents<'_>, spawn: [f32; 3], mv: &MoveVars) {
    let on_ground = |pm: &PlayerMove| pm.onground != -1;
    let flat = record(physents, spawn, mv, |a, b, cmd| {
        on_ground(a)
            && on_ground(b)
            && cmd.buttons == 0
            && a.origin[2] == b.origin[2]
            && speed2d(b) > 200.0
    });
    let stairs = record(physents, spawn, mv, |a, b, cmd| {
        on_ground(a)
            && on_ground(b)
            && cmd.buttons == 0
            && b.origin[2] - a.origin[2] > 4.0
            && speed2d(b) > 100.0
    });
    let crouch_jump = record(physents, spawn, mv, |a, b, cmd| {
        i32::from(cmd.buttons) == IN_JUMP | IN_DUCK && !on_ground(b) && a.origin != b.origin
    });
    // Fifteen players in rows around the spawn: the recorded one squeezes between them.
    let mut crowd = common::map_physents(bsp);
    for k in 0..16 {
        let (row, column) = (k / 4, k % 4);
        if (row, column) == (1, 1) {
            continue;
        }
        crowd
            .push(Physent {
                model: None,
                model_bsp: None,
                origin: [
                    spawn[0] + (column as f32 - 1.0) * 70.0,
                    spawn[1] + (row as f32 - 1.0) * 70.0,
                    spawn[2],
                ],
                angles: [0.0; 3],
                solid: 3, // SOLID_SLIDEBOX
                skin: 0,
                info: k + 1,
                mins: [-16.0, -16.0, -36.0],
                maxs: [16.0, 16.0, 36.0],
                studio: false,
                player: true,
            })
            .expect("a box physent");
    }
    let near = record(&crowd, spawn, mv, |a, b, cmd| {
        on_ground(a)
            && on_ground(b)
            && cmd.buttons == 0
            && (0..2).all(|k| (a.origin[k] - spawn[k]).abs() < 200.0)
    });
    for (kind, set, world) in [
        ("flat", &flat, physents),
        ("stairs", &stairs, physents),
        ("crouch_jump", &crouch_jump, physents),
        ("crowd", &near, &crowd),
    ] {
        if set.len() < KEPT / 16 {
            println!(
                "pm_command map={name} kind={kind} commands={} too few",
                set.len()
            );
            continue;
        }
        let mut runs: Vec<(u64, f64)> = (0..3 * RUNS)
            .map(|_| run_recorded(set, mv, world))
            .collect();
        assert!(runs.iter().all(|r| r.0 == runs[0].0));
        runs.sort_by(|a, b| a.1.total_cmp(&b.1));
        println!(
            "pm_command map={name} kind={kind} commands={} ns_min={:.1} ns_median={:.1} checksum={:#x}",
            set.len(),
            runs[0].1,
            runs[runs.len() / 2].1,
            runs[0].0,
        );
    }
}

fn main() {
    // cargo passes `--bench`.
    let mut maps: Vec<(PathBuf, &str)> = std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with("--"))
        .map(|a| (PathBuf::from(a), "argument"))
        .collect();
    if maps.is_empty() {
        maps.push(match std::env::var_os("TINYHLDS_DE_DUST2") {
            Some(p) => (PathBuf::from(p), "TINYHLDS_DE_DUST2"),
            None => (
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/maps/wedge.bsp"),
                "fallback testdata/maps/wedge.bsp (TINYHLDS_DE_DUST2 unset)",
            ),
        });
    }
    for (path, source) in &maps {
        run_map(path, source);
    }
}

fn run_map(path: &Path, source: &str) {
    let bytes = std::fs::read(path).expect("read the bench map");
    let bsp = Bsp::parse(&bytes).expect("parse the bench map");
    let physents = common::map_physents(&bsp);
    let spawn = spawn_origin(&bsp);
    let mv = cs_move_vars();
    let cmds = random_cmds();

    let n = TABLE as f64;
    let jump = cmds
        .iter()
        .filter(|c| c.buttons & IN_JUMP as u16 != 0)
        .count();
    let duck = cmds
        .iter()
        .filter(|c| c.buttons & IN_DUCK as u16 != 0)
        .count();
    let walk = cmds.iter().filter(|c| c.forwardmove != 0.0).count();
    let strafe = cmds.iter().filter(|c| c.sidemove != 0.0).count();
    println!(
        "pm_usercmds map={} map_source={source} players={PLAYERS} msec={MSEC} \
         cmd_table={TABLE} mix: forward={:.2} side={:.2} jump={:.2} duck={:.2}",
        path.display(),
        walk as f64 / n,
        strafe as f64 / n,
        jump as f64 / n,
        duck as f64 / n,
    );

    // Untimed pass: the same workload through a counting world.
    let counting = Counting {
        inner: &physents,
        traces: Cell::new(0),
        point_tests: Cell::new(0),
    };
    let mut players = spawn_players(spawn);
    run_all(&mut players, &cmds, &mv, &counting);
    let traces_per_cmd = counting.traces.get() as f64 / CMDS_PER_RUN as f64;
    let points_per_cmd = counting.point_tests.get() as f64 / CMDS_PER_RUN as f64;
    let (moved, checksum) = summarize(&players, spawn);
    black_box(&players);

    let mut rates = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let mut players = spawn_players(spawn);
        let start = Instant::now();
        run_all(&mut players, &cmds, &mv, &physents);
        let secs = start.elapsed().as_secs_f64();
        let (run_moved, run_sum) = summarize(&players, spawn);
        black_box(&players);
        assert_eq!(
            (run_moved, run_sum),
            (moved, checksum),
            "every run must reach the same origins"
        );
        rates.push(CMDS_PER_RUN as f64 / secs);
    }
    assert!(
        moved > 0,
        "no player left the spawn: the work did not happen"
    );
    rates.sort_by(|a, b| a.partial_cmp(b).expect("finite rates"));
    let median = rates[RUNS / 2];
    println!(
        "pm_usercmds cmds_per_run={CMDS_PER_RUN} runs={RUNS} min={:.0} median={median:.0} \
         max={:.0} usercmds/s (one thread) ns_per_cmd={:.1} traces_per_cmd={traces_per_cmd:.2} \
         point_tests_per_cmd={points_per_cmd:.2} moved={moved}/{PLAYERS} origin_checksum={checksum:#018x}",
        rates[0],
        rates[RUNS - 1],
        1e9 / median,
    );
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    scenarios(&name, &bsp, &physents, spawn, &mv);
}
