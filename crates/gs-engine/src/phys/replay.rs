//! SV_Physics against recorded frames of the original engine. The recording has every call and every
//! changed field over random scenes. This test builds the same scenes, runs `sv_physics` with a game
//! that makes the same random changes, and expects the same text.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use gs_hooks::surface::{ClientData, CvarRef, EngineApi, GameDll, TraceResult};

use super::*;
use crate::connect::SlotPool;
use crate::edict::{Edict, EdictTable, FL_KILLME, SOLID_BBOX};
use crate::messages::MsgQueues;
use crate::precache::Precache;
use crate::random::EngineRandom;
use crate::server_log::LogSetup;
use crate::spawn::{GameHooks, GameSide};

const MAX_EDICTS: usize = 40;
const CLIENTS: usize = 2;
const FL_PARTIALGROUND: u32 = 1 << 10;

thread_local! {
    /// The calls of the running frame, in order, in the words of the recording.
    static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Adds a line to the calls of the frame. SV_StartSound and the game report here.
pub(crate) fn log(line: String) {
    CALLS.with_borrow_mut(|calls| calls.push(line));
}

/// A float as the recording prints it: its bits, or `nan`.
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

fn trace_text(t: &TraceResult) -> String {
    let flags = [t.all_solid, t.start_solid, t.in_open, t.in_water].map(u8::from);
    format!(
        " {}{}{}{} {} {} {} {} {}",
        flags[0],
        flags[1],
        flags[2],
        flags[3],
        bits(t.fraction),
        vec(t.end_pos),
        vec(t.plane_normal),
        bits(t.plane_dist),
        t.hit
    )
}

/// The random numbers: xorshift32, and the values drawn from it.
struct Dice(u32);

impl Dice {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
    fn pick(&mut self, n: u32) -> u32 {
        self.next() % n
    }
    fn unit(&mut self) -> f32 {
        (self.next() >> 8) as f32 * (1.0 / 16_777_216.0)
    }
    fn spread(&mut self, r: f32) -> f32 {
        (self.unit() - 0.5) * 2.0 * r
    }
    fn spread3(&mut self, r: f32) -> [f32; 3] {
        std::array::from_fn(|_| self.spread(r))
    }
}

/// The game: it reports each call, then changes an entity at random.
struct Chaos {
    dice: Dice,
    num_edicts: u32,
}

impl Chaos {
    /// `act`, number for number.
    fn act(&mut self, eng: &mut dyn EngineApi, this: u16, other: u16) {
        let d = &mut self.dice;
        let what = d.pick(40);
        let num = if d.pick(2) != 0 { this } else { other };
        let time = eng.time();
        if what < 19 || num < 1 || eng.ent(num).is_none() {
            return;
        }
        let not_client = usize::from(num) > CLIENTS;
        match what {
            28 => return eng.increment_force_retouch(),
            30 => {
                if not_client {
                    eng.remove_entity(num);
                }
                return;
            }
            36 => {
                let mask = d.pick(4) as i32;
                return eng.set_group_mask(mask, d.pick(2) as i32);
            }
            _ => {}
        }
        let e = eng.ent_mut(num).expect("a live edict");
        match what {
            19 | 20 => {
                let speed = [10.0, 60.0, 200.0, 400.0, 900.0, 2500.0][d.pick(6) as usize];
                e.velocity = d.spread3(speed);
                if d.pick(4) == 0 {
                    e.velocity[d.pick(3) as usize] = 0.0;
                }
            }
            21 => e.velocity = [0.0; 3],
            22 => {
                let odd = [0x7fc0_0000, 0x7f80_0000, 0xff80_0000, 0x4974_2400];
                let r = d.next();
                e.velocity[(r >> 4) as usize % 3] = f32::from_bits(odd[r as usize % 4]);
            }
            23 | 24 => {
                let wait = d.unit() * 0.25;
                let from = if e.movetype == MOVETYPE_PUSH {
                    e.ltime
                } else {
                    time
                };
                e.nextthink = from + wait;
            }
            25 => {
                if not_client {
                    e.flags |= FL_KILLME;
                }
            }
            26 => {
                let r = d.next();
                let movetype = if e.solid == SOLID_BSP {
                    [MOVETYPE_PUSHSTEP, MOVETYPE_PUSH][r as usize & 1]
                } else {
                    [
                        MOVETYPE_NONE,
                        MOVETYPE_STEP,
                        MOVETYPE_FLY,
                        MOVETYPE_TOSS,
                        MOVETYPE_TOSS,
                        MOVETYPE_NOCLIP,
                        MOVETYPE_FLYMISSILE,
                        MOVETYPE_BOUNCE,
                        MOVETYPE_BOUNCE,
                        MOVETYPE_BOUNCEMISSILE,
                        MOVETYPE_FOLLOW,
                        MOVETYPE_PUSHSTEP,
                        MOVETYPE_STEP,
                        MOVETYPE_PUSHSTEP,
                    ][r as usize % 14]
                };
                if not_client {
                    e.movetype = movetype;
                }
            }
            27 => {
                e.solid =
                    [SOLID_NOT, SOLID_TRIGGER, SOLID_BBOX, SOLID_SLIDEBOX][d.pick(4) as usize];
                let origin = e.origin;
                eng.set_origin(num, origin);
            }
            29 => {
                let by = d.spread3(24.0);
                let origin = vector_add(e.origin, by);
                eng.set_origin(num, origin);
            }
            31 => e.avelocity = d.spread3(300.0),
            32 => {
                e.basevelocity = d.spread3(120.0);
                if d.pick(2) != 0 {
                    e.flags |= FL_BASEVELOCITY;
                }
            }
            33 => e.angles = d.spread3(400.0),
            34 => {
                e.flags ^= [
                    FL_ONGROUND,
                    FL_ALWAYSTHINK,
                    FL_INWATER,
                    FL_SWIM,
                    FL_FLY,
                    FL_MONSTERCLIP,
                    FL_FLOAT,
                    FL_PARTIALGROUND,
                ][d.pick(8) as usize];
            }
            35 => match d.pick(4) {
                0 => e.health = if e.health > 0.0 { 0.0 } else { 100.0 },
                1 => e.gravity = d.unit(),
                2 => e.friction = d.unit(),
                _ => e.speed = d.spread(200.0),
            },
            37 => {
                let which = d.pick(3);
                let to = (d.pick(4) != 0).then(|| d.pick(self.num_edicts) as u16);
                match which {
                    0 => e.aiment = to,
                    1 => e.owner = to,
                    _ => e.groundentity = to,
                }
            }
            38 => e.waterlevel = d.pick(4) as i32,
            _ => e.deadflag = d.pick(3) as u8,
        }
    }

    fn contact(&mut self, eng: &mut dyn EngineApi, what: &str, a: u16, b: u16) {
        let trace = trace_text(&eng.global_trace());
        log(format!("{what} {a} {b} {}{trace}", bits(eng.time())));
        self.act(eng, a, b);
    }
}

impl gs_hooks::surface::GameView for Chaos {
    fn add_to_full_pack(
        &self,
        _state: &mut gs_hooks::surface::EntityState,
        _e: u16,
        _ent: &gs_hooks::surface::EntVars,
        _host: &gs_hooks::surface::FullPackHost<'_>,
        _player: bool,
        _pvs: &mut gs_hooks::surface::PvsStatus,
        _visible: &dyn Fn() -> bool,
    ) -> bool {
        unreachable!("physics sends no packet")
    }
    fn encode(
        &self,
        _encoder: gs_hooks::surface::Encoder,
        _current_player: u16,
        _from: &gs_hooks::surface::EntityState,
        _to: &gs_hooks::surface::EntityState,
        _edits: &mut gs_hooks::surface::FieldEdits,
    ) {
        unreachable!("physics sends no packet")
    }
}

impl gs_hooks::save::SaveGame for Chaos {}

impl GameDll for Chaos {
    fn start_frame(&mut self, eng: &mut dyn EngineApi) {
        log("start".into());
        for _ in 0..2 {
            let e = self.dice.pick(self.num_edicts) as u16;
            self.act(eng, e, e);
        }
    }
    fn think(&mut self, eng: &mut dyn EngineApi, ent: u16) {
        log(format!("think {ent} {}", bits(eng.time())));
        self.act(eng, ent, ent);
    }
    fn touch(&mut self, eng: &mut dyn EngineApi, touched: u16, other: u16) {
        self.contact(eng, "touch", touched, other);
    }
    fn blocked(&mut self, eng: &mut dyn EngineApi, pusher: u16, other: u16) {
        self.contact(eng, "blocked", pusher, other);
    }
    fn client_connect(&mut self, _: &mut dyn EngineApi, _: u16, _: &str) -> bool {
        true
    }
    fn client_command(&mut self, _: &mut dyn EngineApi, _: u16, _: &str) -> bool {
        false
    }
    fn client_data(&mut self, _: &mut dyn EngineApi, _: u16, _: bool) -> ClientData {
        ClientData::default()
    }
    fn client_put_in_server(&mut self, _: &mut dyn EngineApi, _: u16) {}
    fn release_entity_private_data(&mut self, _: &mut dyn EngineApi, _: u16) {}
    fn client_disconnect(&mut self, _: &mut dyn EngineApi, _: u16) {}
    fn client_user_info_changed(
        &mut self,
        _: &mut dyn EngineApi,
        _: u16,
        _: &str,
    ) -> Option<String> {
        None
    }
    fn player_pre_think(&mut self, _: &mut dyn EngineApi, _: u16) {}
    fn player_post_think(&mut self, _: &mut dyn EngineApi, _: u16) {}
    fn key_value(&mut self, _: &mut dyn EngineApi, _: u16, _: &str, _: &str) {}
    fn spawn(&mut self, _: &mut dyn EngineApi, _: u16) -> bool {
        true
    }
    fn server_activate(&mut self, _: &mut dyn EngineApi, _: u8) {}
    fn setup_visibility(&mut self, _: &mut dyn EngineApi, _: u16, _: u16) -> Option<[f32; 3]> {
        None
    }
}

/// Every field the recording prints, in its order.
fn fields(e: &Edict) -> Vec<(&'static str, String)> {
    let v = &e.v;
    let num = |e: Option<u16>| e.map_or(-1, i32::from).to_string();
    let leafs = &e.leafnums[..e.num_leafs as usize];
    let leafs = leafs.iter().fold(2_166_136_261u32, |h, &leaf| {
        (h ^ u32::from(leaf as u16)).wrapping_mul(16_777_619)
    });
    vec![
        ("solid", v.solid.to_string()),
        ("movetype", v.movetype.to_string()),
        ("modelindex", v.modelindex.to_string()),
        ("flags", (v.flags as i32).to_string()),
        ("skin", v.skin.to_string()),
        ("groupinfo", v.groupinfo.to_string()),
        ("fixangle", v.fixangle.to_string()),
        ("waterlevel", v.waterlevel.to_string()),
        ("watertype", v.watertype.to_string()),
        ("deadflag", v.deadflag.to_string()),
        ("groundentity", num(v.groundentity)),
        ("aiment", num(v.aiment)),
        ("owner", num(v.owner)),
        ("origin", vec(v.origin)),
        ("velocity", vec(v.velocity)),
        ("basevelocity", vec(v.basevelocity)),
        ("angles", vec(v.angles)),
        ("avelocity", vec(v.avelocity)),
        ("movedir", vec(v.movedir)),
        ("v_angle", vec(v.v_angle)),
        ("absmin", vec(v.absmin)),
        ("absmax", vec(v.absmax)),
        ("mins", vec(v.mins)),
        ("maxs", vec(v.maxs)),
        ("size", vec(v.size)),
        ("view_ofs", vec(v.view_ofs)),
        ("ltime", bits(v.ltime)),
        ("nextthink", bits(v.nextthink)),
        ("speed", bits(v.speed)),
        ("gravity", bits(v.gravity)),
        ("friction", bits(v.friction)),
        ("health", bits(v.health)),
        ("dmg", bits(v.dmg)),
        ("dmgtime", bits(v.dmgtime)),
        ("air_finished", bits(v.air_finished)),
        ("pain_finished", bits(v.pain_finished)),
        ("radsuit_finished", bits(v.radsuit_finished)),
        ("free", i32::from(e.free).to_string()),
        ("freetime", bits(e.freetime)),
        ("num_leafs", e.num_leafs.to_string()),
        ("headnode", e.headnode.to_string()),
        ("leafs", format!("{leafs:08x}")),
    ]
}

/// The line of edict `num`: its fields that differ from `shown`, or None.
fn edict_line(num: usize, e: &Edict, shown: Option<&Edict>) -> Option<String> {
    let was = shown.map(fields);
    let mut line = String::new();
    for (i, (name, value)) in fields(e).into_iter().enumerate() {
        if was.as_ref().is_none_or(|was| was[i].1 != value) {
            let _ = write!(line, " {name}={value}");
        }
    }
    (!line.is_empty()).then(|| format!("ent {num}{line}"))
}

/// The `key=value` words of a line.
fn words(line: &str) -> HashMap<&str, &str> {
    line.split(' ').filter_map(|w| w.split_once('=')).collect()
}

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).expect("hex")
}

