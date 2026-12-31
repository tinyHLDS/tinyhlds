//! Differential test: map learning against recorded answers of the original.
//!
//! The test builds random worlds out of convex brushes: rooms, steps, ramps, pits, ladders, low
//! ceilings, doors, glass. A bot of the original game learns each one, and so does tinyhlds, with
//! the same trace through the same brushes. Every progress message, every move of the bot and every
//! byte of the saved mesh must be the same.

mod common;

use common::Rng;
use gs_hooks::surface::TraceResult;
use gs_nav::*;
use serde_json::{json, Value};

// The entities.
const WORLD: u16 = 0;
const DOOR: u16 = 1;
const ROTATING_DOOR: u16 = 2;
const BREAKABLE: u16 = 3;
const HARD_BREAKABLE: u16 = 4;
const WALL: u16 = 5;
const FIRST_LADDER: u16 = 6;
const BOT: u16 = 64;

// ---- The worlds ----

struct Brush {
    entity: u16,
    is_glass: bool,
    /// The normal and the distance of each side.
    planes: Vec<[f32; 4]>,
}

struct Map {
    brushes: Vec<Brush>,
    ladders: Vec<LadderBox>,
    origin: Vec3,
    is_crouching: bool,
    quicksave: bool,
    has_folder: bool,
    /// The seconds between two looks at the clock.
    tick: f32,
}

impl Map {
    fn block(&mut self, entity: u16, lo: Vec3, hi: Vec3) -> &mut Brush {
        let planes = (0..3).flat_map(|i| {
            let (mut up, mut down) = ([0.0; 4], [0.0; 4]);
            (up[i], up[3]) = (1.0, hi[i]);
            (down[i], down[3]) = (-1.0, -lo[i]);
            [up, down]
        });
        self.brushes.push(Brush {
            entity,
            is_glass: false,
            planes: planes.collect(),
        });
        self.brushes.last_mut().expect("just added")
    }

    /// A block with a sloped top: `rise` units up over its length along one axis.
    fn ramp(&mut self, lo: Vec3, hi: Vec3, axis: usize, rise: f32) {
        let length = hi[axis] - lo[axis];
        let size = (length * length + rise * rise).sqrt();
        let mut plane = [0.0, 0.0, length / size, 0.0];
        plane[axis] = -rise / size;
        let mut foot = lo;
        if rise < 0.0 {
            foot[axis] = hi[axis];
        }
        plane[3] = plane[0] * foot[0] + plane[1] * foot[1] + plane[2] * foot[2];
        self.block(WORLD, lo, hi).planes.push(plane);
    }
}

const BSP_SIZE: i32 = 4711;

/// A length, most of the time on the grid of the points.
fn length(rng: &mut Rng, low: u32, high: u32) -> f32 {
    let steps = low + rng.below(high - low + 1);
    let off = if rng.one_in(3) {
        rng.range(-12.0, 12.0)
    } else {
        0.0
    };
    steps as f32 * 25.0 + off
}

/// A rectangle on the floor.
fn place(rng: &mut Rng, size: [f32; 2], low: u32, high: u32) -> ([f32; 2], [f32; 2]) {
    let lo = size.map(|size| length(rng, 0, (size / 25.0) as u32 - 1));
    let hi = lo.map(|lo| lo + length(rng, low, high));
    (lo, hi)
}

