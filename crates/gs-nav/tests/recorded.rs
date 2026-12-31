//! Differential test: gs-nav against the real nav files of the original game.
//!
//! The test writes random `.nav` files, some of them damaged. The recording
//! loads each one, then mixes questions and changes, and has every step with its calls into the
//! engine. Tinyhlds
//! repeats the steps, gets the same answers from the engine, and must make the same calls and give
//! the same results, bit for bit. Paths, hiding spots, danger and the walk along a path join in the
//! same way. The one who walks is a puppet that says where it is. The mesh of de_dust2 joins when
//! `$TINYHLDS_DE_DUST2` and `$TINYHLDS_DE_DUST2_NAV` name its files.

mod common;

use common::Rng;
use gs_hooks::surface::TraceResult;
use gs_nav::*;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

// ---- The cases ----

fn floats(out: &mut Vec<u8>, values: &[f32]) {
    out.extend(values.iter().flat_map(|v| v.to_le_bytes()));
}

struct Case {
    bsp_size: i32,
    phrases: bool,
    bot_debug: bool,
    ladders: Vec<LadderBox>,
    loc: Option<Vec<u8>>,
    nav: Option<Vec<u8>>,
}

/// NUM_TRAVERSE_TYPES: the first segment of a path has no way in.
const NUM_TRAVERSE_TYPES: u8 = 7;

/// The entity number of the first ladder.
const FIRST_LADDER: u16 = 6;
const COLUMNS: u32 = 5;
const STEP: f32 = 25.0;
const NAMES: [&str; 8] = [
    "Middle",
    "BombsiteA",
    "Phrase",
    "BombsiteB",
    "CTSpawn",
    "Nowhere",
    "",
    "Tunnel",
];

fn random_case(rng: &mut Rng) -> Case {
    let bsp_size = 1000 + rng.below(1000) as i32;
    let count = if rng.one_in(30) { 0 } else { 1 + rng.below(30) };
    let version = if rng.one_in(2) { 5 } else { rng.below(7) };
    let mut nav = random_nav(rng, version, count, bsp_size);
    match rng.below(12) {
        0 => nav.truncate(rng.below(nav.len() as u32) as usize),
        1 => {
            for _ in 0..=rng.below(3) {
                let i = rng.below(nav.len() as u32) as usize;
                nav[i] = rng.below(256) as u8;
            }
        }
        _ => {}
    }
    Case {
        bsp_size,
        phrases: rng.one_in(2),
        bot_debug: rng.one_in(4),
        ladders: (0..rng.below(5))
            .map(|i| random_ladder(rng, FIRST_LADDER + i as u16))
            .collect(),
        loc: (!rng.one_in(4)).then(|| random_loc(rng, count)),
        nav: (!rng.one_in(40)).then_some(nav),
    }
}

fn random_ladder(rng: &mut Rng, entity: u16) -> LadderBox {
    let x = rng.range(0.0, 800.0);
    let y = rng.range(0.0, 1000.0);
    let z = rng.range(-60.0, 60.0);
    let (wide, thin) = (rng.range(16.0, 48.0), rng.range(1.0, 8.0));
    let [w, d] = if rng.one_in(2) {
        [wide, thin]
    } else {
        [thin, wide]
    };
    LadderBox {
        entity,
        abs_min: [x, y, z],
        abs_max: [x + w, y + d, z + rng.range(20.0, 300.0)],
    }
}

/// The place file of an old mesh.
fn random_loc(rng: &mut Rng, areas: u32) -> Vec<u8> {
    let places = rng.below(5);
    let mut text = format!("{places}\n");
    for _ in 0..places {
        let name = NAMES[rng.below(6) as usize];
        text += &if rng.one_in(3) {
            format!("\"{name}\" // a comment\n")
        } else {
            format!("{name}\n")
        };
    }
    for _ in 0..rng.below(30) {
        // A position past the end of the list reads other memory in the original.
        let position = if places == 0 {
            0
        } else {
            1 + rng.below(places)
        };
        text += &format!("{} {position}\n", rng.below(areas + 3));
    }
    text.into_bytes()
}

