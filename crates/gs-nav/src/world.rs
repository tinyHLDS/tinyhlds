//! What the mesh asks of the game, and the line of sight tests.

use crate::geom::{diff, direction, length, length_squared, raise, Vec3, HALF_HUMAN_HEIGHT};
use crate::places::PlaceNames;
use gs_hooks::surface::TraceResult;

/// `fNoMonsters` of PF_traceline_DLL: monsters are skipped.
pub const IGNORE_MONSTERS: i32 = 1;
/// `fNoMonsters` of PF_traceline_DLL: glass is skipped.
pub const IGNORE_GLASS: i32 = 0x100;

/// Doors count as open.
pub const WALK_THRU_DOORS: u32 = 1;
/// Breakables count as broken.
pub const WALK_THRU_BREAKABLES: u32 = 2;
pub const WALK_THRU_EVERYTHING: u32 = WALK_THRU_DOORS | WALK_THRU_BREAKABLES;

/// What IsEntityWalkable needs to know of an entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Obstacle {
    /// `func_door` or `func_door_rotating`.
    Door,
    /// `func_breakable` with `takedamage` DAMAGE_YES.
    Breakable,
    Other,
}

/// One `func_ladder` of the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LadderBox {
    pub entity: u16,
    pub abs_min: Vec3,
    pub abs_max: Vec3,
}

/// The small part of a live player used by navigation queries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavPlayer {
    pub entity: u16,
    pub team: i32,
    pub origin: Vec3,
    pub forward: Vec3,
}

/// The game, as the mesh sees it.
pub trait NavWorld {
    /// UTIL_TraceLine. `flags` is [`IGNORE_MONSTERS`] and [`IGNORE_GLASS`], as in
    /// `EngineApi::trace_line`.
    fn trace_line(
        &mut self,
        start: Vec3,
        end: Vec3,
        flags: i32,
        ignore: Option<u16>,
    ) -> TraceResult;
    /// The kind of the entity a trace hit. Never called for the world.
    fn obstacle(&mut self, entity: u16) -> Obstacle;
    /// Every `func_ladder`, in entity order.
    fn ladders(&mut self) -> Vec<LadderBox>;
    /// RANDOM_LONG.
    fn random_long(&mut self, low: i32, high: i32) -> i32;
    /// `STRING(gpGlobals->mapname)`.
    fn map_name(&mut self) -> String;
    /// LOAD_FILE_FOR_ME. The names use `\` as in the original.
    fn load_file(&mut self, name: &str) -> Option<Vec<u8>>;
    /// GET_FILE_SIZE: -1 for a file that does not exist.
    fn file_size(&mut self, name: &str) -> i32;
    /// CONSOLE_ECHO, which prints to the server console.
    fn console_echo(&mut self, text: &str);
    /// `ALERT(at_console, ...)`.
    fn alert_console(&mut self, text: &str);
    /// HintMessageToAllPlayers.
    fn hint_to_all(&mut self, text: &str);
    /// `cv_bot_debug.value > 0`.
    fn bot_debug(&mut self) -> bool;
    /// TheBotPhrases, or [`crate::NoPhrases`] while there is none.
    fn phrases(&self) -> &dyn PlaceNames;
    /// UTIL_GetClosestPlayer, which is [`closest_player`].
    fn closest_player(&mut self, pos: Vec3, team: Option<i32>) -> Option<(u16, f32)>;
    /// GetClosestHostage, which is [`closest_hostage`].
    fn closest_hostage(&mut self, pos: Vec3) -> Option<(u16, f64)>;
    /// gpGlobals->maxClients.
    fn max_clients(&mut self) -> u16;
    /// A valid live player in this slot.
    fn player(&mut self, slot: u16) -> Option<NavPlayer>;
    /// UTIL_DrawBeamPoints.
    fn beam(&mut self, from: Vec3, to: Vec3, lifetime: i32, color: [u8; 3]);
}

/// The closest of these players, in slot order, and how far away it is. The original rounds the
/// best squared distance and not the one it compares with it, so of two players at the same place
/// it can take either.
pub fn closest_player(
    players: impl IntoIterator<Item = (u16, Vec3)>,
    pos: Vec3,
) -> Option<(u16, f32)> {
    let (mut closest, mut best) = (None, 1.0e12_f32);
    for (entity, origin) in players {
        let squared = length_squared(diff(origin, pos));
        if squared < f64::from(best) {
            (closest, best) = (Some(entity), squared as f32);
        }
    }
    closest.map(|entity| (entity, f64::from(best).sqrt() as f32))
}