fn random_map(rng: &mut Rng) -> Map {
    // Long maps have sniper spots. Maps with rooms have approach areas.
    let has_rooms = rng.one_in(3);
    let size = match rng.below(4) {
        _ if has_rooms => [900.0, 300.0],
        0 if rng.one_in(3) => [4500.0, 75.0],
        0 => [2000.0, 125.0],
        _ => [length(rng, 4, 18), length(rng, 4, 18)],
    };
    let mut map = Map {
        brushes: Vec::new(),
        ladders: Vec::new(),
        origin: [0, 1]
            .map(|i| size[i] * rng.range(0.05, 0.95))
            .into_point(40.0),
        is_crouching: rng.one_in(4),
        quicksave: rng.one_in(8),
        has_folder: !rng.one_in(4),
        tick: [0.001, 0.01, 0.1, 0.3][rng.below(4) as usize],
    };
    let [w, d] = size;
    map.block(WORLD, [0.0, 0.0, -50.0], [w, d, 0.0]);
    if rng.one_in(2) {
        // Walls around, or the map ends at an abyss.
        for (lo, hi) in [
            ([-16.0, -16.0], [0.0, d + 16.0]),
            ([w, -16.0], [w + 16.0, d + 16.0]),
            ([-16.0, -16.0], [w + 16.0, 0.0]),
            ([-16.0, d], [w + 16.0, d + 16.0]),
        ] {
            map.block(WORLD, lo.into_point(-50.0), hi.into_point(400.0));
        }
    }
    if has_rooms {
        for i in 1..4 {
            let x = i as f32 * 225.0 + 6.0;
            let gap = rng.range(10.0, d - 90.0);
            let entity = if rng.one_in(6) { WALL } else { WORLD };
            map.block(entity, [x, -1.0, -10.0], [x + 14.0, gap, 300.0]);
            map.block(entity, [x, gap + 80.0, -10.0], [x + 14.0, d + 1.0, 300.0]);
        }
    }
    if !has_rooms && rng.one_in(4) {
        canyon(rng, &mut map, w);
    }
    for _ in 0..rng.below(8) {
        random_thing(rng, &mut map, size);
    }
    map
}

/// Stairs up to a plateau north of the map, and lower ground on the other side of a gap that
/// only a jump crosses. A ladder that stands alone leads to that ground.
fn canyon(rng: &mut Rng, map: &mut Map, w: f32) {
    let plateau = -length(rng, 3, 5);
    let rim = plateau - 100.0;
    let far = rim - length(rng, 2, 5);
    map.block(WORLD, [0.0, plateau, 30.0], [w, -0.0, 50.0]);
    map.block(WORLD, [0.0, rim, 80.0], [w, plateau, 100.0]);
    let z = rng.range(-90.0, 40.0);
    map.block(WORLD, [0.0, far - 100.0, z - 10.0], [w, far, z]);
    map.ladders.push(LadderBox {
        entity: FIRST_LADDER,
        abs_min: [w / 2.0 - 16.0, far - 54.0, z],
        abs_max: [w / 2.0 + 16.0, far - 50.0, z + 100.0],
    });
}

trait IntoPoint {
    fn into_point(self, z: f32) -> Vec3;
}

impl IntoPoint for [f32; 2] {
    fn into_point(self, z: f32) -> Vec3 {
        [self[0], self[1], z]
    }
}