/// Areas in rows of [`COLUMNS`], most of them connected to their neighbours. The second half
/// is a floor above the first.
fn random_nav(rng: &mut Rng, version: u32, count: u32, bsp_size: i32) -> Vec<u8> {
    let mut out = Vec::new();
    let magic = if rng.one_in(40) { 7 } else { NAV_MAGIC_NUMBER };
    out.extend(magic.to_le_bytes());
    out.extend(version.to_le_bytes());
    if version >= 4 {
        let size = bsp_size + i32::from(rng.one_in(4));
        out.extend(if rng.one_in(20) { 0 } else { size }.to_le_bytes());
    }
    let places = rng.below(6) as u16;
    if version >= 5 {
        out.extend(places.to_le_bytes());
        for _ in 0..places {
            let name = NAMES[rng.below(8) as usize];
            out.extend((name.len() as u16 + 1).to_le_bytes());
            out.extend(name.as_bytes());
            out.push(0);
        }
    }
    out.extend(count.to_le_bytes());

    // The original cannot save a connection to a missing area, so most files have none.
    let some_missing = rng.one_in(3);
    let twins = rng.one_in(6);
    // Areas of one size give many paths of the same cost.
    let even = rng.one_in(4);
    let first = 1 + rng.below(50);
    let area_id = |rng: &mut Rng, i: u32| {
        if some_missing && rng.one_in(8) {
            rng.below(400)
        } else if twins && i % 7 == 3 {
            first
        } else {
            first + i
        }
    };
    let mut spot_ids = Vec::new();
    for i in 0..count {
        let id = if twins && i % 7 == 3 {
            first
        } else {
            first + i
        };
        let floor = i / (count / 2 + 1);
        let cell = i % (count / 2 + 1);
        let width = if even {
            150.0
        } else {
            STEP * (2 + rng.below(6)) as f32
        };
        let x = (cell % COLUMNS) as f32 * 150.0;
        let y = (cell / COLUMNS) as f32 * 150.0;
        let bump = if even { 0 } else { rng.below(5) * 9 };
        let z = floor as f32 * 100.0 + bump as f32;
        let slope = if even || rng.one_in(2) {
            0.0
        } else {
            rng.range(-60.0, 60.0)
        };
        let depth = if rng.one_in(30) {
            0.0
        } else {
            width.min(150.0)
        };
        out.extend(id.to_le_bytes());
        out.push(rng.below(16) as u8);
        floats(
            &mut out,
            &[x, y, z, x + 150.0f32.min(width * 2.0), y + depth, z + slope],
        );
        floats(
            &mut out,
            &[z + rng.range(-9.0, 9.0), z + rng.range(0.0, slope.abs())],
        );

        let neighbours = [
            i.checked_sub(COLUMNS),
            Some(i + 1),
            Some(i + COLUMNS),
            i.checked_sub(1),
        ]
        .map(|n| n.filter(|&n| n < count));
        for neighbour in neighbours {
            let mut side = Vec::new();
            if let Some(n) = neighbour.filter(|_| !rng.one_in(4)) {
                side.push(area_id(rng, n));
            }
            for _ in 0..rng.below(8) / 6 {
                let n = rng.below(count);
                side.push(area_id(rng, n));
            }
            out.extend((side.len() as u32).to_le_bytes());
            out.extend(side.iter().flat_map(|id| id.to_le_bytes()));
        }

        let spots = rng.below(4);
        out.push(spots as u8);
        for _ in 0..spots {
            if version != 1 {
                let id = if rng.one_in(20) {
                    1
                } else {
                    1 + spot_ids.len() as u32
                };
                spot_ids.push(id);
                out.extend(id.to_le_bytes());
            }
            floats(
                &mut out,
                &[x + rng.range(0.0, 150.0), y + rng.range(0.0, 150.0), z],
            );
            if version != 1 {
                out.push(rng.below(8) as u8);
            }
        }

        let approach = if rng.one_in(400) {
            17
        } else {
            rng.below(5) as u8
        };
        out.push(approach);
        for _ in 0..approach {
            for how in [false, true, true] {
                let n = rng.below(count);
                let id = if rng.one_in(8) { 0 } else { area_id(rng, n) };
                out.extend(id.to_le_bytes());
                if how {
                    out.push(rng.below(9) as u8);
                }
            }
        }

        let encounters = rng.below(4);
        out.extend(encounters.to_le_bytes());
        for _ in 0..encounters {
            for _ in 0..2 {
                let n = neighbours[rng.below(4) as usize].unwrap_or(i);
                let id = area_id(rng, n);
                out.extend(id.to_le_bytes());
                if version >= 3 {
                    out.push(rng.below(4) as u8);
                }
            }
            if version < 3 {
                floats(&mut out, &[0.5; 6]);
            }
            let spots = rng.below(4) as u8;
            out.push(spots);
            for _ in 0..spots {
                if version < 3 {
                    floats(&mut out, &[0.25; 4]);
                    continue;
                }
                let known = rng.below(spot_ids.len().max(1) as u32) as usize;
                let id = spot_ids.get(known).copied().unwrap_or(1);
                let id = if some_missing && rng.one_in(6) {
                    9999
                } else {
                    id
                };
                out.extend(id.to_le_bytes());
                out.push(rng.below(256) as u8);
            }
        }
        if version >= 5 {
            let past_the_end = if rng.one_in(20) { 2 } else { 1 };
            let place = rng.below(u32::from(places) + past_the_end) as u16;
            out.extend(place.to_le_bytes());
        }
    }
    out
}

// ---- The game ----

struct Phrases;

impl PlaceNames for Phrases {
    fn is_valid(&self) -> bool {
        true
    }

    fn name_to_id(&self, name: &[u8]) -> Place {
        match name {
            b"Middle" => 900,
            b"BombsiteA" => 12,
            b"Phrase" => 13,
            b"" => 14,
            _ => UNDEFINED_PLACE,
        }
    }

    fn id_to_name(&self, place: Place) -> Option<&[u8]> {
        match place {
            900 => Some(b"Middle"),
            12 => Some(b"BombsiteA"),
            13 => Some(b"Phrase"),
            14 => Some(b""),
            _ => None,
        }
    }
}

/// The time, the live players, and the hostages.
#[derive(Default)]
struct Scene {
    now: f32,
    players: BTreeMap<u16, NavPlayer>,
    hostages: Vec<(u16, Vec3)>,
}

/// The game of one case. With `calls`, every call must be the next one that the recording recorded,
/// and gives its result. Without, each trace is clear.
struct World<'a> {
    case: &'a Case,
    calls: Option<VecDeque<Value>>,
    /// The traces of this step. Nobody records the same question twice.
    traces: BTreeMap<String, TraceResult>,
    scene: Scene,
}

impl World<'_> {
    /// Checks the next call and returns what the engine answered.
    fn call(&mut self, given: Value) -> Option<Vec<Value>> {
        let calls = self.calls.as_mut()?;
        let Some(Value::Array(mut call)) = calls.pop_front() else {
            panic!("a call that the original does not make: {given}");
        };
        let given = given.as_array().expect("the call is a list");
        let answer = call.split_off(given.len().min(call.len()));
        assert!(
            call.len() == given.len() && call.iter().zip(given).all(|(a, b)| is_same(a, b)),
            "a call differs:\n{call:?} from the C++,\n{given:?} from tinyhlds"
        );
        Some(answer)
    }
}