fn hex64(s: &str) -> f64 {
    f64::from_bits(u64::from_str_radix(s, 16).expect("hex"))
}

/// The edict of an `ent` line, not linked yet.
fn parse_edict(num: usize, line: &str) -> Edict {
    let w = words(line);
    let int = |k: &str| w[k].parse::<i32>().expect("int");
    let float = |k: &str| f32::from_bits(hex(w[k]));
    let vec = |k: &str| {
        let mut it = w[k].split(',').map(|s| f32::from_bits(hex(s)));
        std::array::from_fn(|_| it.next().expect("three floats"))
    };
    let edict = |k: &str| u16::try_from(int(k)).ok();
    let mut e = Edict::default();
    let v = &mut e.v;
    v.classname = format!("ent{num}");
    v.model = String::new();
    v.solid = int("solid") as u8;
    v.movetype = int("movetype") as u8;
    v.modelindex = int("modelindex") as u16;
    v.flags = int("flags") as u32;
    v.skin = int("skin");
    v.groupinfo = int("groupinfo");
    v.groundentity = edict("groundentity");
    v.aiment = edict("aiment");
    v.owner = edict("owner");
    v.origin = vec("origin");
    v.velocity = vec("velocity");
    v.basevelocity = vec("basevelocity");
    v.angles = vec("angles");
    v.avelocity = vec("avelocity");
    v.movedir = vec("movedir");
    v.v_angle = vec("v_angle");
    v.mins = vec("mins");
    v.maxs = vec("maxs");
    v.size = vec("size");
    v.view_ofs = vec("view_ofs");
    v.ltime = float("ltime");
    v.nextthink = float("nextthink");
    v.speed = float("speed");
    v.gravity = float("gravity");
    v.friction = float("friction");
    v.health = float("health");
    v.max_health = 100.0;
    e
}