fn random_thing(rng: &mut Rng, map: &mut Map, size: [f32; 2]) {
    let (lo, hi) = place(rng, size, 2, 8);
    match rng.below(12) {
        // A crate, a step, or something too high.
        0 | 1 => {
            let z = [8.0, 16.0, 40.0, 57.5, 58.05, 62.0, 100.0][rng.below(7) as usize];
            let entity = if rng.one_in(3) { WALL } else { WORLD };
            map.block(entity, lo.into_point(-10.0), hi.into_point(z));
        }
        2 | 3 => {
            let axis = rng.below(2) as usize;
            let length = hi[axis] - lo[axis];
            let rise = length * rng.range(-1.2, 1.2);
            let hi = hi.into_point(rise.abs());
            map.ramp(lo.into_point(0.0), hi, axis, rise);
        }
        // A low ceiling.
        4 => {
            // A point on the floor is 1/32 up, and a bot stands in 71.9 units.
            let z = match rng.below(4) {
                0 => 72.0,
                _ => rng.range(37.0, 90.0),
            };
            map.block(WORLD, lo.into_point(z), hi.into_point(z + 20.0));
        }
        5 | 6 => {
            let entity = [DOOR, ROTATING_DOOR, BREAKABLE, HARD_BREAKABLE][rng.below(4) as usize];
            let z = rng.range(5.0, 120.0);
            let hi = if rng.one_in(2) {
                [lo[0] + 8.0, hi[1]]
            } else {
                hi
            };
            map.block(entity, lo.into_point(0.0), hi.into_point(z));
        }
        7 => {
            let hi = [lo[0] + 4.0, hi[1]];
            let glass = map.block(WALL, lo.into_point(0.0), hi.into_point(200.0));
            glass.is_glass = true;
        }
        // A pillar to hide behind.
        8 => {
            let hi = lo.map(|lo| lo + rng.range(30.0, 70.0));
            map.block(WORLD, lo.into_point(-10.0), hi.into_point(200.0));
        }
        // A high floor, some of them with a ladder.
        _ => {
            let z = rng.range(70.0, 260.0);
            let bottom = if rng.one_in(2) { z - 16.0 } else { -10.0 };
            map.block(WORLD, lo.into_point(bottom), hi.into_point(z));
            if map.ladders.len() < 4 && !rng.one_in(4) {
                let middle = (lo[1] + hi[1]) / 2.0;
                let (abs_min, abs_max) = if rng.one_in(2) {
                    (
                        [lo[0] - 4.0, middle - 16.0, 0.0],
                        [lo[0], middle + 16.0, z + 2.0],
                    )
                } else {
                    (
                        [hi[0], middle - 16.0, rng.range(0.0, 30.0)],
                        [hi[0] + 4.0, middle + 16.0, z],
                    )
                };
                let entity = FIRST_LADDER + map.ladders.len() as u16;
                if rng.one_in(3) {
                    map.block(entity, abs_min, abs_max);
                }
                map.ladders.push(LadderBox {
                    entity,
                    abs_min,
                    abs_max,
                });
            }
        }
    }
}

// ---- The game ----

struct World<'a> {
    map: &'a Map,
    now: f32,
    origin: Vec3,
    folder: String,
    /// The calls of this step, as nav.c prints them.
    calls: Vec<Value>,
    file: Option<Vec<u8>>,
}

fn text(call: &str, text: &str) -> Value {
    json!([call, text])
}

impl NavWorld for World<'_> {
    /// As `trace_brushes`.
    fn trace_line(
        &mut self,
        start: Vec3,
        end: Vec3,
        flags: i32,
        ignore: Option<u16>,
    ) -> TraceResult {
        let mut result = TraceResult {
            fraction: 1.0,
            ..TraceResult::default()
        };
        for brush in &self.map.brushes {
            if ignore == Some(brush.entity) && brush.entity != WORLD {
                continue;
            }
            if brush.is_glass && flags & IGNORE_GLASS != 0 {
                continue;
            }
            let (mut enter, mut leave, mut clip) = (-1.0, 1.0, None);
            let (mut starts_out, mut ends_out, mut misses) = (false, false, false);
            for p in &brush.planes {
                let side = |v: Vec3| p[0] * v[0] + p[1] * v[1] + p[2] * v[2] - p[3];
                let (d1, d2) = (side(start), side(end));
                starts_out |= d1 > 0.0;
                ends_out |= d2 > 0.0;
                if d1 > 0.0 && d2 >= d1 {
                    misses = true;
                    break;
                }
                if d1 <= 0.0 && d2 <= 0.0 {
                    continue;
                }
                if d1 > d2 {
                    let f = (d1 - 0.03125) / (d1 - d2);
                    if f > enter {
                        (enter, clip) = (f, Some([p[0], p[1], p[2]]));
                    }
                } else {
                    leave = ((d1 + 0.03125) / (d1 - d2)).min(leave);
                }
            }
            if misses {
                continue;
            }
            if !starts_out {
                result.start_solid = true;
                if !ends_out {
                    (result.fraction, result.hit) = (0.0, brush.entity);
                }
                continue;
            }
            if let Some(normal) = clip.filter(|_| enter < leave && enter < result.fraction) {
                (result.fraction, result.hit) = (enter.max(0.0), brush.entity);
                result.plane_normal = normal;
            }
        }
        result.end_pos = [0, 1, 2].map(|i| start[i] + result.fraction * (end[i] - start[i]));
        result
    }

    fn obstacle(&mut self, entity: u16) -> Obstacle {
        match entity {
            DOOR | ROTATING_DOOR => Obstacle::Door,
            BREAKABLE => Obstacle::Breakable,
            _ => Obstacle::Other,
        }
    }

    fn ladders(&mut self) -> Vec<LadderBox> {
        self.map.ladders.clone()
    }

    fn map_name(&mut self) -> String {
        "sample".into()
    }

    fn file_size(&mut self, name: &str) -> i32 {
        self.calls.push(text("size", name));
        BSP_SIZE
    }

    fn console_echo(&mut self, message: &str) {
        self.calls.push(text("echo", message));
    }

    fn hint_to_all(&mut self, message: &str) {
        self.calls.push(text("hint", message));
    }

    fn alert_console(&mut self, message: &str) {
        self.calls.push(text("alert", message));
    }

    fn bot_debug(&mut self) -> bool {
        false
    }

    fn phrases(&self) -> &dyn PlaceNames {
        &NoPhrases
    }

    fn random_long(&mut self, _: i32, _: i32) -> i32 {
        unreachable!()
    }
    fn load_file(&mut self, _: &str) -> Option<Vec<u8>> {
        unreachable!()
    }
    fn closest_player(&mut self, _: Vec3, _: Option<i32>) -> Option<(u16, f32)> {
        unreachable!()
    }
    fn closest_hostage(&mut self, _: Vec3) -> Option<(u16, f64)> {
        unreachable!()
    }
    fn max_clients(&mut self) -> u16 {
        unreachable!()
    }
    fn player(&mut self, _: u16) -> Option<NavPlayer> {
        unreachable!()
    }
    fn beam(&mut self, _: Vec3, _: Vec3, _: i32, _: [u8; 3]) {
        unreachable!()
    }
}

