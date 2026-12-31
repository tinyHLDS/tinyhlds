//! The spots of `mp_randomspawn`, made from the navigation mesh.
//!
//! The original game makes `info_spawn_point` entities when its bot manager loads the mesh. Which
//! spots it takes is not ported: this is our own design (docs/src/server/differences.md). The same
//! map gives the same spots on every load, and no random number is drawn.

use gs_hooks::surface::{EngineApi, TraceResult};
use gs_nav::{NavMesh, Vec3, ATTR_CROUCH, ATTR_JUMP};

use crate::consts::SOLID_NOT;
use crate::player::{HULL_MAXS, HULL_MINS};
use crate::spawnpoints::SpawnPoint;

/// The most spots of a map.
pub(super) const MAX_SPOTS: usize = 128;
/// Two spots are at least this far apart, twice the width of a player.
const SPACING: f32 = 64.0;
/// A large area offers a spot in each cell of this size.
const CELL: f32 = 96.0;
/// From the feet of a standing player to its origin.
const FEET: f32 = -HULL_MINS[2];
/// The height of a step: how far the floor can be from the height of the mesh.
const STEP: f32 = 18.0;
/// The least upward part of the normal of a floor that a player can stand on.
const FLOOR_NORMAL: f32 = 0.7;
/// Edicts that stay free for the game. With fewer, a spot is not made.
const SPARE_EDICTS: usize = 128;
/// The hull of a standing player in a hull trace.
const HUMAN_HULL: i32 = 1;
/// `dont_ignore_monsters`: a hostage is in the way.
const MONSTERS: i32 = 0;
/// `ignore_monsters`.
const NO_MONSTERS: i32 = 1;
const CONTENTS_EMPTY: i32 = -1;
/// The ends of the world, on each axis.
const WORLD: f32 = 4096.0;
/// Sixteen yaws around, each with its direction.
const DIRECTIONS: [(f32, f32, f32); 16] = {
    const A: f32 = 0.923_879_5;
    const B: f32 = std::f32::consts::FRAC_1_SQRT_2;
    const C: f32 = 0.382_683_43;
    [
        (0.0, 1.0, 0.0),
        (22.5, A, C),
        (45.0, B, B),
        (67.5, C, A),
        (90.0, 0.0, 1.0),
        (112.5, -C, A),
        (135.0, -B, B),
        (157.5, -A, C),
        (180.0, -1.0, 0.0),
        (202.5, -A, -C),
        (225.0, -B, -B),
        (247.5, -C, -A),
        (270.0, 0.0, -1.0),
        (292.5, C, -A),
        (315.0, B, -B),
        (337.5, A, -C),
    ]
};

/// Makes the `info_spawn_point` entities of the level and gives their spots. A level that has
/// such entities already, from its map or from an earlier load, gets none. Their yaw is zero
/// until a player first takes one, see `open_yaw`: the load makes no line trace for it, which
/// every trace hook of a plugin would pay in one go.
pub(super) fn make(eng: &mut dyn EngineApi, nav: &NavMesh) -> Vec<SpawnPoint> {
    let mut made = Vec::new();
    let class = gs_hooks::surface::EntField::ClassName;
    if eng
        .find_entity_by_string(None, class, "info_spawn_point")
        .is_some()
    {
        return made;
    }
    for origin in spots(eng, nav) {
        let (used, most) = eng.entity_count();
        if most.saturating_sub(used) <= SPARE_EDICTS {
            break;
        }
        let Some(ent) = eng.create_entity() else {
            break;
        };
        let angles = [0.0; 3];
        if let Some(v) = eng.ent_mut(ent) {
            v.classname = "info_spawn_point".into();
            v.angles = angles;
            v.solid = SOLID_NOT;
        }
        eng.set_origin(ent, origin);
        made.push(SpawnPoint {
            ent,
            deathmatch: false,
            master: None,
            origin,
            angles,
            removed: false,
        });
    }
    if !made.is_empty() {
        eng.server_print(&format!("Total spawns points: {}\n", made.len()));
    }
    made
}

