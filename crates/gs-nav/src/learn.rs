//! How a bot learns a map without a `.nav` file: it flood-fills the floor from where it stands,
//! makes areas out of that, analyses them, and saves the file.
//!
//! The original spreads the work over the thinks of the bot, half a second at a time. So does
//! [`MapLearner::update`]: the players see a progress bar, and the server still answers.

use crate::area::ATTR_CROUCH;
use crate::geom::{
    add, add_direction_vector, diff, raise, snap_position_to_grid, to_int, NavDir, Vec3,
    DEATH_DROP, GENERATION_STEP_SIZE, HALF_HUMAN_HEIGHT, HALF_HUMAN_WIDTH, HUMAN_HEIGHT,
    JUMP_CROUCH_HEIGHT, MAX_UNIT_Z_SLOPE, STEP, STEP_HEIGHT,
};
use crate::mesh::{AreaId, NavMesh};
use crate::node::{NodeId, Nodes};
use crate::search::NavSearch;
use crate::world::{
    ground_height, is_entity_walkable, NavWorld, IGNORE_MONSTERS, WALK_THRU_EVERYTHING,
};

/// The bot that learns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Learner {
    pub entity: u16,
    pub origin: Vec3,
    pub is_crouching: bool,
}

/// A `BotProgress` message to all players.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// BOT_PROGGRESS_DRAW with the percentage and the title.
    Draw(u8, &'static str),
    /// BOT_PROGGRESS_START.
    Start(&'static str),
    /// BOT_PROGGRESS_HIDE.
    Hide,
}

/// The game, as map learning sees it.
pub trait LearnWorld: NavWorld {
    /// pfnTime: the real time in seconds.
    fn time(&mut self) -> f32;
    /// `cv_bot_quicksave.value > 0`: skip the slow half of the analysis.
    fn quicksave(&mut self) -> bool;
    fn learner(&mut self) -> Learner;
    /// UTIL_SetOrigin of the learner.
    fn set_origin(&mut self, origin: Vec3);
    /// Sends gmsgBotProgress.
    fn progress(&mut self, message: Progress);
    /// GET_GAME_DIR.
    fn game_dir(&mut self) -> String;
    /// Creates this file and says whether that worked. Dropping an unfinished file keeps its old
    /// contents.
    fn begin_file(&mut self, name: &str) -> bool;
    /// Fills the file that `begin_file` made and installs it.
    fn finish_file(&mut self, data: &[u8]);
}

const LEARNING: &str = "#CZero_LearningMap";
const HIDING_SPOTS: &str = "#CZero_AnalyzingHidingSpots";
const APPROACH_POINTS: &str = "#CZero_AnalyzingApproachPoints";

/// The process modes of CCSBot, except the normal one.
#[derive(Debug)]
enum Phase {
    Learn {
        nodes: Nodes,
        /// Where the flood fill stands. `None` when it is stuck, and a ladder may lead on.
        current: Option<NodeId>,
    },
    /// Hiding spots and approach areas.
    AnalyzeAlpha {
        /// `_generationIndex`.
        index: usize,
        good_sized: Vec<AreaId>,
        search: NavSearch,
    },
    /// Encounters and sniper spots.
    AnalyzeBeta {
        index: usize,
    },
    Save,
}

/// A map learning process. Call [`MapLearner::update`] each time the bot thinks.
#[derive(Debug)]
pub struct MapLearner {
    phase: Phase,
}

impl MapLearner {
    /// Forgets the mesh and starts where the bot stands. `None` when there is no floor. The
    /// caller also makes that place the goal of the bot.
    pub fn start(mesh: &mut NavMesh, world: &mut dyn LearnWorld) -> Option<Self> {
        world.progress(Progress::Start(LEARNING));
        draw(world, 0.0, LEARNING);
        mesh.destroy();
        mesh.build_ladders(world);

        let mut pos = world.learner().origin;
        snap_position_to_grid(&mut pos);
        let Some((ground, normal)) = ground_height(world, pos) else {
            world.console_echo("ERROR: Start position invalid\n\n");
            return None;
        };
        pos[2] = ground;
        let mut nodes = Nodes::default();
        let current = Some(nodes.add(pos, normal, None));
        Some(MapLearner {
            phase: Phase::Learn { nodes, current },
        })
    }

    /// Analyses the areas that the mesh already has, for `bot_nav_analyze`.
    pub fn analyze(mesh: &mut NavMesh, world: &mut dyn LearnWorld) -> Self {
        let good_sized = mesh.good_sized_areas();
        mesh.destroy_hiding_spots();
        world.progress(Progress::Start(HIDING_SPOTS));
        draw(world, 0.0, HIDING_SPOTS);
        MapLearner {
            phase: Phase::AnalyzeAlpha {
                index: 0,
                good_sized,
                search: NavSearch::default(),
            },
        }
    }

    /// Works for half a second. False when the file is saved: the caller then calls
    /// AnalysisCompleted, which loads it.
    pub fn update(&mut self, mesh: &mut NavMesh, world: &mut dyn LearnWorld) -> bool {
        const TIME_SLICE: f64 = 0.5;
        if let Phase::Save = self.phase {
            save(mesh, world);
            return false;
        }
        let start = f64::from(world.time());
        while f64::from(world.time()) - start < TIME_SLICE {
            if self.step(mesh, world) {
                continue;
            }
            match self.phase {
                Phase::Learn { .. } => *self = MapLearner::analyze(mesh, world),
                Phase::AnalyzeAlpha { .. } => {
                    draw(world, 0.5, HIDING_SPOTS);
                    self.phase = Phase::AnalyzeBeta { index: 0 };
                }
                Phase::AnalyzeBeta { .. } => {
                    draw(world, 1.0, APPROACH_POINTS);
                    self.phase = Phase::Save;
                }
                Phase::Save => {}
            }
            return true;
        }
        let done = |index: usize| index as f64 / mesh.order.len() as f64;
        match self.phase {
            Phase::AnalyzeAlpha { index, .. } => {
                draw(world, (done(index) * 0.5) as f32, HIDING_SPOTS);
            }
            Phase::AnalyzeBeta { index } => {
                draw(world, ((done(index) + 1.0) * 0.5) as f32, APPROACH_POINTS);
            }
            Phase::Learn { .. } | Phase::Save => {}
        }
        true
    }

    /// One area, or one step of the flood fill. False at the end. The analysis leaves out the last
    /// area of the list, as the original does.
    fn step(&mut self, mesh: &mut NavMesh, world: &mut dyn LearnWorld) -> bool {
        match &mut self.phase {
            Phase::Learn { nodes, current } => learn_step(nodes, current, mesh, world),
            Phase::AnalyzeAlpha {
                index,
                good_sized,
                search,
            } => {
                *index += 1;
                if *index >= mesh.order.len() {
                    return false;
                }
                let area = mesh.order[*index - 1];
                mesh.compute_hiding_spots(area, world);
                mesh.area_mut(area).approach.clear();
                if !world.quicksave() {
                    mesh.compute_approach_areas(area, good_sized, search, world);
                }
                true
            }
            Phase::AnalyzeBeta { index } => {
                *index += 1;
                if *index >= mesh.order.len() {
                    return false;
                }
                let area = mesh.order[*index - 1];
                if !world.quicksave() {
                    mesh.compute_spot_encounters(area, world);
                    mesh.compute_sniper_spots(area, world);
                }
                true
            }
            Phase::Save => false,
        }
    }
}

fn draw(world: &mut dyn LearnWorld, progress: f32, title: &'static str) {
    let percent = to_int(f64::from(progress) * 100.0) as u8;
    world.progress(Progress::Draw(percent, title));
}

fn save(mesh: &mut NavMesh, world: &mut dyn LearnWorld) {
    let name = format!("{}/maps/{}.nav", world.game_dir(), world.map_name());
    // SaveNavigationMap turns the slashes in the name of its caller.
    let name = name.replace('\\', "/");
    if world.begin_file(&name) {
        let data = mesh.save(world);
        world.finish_file(&data);
    }
    let text = format!("Navigation file '{name}' saved.");
    world.hint_to_all(&text);
    world.console_echo(&format!("{text}\n"));
    world.progress(Progress::Hide);
}

/// Tries one direction from the current point. False when the floor is done and the mesh is
/// generated.
fn learn_step(
    nodes: &mut Nodes,
    current: &mut Option<NodeId>,
    mesh: &mut NavMesh,
    world: &mut dyn LearnWorld,
) -> bool {
    // Back along the path until a direction is left.
    let (node, dir) = loop {
        if current.is_none() {
            *current = find_ladder_end(nodes, mesh, world);
        }
        let Some(node) = *current else {
            mesh.generate(nodes, world);
            return false;
        };
        let is_new = |dir: &NavDir| !nodes[node].has_visited(*dir);
        if let Some(dir) = NavDir::ALL.into_iter().find(is_new) {
            break (node, dir);
        }
        *current = nodes[node].parent;
    };
    nodes[node].mark_as_visited(dir);

    let bot = world.learner();
    let feet = if bot.is_crouching {
        STEP_HEIGHT
    } else {
        HALF_HUMAN_HEIGHT
    };
    let feet_offset = bot.origin[2] - (bot.origin[2] - feet);
    let from = nodes[node].pos;
    let mut pos = from;
    add_direction_vector(&mut pos, dir, STEP);
    let Some((ground, normal)) = ground_height(world, pos) else {
        return true;
    };
    let to = [pos[0], pos[1], ground];
    let to_origin = raise(to, feet_offset);
    world.set_origin(to_origin);
    let from_origin = raise(from, feet_offset);
    let result = world.trace_line(from_origin, to_origin, IGNORE_MONSTERS, Some(bot.entity));
    let is_walkable = if result.fraction == 1.0 && !result.start_solid {
        is_walkable(world, from, to)
    } else {
        result.hit != 0 && is_entity_walkable(world.obstacle(result.hit), WALK_THRU_EVERYTHING)
    };
    // The original also asks for an area at this place, but there is none before `generate`.
    if is_walkable {
        if let Some(new) = add_node(nodes, world, bot.entity, to, normal, dir, node) {
            *current = Some(new);
        }
    }
    true
}

/// True when a bot can walk, jump or fall from one point to the next, over ground that is
/// there all the way and not too steep.
fn is_walkable(world: &mut dyn LearnWorld, from: Vec3, to: Vec3) -> bool {
    const INCREMENT: f32 = 2.0;
    const EPSILON: f32 = 0.1;
    let climb = f64::from(to[2]) - f64::from(from[2]);
    if climb > f64::from(JUMP_CROUCH_HEIGHT + EPSILON) || -climb > f64::from(DEATH_DROP) {
        return false;
    }
    let delta = diff(to, from);
    let mut along = INCREMENT;
    loop {
        let is_last = along >= STEP;
        let pos = if is_last {
            to
        } else {
            let part = f64::from(along) / GENERATION_STEP_SIZE;
            [0, 1, 2].map(|i| (f64::from(from[i]) + f64::from(delta[i] as f32) * part) as f32)
        };
        let Some((_, normal)) = ground_height(world, pos) else {
            return false;
        };
        if normal[2] < MAX_UNIT_Z_SLOPE {
            return false;
        }
        if is_last {
            return true;
        }
        along += INCREMENT;
    }
}

/// Connects `source` to the point at `pos`. Returns that point if it is a new one.
fn add_node(
    nodes: &mut Nodes,
    world: &mut dyn LearnWorld,
    bot: u16,
    pos: Vec3,
    normal: Vec3,
    dir: NavDir,
    source: NodeId,
) -> Option<NodeId> {
    const Z_TOLERANCE: f32 = 10.0;
    let known = nodes.find(pos);
    let node = known.unwrap_or_else(|| nodes.add(pos, normal, Some(source)));
    nodes[source].to[dir as usize] = Some(node);
    // About the same height: the way back is free too.
    let rise = f64::from(nodes[source].pos[2]) - f64::from(pos[2]);
    if rise.abs() < f64::from(Z_TOLERANCE) {
        nodes[node].to[dir.opposite() as usize] = Some(source);
        nodes[node].mark_as_visited(dir.opposite());
    }

    const SIDES: [f32; 3] = [-HALF_HUMAN_WIDTH, 0.0, HALF_HUMAN_WIDTH];
    let is_low = SIDES.into_iter().any(|y| {
        SIDES.into_iter().any(|x| {
            let floor = add(pos, [x, y, 5.0]);
            let ceiling = add(pos, [x, y, HUMAN_HEIGHT - 0.1]);
            let result = world.trace_line(floor, ceiling, IGNORE_MONSTERS, Some(bot));
            result.fraction != 1.0
        })
    });
    if is_low {
        nodes[node].attributes = ATTR_CROUCH;
    }
    known.is_none().then_some(node)
}

/// A new point at the first ladder that leads somewhere else.
fn find_ladder_end(
    nodes: &mut Nodes,
    mesh: &NavMesh,
    world: &mut dyn LearnWorld,
) -> Option<NodeId> {
    mesh.ladders().iter().find_map(|ladder| {
        let ends = [ladder.bottom, ladder.top];
        ends.into_iter()
            .find_map(|end| ladder_end_search(nodes, world, ladder.entity, end, ladder.dir))
    })
}

/// Looks for floor around one end of a ladder, where nobody has been.
fn ladder_end_search(
    nodes: &mut Nodes,
    world: &mut dyn LearnWorld,
    entity: u16,
    end: Vec3,
    mount_dir: NavDir,
) -> Option<NodeId> {
    const FUDGE: f32 = 2.0;
    let mut center = end;
    add_direction_vector(&mut center, mount_dir, HALF_HUMAN_WIDTH);
    let around = |steps: f32| NavDir::ALL.map(|dir| (dir, steps * STEP));
    let tries = [(NavDir::North, 0.0)]
        .into_iter()
        .chain(around(1.0))
        .chain(around(2.0));
    for (dir, distance) in tries {
        let mut pos = center;
        add_direction_vector(&mut pos, dir, distance);
        pos[2] += STEP;
        snap_position_to_grid(&mut pos);
        let Some((ground, normal)) = ground_height(world, pos) else {
            continue;
        };
        pos[2] = ground;
        let (from, to) = (raise(center, FUDGE), raise(pos, FUDGE));
        let result = world.trace_line(from, to, IGNORE_MONSTERS, Some(entity));
        if result.fraction == 1.0 && !result.start_solid && nodes.find(pos).is_none() {
            return Some(nodes.add(pos, normal, None));
        }
    }
    None
}