impl LearnWorld for World<'_> {
    fn time(&mut self) -> f32 {
        self.now += self.map.tick;
        self.now
    }

    fn quicksave(&mut self) -> bool {
        self.map.quicksave
    }

    fn learner(&mut self) -> Learner {
        Learner {
            entity: BOT,
            origin: self.origin,
            is_crouching: self.map.is_crouching,
        }
    }

    fn set_origin(&mut self, origin: Vec3) {
        self.origin = origin;
    }

    fn progress(&mut self, message: Progress) {
        const MSG_ALL: i32 = 2;
        const BOT_PROGRESS: i32 = 77;
        self.calls.push(match message {
            Progress::Draw(percent, title) => {
                json!(["message", MSG_ALL, BOT_PROGRESS, 0, percent, title])
            }
            Progress::Start(title) => json!(["message", MSG_ALL, BOT_PROGRESS, 1, title]),
            Progress::Hide => json!(["message", MSG_ALL, BOT_PROGRESS, 2]),
        });
    }

    fn game_dir(&mut self) -> String {
        self.folder.clone()
    }

    fn begin_file(&mut self, name: &str) -> bool {
        assert_eq!(name, format!("{}/maps/sample.nav", self.folder));
        self.map.has_folder
    }

    fn finish_file(&mut self, data: &[u8]) {
        self.file = Some(data.to_vec());
    }
}

// ---- The test ----

/// The learning process of tinyhlds, one think for each step.
struct Port<'a> {
    world: World<'a>,
    mesh: NavMesh,
    learner: Option<MapLearner>,
    is_started: bool,
}

impl<'a> Port<'a> {
    fn new(map: &'a Map) -> Self {
        Port {
            world: World {
                map,
                now: 0.0,
                origin: map.origin,
                folder: String::new(),
                calls: Vec::new(),
                file: None,
            },
            mesh: NavMesh::default(),
            learner: None,
            is_started: false,
        }
    }

    fn think(&mut self) {
        let Port { world, mesh, .. } = self;
        if !self.is_started {
            self.is_started = true;
            self.learner = MapLearner::start(mesh, world);
            return;
        }
        let learner = self.learner.as_mut().expect("the original is done too");
        if !learner.update(mesh, world) {
            self.learner = None;
            world.calls.push(json!(["completed"]));
        }
    }
}