/// The origin of each spot, at most `MAX_SPOTS`. Each next one is the good place that
/// is farthest from those before it, the first is the first good place of the mesh.
pub(super) fn spots(eng: &mut dyn EngineApi, nav: &NavMesh) -> Vec<Vec3> {
    let level = Obstacles::of(eng);
    let mut places = candidates(nav);
    // The squared distance to the closest spot. Below zero: not a place.
    let mut apart = vec![f32::INFINITY; places.len()];
    let mut spots = Vec::new();
    while spots.len() < MAX_SPOTS {
        let mut best = None;
        let mut most = SPACING * SPACING;
        for (i, &d) in apart.iter().enumerate() {
            if d >= most && (best.is_none() || d > most) {
                (best, most) = (Some(i), d);
            }
        }
        let Some(best) = best else { break };
        apart[best] = -1.0;
        // A place is only looked at when it is its turn: most never get one.
        let Some(origin) = stand(eng, &level, places[best]) else {
            continue;
        };
        places[best] = origin;
        for (d, place) in apart.iter_mut().zip(&places) {
            let squared = |i: usize| (place[i] - origin[i]) * (place[i] - origin[i]);
            *d = d.min(squared(0) + squared(1) + squared(2));
        }
        spots.push(origin);
    }
    spots
}

/// The points of the mesh that could hold a spot, on the floor, in the order of its areas.
fn candidates(nav: &NavMesh) -> Vec<Vec3> {
    let mut places = Vec::new();
    for (_, area) in nav.areas() {
        if area.attributes & (ATTR_CROUCH | ATTR_JUMP) != 0 || area.is_degenerate() {
            continue;
        }
        let (lo, hi) = (area.extent.lo, area.extent.hi);
        let cells = |i: usize| (((hi[i] - lo[i]) / CELL) as usize).clamp(1, 64);
        let (nx, ny) = (cells(0), cells(1));
        for x in 0..nx {
            for y in 0..ny {
                let at = |i: usize, cell: usize, n: usize| {
                    lo[i] + (hi[i] - lo[i]) * (cell as f32 + 0.5) / n as f32
                };
                let (x, y) = (at(0, x, nx), at(1, y, ny));
                places.push([x, y, area.z_at(x, y) as f32]);
            }
        }
    }
    places
}

/// The brush entities that rule a spot out.
#[derive(Default)]
struct Obstacles {
    /// trigger_hurt, the zone a VIP escapes in and the one a Terrorist escapes in.
    triggers: Vec<(u16, Vec3, Vec3)>,
    /// Where a door, lift, train or other moving brush can be.
    movers: Vec<(Vec3, Vec3)>,
}

impl Obstacles {
    fn of(eng: &dyn EngineApi) -> Obstacles {
        let mut level = Obstacles::default();
        for ent in 1..eng.entity_count().1.min(8192) as u16 {
            let Some(v) = eng.ent(ent) else { continue };
            let flat = v.size[0].max(v.size[1]);
            // How far beyond its box the brush goes: sideways, and whether up and down.
            let (side, tall) = match v.classname.as_str() {
                "trigger_hurt" | "func_vip_safetyzone" | "func_escapezone" => {
                    level.triggers.push((ent, v.absmin, v.absmax));
                    continue;
                }
                "func_door" | "momentary_door" | "func_pushable" => (32.0, false),
                "func_door_rotating" | "func_rotating" | "func_pendulum" => (flat, false),
                "func_plat"
                | "func_platrot"
                | "func_train"
                | "func_tracktrain"
                | "func_vehicle"
                | "func_trackchange"
                | "func_trackautochange" => (32.0, true),
                _ => continue,
            };
            let up = if tall { WORLD * 2.0 } else { 0.0 };
            let [x, y, z] = v.absmin;
            let lo = [x - side, y - side, z - up];
            let [x, y, z] = v.absmax;
            level.movers.push((lo, [x + side, y + side, z + up]));
        }
        level
    }
}