/// The closest of these hostages, in the order of the list, and how far away it is, not
/// rounded.
pub fn closest_hostage(
    hostages: impl IntoIterator<Item = (u16, Vec3)>,
    pos: Vec3,
) -> Option<(u16, f64)> {
    let (mut closest, mut best) = (None, 1.0e8);
    for (entity, origin) in hostages {
        let range = length(diff(origin, pos));
        if range < best {
            (closest, best) = (Some(entity), range);
        }
    }
    closest.map(|entity| (entity, best))
}

/// True when a bot can walk through the entity: a door opens, a breakable gets shot.
pub fn is_entity_walkable(obstacle: Obstacle, flags: u32) -> bool {
    match obstacle {
        Obstacle::Door => flags & WALK_THRU_DOORS != 0,
        Obstacle::Breakable => flags & WALK_THRU_BREAKABLES != 0,
        Obstacle::Other => false,
    }
}

/// Line of sight that looks through the entities a bot can walk through.
pub fn is_walkable_trace_line_clear(
    world: &mut dyn NavWorld,
    from: Vec3,
    to: Vec3,
    flags: u32,
) -> bool {
    const MAX_TRIES: usize = 50;
    let (mut ignore, mut previous) = (None, None);
    let mut use_from = from;
    let mut fraction = 0.0;
    for _ in 0..MAX_TRIES {
        let result = world.trace_line(use_from, to, IGNORE_MONSTERS, ignore);
        fraction = result.fraction;
        if fraction == 1.0
            || result.hit == 0
            || !is_entity_walkable(world.obstacle(result.hit), flags)
        {
            break;
        }
        if Some(result.hit) == previous {
            return false;
        }
        previous = ignore;
        ignore = Some(result.hit);

        // Start just beyond the hit, so that the next trace does not stop at it again.
        let (dir, _) = direction(diff(to, from));
        use_from = [0, 1, 2].map(|i| (dir[i] * 5.0 + f64::from(result.end_pos[i])) as f32);
    }
    fraction == 1.0
}

/// How far down a search for the ground goes.
const GROUND_DEPTH: f32 = 9999.9;

/// The height and the normal of the ground under `pos`, through doors and breakables. A step
/// that a bot can climb, up to 100 units above `pos`, counts as the ground.
pub fn ground_height(world: &mut dyn NavWorld, pos: Vec3) -> Option<(f32, Vec3)> {
    // The original keeps 16 layers, but the offsets from 1 to 91 make at most 10.
    const OFFSETS: u8 = 10;
    let to = [pos[0], pos[1], pos[2] - GROUND_DEPTH];
    let mut ignore = None;
    // The lowest chain of layers less than a crouched bot apart ends at `ground`. `top` is the
    // highest layer so far.
    let mut ground: Option<(f32, Vec3)> = None;
    let mut top = 0.0;
    let mut chain_ended = false;
    for step in 0..OFFSETS {
        let from = raise(pos, 1.0 + 10.0 * f32::from(step));
        let result = world.trace_line(from, to, IGNORE_MONSTERS, ignore);
        if result.fraction != 1.0
            && result.hit != 0
            && is_entity_walkable(world.obstacle(result.hit), WALK_THRU_EVERYTHING)
        {
            ignore = Some(result.hit);
            continue;
        }
        let height = result.end_pos[2];
        if result.start_solid || (ground.is_some() && height <= top) {
            continue;
        }
        // Unrounded: the top of a table in cs_italy is a hair less than 36 above the floor.
        let gap = f64::from(height) - f64::from(top);
        chain_ended |= ground.is_some() && gap >= f64::from(HALF_HUMAN_HEIGHT);
        top = height;
        if !chain_ended {
            ground = Some((height, result.plane_normal));
        }
    }
    ground
}

/// The height and the normal of the first surface under `pos`. `None` inside a wall.
pub fn simple_ground_height(world: &mut dyn NavWorld, pos: Vec3) -> Option<(f32, Vec3)> {
    let to = [pos[0], pos[1], pos[2] - GROUND_DEPTH];
    let result = world.trace_line(pos, to, IGNORE_MONSTERS, None);
    (!result.start_solid).then_some((result.end_pos[2], result.plane_normal))
}