fn bits(v: Vec3) -> Value {
    json!(v.map(f32::to_bits))
}

/// What the maps had, to know that the comparison reached the code.
#[derive(Debug, Default)]
struct Seen {
    areas: usize,
    crouch: usize,
    jump: usize,
    no_start: usize,
    cover: usize,
    good_sniper: usize,
    ideal_sniper: usize,
    approach: usize,
    encounter_spots: usize,
    failed_saves: usize,
}

#[test]
fn learned_maps_match_the_original() {
    let mut rng = Rng(0x1357_2468);
    let maps: Vec<Map> = (0..MAPS).map(|_| random_map(&mut rng)).collect();
    let output = recorded::recorded("nav_learn");

    let mut seen = Seen::default();
    let mut ports: Vec<Port> = maps.iter().map(Port::new).collect();
    for line in output.lines() {
        let step: Value = serde_json::from_str(line).expect("sample prints JSON");
        let case = step["case"].as_u64().expect("a number") as usize;
        let port = &mut ports[case];
        let op = step["op"].as_str().expect("a name");
        let out = match op {
            "folder" => {
                port.world.folder = step["out"].as_str().expect("a name").into();
                step["out"].clone()
            }
            "think" => {
                port.think();
                if port.learner.is_none() && port.world.file.is_none() {
                    seen.failed_saves += 1;
                }
                // Tinyhlds has no number for its mode, so only the normal one counts.
                let mode = match &port.learner {
                    Some(_) if step["out"][0] != 0 => step["out"][0].clone(),
                    Some(_) => json!("running"),
                    None => json!(0),
                };
                json!([mode, bits(port.world.origin)])
            }
            "file" => json!(u8::from(port.world.file.is_some())),
            "save" => json!(port.mesh.save(&mut port.world)),
            "spots" => {
                look(&port.mesh, &mut seen);
                let spots = port.mesh.hiding_spots().iter();
                json!(spots
                    .map(|spot| json!([spot.id, bits(spot.pos), spot.flags]))
                    .collect::<Vec<_>>())
            }
            _ => panic!("map {case}: sample says {op}"),
        };
        let calls = Value::from(std::mem::take(&mut port.world.calls));
        assert_eq!(
            calls, step["calls"],
            "map {case}: {op} calls, left tinyhlds"
        );
        assert_eq!(out, step["out"], "map {case}: {op}, left tinyhlds");
    }
    for (case, port) in ports.iter().enumerate() {
        assert!(port.is_started && port.learner.is_none(), "map {case} ends");
    }
    println!("{seen:?}");
    let Seen {
        areas,
        crouch,
        jump,
        no_start,
        cover,
        good_sniper,
        ideal_sniper,
        approach,
        encounter_spots,
        failed_saves,
    } = seen;
    assert!(areas > 1000 && crouch > 100 && jump > 50 && no_start > 5);
    assert!(cover > 100 && good_sniper > 10 && ideal_sniper > 10);
    assert!(approach > 100 && encounter_spots > 1000 && failed_saves > 10);
}

const MAPS: usize = 100;

fn look(mesh: &NavMesh, seen: &mut Seen) {
    for (_, area) in mesh.areas() {
        seen.areas += 1;
        seen.crouch += usize::from(area.attributes & ATTR_CROUCH != 0);
        seen.jump += usize::from(area.attributes & ATTR_JUMP != 0);
        seen.approach += area.approach.len();
        seen.encounter_spots += area
            .encounters
            .iter()
            .map(|encounter| encounter.spots.len())
            .sum::<usize>();
    }
    for spot in mesh.hiding_spots() {
        seen.cover += usize::from(spot.flags & SPOT_IN_COVER != 0);
        seen.good_sniper += usize::from(spot.flags & SPOT_GOOD_SNIPER != 0);
        seen.ideal_sniper += usize::from(spot.flags & SPOT_IDEAL_SNIPER != 0);
    }
    seen.no_start += usize::from(mesh.areas().next().is_none());
}
