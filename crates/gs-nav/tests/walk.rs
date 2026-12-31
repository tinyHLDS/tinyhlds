//! Paths and walks on small meshes made by hand. tests/the recording.rs compares far more of them
//! with the original, but it needs the original sources.

use gs_hooks::surface::TraceResult;
use gs_nav::*;

/// An open field: nothing stops a trace.
struct Field;

impl NavWorld for Field {
    fn trace_line(&mut self, _: Vec3, end: Vec3, _: i32, _: Option<u16>) -> TraceResult {
        TraceResult {
            fraction: 1.0,
            end_pos: end,
            ..TraceResult::default()
        }
    }
    fn obstacle(&mut self, _: u16) -> Obstacle {
        Obstacle::Other
    }
    fn ladders(&mut self) -> Vec<LadderBox> {
        Vec::new()
    }
    fn random_long(&mut self, low: i32, _: i32) -> i32 {
        low
    }
    fn map_name(&mut self) -> String {
        String::new()
    }
    fn load_file(&mut self, _: &str) -> Option<Vec<u8>> {
        None
    }
    fn file_size(&mut self, _: &str) -> i32 {
        -1
    }
    fn console_echo(&mut self, _: &str) {}
    fn alert_console(&mut self, _: &str) {}
    fn hint_to_all(&mut self, _: &str) {}
    fn bot_debug(&mut self) -> bool {
        false
    }
    fn phrases(&self) -> &dyn PlaceNames {
        &NoPhrases
    }
    fn closest_player(&mut self, _: Vec3, _: Option<i32>) -> Option<(u16, f32)> {
        None
    }
    fn closest_hostage(&mut self, _: Vec3) -> Option<(u16, f64)> {
        None
    }
    fn max_clients(&mut self) -> u16 {
        0
    }
    fn player(&mut self, _: u16) -> Option<NavPlayer> {
        None
    }
    fn beam(&mut self, _: Vec3, _: Vec3, _: i32, _: [u8; 3]) {}
}

/// Areas of 100 by 100 units, by column, row and height. Neighbours connect both ways, except
/// up to an area that is much higher.
fn mesh(cells: &[(i16, i16, f32)]) -> (NavMesh, Vec<AreaId>) {
    let mut mesh = NavMesh::default();
    let mut ids = Vec::new();
    for &(x, y, z) in cells {
        let (x, y) = (f32::from(x) * 100.0, f32::from(y) * 100.0);
        let area = mesh.new_flat_area([x, y, z], [x + 100.0, y + 100.0, z]);
        ids.push(mesh.add_area(area));
    }
    for (from, a) in ids.iter().zip(cells) {
        for (to, b) in ids.iter().zip(cells) {
            let dir = match (b.0 - a.0, b.1 - a.1) {
                (0, -1) => NavDir::North,
                (1, 0) => NavDir::East,
                (0, 1) => NavDir::South,
                (-1, 0) => NavDir::West,
                _ => continue,
            };
            if b.2 - a.2 < JUMP_CROUCH_HEIGHT {
                mesh.connect(*from, *to, dir);
            }
        }
    }
    (mesh, ids)
}

fn path(mesh: &NavMesh, start: Vec3, goal: Vec3) -> Option<NavPath> {
    let mut path = NavPath::default();
    let mut cost = |area, from| shortest_path_cost(mesh, area, from);
    let mut search = NavSearch::default();
    path.compute(&mut search, mesh, start, goal, &mut cost, &mut Field)
        .then_some(path)
}

fn areas(path: &NavPath) -> Vec<AreaId> {
    path.segments().iter().map(|segment| segment.area).collect()
}

#[test]
fn a_path_goes_around_a_dead_end() {
    let cells = [
        (0, 0, 0.0),
        (1, 0, 0.0),
        (2, 0, 0.0),
        (0, 1, 0.0),
        (1, 1, 0.0),
        (2, 1, 0.0),
    ];
    let (mesh, ids) = mesh(&cells);
    let mut search = NavSearch::default();
    let mut cost = |area, from| {
        if area == ids[1] {
            -1.0
        } else {
            shortest_path_cost(&mesh, area, from)
        }
    };
    let found = search.build_path(&mesh, ids[0], Some(ids[2]), None, &mut cost);
    assert_eq!(found, (true, Some(ids[2])));
    let mut way = vec![ids[2]];
    while let Some((parent, _)) = search.parent(way[way.len() - 1]) {
        way.push(parent);
    }
    assert_eq!(way, [ids[2], ids[5], ids[4], ids[3], ids[0]]);
}

/// Two ways of the same length: the area that came first on the open list wins.
#[test]
fn the_first_of_two_equal_ways_wins() {
    let (mesh, ids) = mesh(&[(0, 0, 0.0), (1, 0, 0.0), (0, 1, 0.0), (1, 1, 0.0)]);
    let path = path(&mesh, [50.0, 50.0, 10.0], [150.0, 150.0, 10.0]).expect("a path");
    // East comes before south.
    assert_eq!(areas(&path), [ids[0], ids[1], ids[3], ids[3]]);
}