impl NavWorld for World<'_> {
    fn trace_line(
        &mut self,
        start: Vec3,
        end: Vec3,
        flags: i32,
        ignore: Option<u16>,
    ) -> TraceResult {
        let ignore = ignore.map_or(-1, i32::from);
        let question = json!(["trace", vec(start), vec(end), flags, ignore]);
        let key = question.to_string();
        if let Some(&asked) = self.traces.get(&key) {
            return asked;
        }
        let Some(answer) = self.call(question) else {
            return TraceResult {
                fraction: 1.0,
                end_pos: end,
                ..TraceResult::default()
            };
        };
        let result = TraceResult {
            fraction: float(&answer[0]),
            end_pos: vector(&answer[1]),
            plane_normal: vector(&answer[2]),
            start_solid: answer[3] != 0,
            hit: int(&answer[4]) as u16,
            ..TraceResult::default()
        };
        self.traces.insert(key, result);
        result
    }

    fn obstacle(&mut self, entity: u16) -> Obstacle {
        match entity {
            0 => panic!("the world is no obstacle"),
            1 | 2 => Obstacle::Door,
            3 => Obstacle::Breakable,
            _ => Obstacle::Other,
        }
    }

    fn ladders(&mut self) -> Vec<LadderBox> {
        self.case.ladders.clone()
    }

    fn random_long(&mut self, low: i32, high: i32) -> i32 {
        let call = self.call(json!(["random", low, high]));
        call.map_or(low, |answer| int(&answer[0]) as i32)
    }

    fn map_name(&mut self) -> String {
        "sample".to_owned()
    }

    fn load_file(&mut self, name: &str) -> Option<Vec<u8>> {
        self.call(json!(["load", name]));
        if name.ends_with(".loc") {
            self.case.loc.clone()
        } else {
            self.case.nav.clone()
        }
    }

    fn file_size(&mut self, name: &str) -> i32 {
        self.call(json!(["size", name]));
        self.case.bsp_size
    }

    fn console_echo(&mut self, text: &str) {
        self.call(json!(["echo", text]));
    }

    fn alert_console(&mut self, text: &str) {
        self.call(json!(["alert", text]));
    }

    fn hint_to_all(&mut self, text: &str) {
        self.call(json!(["hint", text]));
    }

    fn bot_debug(&mut self) -> bool {
        self.case.bot_debug
    }

    fn phrases(&self) -> &dyn PlaceNames {
        if self.case.phrases {
            &Phrases
        } else {
            &NoPhrases
        }
    }

    fn closest_player(&mut self, pos: Vec3, team: Option<i32>) -> Option<(u16, f32)> {
        let players = self.scene.players.values();
        let players = players.filter(|p| team.is_none_or(|team| p.team == team));
        closest_player(players.map(|p| (p.entity, p.origin)), pos)
    }

    fn closest_hostage(&mut self, pos: Vec3) -> Option<(u16, f64)> {
        closest_hostage(self.scene.hostages.iter().copied(), pos)
    }

    fn max_clients(&mut self) -> u16 {
        8
    }

    fn player(&mut self, slot: u16) -> Option<NavPlayer> {
        self.scene.players.get(&slot).copied()
    }

    fn beam(&mut self, from: Vec3, to: Vec3, lifetime: i32, [r, g, b]: [u8; 3]) {
        self.call(json!(["beam", vec(from), vec(to), lifetime, r, g, b]));
    }
}

// ---- Values ----

fn bits(value: f32) -> Value {
    json!(value.to_bits())
}

fn vec(v: Vec3) -> Value {
    json!(v.map(f32::to_bits))
}

fn int(value: &Value) -> i64 {
    value.as_i64().expect("a number")
}

fn float(value: &Value) -> f32 {
    f32::from_bits(int(value) as u32)
}

fn vector(value: &Value) -> Vec3 {
    [0, 1, 2].map(|i| float(&value[i]))
}

fn direction(value: &Value) -> NavDir {
    NavDir::ALL[int(value) as usize]
}

fn list(value: &Value) -> &Vec<Value> {
    value.as_array().expect("a list")
}

/// An entity number. `None` for -1.
fn entity(value: &Value) -> Option<u16> {
    u16::try_from(int(value)).ok()
}

/// The costs, with their checksum.
struct Cost {
    kind: i64,
    sum: u32,
}

impl Cost {
    fn new(kind: &Value) -> Self {
        let kind = int(kind);
        let sum = 2_166_136_261;
        Cost { kind, sum }
    }

    fn of(&mut self, port: &Ids, mesh: &NavMesh, area: AreaId, from: Option<From>) -> f64 {
        let ladder = from.and_then(|from| from.ladder);
        let parts = [
            port.number(mesh, Some(area)),
            port.number(mesh, from.map(|from| from.area)),
            ladder.map_or(json!(-1), |id| ladder_number(mesh, id)),
        ];
        for part in &parts {
            self.sum = (self.sum ^ int(part) as u32).wrapping_mul(16_777_619);
        }
        let Some(from) = from.filter(|_| self.kind != 0) else {
            return shortest_path_cost(mesh, area, from);
        };
        let id = mesh[area].id;
        if id % 7 == 3 {
            -1.0
        } else {
            f64::from(from.cost_so_far) + (50 * (self.kind + i64::from(id % 3))) as f64
        }
    }
}

/// Who follows the path. It says what nav.c said, and writes down what it must do.
struct Walker<'a> {
    input: &'a Value,
    mesh: &'a NavMesh,
    ids: &'a Ids,
    acts: Vec<Value>,
}