/// What the scenes of one map share.
struct Stage<'a> {
    bsp: &'a Bsp,
    precache: Precache,
    cvars: crate::cvars::Cvars,
}

impl<'a> Stage<'a> {
    fn new(bsp: &'a Bsp) -> Self {
        let mut precache = Precache::default();
        for n in 1..=bsp.models.len() {
            let name = if n == 1 {
                "maps/test.bsp".into()
            } else {
                format!("*{}", n - 1)
            };
            if precache.models.push_raw(name, 0).is_err() {
                break;
            }
        }
        // PM_WaterMove plays these; the game precaches them (ClientPrecache).
        for n in 1..=4 {
            let name = format!("player/pl_wade{n}.wav");
            precache.sounds.push_raw(name, 0).expect("room for a sound");
        }
        let mut cvars = crate::cvars::Cvars::engine();
        cvars.set_float(CvarRef::Name("developer"), 1.0);
        cvars.log_mut().setup(LogSetup {
            game_dir: ".".into(),
            game: String::new(),
            version: String::new(),
            max_clients: CLIENTS,
            con: Arc::new(|_, text| log(format!("print {text}"))),
        });
        Stage {
            bsp,
            precache,
            cvars,
        }
    }

    /// Runs the scene of `lines` (from its `scene` line to the next one). Err names the
    /// first line that differs.
    fn run(&mut self, lines: &[&str]) -> Result<usize, String> {
        let head = words(lines[0]);
        let count: usize = head["edicts"].parse().expect("a count");
        let time = hex64(head["time"]);
        self.cvars.set_string(
            CvarRef::Name("sv_tinyhlds_hull_centering"),
            head["centering"],
        );
        let bsp = self.bsp;
        let world = &bsp.models[0];

        let mut edicts = EdictTable::new(CLIENTS, MAX_EDICTS);
        edicts.clear_world(world.mins, world.maxs);
        edicts.num_edicts = count;
        // An entity may name an aiment or a ground entity that comes after it, so all are
        // read first, and the world is never linked.
        for num in 0..count {
            let mut e = parse_edict(num, lines[1 + num]);
            e.free = false;
            edicts.edicts[num] = e;
        }
        for num in 1..count {
            link_edict(num, &mut edicts, bsp);
        }
        let mut shown = Vec::new();
        for num in 0..count {
            let line = edict_line(num, &edicts.edicts[num], None).expect("every field");
            check(lines[1 + num], &line, &format!("{} at the start", lines[0]))?;
            shown.push(edicts.edicts[num].clone());
        }

        let mut game = GameSide {
            engine_hooks: Default::default(),
            random: EngineRandom::from_idum(-1),
            game: Chaos {
                dice: Dice(hex(head["act"])),
                num_edicts: count as u32,
            },
            hooks: GameHooks::default(),
            cvars: crate::cvars::Cvars::engine(),
        };
        let mut random = EngineRandom::from_idum(head["idum"].parse().expect("a seed"));
        let mut msgs = MsgQueues::new(CLIENTS);
        let mut force_retouch = f32::from_bits(hex(head["retouch"]));
        let mut gtime = time as f32;
        let mut global_trace = TraceResult::default();
        let mut scratch = PhysScratch::default();
        let mut rest = &lines[1 + count..];
        let mut frames = 0;
        while let Some((&frame, after)) = rest.split_first() {
            let w = words(frame);
            let (time, frametime) = (hex64(w["time"]), hex64(w["ft"]));
            CALLS.with_borrow_mut(Vec::clear);
            let mut eng = SignonApi {
                hooks: &Default::default(),
                random: &mut random,
                files: None,
                edicts: &mut edicts,
                msgs: &mut msgs,
                precache: &mut self.precache,
                events: &mut crate::events::EventState::new(CLIENTS, None),
                cvars: &mut self.cvars,
                user_msgs: &[],
                world: Some(bsp),
                max_clients: CLIENTS,
                infos: &mut [],
                server_cmds: &mut Vec::new(),
                execute: false,
                map: "",
                spawncount: 0,
                last_changelevel: &mut 0,
                server_active: true,
                pm: &mut gs_pm::PmStatics::default(),
                slots: &SlotPool::default(),
                active: &mut [false; CLIENTS],
                time,
                gtime,
                force_retouch: &mut force_retouch,
                frametime: frametime as f32,
                global_trace,
                paused: false,
            };
            sv_physics(
                &mut eng,
                game.by_ref(),
                bsp,
                &Movevars::defaults(),
                &mut scratch,
                time,
                1.0,
                frametime,
            );
            gtime = eng.gtime;
            global_trace = eng.global_trace;

            let mut got = CALLS.with_borrow_mut(std::mem::take);
            for (num, shown) in shown.iter_mut().enumerate() {
                got.extend(edict_line(num, &edicts.edicts[num], Some(shown)));
                *shown = edicts.edicts[num].clone();
            }
            got.push(lists_text(&edicts));
            got.push(format!(
                "end group={},{} retouch={} trace={}",
                msgs.groupmask,
                msgs.groupop,
                bits(force_retouch),
                trace_text(&global_trace)
            ));
            let end = after.iter().position(|l| l.starts_with("end "));
            let end = end.unwrap_or_else(|| panic!("{}: the engine stopped", lines[0]));
            for (i, want) in after[..=end].iter().enumerate() {
                let got = got.get(i).map_or("", String::as_str);
                let place = format!("{}\n  {frame}, line {i}", lines[0]);
                check(want, got, &place).map_err(|err| {
                    let before = after[i.saturating_sub(4)..i].join("\n    ");
                    format!("{err}\n  after\n    {before}")
                })?;
            }
            rest = &after[end + 1..];
            frames += 1;
        }
        Ok(frames)
    }
}