fn touches(lo: Vec3, hi: Vec3, origin: Vec3) -> bool {
    (0..3).all(|i| origin[i] + HULL_MAXS[i] >= lo[i] && origin[i] + HULL_MINS[i] <= hi[i])
}

fn raised(p: Vec3, by: f32) -> Vec3 {
    [p[0], p[1], p[2] + by]
}

/// Where a standing player rests at a point of the mesh, when that is a good spot.
fn stand(eng: &mut dyn EngineApi, level: &Obstacles, floor: Vec3) -> Option<Vec3> {
    let middle = raised(floor, FEET);
    let down = raised(middle, -STEP);
    let drop = |eng: &mut dyn EngineApi, lift| {
        let trace = eng.trace_hull(raised(middle, lift), down, MONSTERS, HUMAN_HULL, None);
        (!trace.start_solid && !trace.all_solid).then_some(trace)
    };
    // Under a low ceiling there is no room a step above.
    let trace: TraceResult = drop(eng, STEP).or_else(|| drop(eng, 2.0))?;
    if trace.fraction >= 1.0 || trace.plane_normal[2] < FLOOR_NORMAL || !is_still(eng, trace.hit) {
        return None;
    }
    let origin = trace.end_pos;
    if origin.iter().any(|c| c.abs() >= WORLD) {
        return None;
    }
    // A player appears one unit above its spot.
    let placed = raised(origin, 1.0);
    if eng
        .trace_hull(placed, placed, MONSTERS, HUMAN_HULL, None)
        .start_solid
    {
        return None;
    }
    // The box can rest on a corner: the floor has to be under the middle too.
    let below = eng.trace_line(origin, raised(origin, -FEET - STEP), NO_MONSTERS, None);
    if below.fraction >= 1.0 || !is_still(eng, below.hit) {
        return None;
    }
    // No water, slime, lava, sky or solid at the head, the middle and the feet.
    let feet = HULL_MINS[2] + 1.0;
    let corners = [[-15.0, -15.0], [-15.0, 15.0], [15.0, -15.0], [15.0, 15.0]];
    let points = corners.map(|[x, y]| [x, y, feet]).into_iter();
    let points = points.chain([[0.0, 0.0, feet], [0.0; 3], [0.0, 0.0, HULL_MAXS[2] - 1.0]]);
    for offset in points {
        let at = std::array::from_fn(|i| origin[i] + offset[i]);
        if eng.point_contents(at) != CONTENTS_EMPTY {
            return None;
        }
    }
    if level.movers.iter().any(|&(lo, hi)| touches(lo, hi, origin)) {
        return None;
    }
    for &(ent, lo, hi) in &level.triggers {
        if touches(lo, hi, origin) && eng.trace_model(placed, placed, HUMAN_HULL, ent).start_solid {
            return None;
        }
    }
    Some(origin)
}

/// The floor is the world or a wall that stays where it is.
fn is_still(eng: &dyn EngineApi, ground: u16) -> bool {
    ground == 0 || eng.ent(ground).is_some_and(|v| v.classname == "func_wall")
}