impl Walker<'_> {
    fn flag(&self, i: usize) -> bool {
        self.input[i] != 0
    }

    fn ladder_act(
        &self,
        name: &str,
        ladder: LadderId,
        how: Traverse,
        from: Option<Vec3>,
        to: Option<Vec3>,
    ) -> Vec<Value> {
        vec![
            json!(name),
            ladder_number(self.mesh, ladder),
            json!(how.number()),
            json!(from.map(vec)),
            json!(to.map(vec)),
        ]
    }
}

impl Improv for Walker<'_> {
    fn feet(&self) -> Vec3 {
        vector(&self.input[0])
    }
    fn centroid(&self) -> Vec3 {
        vector(&self.input[1])
    }
    fn eyes(&self) -> Vec3 {
        vector(&self.input[2])
    }
    fn move_angle(&self) -> f32 {
        float(&self.input[3])
    }
    fn is_running(&self) -> bool {
        self.flag(4)
    }
    fn is_crouching(&self) -> bool {
        self.flag(5)
    }
    fn is_jumping(&self) -> bool {
        self.flag(6)
    }
    fn is_using_ladder(&self) -> bool {
        self.flag(7)
    }
    fn last_known_area(&self) -> Option<AreaId> {
        let i = usize::try_from(int(&self.input[8])).ok()?;
        Some(self.ids.0[i])
    }
    fn ground_with_floor(&mut self, pos: Vec3, _: &mut dyn NavWorld) -> Option<(f32, Vec3)> {
        self.acts.push(json!(["ground", vec(pos)]));
        let ground = self.input[10].as_array()?;
        Some((float(&ground[0]), vector(&ground[1])))
    }
    fn crouch(&mut self) {
        self.acts.push(json!("crouch"));
    }
    fn stand_up(&mut self, _: &mut dyn NavWorld) {
        self.acts.push(json!("stand"));
    }
    fn track_path(&mut self, goal: Vec3, delta: f32) {
        self.acts.push(json!(["track", vec(goal), bits(delta)]));
    }
    fn start_ladder(
        &mut self,
        ladder: LadderId,
        how: Traverse,
        from: Option<Vec3>,
        to: Option<Vec3>,
    ) {
        let act = self.ladder_act("start ladder", ladder, how, from, to);
        self.acts.push(act.into());
    }
    fn traverse_ladder(
        &mut self,
        ladder: LadderId,
        how: Traverse,
        from: Option<Vec3>,
        to: Option<Vec3>,
        delta: f32,
    ) -> bool {
        let mut act = self.ladder_act("ladder", ladder, how, from, to);
        act.push(bits(delta));
        self.acts.push(act.into());
        self.flag(9)
    }
    fn on_move_to_success(&mut self, goal: Vec3) {
        self.acts.push(json!(["success", vec(goal)]));
    }
    fn on_move_to_failure(&mut self, goal: Vec3, reason: MoveFailure) {
        self.acts.push(json!(["failure", vec(goal), reason as u8]));
    }
}

/// The areas in the order of creation.
#[derive(Default)]
struct Ids(Vec<AreaId>);

impl Ids {
    /// The number of an area. -1 for none and for a deleted one.
    fn number(&self, mesh: &NavMesh, id: Option<AreaId>) -> Value {
        let id = id.filter(|&id| mesh.get(id).is_some());
        let position = id.and_then(|id| self.0.iter().position(|&other| other == id));
        position.map_or(json!(-1), |i| json!(i))
    }
}

fn ladder_number(mesh: &NavMesh, id: LadderId) -> Value {
    let ladder = &mesh[id];
    let mut ladders = mesh.ladders().iter();
    json!(ladders.position(|other| std::ptr::eq(other, ladder)))
}

/// The state of tinyhlds.
#[derive(Default)]
struct Port {
    mesh: NavMesh,
    ids: Ids,
    search: NavSearch,
    danger: DangerMap,
    path: NavPath,
    follower: PathFollower,
}

impl Port {
    fn id(&self, value: &Value) -> AreaId {
        self.ids.0[int(value) as usize]
    }

    fn area(&self, value: &Value) -> &NavArea {
        &self.mesh[self.id(value)]
    }

    fn number(&self, id: Option<AreaId>) -> Value {
        self.ids.number(&self.mesh, id)
    }

    fn spot_number(&self, id: Option<SpotId>) -> Value {
        let spot = id.map(|id| &self.mesh[id]);
        let mut spots = self.mesh.hiding_spots().iter();
        let position = spot.and_then(|spot| spots.position(|other| std::ptr::eq(other, spot)));
        position.map_or(json!(-1), |i| json!(i))
    }

    fn print_path(&self) -> Value {
        let segments = self.path.segments().iter();
        json!(segments
            .map(|s| json!([
                self.number(Some(s.area)),
                s.how.map_or(NUM_TRAVERSE_TYPES, Traverse::number),
                vec(s.pos),
                s.ladder
                    .map_or(json!(-1), |id| ladder_number(&self.mesh, id))
            ]))
            .collect::<Vec<_>>())
    }