/// The entity lists of the area tree, in their order: `node:solid/trigger`.
fn lists_text(edicts: &EdictTable) -> String {
    let join = |list: &[u16]| -> String { list.iter().map(|n| format!(",{n}")).collect() };
    let mut text = String::from("lists");
    for (i, node) in edicts.tree.nodes.iter().enumerate() {
        if !node.solid.is_empty() || !node.trigger.is_empty() {
            let _ = write!(text, " {i}:{}/{}", join(&node.solid), join(&node.trigger));
        }
    }
    text
}

/// Ok when the lines are the same, else the words that differ.
fn check(want: &str, got: &str, place: &str) -> Result<(), String> {
    if want == got {
        return Ok(());
    }
    let (a, b): (Vec<_>, Vec<_>) = (want.split(' ').collect(), got.split(' ').collect());
    let same_shape = a.first() == b.first() && a.get(1) == b.get(1);
    let only = |x: &[&str], y: &[&str]| {
        let words = x.iter().filter(|w| !y.contains(w)).copied();
        words.collect::<Vec<_>>().join(" ")
    };
    Err(if same_shape {
        let (what, num) = (a[0], a.get(1).unwrap_or(&""));
        format!(
            "{place}: {what} {num}\n  engine {}\n  port   {}",
            only(&a, &b),
            only(&b, &a)
        )
    } else {
        format!("{place}\n  engine {want}\n  port   {got}")
    })
}

#[test]
fn sv_physics_matches_the_engine_frame_by_frame() {
    let mut failures = String::new();
    for (name, path) in recorded::maps() {
        let bsp = Bsp::parse(&std::fs::read(&path).expect("a map")).expect("the map parses");
        let text = recorded::on_map("phys", &path);
        let lines: Vec<&str> = text.lines().collect();
        let mut stage = Stage::new(&bsp);
        let (mut frames, mut scenes, mut wrong) = (0, 0, Vec::new());
        for scene in lines.chunk_by(|_, next| !next.starts_with("scene ")) {
            scenes += 1;
            match stage.run(scene) {
                Ok(n) => frames += n,
                Err(err) => wrong.push(err),
            }
        }
        eprintln!(
            "{name}: {frames} frames match, {} of {scenes} scenes differ",
            wrong.len()
        );
        if !wrong.is_empty() {
            let shown: Vec<_> = wrong.iter().take(4).cloned().collect();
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