#[test]
fn a_jump_down_gets_a_point_in_the_air_and_one_below() {
    let (mesh, ids) = mesh(&[(0, 0, 100.0), (1, 0, 0.0)]);
    let path = path(&mesh, [50.0, 50.0, 110.0], [180.0, 50.0, 10.0]).expect("a path");
    assert_eq!(areas(&path), [ids[0], ids[1], ids[1], ids[1]]);
    let points: Vec<Vec3> = path.segments().iter().map(|segment| segment.pos).collect();
    assert_eq!(points[0], [50.0, 50.0, 100.0]);
    assert_eq!(points[1], [130.0, 50.0, 100.0]);
    assert_eq!(points[2], [155.0, 50.0, 0.0]);
    assert_eq!(points[3], [180.0, 50.0, 0.0]);
    assert!(self::path(&mesh, [180.0, 50.0, 10.0], [50.0, 50.0, 110.0])
        .is_some_and(|p| { p.endpoint() == Some([50.0, 50.0, 100.0]) && p.segments().len() == 2 }));
}

#[test]
fn danger_fades_in_two_minutes() {
    let (mesh, ids) = mesh(&[(0, 0, 0.0), (1, 0, 0.0), (5, 0, 0.0)]);
    let (mut danger, mut search) = (DangerMap::default(), NavSearch::default());
    let pos = mesh[ids[0]].center;
    danger.increase_nearby(&mut search, &mesh, 1, 1.0, ids[0], pos, 200.0, 10.0);
    assert_eq!(danger.get(ids[0], 1, 10.0), 1.0);
    assert_eq!(danger.get(ids[1], 1, 10.0), 0.5, "100 units of 200");
    assert_eq!(danger.get(ids[2], 1, 10.0), 0.0, "not connected");
    assert_eq!(danger.get(ids[0], 0, 10.0), 0.0, "the other team");
    assert!((danger.get(ids[0], 1, 70.0) - 0.5).abs() < 0.001);
    assert_eq!(danger.get(ids[0], 1, 131.0), 0.0);
}

/// Walks straight to the goal at that speed.
struct Walker {
    feet: Vec3,
    speed: f32,
    end: Option<Result<Vec3, MoveFailure>>,
}

impl Improv for Walker {
    fn feet(&self) -> Vec3 {
        self.feet
    }
    fn centroid(&self) -> Vec3 {
        [self.feet[0], self.feet[1], self.feet[2] + HALF_HUMAN_HEIGHT]
    }
    fn eyes(&self) -> Vec3 {
        self.centroid()
    }
    fn move_angle(&self) -> f32 {
        0.0
    }
    fn is_running(&self) -> bool {
        true
    }
    fn is_crouching(&self) -> bool {
        false
    }
    fn is_jumping(&self) -> bool {
        false
    }
    fn is_using_ladder(&self) -> bool {
        false
    }
    fn last_known_area(&self) -> Option<AreaId> {
        None
    }
    fn ground_with_floor(&mut self, _: Vec3, _: &mut dyn NavWorld) -> Option<(f32, Vec3)> {
        Some((0.0, [0.0, 0.0, 1.0]))
    }
    fn crouch(&mut self) {}
    fn stand_up(&mut self, _: &mut dyn NavWorld) {}
    fn track_path(&mut self, goal: Vec3, delta: f32) {
        let way = [goal[0] - self.feet[0], goal[1] - self.feet[1]];
        let length = way[0].hypot(way[1]).max(1.0);
        for (feet, way) in self.feet.iter_mut().zip(way) {
            *feet += way / length * self.speed * delta;
        }
    }
    fn start_ladder(&mut self, _: LadderId, _: Traverse, _: Option<Vec3>, _: Option<Vec3>) {}
    fn traverse_ladder(
        &mut self,
        _: LadderId,
        _: Traverse,
        _: Option<Vec3>,
        _: Option<Vec3>,
        _: f32,
    ) -> bool {
        true
    }
    fn on_move_to_success(&mut self, goal: Vec3) {
        self.end = Some(Ok(goal));
    }
    fn on_move_to_failure(&mut self, _: Vec3, reason: MoveFailure) {
        self.end = Some(Err(reason));
    }
}

/// How a walk around a corner ends, for a walker of that speed that starts at that height.
fn walk(speed: f32, z: f32) -> Option<Result<Vec3, MoveFailure>> {
    const DELTA: f32 = 0.1;
    let (mesh, _) = mesh(&[
        (0, 0, 0.0),
        (1, 0, 0.0),
        (2, 0, 0.0),
        (2, 1, 0.0),
        (2, 2, 0.0),
    ]);
    let start = [10.0, 50.0, 0.0];
    let mut path = path(&mesh, start, [250.0, 280.0, 0.0]).expect("a path");
    let mut walker = Walker {
        feet: [start[0], start[1], z],
        speed,
        end: None,
    };
    let mut follower = PathFollower::new();
    follower.reset();
    for frame in 1_u8..100 {
        let now = f32::from(frame) * DELTA;
        follower.update(&mut path, &mut walker, &mesh, &mut Field, now, DELTA, true);
        if !path.is_valid() {
            break;
        }
    }
    walker.end
}

#[test]
fn a_walk_ends_at_the_goal_or_says_why_not() {
    assert_eq!(walk(250.0, 0.0), Some(Ok([250.0, 280.0, 0.0])));
    assert_eq!(walk(0.0, 0.0), Some(Err(MoveFailure::Stuck)));
    assert_eq!(walk(250.0, -100.0), Some(Err(MoveFailure::FellOff)));
}