    fn print_area(&self, area: &NavArea) -> Value {
        let number = |id: &Option<AreaId>| self.number(*id);
        let sides = area.connect.each_ref();
        let connect = sides.map(|side| side.iter().map(number).collect::<Vec<_>>());
        let ladders = area.ladders.each_ref().map(|list| {
            list.iter()
                .map(|&id| ladder_number(&self.mesh, id))
                .collect::<Vec<_>>()
        });
        let spots: Vec<_> = area
            .hiding_spots
            .iter()
            .map(|&id| self.spot_number(Some(id)))
            .collect();
        let approach: Vec<_> = area
            .approach
            .iter()
            .map(|a| {
                json!([
                    self.number(a.here),
                    self.number(a.prev),
                    a.prev_to_here,
                    self.number(a.next),
                    a.here_to_next
                ])
            })
            .collect();
        let encounters: Vec<_> = area
            .encounters
            .iter()
            .map(|e| {
                let path = (e.from.is_some() && e.to.is_some()).then_some(e.path);
                let spots: Vec<_> = e
                    .spots
                    .iter()
                    .map(|order| json!([bits(order.t), self.spot_number(order.spot)]))
                    .collect();
                json!([
                    self.number(e.from),
                    e.from_dir,
                    self.number(e.to),
                    e.to_dir,
                    path.map(|path| vec(path.from)),
                    path.map(|path| vec(path.to)),
                    spots
                ])
            })
            .collect();
        json!([
            area.id,
            area.attributes,
            area.place,
            vec(area.extent.lo),
            vec(area.extent.hi),
            vec(area.center),
            bits(area.ne_z),
            bits(area.sw_z),
            connect,
            ladders,
            spots,
            approach,
            encounters
        ])
    }

    fn print_ladder(&self, ladder: &NavLadder) -> Value {
        json!([
            ladder.entity,
            vec(ladder.top),
            vec(ladder.bottom),
            bits(ladder.length),
            ladder.dir as u8,
            self.number(ladder.bottom_area),
            self.number(ladder.top_forward),
            self.number(ladder.top_left),
            self.number(ladder.top_right),
            self.number(ladder.top_behind),
            u8::from(ladder.is_dangling)
        ])
    }

    /// Runs one step and returns its result.
    fn step(&mut self, op: &str, input: &Value, world: &mut World) -> Value {
        let flag = |b: bool| json!(u8::from(b));
        let ground = |found: Option<(f32, Vec3)>| json!(found.map(|(z, n)| [bits(z), vec(n)]));
        match op {
            "sanity" => {
                sanity_check(world, Some("sample"));
                Value::Null
            }
            "load" => {
                let error = self.mesh.load(world);
                self.ids.0 = self.mesh.areas().map(|(id, _)| id).collect();
                self.danger.clear();
                json!(error as u8)
            }
            "save" => json!(self.mesh.save(world)),
            "area" => self.print_area(self.area(input)),
            "spots" => {
                let spots = self.mesh.hiding_spots().iter();
                json!(spots
                    .map(|spot| json!([spot.id, vec(spot.pos), spot.flags]))
                    .collect::<Vec<_>>())
            }
            "ladders" => {
                let ladders = self.mesh.ladders().iter();
                json!(ladders.map(|l| self.print_ladder(l)).collect::<Vec<_>>())
            }
            "count" => json!([self.mesh.area_count(), flag(self.mesh.is_valid())]),

            "strip" => {
                self.mesh.strip();
                Value::Null
            }
            "destroy_spots" => {
                self.mesh.destroy_hiding_spots();
                Value::Null
            }
            "destroy" => {
                self.mesh.destroy();
                self.ids.0.clear();
                Value::Null
            }
            "connect" => {
                let (from, to) = (self.id(&input[0]), self.id(&input[1]));
                self.mesh.connect(from, to, direction(&input[2]));
                Value::Null
            }
            "disconnect" => {
                let (from, to) = (self.id(&input[0]), self.id(&input[1]));
                self.mesh.disconnect(from, to);
                Value::Null
            }
            "delete" => {
                self.mesh.delete_area(self.id(input));
                Value::Null
            }
            "create" => {
                let corners: Vec<Vec3> = input.as_array().unwrap().iter().map(vector).collect();
                let area = match corners[..] {
                    [corner, other] => self.mesh.new_flat_area(corner, other),
                    [nw, ne, se, sw] => self.mesh.new_area([nw, ne, se, sw]),
                    _ => panic!("corners: {input}"),
                };
                let number = json!(area.id);
                self.ids.0.push(self.mesh.add_area(area));
                number
            }

            "area_at" => self.number(self.mesh.area_at(vector(&input[0]), float(&input[1]))),
            "nearest" => {
                let any_z = input[1] != 0;
                self.number(self.mesh.nearest_area(vector(&input[0]), any_z, world))
            }
            "place_at" => json!(self.mesh.place_at(vector(input), world)),
            "by_number" => self.number(self.mesh.area_by_number(int(input) as u32)),
            "contains" => {
                let (id, pos) = (self.id(&input[0]), vector(&input[1]));
                let in_extent = self.mesh[id].extent.contains(pos);
                json!([flag(self.mesh.contains(id, pos)), flag(in_extent)])
            }
            "closest" => vec(self.area(&input[0]).closest_point(vector(&input[1]))),
            "distance" => bits(self.area(&input[0]).distance_squared(vector(&input[1])) as f32),
            "z" => {
                let (area, pos) = (self.area(&input[0]), vector(&input[1]));
                json!([
                    bits(area.z_at(pos[0], pos[1]) as f32),
                    flag(area.is_overlapping_point(pos))
                ])
            }
            "direction" => json!(self.area(&input[0]).direction_to(vector(&input[1])) as u8),
            "portal" => {
                let (from, to) = (self.area(&input[0]), self.area(&input[1]));
                let ([x, y], half_width) = from.portal_center(to, direction(&input[2]));
                json!([bits(x), bits(y), bits(half_width)])
            }
            "cross" => {
                let (from, to) = (self.id(&input[0]), self.id(&input[1]));
                let (dir, pos) = (direction(&input[2]), vector(&input[3]));
                let point = self.mesh.closest_point_in_portal(from, to, dir, pos);
                json!([bits(point[0]), bits(point[1])])
            }
            "edge" => flag(self.mesh.is_edge(self.id(&input[0]), direction(&input[1]))),
            "connected" => {
                let dir = NavDir::ALL.get(int(&input[2]) as usize).copied();
                let (from, to) = (self.id(&input[0]), self.id(&input[1]));
                flag(self.mesh.is_connected(from, to, dir))
            }
            "pair" => {
                let height = self
                    .mesh
                    .height_change(self.id(&input[0]), self.id(&input[1]));
                let (a, b) = (self.area(&input[0]), self.area(&input[1]));
                json!([
                    bits(height as f32),
                    flag(a.is_overlapping(b)),
                    flag(a.is_overlapping_x(b)),
                    flag(a.is_overlapping_y(b)),
                    flag(a.is_coplanar(b)),
                    bits(a.slope() as f32),
                    flag(a.is_degenerate())
                ])
            }
            "random_adjacent" => {
                let (area, dir) = (self.id(&input[0]), direction(&input[1]));
                self.number(self.mesh.random_adjacent_area(area, dir, world))
            }
            "corners" => json!(self.area(input).corners().map(vec)),

            "ground" => ground(ground_height(world, vector(input))),
            "simple_ground" => ground(simple_ground_height(world, vector(input))),
            "walkable" => {
                let (from, to) = (vector(&input[0]), vector(&input[1]));
                let flags = int(&input[2]) as u32;
                flag(is_walkable_trace_line_clear(world, from, to, flags))
            }
            "angles" => {
                let (a, b, dir) = (float(&input[0]), float(&input[1]), direction(&input[2]));
                let (p, q) = (vector(&input[3]), vector(&input[4]));
                let (mut snap, mut moved) = (p, p);
                snap_position_to_grid(&mut snap);
                add_direction_vector(&mut moved, dir, a);
                json!([
                    bits(normalize_angle(a.into()) as f32),
                    bits(normalize_angle_positive(a.into()) as f32),
                    bits(angle_difference(a, b) as f32),
                    flag(angles_are_equal(a, b, 5.0)),
                    angle_to_direction(a.into()) as u8,
                    dir.opposite() as u8,
                    dir.left() as u8,
                    dir.right() as u8,
                    bits(dir.angle()),
                    bits(snap_to_grid(a)),
                    vec(snap),
                    vec(moved),
                    flag(vectors_are_equal(p, q, 0.1))
                ])
            }
            _ => self.search_step(op, input, world),
        }
    }