/// The yaw with the most room ahead and to both sides of it.
pub(crate) fn open_yaw(eng: &mut dyn EngineApi, origin: Vec3) -> f32 {
    let eyes = raised(origin, 17.0);
    let room = DIRECTIONS.map(|(_, x, y)| {
        let end = [eyes[0] + x * WORLD, eyes[1] + y * WORLD, eyes[2]];
        eng.trace_line(eyes, end, NO_MONSTERS, None).fraction
    });
    let (mut best, mut most) = (0.0, f32::MIN);
    for (i, &(yaw, ..)) in DIRECTIONS.iter().enumerate() {
        let n = DIRECTIONS.len();
        let open = room[(i + n - 1) % n] + 2.0 * room[i] + room[(i + 1) % n];
        if open > most {
            (best, most) = (yaw, open);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;

    const FLOOR: (Vec3, Vec3) = ([-3000.0, -3000.0, -16.0], [3000.0, 3000.0, 0.0]);

    fn room() -> Double {
        let mut eng = Double::new(512);
        eng.walls.push(FLOOR);
        eng
    }

    fn mesh(lo: [f32; 2], hi: [f32; 2], attributes: u8) -> NavMesh {
        let mut nav = NavMesh::default();
        let mut area = nav.new_flat_area([lo[0], lo[1], 0.0], [hi[0], hi[1], 0.0]);
        area.attributes = attributes;
        nav.add_area(area);
        nav
    }

    /// The spots of one small area around the origin of the map.
    fn small(eng: &mut Double) -> usize {
        spots(eng, &mesh([-32.0, -32.0], [32.0, 32.0], 0)).len()
    }

    fn brush(eng: &mut Double, ent: u16, class: &str, lo: Vec3, hi: Vec3) {
        let v = eng.ent_mut(ent).expect("a slot");
        v.classname = class.into();
        (v.absmin, v.absmax) = (lo, hi);
        (v.mins, v.maxs) = (lo, hi);
        v.size = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    }

    #[test]
    fn a_spot_is_on_the_floor_with_room_for_a_standing_player() {
        let mut eng = room();
        let found = spots(&mut eng, &mesh([-32.0, -32.0], [32.0, 32.0], 0));
        assert_eq!(found.len(), 1);
        assert!((found[0][2] - 36.0).abs() < 0.1, "{found:?}");
        // A ceiling that a player fits under, and one that it does not.
        for (ceiling, want) in [(80.0, 1), (60.0, 0)] {
            let mut eng = room();
            eng.walls
                .push(([-100.0, -100.0, ceiling], [100.0, 100.0, 200.0]));
            assert_eq!(small(&mut eng), want, "ceiling at {ceiling}");
        }
        // A crate in the way of the body.
        let mut eng = room();
        eng.walls.push(([10.0, -8.0, 30.0], [20.0, 8.0, 40.0]));
        assert_eq!(small(&mut eng), 0);
    }

    #[test]
    fn a_spot_needs_firm_ground_right_below() {
        for walls in [
            vec![],
            vec![([-100.0, -100.0, -80.0], [100.0, 100.0, -40.0])],
            // The box rests with a side on a ledge, over a drop.
            vec![([10.0, -100.0, -16.0], [100.0, 100.0, 0.0])],
        ] {
            let mut eng = Double::new(8);
            eng.walls = walls.clone();
            assert_eq!(small(&mut eng), 0, "{walls:?}");
        }
    }

    #[test]
    fn a_spot_is_not_on_a_steep_or_moving_floor() {
        for (normal_z, class, want) in [
            (0.69, "worldspawn", 0),
            (0.71, "worldspawn", 1),
            (1.0, "func_wall", 1),
            (1.0, "func_plat", 0),
            (1.0, "func_breakable", 0),
        ] {
            let mut eng = room();
            brush(&mut eng, 5, class, [500.0; 3], [600.0; 3]);
            eng.hull_results.push(TraceResult {
                fraction: 0.5,
                end_pos: [0.0, 0.0, 36.0],
                plane_normal: [0.0, 0.0, normal_z],
                hit: if class == "worldspawn" { 0 } else { 5 },
                ..TraceResult::default()
            });
            assert_eq!(small(&mut eng), want, "{normal_z} {class}");
        }
    }

    #[test]
    fn a_spot_is_not_in_water_slime_lava_or_solid() {
        for contents in [-3, -4, -5, -2, -6] {
            // At the feet, and only at the head.
            for (lo, hi) in [(0.0, 8.0), (66.0, 80.0)] {
                let mut eng = room();
                eng.contents
                    .push(([-100.0, -100.0, lo], [100.0, 100.0, hi], contents));
                assert_eq!(small(&mut eng), 0, "{contents} from {lo}");
            }
        }
    }

    #[test]
    fn a_spot_is_not_where_a_brush_hurts_moves_or_ends_the_round() {
        let near = ([-20.0, -20.0, 0.0], [20.0, 20.0, 20.0]);
        let above = ([-20.0, -20.0, 500.0], [20.0, 20.0, 520.0]);
        for (class, (lo, hi), want) in [
            ("trigger_hurt", near, 0),
            ("trigger_hurt", above, 1),
            ("func_escapezone", near, 0),
            ("func_vip_safetyzone", near, 0),
            ("func_buyzone", near, 1),
            ("func_door", near, 0),
            ("func_door_rotating", near, 0),
            ("func_door", above, 1),
            // A lift comes down to where it is under.
            ("func_plat", above, 0),
            ("func_train", above, 0),
        ] {
            let mut eng = room();
            brush(&mut eng, 5, class, lo, hi);
            assert_eq!(small(&mut eng), want, "{class} {lo:?}");
        }
    }

    #[test]
    fn a_spot_is_in_the_world_and_in_an_area_to_stand_in() {
        for attributes in [ATTR_CROUCH, ATTR_JUMP] {
            let nav = mesh([-32.0, -32.0], [32.0, 32.0], attributes);
            assert!(spots(&mut room(), &nav).is_empty(), "{attributes}");
        }
        let mut eng = Double::new(8);
        eng.walls
            .push(([4000.0, -100.0, -16.0], [5000.0, 100.0, 0.0]));
        let nav = mesh([4100.0, -32.0], [4164.0, 32.0], 0);
        assert!(spots(&mut eng, &nav).is_empty());
    }

    #[test]
    fn the_spots_are_spread_at_most_128_and_the_same_each_time() {
        let nav = mesh([-1000.0, -1000.0], [1000.0, 1000.0], 0);
        let found = spots(&mut room(), &nav);
        assert_eq!(found.len(), MAX_SPOTS);
        assert_eq!(found, spots(&mut room(), &nav));
        for (i, at) in found.iter().enumerate() {
            for other in &found[..i] {
                let apart = (at[0] - other[0]).hypot(at[1] - other[1]);
                assert!(apart >= 128.0, "{at:?} {other:?}: {apart}");
            }
        }
    }

    #[test]
    fn a_spot_looks_at_the_open_side() {
        let mut eng = room();
        // Walls on the east, north and west.
        eng.walls.extend([
            ([100.0, -200.0, 0.0], [120.0, 200.0, 200.0]),
            ([-200.0, 100.0, 0.0], [200.0, 120.0, 200.0]),
            ([-120.0, -200.0, 0.0], [-100.0, 200.0, 200.0]),
        ]);
        let found = spots(&mut eng, &mesh([-32.0, -32.0], [32.0, 32.0], 0));
        assert_eq!(open_yaw(&mut eng, found[0]), 270.0);
    }

    #[test]
    fn the_entities_are_made_once_and_only_while_there_is_room() {
        let nav = mesh([-1000.0, -1000.0], [1000.0, 1000.0], 0);
        let mut eng = room();
        let made = make(&mut eng, &nav);
        assert_eq!(made.len(), MAX_SPOTS);
        for spot in &made {
            let v = eng.ent(spot.ent).expect("an entity");
            assert_eq!(v.classname.as_str(), "info_spawn_point");
            assert_eq!((v.origin, v.angles), (spot.origin, spot.angles));
        }
        assert!(make(&mut eng, &nav).is_empty());
        // No entity left: the spots that have none are left out.
        let mut eng = Double::new(40);
        eng.walls.push(FLOOR);
        let made = make(&mut eng, &nav).len();
        assert!((1..40).contains(&made), "{made}");
    }
}
