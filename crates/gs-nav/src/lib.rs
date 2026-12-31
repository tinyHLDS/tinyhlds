//! The navigation mesh of the original game's bots and hostages (game_shared/bot/nav*).
//!
//! [`NavMesh`] owns what the original keeps in globals: the areas, hiding spots, ladders, lookup
//! grid, place directory and the next free ids. Areas refer to each other by [`AreaId`], a small
//! index, and never by pointer. Every list keeps the order of the original, because the order
//! decides ties.
//!
//! The mesh reaches the game through [`NavWorld`]. A `.nav` file comes from the internet, so
//! the reader takes nothing in it on trust: see [`NavMesh::load`].
//!
//! The original tells the bots before it frees an area, a spot or an encounter
//! (CCSBotManager::OnDestroyNavDataNotify). Here the caller of [`NavMesh::delete_area`],
//! [`NavMesh::destroy_hiding_spots`] and [`NavMesh::destroy`] drops the ids it keeps.

mod analyze;
mod area;
mod danger;
mod file;
mod follow;
mod generate;
mod geom;
mod grid;
mod ladder;
mod learn;
mod mesh;
mod node;
mod path;
mod places;
mod search;
mod spots;
mod trig;
mod world;

pub use area::{
    traverse_dir, ApproachInfo, HidingSpot, LadderDirection, NavArea, SpotEncounter, SpotOrder,
    ATTR_CROUCH, ATTR_JUMP, ATTR_NO_JUMP, ATTR_PRECISE, SPOT_GOOD_SNIPER, SPOT_IDEAL_SNIPER,
    SPOT_IN_COVER,
};
pub use danger::DangerMap;
pub use file::{sanity_check, NavErrorType, NAV_MAGIC_NUMBER, NAV_VERSION};
pub use follow::{
    avoid_obstacles, find_our_position, find_path_point, Feelers, Improv, MoveFailure,
    PathFollower, StuckMonitor, Walker,
};
pub use geom::*;
pub use ladder::NavLadder;
pub use learn::{LearnWorld, Learner, MapLearner, Progress};
pub use mesh::{AreaId, LadderId, NavMesh, SpotId, BENEATH_LIMIT};
pub use path::{BotPath, NavPath, PathSegment};
pub use places::{
    default_place_name, find_place, NoPhrases, Place, PlaceNames, ANY_PLACE, UNDEFINED_PLACE,
};
pub use search::{
    far_away_cost, find_minimum_cost_area, shortest_path_cost, From, NavSearch, Traverse,
};
pub use spots::{
    find_nearby_hiding_spot, find_nearby_retreat_spot, find_random_hiding_spot,
    is_crossing_line_of_fire, is_spot_occupied,
};
pub use trig::{bot_cos, bot_sin};
pub use world::{
    closest_hostage, closest_player, ground_height, is_entity_walkable,
    is_walkable_trace_line_clear, simple_ground_height, LadderBox, NavPlayer, NavWorld, Obstacle,
    IGNORE_GLASS, IGNORE_MONSTERS, WALK_THRU_BREAKABLES, WALK_THRU_DOORS, WALK_THRU_EVERYTHING,
};