    /// The steps about paths, spots, danger and players.
    fn search_step(&mut self, op: &str, input: &Value, world: &mut World) -> Value {
        let flag = |b: bool| json!(u8::from(b));
        let now = world.scene.now;
        let mesh = &self.mesh;
        let ids = &self.ids;
        let area = |i: usize| ids.0[int(&input[i]) as usize];
        let some_area = |i: usize| (input[i] != -1).then(|| area(i));
        let costs = |cost: &Value| Cost::new(cost);
        match op {
            "scene" => {
                let players = list(&input[1]).iter().map(|p| {
                    let player = NavPlayer {
                        entity: int(&p[1]) as u16,
                        team: int(&p[2]) as i32,
                        origin: vector(&p[3]),
                        forward: vector(&p[4]),
                    };
                    (int(&p[0]) as u16, player)
                });
                let hostages = list(&input[2]).iter();
                world.scene = Scene {
                    now: float(&input[0]),
                    players: players.collect(),
                    hostages: hostages
                        .map(|h| (int(&h[0]) as u16, vector(&h[1])))
                        .collect(),
                };
                Value::Null
            }
            "search" => {
                let mut cost = costs(&input[3]);
                let (start, goal) = (area(0), some_area(1));
                let goal_pos = (!input[2].is_null()).then(|| vector(&input[2]));
                let (found, closest) =
                    self.search
                        .build_path(mesh, start, goal, goal_pos, &mut |area, from| {
                            cost.of(ids, mesh, area, from)
                        });
                let mut way = Vec::new();
                let mut at = closest;
                while let Some(area) = at {
                    let parent = self.search.parent(area);
                    let so_far = if closest == Some(start) {
                        json!(0)
                    } else {
                        bits(self.search.cost_so_far(area))
                    };
                    way.push(json!([
                        self.number(at),
                        parent.map_or(-1, |(_, how)| i32::from(how.number())),
                        so_far
                    ]));
                    at = parent.map(|(area, _)| area);
                }
                json!([flag(found), cost.sum, way])
            }
            "travel" => {
                let mut cost = costs(&input[2]);
                let length =
                    self.search
                        .travel_distance(mesh, area(0), area(1), &mut |area, from| {
                            cost.of(ids, mesh, area, from)
                        });
                json!([cost.sum, bits(length as f32)])
            }
            "travel_to" => {
                let mut cost = costs(&input[3]);
                let length = self.search.travel_distance_to(
                    mesh,
                    vector(&input[0]),
                    area(1),
                    vector(&input[2]),
                    &mut |area, from| cost.of(ids, mesh, area, from),
                    world,
                );
                json!([cost.sum, bits(length as f32)])
            }
            "surrounding" => {
                let mut seen = Vec::new();
                let stop = int(&input[3]) as u32;
                let (pos, range) = (vector(&input[1]), float(&input[2]));
                self.search
                    .surrounding(mesh, area(0), pos, range, &mut |area, _| {
                        seen.push(ids.number(mesh, Some(area)));
                        !mesh[area].id.is_multiple_of(stop)
                    });
                json!(seen)
            }

            "danger_add" => {
                let (team, amount) = (int(&input[1]) as usize, float(&input[2]));
                self.danger.increase(area(0), team, amount.into(), now);
                Value::Null
            }
            "danger_near" => {
                let (team, amount) = (int(&input[0]) as usize, float(&input[1]));
                let (start, pos, radius) = (area(2), vector(&input[3]), float(&input[4]));
                self.danger.increase_nearby(
                    &mut self.search,
                    mesh,
                    team,
                    amount,
                    start,
                    pos,
                    radius,
                    now,
                );
                Value::Null
            }
            "danger" => bits(self.danger.get(area(0), int(&input[1]) as usize, now)),
            "danger_draw" => {
                self.danger.draw(mesh, now, world);
                Value::Null
            }

            "occupied" => flag(is_spot_occupied(
                entity(&input[0]),
                vector(&input[1]),
                world,
            )),
            "hide" => {
                let spot = find_nearby_hiding_spot(
                    &mut self.search,
                    mesh,
                    entity(&input[0]),
                    vector(&input[1]),
                    area(2),
                    float(&input[3]),
                    input[4] != 0,
                    input[5] != 0,
                    world,
                );
                self.spot_number(spot)
            }
            "hide_anywhere" => {
                let (me, place) = (entity(&input[0]), int(&input[1]) as Place);
                let spot = find_random_hiding_spot(mesh, me, place, input[2] != 0, world);
                self.spot_number(spot)
            }
            "retreat" => {
                let spot = find_nearby_retreat_spot(
                    &mut self.search,
                    mesh,
                    entity(&input[0]),
                    vector(&input[1]),
                    area(2),
                    float(&input[3]),
                    int(&input[4]) as i32,
                    input[5] != 0,
                    world,
                );
                self.spot_number(spot)
            }
            "line_of_fire" => flag(is_crossing_line_of_fire(
                vector(&input[0]),
                vector(&input[1]),
                entity(&input[2]),
                int(&input[3]) as i32,
                world,
            )),
            "far_away" => {
                let pos = vector(input);
                let mut cost = |area| far_away_cost(mesh, pos, area);
                self.number(find_minimum_cost_area(mesh, &mut cost, world))
            }
            "trig" => json!([bits(bot_cos(float(input))), bits(bot_sin(float(input)))]),
            "player_count" => {
                let team = int(&input[1]) as i32;
                json!(mesh.player_count(area(0), team, entity(&input[2]), world))
            }
            "encounter" => {
                let home = &mesh[area(0)];
                let found = home.spot_encounter(area(1), area(2));
                let found = found.expect("an encounter that the original finds");
                let mut all = home.encounters.iter();
                json!(all.position(|other| std::ptr::eq(other, found)))
            }

            "follow" => {
                let mut cost = costs(&input[2]);
                let found = self.path.compute(
                    &mut self.search,
                    mesh,
                    vector(&input[0]),
                    vector(&input[1]),
                    &mut |area, from| cost.of(ids, mesh, area, from),
                    world,
                );
                self.follower.set_debug(input[3] != 0);
                self.follower.reset();
                json!([flag(found), cost.sum, self.print_path()])
            }
            "walk" => {
                let mut walker = Walker {
                    input,
                    mesh,
                    ids,
                    acts: Vec::new(),
                };
                let now = float(&input[11]);
                world.scene.now = now;
                self.follower.update(
                    &mut self.path,
                    &mut walker,
                    mesh,
                    world,
                    now,
                    float(&input[12]),
                    input[13] != 0,
                );
                json!([
                    walker.acts,
                    self.path.segments().len(),
                    flag(self.follower.is_stuck()),
                    bits(self.follower.stuck_duration(now) as f32)
                ])
            }
            "reset_stuck" => {
                self.follower.reset_stuck();
                Value::Null
            }
            _ => panic!("unknown step {op}"),
        }
    }
}

// ---- The tests ----

/// Whether two answers are equal. The original works with 80 bits and tinyhlds with 64, so where
/// two almost equal sums cancel, the original can keep 1e-18 and tinyhlds a plain 0. Floats are
/// printed as their bits: a smaller number than `TINY_BITS` is a count or an id, which must be
/// equal.
///
/// A sum can also be exactly between two floats, and then its last bit depends on those 80 bits.
/// That is rare, so [`compare`] allows `MAX_TIES` of them.
fn is_same(a: &Value, b: &Value) -> bool {
    const TINY_BITS: u64 = 0x1000_0000;
    let is_zero = |v: &Value| {
        v.as_u64().is_some_and(|bits| {
            let is_float = bits == 0 || (TINY_BITS..=u64::from(u32::MAX)).contains(&bits);
            is_float && f32::from_bits(bits as u32).abs() < 1.0e-12
        })
    };
    match (a, b) {
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| is_same(a, b))
        }
        _ if a == b || is_zero(a) && is_zero(b) => true,
        _ => {
            let bits = |v: &Value| v.as_u64().filter(|&bits| bits >= TINY_BITS);
            let is_tie = matches!((bits(a), bits(b)), (Some(a), Some(b)) if a.abs_diff(b) == 1);
            if is_tie {
                println!("{a} and {b} differ in the last bit");
                TIES.with_borrow_mut(|ties| ties.insert(a.to_string()));
            }
            is_tie
        }
    }
}

/// How many different numbers are such a tie in the random meshes. With another seed it can be
/// one more or less, but a wrong rounding in tinyhlds gives hundreds.
const MAX_TIES: usize = 4;

thread_local! {
    static TIES: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// For each kind of step, how often it ran and how many different results it had.
type Steps = BTreeMap<String, (usize, BTreeSet<String>)>;

fn compare(cases: &[Case], output: &str) -> Steps {
    let mut steps = Steps::new();
    let mut current = None;
    let mut port = Port::default();
    let mut scene = Scene::default();
    for line in output.lines() {
        let mut step: Value = serde_json::from_str(line).expect("sample prints JSON");
        let number = int(&step["case"]) as usize;
        if current != Some(number) {
            current = Some(number);
            port = Port::default();
            scene = Scene::default();
        }
        let op = step["op"].as_str().expect("a step name").to_owned();
        let count = steps.entry(op.clone()).or_default();
        count.0 += 1;
        if op == "crash" {
            continue;
        }
        let Value::Array(calls) = step["calls"].take() else {
            panic!("no calls: {line}");
        };
        let mut world = World {
            case: &cases[number],
            calls: Some(calls.into()),
            traces: BTreeMap::new(),
            scene,
        };
        let short: String = line.chars().take(2000).collect();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            port.step(&op, &step["in"], &mut world)
        }));
        let out = result.unwrap_or_else(|_| panic!("tinyhlds failed at {short}"));
        assert!(
            is_same(&out, &step["out"]),
            "{op} of {} gives\n{out}, not\n{} at {short}",
            step["in"],
            step["out"]
        );
        scene = world.scene;
        let rest = world.calls.unwrap_or_default();
        assert!(
            rest.is_empty(),
            "tinyhlds does not call {rest:?} at {short}"
        );
        if count.1.len() < 10 {
            count.1.insert(out.to_string());
        }
    }
    assert_eq!(current, Some(cases.len() - 1), "sample ran every case");
    let ties = TIES.take();
    assert!(ties.len() <= MAX_TIES, "the last bit differs: {ties:?}");
    steps
}

#[test]
fn random_meshes_match_the_original() {
    let mut rng = Rng(0x2545_F491);
    let cases: Vec<Case> = (0..300).map(|_| random_case(&mut rng)).collect();
    let output = recorded::recorded("nav");
    let steps = compare(&cases, &output);
    for (op, (count, results)) in &steps {
        println!("{op}: {count} steps, {} different results", results.len());
    }

    // The steps must reach the code, or the comparison proves nothing.
    let crashes = steps.get("crash").map_or(0, |step| step.0);
    assert!(crashes < 30, "{crashes} cases crash the C++");
    assert_eq!(steps["load"].1.len(), 5, "every kind of load result");
    for op in [
        "area_at",
        "contains",
        "nearest",
        "place_at",
        "by_number",
        "closest",
        "distance",
        "z",
        "portal",
        "cross",
        "pair",
        "random_adjacent",
        "corners",
        "ground",
        "simple_ground",
        "angles",
        "save",
        "ladders",
        "search",
        "travel",
        "travel_to",
        "surrounding",
        "danger",
        "hide",
        "hide_anywhere",
        "retreat",
        "far_away",
        "trig",
        "follow",
        "walk",
    ] {
        assert!(
            steps[op].1.len() >= 4,
            "{op} gives too few different results"
        );
    }
    for op in ["edge", "connected", "walkable", "occupied", "line_of_fire"] {
        assert_eq!(steps[op].1.len(), 2, "{op} gives only one result");
    }
    assert_eq!(steps["direction"].1.len(), 4, "every direction");
    assert_eq!(
        steps["encounter"].1.len(),
        3,
        "an area has up to 3 encounters"
    );
    // Stuck and fell off. The third reason, a point past the end, cannot happen after a reset.
    let walks: Vec<&str> = output.lines().filter(|l| l.contains("\"walk\"")).collect();
    let count = |what: &str| walks.iter().filter(|walk| walk.contains(what)).count();
    for what in [
        "track",
        "success",
        "start ladder",
        "ladder",
        "crouch",
        "stand",
        "ground",
    ] {
        assert!(count(&format!("\"{what}\"")) > 0, "no walk has {what}");
    }
    for reason in 1..3 {
        let is_it = |walk: &&&str| {
            let end = walk.split("\"failure\"").nth(1);
            end.is_some_and(|end| end.contains(&format!("],{reason}]]")))
        };
        let count = walks.iter().filter(is_it).count();
        println!("failure {reason}: {count} walks");
        assert!(count > 0, "no walk fails for reason {reason}");
    }
}

/// A damaged file may crash the original. Tinyhlds must load what it can and go on.
#[test]
fn damaged_files_do_not_panic() {
    let mut rng = Rng(0x9E37_79B9);
    for _ in 0..3000 {
        let mut case = random_case(&mut rng);
        if let Some(nav) = &mut case.nav {
            for _ in 0..rng.below(6) {
                let i = rng.below(nav.len() as u32 + 1) as usize;
                if let Some(byte) = nav.get_mut(i) {
                    *byte = rng.below(256) as u8;
                } else {
                    nav.truncate(i / 2);
                }
                if nav.is_empty() {
                    break;
                }
            }
        }
        let mut world = World {
            case: &case,
            calls: None,
            traces: BTreeMap::new(),
            scene: Scene::default(),
        };
        let mut mesh = NavMesh::default();
        sanity_check(&mut world, Some("sample"));
        mesh.load(&mut world);
        mesh.save(&mut world);
        let areas: Vec<_> = mesh.areas().map(|(id, area)| (id, area.center)).collect();
        let mut search = NavSearch::default();
        let mut path = NavPath::default();
        let mut danger = DangerMap::default();
        let goal = areas.last().map_or([0.0; 3], |area| area.1);
        for (id, center) in areas {
            let mut cost = |area, from| shortest_path_cost(&mesh, area, from);
            path.compute(&mut search, &mesh, center, goal, &mut cost, &mut world);
            danger.increase_nearby(&mut search, &mesh, 0, 1.0, id, center, 300.0, 1.0);
            find_nearby_hiding_spot(
                &mut search,
                &mesh,
                None,
                center,
                id,
                500.0,
                false,
                true,
                &mut world,
            );
            mesh.nearest_area(center, false, &mut world);
            for dir in NavDir::ALL {
                mesh.is_edge(id, dir);
            }
            mesh.delete_area(id);
        }
        mesh.save(&mut world);
    }
}
