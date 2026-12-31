//! The body of an improved hostage, which `hostage_ai_enable 1` gives to every hostage of a map
//! with a.nav file: where it goes, how it walks, climbs and jumps there, and what it touches. What
//! it wants is in `follow`. ClearPath's damage and door callbacks make the active improv visible to
//! re-entry, and OnTouch follows the pinned x87 temporary-store order.

use crate::questions;
use std::ops::{Deref, DerefMut};

use gs_hooks::surface::{CvarRef, EngineApi};
use gs_nav::{
    add_direction_vector, shortest_path_cost, simple_ground_height, AreaId, From, LadderId,
    MoveFailure, NavMesh, NavPath, NavWorld, PathFollower, Traverse, Vec3, ATTR_CROUCH, ATTR_JUMP,
    ATTR_NO_JUMP, BENEATH_LIMIT, HALF_HUMAN_HEIGHT, HUMAN_HEIGHT, IGNORE_GLASS, IGNORE_MONSTERS,
    JUMP_HEIGHT, STEP_HEIGHT,
};

use super::animate::{
    Animate, Countdown, Performance, ACT_CROUCH_DIE, ACT_CROUCH_IDLE, ACT_CROUCH_IDLE_SCARED,
    ACT_CROUCH_WALK, ACT_CROUCH_WALK_SCARED, ACT_FALL, ACT_HOP, ACT_RESET, ACT_RUN_SCARED,
    ACT_WALK_BACK, ACT_WALK_SCARED, ACT_WALK_SNEAKY,
};
use super::follow::Behavior;
use super::{Hostage, VEC_HOSTAGE_HULL_MAX, VEC_HOSTAGE_HULL_MIN};
use crate::actors::Actors;
use crate::bots::Level;
use crate::consts::{DAMAGE_YES, DEAD_DEAD, DEAD_NO, FL_ONGROUND};
use crate::entity::GameState;
use crate::localnav::MAX_UNIT_Z_SLOPE;
use crate::pathtrack::{dot, unrounded};
use crate::player::anim::{ACT_RUN, ACT_WALK};
use crate::player::Team;
use crate::player_ents::set_controller;
use crate::toggle::length_f64;
use gs_bsp::mathlib::vector_angles;

/// MAX_HOSTAGES: the hostages that CHostageManager knows.
pub(super) const MAX_HOSTAGES: usize = 12;
/// DMG_BULLET
const DMG_BULLET: i32 = 1 << 1;
const DONT_IGNORE_GLASS: i32 = 0;

/// CHostageImprov::MoveType
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum MoveType {
    #[default]
    Stopped,
    Walking,
    Running,
}

/// CHostageImprov::ScareType.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Scare {
    #[default]
    Nervous,
    Scared,
    Terrified,
}

/// HostageChatterType.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Chatter {
    #[default]
    StartFollow,
    StopFollow,
    Intimidated,
    Pain,
    ScaredOfGunfire,
    ScaredOfMurder,
    LookOut,
    PleaseRescueMe,
    SeeRescueZone,
    ImpatientForRescue,
    CtsWin,
    TerroristsWin,
    Rescued,
    WarnNearby,
    WarnSpotted,
    CallToRescuer,
    Retreat,
    Cough,
    Blinded,
    SawHeGrenade,
    DeathCry,
}

/// CHostageImprov
#[derive(Debug, Default)]
pub(crate) struct Improv {
    pub(super) behavior: Behavior,
    pub(super) animate: Animate,
    pub(super) path: NavPath,
    follower: PathFollower,
    last_known_area: Option<AreaId>,
    pub(super) move_goal: Vec3,
    view_goal: Option<Vec3>,
    face_goal: Option<Vec3>,
    jump_target: Vec3,
    has_known_good_pos: bool,
    known_good_pos: Vec3,
    has_prior_known_good_pos: bool,
    prior_known_good_pos: Vec3,
    prior_known_good_pos_timer: Countdown,
    pub(super) move_type: MoveType,
    pub(super) move_limit: MoveType,
    vel: [f32; 2],
    /// What the hostage really moved since the last update, for two dimensions.
    actual_vel: [f32; 2],
    last_position: Vec3,
    /// The direction of the movement, in degrees.
    pub(super) move_angle: f32,
    pub(super) is_crouching: bool,
    min_crouch_timer: Countdown,
    jump_timer: Countdown,
    has_jumped: bool,
    has_jumped_into_air: bool,
    is_traversing_ladder: bool,
    wiggle_timer: Countdown,
    wiggle_jump_timer: Countdown,
    wiggle_direction: i32,
    clear_path_timer: Countdown,
    inhibit_obstacle_avoidance: Countdown,
    /// When it last touched something: m_collisionTimer, an IntervalTimer.
    collision_time: Option<f32>,
    blink_timer: Countdown,
    blink_counter: i32,
    vision_timer: Countdown,
    /// The living players in sight, in slot order.
    pub(super) visible_players: Vec<u16>,
    pub(super) scared_timer: Countdown,
    scare_intensity: Scare,
    ignore_terrorist_timer: Countdown,
    chatter_timer: Countdown,
    talking_timer: Countdown,
    delayed_chatter_timer: Countdown,
    is_delayed_chatter_pending: bool,
    delayed_chatter_type: Chatter,
    delayed_chatter_must_speak: bool,
    cough_timer: Countdown,
    grenade_timer: Countdown,
    last_saw_ct: Option<f32>,
    last_saw_terrorist: Option<f32>,
    nearby_terrorist_timer: Countdown,
    check_nearby_terrorist_timer: Countdown,
    is_terrorist_nearby: bool,
    last_injury: Option<f32>,
    last_noise: Option<f32>,
    aggression: f32,
    did_fidget: bool,
}

impl PartialEq for Improv {
    /// Two hostages have the same improv only when it is one.
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

/// The running improv stays in this box while a callback is not re-entering the hostage.  Moving
/// the same box into `Hostage::improv` makes it visible to the callback without a new allocation.
pub(super) struct ActiveImprov(Option<Box<Improv>>);

impl ActiveImprov {
    fn take(&mut self) -> Box<Improv> {
        self.0.take().expect("the running improv")
    }
}

impl Deref for ActiveImprov {
    type Target = Improv;

    fn deref(&self) -> &Self::Target {
        self.0.as_deref().expect("the running improv")
    }
}

impl DerefMut for ActiveImprov {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0.as_deref_mut().expect("the running improv")
    }
}

/// An improved hostage in the game, for as long as it moves or thinks.
pub(super) struct Runner<'a, 'b> {
    pub(super) it: ActiveImprov,
    pub(super) state: &'a mut GameState,
    pub(super) actors: &'a mut Actors<'b>,
    pub(super) eng: &'a mut dyn EngineApi,
    pub(super) ent: u16,
    pub(super) now: f32,
}

/// Runs `f` with the improv of the hostage `ent`. `None` for a hostage without one.
pub(super) fn with<R>(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    f: impl FnOnce(&mut Runner<'_, '_>) -> R,
) -> Option<R> {
    let it = state.hostages.get_mut(&ent)?.improv.take()?;
    let now = eng.time();
    let (result, it) = {
        let mut runner = Runner {
            it: ActiveImprov(Some(it)),
            state,
            actors,
            eng,
            ent,
            now,
        };
        let result = f(&mut runner);
        (result, runner.it.0)
    };
    if let Some(h) = state.hostages.get_mut(&ent) {
        h.improv = it;
    }
    Some(result)
}

/// NormalizeInPlace, in three dimensions: the direction and the length.
pub(super) fn direction(v: [f64; 3]) -> (Vec3, f64) {
    let length = length_f64(v);
    if length == 0.0 {
        return ([0.0, 0.0, 1.0], 0.0);
    }
    (v.map(|c| (c / length) as f32), length)
}

/// NormalizeInPlace of a Vector2D. Neither the vector nor the direction is rounded: both stay on
/// the x87 stack.
pub(super) fn direction_2d([x, y]: [f64; 2]) -> ([f64; 2], f64) {
    let length = (x * x + y * y).sqrt();
    if length == 0.0 {
        return ([1.0, 0.0], 0.0);
    }
    ([x, y].map(|c| 1.0 / length * c), length)
}

/// `to - from` on the ground, not rounded.
fn flat_way(to: Vec3, from: Vec3) -> [f64; 2] {
    let [x, y, _] = unrounded(to, from);
    [x, y]
}

pub(super) fn flat([x, y, _]: Vec3) -> [f32; 2] {
    [x, y]
}

/// CrossProduct, before its Vector destination rounds it.
fn cross_unrounded(a: Vec3, b: Vec3) -> [f64; 3] {
    let [a, b] = [a, b].map(|v| v.map(f64::from));
    [(1, 2), (2, 0), (0, 1)].map(|(i, j)| a[i] * b[j] - a[j] * b[i])
}

/// CrossProduct, stored in `alongFloor`.
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    cross_unrounded(a, b).map(|component| component as f32)
}

/// Vector's scalar multiplication constructs and stores a new vector before its next operator.
fn scaled(a: Vec3, scale: f32) -> Vec3 {
    a.map(|component| (f64::from(component) * f64::from(scale)) as f32)
}

/// Vector's addition likewise stores its result in a new Vector.
fn added(a: Vec3, b: Vec3) -> Vec3 {
    [0, 1, 2].map(|i| (f64::from(a[i]) + f64::from(b[i])) as f32)
}

/// `GetFeet() + alongFloor * range`: its only Vector store is the final `stepAhead`.
pub(super) fn step_point(feet: Vec3, along: Vec3, range: f32, eyes_z: f32) -> Vec3 {
    let mut step =
        [0, 1, 2].map(|i| (f64::from(feet[i]) + f64::from(along[i]) * f64::from(range)) as f32);
    step[2] = eyes_z;
    step
}

/// `pos = alongFloor * 30`: `alongFloor` stores, but this expression uses the live x87 cross
/// product and rounds only in `pos` (CHostageImprov::OnTouch+0x28f).
pub(super) fn touch_ahead(normal: Vec3, right: Vec3) -> Vec3 {
    cross_unrounded(normal, right).map(|component| (component * 30.0) as f32)
}

/// The start and end of a step probe. Its start Vector stores `feet.z + offset`; its end uses
/// the unrounded z expression, while x and y each store one feet-plus-pos addition (OnTouch
/// +0x2f9 and +0x31c).
pub(super) fn step_trace_points(feet: Vec3, pos: Vec3, offset: f32) -> (Vec3, Vec3) {
    let start = [
        feet[0],
        feet[1],
        (f64::from(feet[2]) + f64::from(offset)) as f32,
    ];
    let end = [
        (f64::from(feet[0]) + f64::from(pos[0])) as f32,
        (f64::from(feet[1]) + f64::from(pos[1])) as f32,
        (f64::from(feet[2]) + f64::from(offset) + f64::from(pos[2])) as f32,
    ];
    (start, end)
}

/// The start and end of one seam probe. `alongFloor * 50` stores before the start; the trace's
/// end z is the unrounded start expression minus 9999, then stores (OnTouch +0x5ef, +0x6c3).
pub(super) fn seam_points(eyes: Vec3, along: Vec3, range: f64) -> (Vec3, Vec3) {
    let product = scaled(along, range as f32);
    let from = [0, 1, 2].map(|i| (f64::from(eyes[i]) + f64::from(product[i])) as f32);
    let to = [
        from[0],
        from[1],
        (f64::from(eyes[2]) + f64::from(product[2]) - f64::from(9999.0_f32)) as f32,
    ];
    (from, to)
}

/// `GetFeet() + normal * 50`: unlike `pos`, the product stores before the addition (OnTouch
/// +0x540).
pub(super) fn debug_beam_start(feet: Vec3, normal: Vec3) -> Vec3 {
    added(feet, scaled(normal, 50.0))
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    unrounded(a, b).map(|c| c as f32)
}

fn centroid(origin: Vec3) -> Vec3 {
    [origin[0], origin[1], origin[2] + HALF_HUMAN_HEIGHT]
}

fn eyes(origin: Vec3) -> Vec3 {
    [
        origin[0],
        origin[1],
        (f64::from(origin[2]) + 72.0 - 7.0) as f32,
    ]
}

/// BotCOS and BotSIN of the direction of the movement.
fn heading(angle: f32) -> [f32; 2] {
    [gs_nav::bot_cos(angle), gs_nav::bot_sin(angle)]
}

/// HostagePathCost
fn path_cost(mesh: &NavMesh, area: AreaId, from: Option<From>) -> f64 {
    let Some(from) = from else { return 0.0 };
    if let Some(ladder) = from.ladder {
        // ladders are slow to use
        return f64::from(mesh[ladder].length) * 10.0 + f64::from(from.cost_so_far);
    }
    let here = &mesh[area];
    let dist = length_f64(unrounded(here.center, mesh[from.area].center));
    let mut cost = dist + f64::from(from.cost_so_far);
    for penalty in [ATTR_CROUCH, ATTR_JUMP] {
        if here.attributes & penalty != 0 {
            cost += 10.0 * dist;
        }
    }
    cost
}

impl Runner<'_, '_> {
    pub(super) fn h(&mut self) -> Option<&mut Hostage> {
        self.state.hostages.get_mut(&self.ent)
    }

    pub(super) fn feet(&self) -> Vec3 {
        self.eng.ent(self.ent).map_or([0.0; 3], |v| v.origin)
    }

    /// GetLastKnownArea.
    pub(super) fn last_known_area(&self) -> Option<AreaId> {
        self.it.last_known_area
    }

    pub(super) fn centroid(&self) -> Vec3 {
        centroid(self.feet())
    }

    pub(super) fn eyes(&self) -> Vec3 {
        eyes(self.feet())
    }

    fn is_on_ground(&self) -> bool {
        self.eng
            .ent(self.ent)
            .is_some_and(|v| v.flags & FL_ONGROUND != 0)
    }

    fn is_moving(&mut self) -> bool {
        let [x, y] = self.it.actual_vel.map(f64::from);
        let moving = (x * x + y * y).sqrt() > 10.0;
        let ent = self.ent;
        self.actors
            .hooks
            .is_moving
            .dispatch(&mut (), &mut *self.eng, ent, |_, _, _| moving)
    }

    /// CHostageImprov::IsJumping
    fn is_jumping(&self) -> bool {
        !self.it.jump_timer.is_elapsed(self.now)
    }

    pub(super) fn set_velocity(&mut self, velocity: Vec3) {
        if let Some(v) = self.eng.ent_mut(self.ent) {
            v.velocity = velocity;
        }
    }

    fn set_velocity_2d(&mut self, [x, y]: [f32; 2]) {
        if let Some(v) = self.eng.ent_mut(self.ent) {
            (v.velocity[0], v.velocity[1]) = (x, y);
        }
    }

    pub(super) fn trace(
        &mut self,
        start: Vec3,
        end: Vec3,
        flags: i32,
    ) -> gs_hooks::surface::TraceResult {
        self.eng.trace_line(start, end, flags, Some(self.ent))
    }

    fn hostage_debug(&self) -> f32 {
        self.state
            .cvars
            .as_ref()
            .and_then(|cvars| cvars.hostage_debug)
            .map_or(0.0, |cvar| self.eng.cvar_get_float(CvarRef::Handle(cvar)))
    }

    fn is_debug(&self) -> bool {
        self.hostage_debug() > 0.0
    }

    /// BotPrecache records this sprite index; the hostage precache only requests the model, so
    /// debugging does not look it up on every touch or think.
    fn draw_beam(&mut self, start: Vec3, end: Vec3, lifetime: u8, color: [u8; 3]) {
        let sprite = self.state.hostage_beam_sprite;
        crate::bots::util::draw_beam_points(self.eng, sprite, [start, end], lifetime, color);
    }

    /// It is intentionally only level one, unlike the seam
    /// report and floor-normal beam.
    fn draw_axes(&mut self, origin: Vec3, color: [u8; 3]) {
        if self.hostage_debug() != 1.0 {
            return;
        }
        for (from, to) in [
            (
                [origin[0] - 10.0, origin[1], origin[2]],
                [origin[0] + 10.0, origin[1], origin[2]],
            ),
            (
                [origin[0], origin[1] - 10.0, origin[2]],
                [origin[0], origin[1] + 10.0, origin[2]],
            ),
            (
                [origin[0], origin[1], origin[2] + 10.0],
                [origin[0], origin[1], origin[2] - 10.0],
            ),
        ] {
            self.draw_beam(from, to, 2, color);
        }
    }

    /// AddSequence of `activity`, which `hold` seconds end, or its last frame below zero.
    pub(super) fn add_sequence(&mut self, activity: i32, hold: f32, rate: f32) {
        if let Some(h) = self.state.hostages.get_mut(&self.ent) {
            self.it.animate.add(
                self.actors.hooks,
                self.eng,
                &mut h.anim,
                self.ent,
                activity,
                (hold, rate),
            );
        }
    }

    fn add_sequence_named(&mut self, name: &str, hold: f32) {
        if let Some(h) = self.state.hostages.get_mut(&self.ent) {
            self.it.animate.add_named(
                self.actors.hooks,
                self.eng,
                &mut h.anim,
                self.ent,
                name,
                hold,
            );
        }
    }

    pub(super) fn perform(
        &mut self,
        performance: Performance,
        activity: i32,
        (hold, rate): (f32, f32),
    ) {
        self.it.animate.reset();
        self.it.animate.performance = performance;
        self.add_sequence(activity, hold, rate);
    }

    /// Also for a new improv.
    pub(super) fn on_reset(&mut self) {
        let angles = self.eng.ent(self.ent).map_or([0.0; 3], |v| v.angles);
        let start = self.h().map_or([0.0; 3], |h| h.start_origin);
        let old = std::mem::take(&mut *self.it);
        *self.it = Improv {
            move_limit: MoveType::Running,
            move_angle: angles[1],
            move_goal: start,
            // The reset leaves these as they are.
            follower: old.follower,
            jump_target: old.jump_target,
            known_good_pos: old.known_good_pos,
            prior_known_good_pos: old.prior_known_good_pos,
            prior_known_good_pos_timer: old.prior_known_good_pos_timer,
            last_position: old.last_position,
            min_crouch_timer: old.min_crouch_timer,
            has_jumped_into_air: old.has_jumped_into_air,
            is_traversing_ladder: old.is_traversing_ladder,
            wiggle_timer: old.wiggle_timer,
            wiggle_jump_timer: old.wiggle_jump_timer,
            wiggle_direction: old.wiggle_direction,
            clear_path_timer: old.clear_path_timer,
            inhibit_obstacle_avoidance: old.inhibit_obstacle_avoidance,
            collision_time: old.collision_time,
            vision_timer: old.vision_timer,
            talking_timer: old.talking_timer,
            delayed_chatter_timer: old.delayed_chatter_timer,
            delayed_chatter_type: old.delayed_chatter_type,
            delayed_chatter_must_speak: old.delayed_chatter_must_speak,
            cough_timer: old.cough_timer,
            grenade_timer: old.grenade_timer,
            nearby_terrorist_timer: old.nearby_terrorist_timer,
            ignore_terrorist_timer: old.ignore_terrorist_timer,
            scare_intensity: old.scare_intensity,
            last_injury: old.last_injury,
            last_noise: old.last_noise,
            behavior: old.behavior,
            ..Improv::default()
        };
        self.set_bones(&[(2, 0.0), (3, 0.0), (4, 0.0)]);
        self.it.last_saw_ct = Some(self.now);
        self.it.last_saw_terrorist = Some(self.now);
        // m_aggression, which the escape state reads.
        self.it.aggression = self.eng.random_float(0.0, 1.0) as f32;
        self.behavior_reset();
    }

    fn set_bones(&mut self, bones: &[(usize, f32)]) {
        let model = self
            .eng
            .ent(self.ent)
            .and_then(|v| self.eng.studio_model(v.modelindex));
        if let (Some(model), Some(v)) = (model, self.eng.ent_mut(self.ent)) {
            for &(i, value) in bones {
                set_controller(&model, &mut v.controller, &mut v.blending, i, value);
            }
        }
    }

    pub(super) fn move_to(&mut self, goal: Vec3) {
        self.it.move_goal = goal;
        self.it.path.invalidate();
        if !self.it.has_known_good_pos {
            self.it.has_known_good_pos = true;
            let feet = self.feet();
            self.set_known_good_position(feet);
        }
    }

    fn ground_with_floor(&mut self, pos: Vec3) -> Option<(f32, Vec3)> {
        let bots = &self.state.bots;
        let mut level = Level::of(self.eng, &bots.phrases);
        ground_with_floor(&bots.map.nav, self.it.last_known_area, pos, &mut level)
    }

    /// A jump where the ground ahead is higher than a step, or too low to drop to.
    fn discontinuity_jump(&mut self, ground: f32, only_down: bool) -> bool {
        // only works if we're on the ground
        if self.is_jumping() || self.it.is_crouching {
            return false;
        }
        let dz = ground - self.feet()[2];
        if (dz > STEP_HEIGHT && !only_down) || dz < -JUMP_HEIGHT {
            self.jump();
            return true;
        }
        false
    }

    pub(super) fn look_at(&mut self, target: Vec3) {
        self.it.view_goal = Some(target);
    }

    pub(super) fn clear_face_to(&mut self) {
        self.it.face_goal = None;
    }

    pub(super) fn clear_look_at(&mut self) {
        self.it.view_goal = None;
    }

    /// `CHostage::IsAtHome` uses a
    /// twenty-unit three-dimensional range around its start origin, including the edge.
    pub(super) fn is_at_home(&mut self) -> bool {
        let start = self.h().map_or([0.0; 3], |h| h.start_origin);
        length_f64(unrounded(self.feet(), start)) <= 20.0
    }

    /// It faces the furthest of
    /// four diagonal traces, keeping the first corner on ties.
    pub(super) fn face_outwards(&mut self) {
        let from = self.centroid();
        let mut best = 0;
        let mut farthest = 0.0_f64;
        let corners = [
            [-1000.0, 1000.0, 0.0],
            [1000.0, 1000.0, 0.0],
            [-1000.0, -1000.0, 0.0],
            [1000.0, -1000.0, 0.0],
        ];
        for (i, corner) in corners.iter().enumerate() {
            let to = [0, 1, 2].map(|axis| from[axis] + corner[axis]);
            let hit = self.trace(from, to, IGNORE_MONSTERS | IGNORE_GLASS).end_pos;
            let range = length_f64(unrounded(hit, from)).powi(2);
            if range > farthest {
                (best, farthest) = (i, range);
            }
        }
        let corner = corners[best];
        self.it.face_goal = Some([0, 1, 2].map(|axis| from[axis] + corner[axis]));
    }

    pub(super) fn crouch(&mut self) {
        if self.it.is_crouching {
            return;
        }
        self.it.is_crouching = true;
        self.it.min_crouch_timer.start(self.now, 1.0);
        self.eng
            .set_size(self.ent, VEC_HOSTAGE_HULL_MIN, [10.0, 10.0, 30.0]);
    }

    /// The ground `dist` ahead, and whether it made the hostage jump.
    fn jumps_at(&mut self, ahead: Vec3, dist: f32, only_down: bool) -> Option<bool> {
        let feet = self.feet();
        let mut step =
            [0, 1, 2].map(|i| (f64::from(feet[i]) + f64::from(ahead[i]) * f64::from(dist)) as f32);
        step[2] += HUMAN_HEIGHT;
        let (ground, normal) = self.ground_with_floor(step)?;
        let is_fast = dist > 30.0;
        if is_fast && normal[2] <= 0.9 {
            return None;
        }
        Some(self.discontinuity_jump(ground, only_down))
    }

    /// Speeds up toward a point close by, and jumps at a step or a gap before it.
    pub(super) fn move_towards(&mut self, pos: Vec3, delta: f32) {
        self.clear_path();

        let feet = self.feet();
        let [x, y] = flat_way(pos, feet);
        let (ahead, _) = direction([x, f64::from(y as f32), 0.0]);
        let nav = &self.state.bots.map.nav;
        let area = self.it.last_known_area.and_then(|area| nav.get(area));
        let can_jump = area.is_none_or(|area| area.attributes & ATTR_NO_JUMP == 0);
        if can_jump && !self.is_jumping() && self.is_on_ground() && !self.it.is_crouching {
            let is_running = self.it.move_type == MoveType::Running;
            // a drop far ahead, then a step or a drop, then a drop right before it
            let jumped = (is_running && self.jumps_at(ahead, 80.0, true) == Some(true))
                || self.jumps_at(ahead, 30.0, false) == Some(true);
            if !jumped {
                self.jumps_at(ahead, 10.0, true);
            }
        }

        let accel = match (self.it.move_type, self.it.is_crouching) {
            (MoveType::Stopped, _) => 0.0,
            (_, true) => 250.0,
            (MoveType::Walking, _) => 400.0,
            (MoveType::Running, _) => 1000.0,
        };
        // IsZero: a move below 0.01 keeps its length
        let is_zero = [x, y].iter().all(|c| c.abs() < f64::from(0.01_f32));
        let way = if is_zero {
            [x as f32, y as f32, 0.0]
        } else {
            direction([x, y, 0.0]).0
        };
        for (vel, way) in self.it.vel.iter_mut().zip(way) {
            *vel = (f64::from(way) * accel * f64::from(delta) + f64::from(*vel)) as f32;
        }
    }

    /// Turns the body toward a point. True when it faces it.
    pub(super) fn face_towards(&mut self, target: Vec3, delta: f32) -> bool {
        let feet = self.feet();
        let to = direction_2d(flat_way(target, feet)).0.map(|c| c as f32);
        let lat = heading(self.it.move_angle);
        let dir = [-lat[1], lat[0]];
        let dot = |a: [f32; 2], b: [f32; 2]| {
            f64::from(a[0]) * f64::from(b[0]) + f64::from(a[1]) * f64::from(b[1])
        };
        let mut side = dot(to, dir);
        let is_behind = dot(to, lat) < 0.0;
        if is_behind {
            side = if side >= 0.0 { 1.0 } else { -1.0 };
        }
        if !is_behind && side.abs() < f64::from(0.05_f32) {
            return true;
        }
        // turn rate, in degrees a second
        let turn = (side * f64::from(delta)) as f32;
        let angle = (f64::from(turn) * 300.0 + f64::from(self.it.move_angle)) as f32;
        self.it.move_angle = angle;
        if let Some(v) = self.eng.ent_mut(self.ent) {
            v.angles[1] = angle;
        }
        false
    }

    pub(super) fn is_at_move_goal(&self, tolerance: f64) -> bool {
        length_f64(unrounded(self.feet(), self.it.move_goal)) < tolerance
    }

    /// The other living hostages with an improv, where their centroid is.
    pub(super) fn is_hostage_near(&self, range: f64, f: impl Fn(&Improv) -> bool) -> bool {
        let me = self.centroid();
        self.state
            .hostages
            .iter()
            .take(MAX_HOSTAGES)
            .any(|(&ent, h)| {
                let Some(v) = self
                    .eng
                    .ent(ent)
                    .filter(|v| ent != self.ent && v.deadflag != DEAD_DEAD)
                else {
                    return false;
                };
                let is_close = length_f64(unrounded(centroid(v.origin), me)) <= range;
                h.improv
                    .as_deref()
                    .is_some_and(|improv| is_close && f(improv))
            })
    }

    fn is_nearby_hostage_jumping(&self) -> bool {
        self.is_hostage_near(500.0, |other| !other.jump_timer.is_elapsed(self.now))
    }

    /// The source asks for `!IsTalking`, but IsTalking returns whether the talking timer has
    /// elapsed, so both negations cancel: a nearby hostage still talks.
    fn is_nearby_hostage_talking(&self) -> bool {
        self.is_hostage_near(500.0, |other| !other.talking_timer.is_elapsed(self.now))
    }

    /// Another hostage stands close ahead. The original asks for the players too, but ForEachPlayer
    /// works on a copy of CheckAhead, so they never count.
    pub(super) fn is_friend_in_the_way(&mut self) -> bool {
        // CheckAhead
        let me = self.centroid();
        let [x, y] = heading(self.it.move_angle);
        let (hooks, me_ent) = (self.actors.hooks, self.ent);
        let living: Vec<u16> = self.living_hostages().collect();
        let eng = &mut *self.eng;
        let mut is_ahead = |ent: u16| {
            let Some(v) = eng.ent(ent).filter(|_| ent != me_ent) else {
                return false;
            };
            let center =
                [0, 1, 2].map(|i| ((f64::from(v.absmin[i]) + f64::from(v.absmax[i])) * 0.5) as f32);
            let center = questions::center(hooks, eng, ent, center);
            let to = unrounded(center, me);
            let range = length_f64(to);
            let ahead = (to[0] * f64::from(x) + to[1] * f64::from(y)) / range;
            range <= 60.0 && ahead >= f64::from(0.95_f32)
        };
        living.into_iter().any(&mut is_ahead)
    }

    /// The hostages that ForEachHostage of CHostageManager visits.
    fn living_hostages(&self) -> impl Iterator<Item = u16> + '_ {
        let all = self.state.hostages.keys().copied().take(MAX_HOSTAGES);
        all.filter(|&ent| self.eng.ent(ent).is_some_and(|v| v.deadflag != DEAD_DEAD))
    }

    fn jump(&mut self) -> bool {
        // don't jump if a nearby hostage is jumping, so that they do not stack up
        if self.it.is_crouching || self.is_nearby_hostage_jumping() || self.is_jumping() {
            return false;
        }
        self.it.has_jumped = false;
        if let Some(v) = self.eng.ent_mut(self.ent) {
            let velocity = v.velocity.map(f64::from);
            if velocity.iter().map(|c| c * c).sum::<f64>() < 1.0 {
                v.origin[2] += 2.0;
            }
        }
        self.it.jump_timer.start(self.now, 3.0);
        self.perform(Performance::Jump, ACT_HOP, (-1.0, 1.0));
        true
    }

    pub(super) fn run(&mut self) {
        self.it.move_type = self.it.move_limit;
    }

    pub(super) fn walk(&mut self) {
        self.it.walk();
    }

    pub(super) fn stop(&mut self) {
        let feet = self.feet();
        self.move_to(feet);
        self.set_velocity([0.0; 3]);
        self.it.move_type = MoveType::Stopped;
    }

    pub(super) fn is_visible(&mut self, pos: Vec3) -> bool {
        let eyes = self.eyes();
        self.trace(eyes, pos, IGNORE_MONSTERS | IGNORE_GLASS)
            .fraction
            == 1.0
    }

    pub(super) fn is_player_looking_at_me(&mut self, other: u16, tolerance: f32) -> bool {
        let me = self.centroid();
        let Some(v) = self.eng.ent(other) else {
            return false;
        };
        let to = direction_2d(flat_way(v.origin, me)).0.map(|c| c as f32);
        let eye = [0, 1, 2].map(|i| v.origin[i] + v.view_ofs[i]);
        let angles = [0, 1, 2].map(|i| v.punchangle[i] + v.v_angle[i]);
        let [x, y, _] = crate::make_vectors(angles)[0].map(f64::from);
        let (dir, _) = direction_2d([x, y]);
        let dot = f64::from(to[0]) * dir[0] + f64::from(to[1]) * dir[1];
        -f64::from(tolerance) > dot && {
            let eye = questions::eye_position(self.actors.hooks, self.eng, other, eye);
            self.is_visible(eye)
        }
    }

    /// `UTIL_PlayerByIndex` preserves client-slot order rather than visible-player order.
    pub(super) fn is_any_player_looking_at_me(&mut self, team: Team, tolerance: f32) -> bool {
        for ent in 1..=self.eng.max_clients() {
            let Some(player) = self.actors.players.get(&ent) else {
                continue;
            };
            let valid =
                !player.netname.is_empty() && !crate::multiplay::is_dormant(&*self.eng, ent);
            let same_team = player.team == Some(team);
            if valid
                && questions::asked_alive(self.actors.hooks, self.eng, ent)
                && same_team
                && self.is_player_looking_at_me(ent, tolerance)
            {
                return true;
            }
        }
        false
    }

    fn update_vision(&mut self) {
        if !self.it.vision_timer.is_elapsed(self.now) {
            return;
        }
        self.it.visible_players.clear();
        for ent in 1..=self.eng.max_clients() {
            let Some(named) = self
                .actors
                .players
                .get(&ent)
                .map(|player| !player.netname.is_empty())
            else {
                continue;
            };
            if !named || crate::multiplay::is_dormant(&*self.eng, ent) {
                continue;
            }
            if !questions::asked_alive(self.actors.hooks, self.eng, ent) {
                continue;
            }
            let Some(v) = self.eng.ent(ent) else {
                continue;
            };
            let origin = v.origin;
            if self.is_visible(origin) {
                self.it.visible_players.push(ent);
                match self.actors.players.get(&ent).and_then(|player| player.team) {
                    Some(Team::Terrorist) => self.it.last_saw_terrorist = Some(self.now),
                    Some(Team::CounterTerrorist) | None => self.it.last_saw_ct = Some(self.now),
                }
            }
        }
        let wait = self.eng.random_float(0.4, 0.6) as f32;
        self.it.vision_timer.start(self.now, wait);
    }

    /// GetClosestVisiblePlayer of one team
    pub(super) fn closest_visible_player(&self, team: Team) -> Option<u16> {
        self.closest_visible(Some(team))
    }

    /// GetClosestVisiblePlayer(UNASSIGNED)
    pub(super) fn closest_visible_any_player(&self) -> Option<u16> {
        self.closest_visible(None)
    }

    /// `None` is a `team` of 0, which takes every player.
    fn closest_visible(&self, team: Option<Team>) -> Option<u16> {
        let me = self.centroid();
        let mut close = 1.0e8_f32;
        let mut closest = None;
        for &ent in &self.it.visible_players {
            let is_wanted = team.is_none()
                || self
                    .actors
                    .players
                    .get(&ent)
                    .is_some_and(|p| p.team == team);
            let Some(v) = self.eng.ent(ent).filter(|_| is_wanted) else {
                continue;
            };
            let [x, y, z] = unrounded(me, v.origin);
            let range = x * x + y * y + z * z;
            if range < f64::from(close) {
                close = range as f32;
                closest = Some(ent);
            }
        }
        closest
    }

    fn track_path(&mut self, goal: Vec3, delta: f32) {
        self.face_towards(goal, delta);
        self.move_towards(goal, delta);
        self.it.jump_target = goal;
        self.draw_axes(goal, [255, 0, 255]);
    }

    fn set_known_good_position(&mut self, pos: Vec3) {
        if self.is_jumping() || self.it.is_crouching {
            return;
        }
        if self.it.has_known_good_pos && self.it.prior_known_good_pos_timer.is_elapsed(self.now) {
            self.it.has_prior_known_good_pos = true;
            self.it.prior_known_good_pos = self.it.known_good_pos;
            self.it.prior_known_good_pos_timer.start(self.now, 1.0);
        }
        self.it.has_known_good_pos = true;
        self.it.known_good_pos = pos;
    }

    fn reset_to_known_good_position(&mut self) {
        let start = self.h().map_or([0.0; 3], |h| h.start_origin);
        let is_there = length_f64(unrounded(self.feet(), self.it.known_good_pos)) < 10.0;
        if !self.it.has_known_good_pos {
            self.it.known_good_pos = start;
        } else if is_there && self.it.has_prior_known_good_pos {
            // this position is no good after all
            self.it.has_prior_known_good_pos = false;
            self.it.known_good_pos = self.it.prior_known_good_pos;
            self.it.prior_known_good_pos_timer.start(self.now, 5.0);
        } else if is_there {
            self.it.has_known_good_pos = false;
            self.it.known_good_pos = start;
        }
        let pos = self.it.known_good_pos;
        if let Some(v) = self.eng.ent_mut(self.ent) {
            v.origin = pos;
            v.velocity = [0.0; 3];
        }
        self.stop();
    }

    fn update_position(&mut self, delta: f32) {
        let nav = &self.state.bots.map.nav;
        if let Some(area) = nav.area_at(self.feet(), BENEATH_LIMIT) {
            self.it.last_known_area = Some(area);
        }
        self.draw_axes(self.it.move_goal, [255, 255, 0]);

        if self.is_jumping() {
            return self.update_jump(delta);
        }

        if let Some(goal) = self.it.view_goal {
            let angles = vector_angles(sub(goal, self.eyes()));
            let body = self.eng.ent(self.ent).map_or([0.0; 3], |v| v.angles);
            let wrapped = |i: usize| {
                let mut angle = f64::from(angles[i]) - f64::from(body[i]);
                while angle > 180.0 {
                    angle -= 360.0;
                }
                while angle < -180.0 {
                    angle += 360.0;
                }
                angle
            };
            let (pitch, yaw) = (wrapped(0), wrapped(1));
            self.set_bones(&[(0, yaw as f32), (1, -pitch as f32)]);
            // if we are not moving, rotate our body to face our view target
            if self.is_at_move_goal(20.0) && self.it.face_goal.is_none() && yaw.abs() > 45.0 {
                self.face_towards(goal, delta);
            }
        } else {
            self.set_bones(&[(0, 0.0), (1, 0.0)]);
        }

        if let Some(goal) = self.it.face_goal {
            if self.face_towards(goal, delta) {
                self.it.face_goal = None;
            }
        }

        if !self.is_at_move_goal(20.0) || self.it.path.is_valid() {
            if !self.it.path.is_valid() && self.compute_path() {
                self.it.follower.reset();
                let debug = self.is_debug();
                self.it.follower.set_debug(debug);
            }
            self.follow_path(delta);
            if self.it.move_type == MoveType::Stopped {
                self.it.follower.reset_stuck();
            }
            if self.it.follower.is_stuck() {
                self.wiggle();
            }
        }

        // dampen velocity
        let damped = self
            .it
            .vel
            .map(f64::from)
            .map(|c| c * -3.0 * f64::from(delta) + c);
        const MAX_SPEED: f64 = 285.0;
        let (_, length) = direction_2d(damped);
        let speed = length.min(MAX_SPEED);
        // The length is the one before the rounding of the store.
        self.it.vel = damped.map(|c| (1.0 / length * f64::from(c as f32) * speed) as f32);
        if length == 0.0 {
            self.it.vel = [0.0; 2];
        }

        self.keep_personal_space();
        self.set_velocity_2d(self.it.vel);
    }

    /// The middle of UpdatePosition, for a hostage in a jump.
    fn update_jump(&mut self, delta: f32) {
        if !self.it.has_jumped {
            self.it.has_jumped = true;
            self.it.has_jumped_into_air = false;
            if let Some(v) = self.eng.ent_mut(self.ent) {
                v.velocity[2] += 300.0;
            }
        } else {
            self.reset_jump();
        }
        let (target, feet) = (self.it.jump_target, self.feet());
        let way = flat_way(target, feet);
        let (_, length) = direction_2d(way);
        let push = |c: f64| {
            if length > 0.0 {
                c / length * 100.0
            } else {
                0.0
            }
        };
        self.set_velocity_2d(way.map(|c| push(c) as f32));
        self.set_bones(&[(0, 0.0), (1, 0.0)]);
        self.face_towards(target, delta);
    }

    /// CHostageImprov::ResetJump
    fn reset_jump(&mut self) {
        if self.it.has_jumped_into_air {
            if self.is_on_ground() {
                self.it.jump_timer.invalidate();
            }
        } else if !self.is_on_ground() {
            self.it.has_jumped_into_air = true;
        }
    }

    fn compute_path(&mut self) -> bool {
        let (feet, goal) = (self.feet(), self.it.move_goal);
        let bots = &mut self.state.bots;
        let map = &mut bots.map;
        let mut level = Level::of(self.eng, &bots.phrases);
        let mut cost = |area, from| path_cost(&map.nav, area, from);
        let path = &mut self.it.path;
        path.compute(&mut map.search, &map.nav, feet, goal, &mut cost, &mut level)
    }

    /// The temporary CNavPath of HostageEscapeToCoverState::OnEnter.  This stays separate from
    /// the follower's path because the source invalidates that path before making this query.
    pub(super) fn path_point_ahead(&mut self, goal: Vec3, distance: f32) -> Option<Vec3> {
        let feet = self.feet();
        let bots = &mut self.state.bots;
        let map = &mut bots.map;
        let mut level = Level::of(self.eng, &bots.phrases);
        let mut cost = |area, from| path_cost(&map.nav, area, from);
        let mut path = NavPath::default();
        path.compute(&mut map.search, &map.nav, feet, goal, &mut cost, &mut level)
            .then_some(())?;
        let mut index = path.segment_at(distance)?;
        if index < path.segments().len().saturating_sub(1) {
            index += 1;
        }
        path.segments().get(index).map(|segment| segment.pos)
    }

    /// One step along the path, and what the follower asked the body to do.
    fn follow_path(&mut self, delta: f32) {
        let avoid = self.it.inhibit_obstacle_avoidance.is_elapsed(self.now);
        let mut path = std::mem::take(&mut self.it.path);
        let mut follower = std::mem::take(&mut self.it.follower);
        let bots = &self.state.bots;
        let mut legs = Legs {
            feet: self.eng.ent(self.ent).map_or([0.0; 3], |v| v.origin),
            mesh: &bots.map.nav,
            ent: self.ent,
            now: self.now,
            track: None,
            climb: None,
            hull: None,
            is_lost: false,
            arrived: false,
            failure: None,
            it: &mut self.it,
        };
        let mut level = Level::of(self.eng, &bots.phrases);
        let nav = &bots.map.nav;
        follower.update(
            &mut path, &mut legs, nav, &mut level, self.now, delta, avoid,
        );
        let Legs {
            track,
            climb,
            hull,
            is_lost,
            arrived,
            failure,
            ..
        } = legs;
        (self.it.path, self.it.follower) = (path, follower);

        if let Some(top) = hull {
            self.eng.set_size(self.ent, VEC_HOSTAGE_HULL_MIN, top);
        }
        if let (Some(speed), Some(v)) = (climb, self.eng.ent_mut(self.ent)) {
            v.velocity[2] = speed;
        }
        if let Some(goal) = track {
            self.track_path(goal, delta);
        }
        if arrived {
            self.on_move_to_success();
        } else if failure.is_some() {
            self.on_move_failed(is_lost);
        }
    }

    /// The state hears of it first, then a stuck hostage goes back to where it was good.
    pub(super) fn on_move_failed(&mut self, stuck: bool) {
        self.on_move_to_failure();
        if stuck {
            self.reset_to_known_good_position();
        }
    }

    /// Pushes the hostage away from everybody who is too close.
    fn keep_personal_space(&mut self) {
        const SPACE: f64 = 50.0;
        let [x, y] = self.it.actual_vel.map(f64::from);
        let speed = f64::from((x * x + y * y).sqrt() as f32);
        let dir = if speed > 0.0 {
            [x, y].map(|c| f64::from((c / speed) as f32))
        } else {
            [0.0; 2]
        };
        let is_following = self.it.behavior.is_following(None);
        let push = |me: &mut Self, other: u16, team: Option<Team>| {
            // A dead player is dropped before the distance.
            if questions::asked_player(me.actors.hooks, me.eng, other) && {
                let alive = me.eng.ent(other).is_some_and(|v| v.deadflag == DEAD_NO);
                !questions::is_alive(me.actors.hooks, me.eng, other, alive)
            } {
                return;
            }
            let Some(v) = me.eng.ent(other) else { return };
            let (to, range) = direction(unrounded(v.origin, me.centroid()));
            if range >= SPACE {
                return;
            }
            // don't push back against a CT who wants to use us
            if questions::asked_player(me.actors.hooks, me.eng, other)
                && team == Some(Team::CounterTerrorist)
                && !is_following
                && me.is_player_looking_at_me(other, 0.8)
            {
                return;
            }
            let force = f64::from(range as f32) - SPACE;
            let drag = speed * f64::from(-0.1_f32);
            // both pushes, rounded once
            me.apply_force([0, 1].map(|i| f64::from(to[i]) * force + drag * dir[i]));
        };
        for ent in 1..=self.eng.max_clients() {
            let Some(player) = self.actors.players.get(&ent) else {
                continue;
            };
            let team = player.team;
            let is_here = !player.netname.is_empty()
                && !crate::multiplay::is_dormant(&*self.eng, ent)
                && self
                    .eng
                    .ent(ent)
                    .is_some_and(|v| v.deadflag == DEAD_NO && v.health > 0.0);
            if is_here {
                push(self, ent, team);
            }
        }
        let mut last = None;
        loop {
            let next = self.living_hostages().find(|&ent| Some(ent) > last);
            let Some(ent) = next else { return };
            last = next;
            if ent != self.ent {
                push(self, ent, None);
            }
        }
    }

    pub(super) fn apply_force(&mut self, force: [f64; 2]) {
        for (vel, force) in self.it.vel.iter_mut().zip(force) {
            *vel = (force + f64::from(*vel)) as f32;
        }
    }

    /// For every think: thirty times a second.
    pub(super) fn on_upkeep(&mut self, delta: f32) {
        if self.is_alive() {
            self.update_position(delta);
        }
    }

    pub(super) fn is_alive(&self) -> bool {
        self.eng
            .ent(self.ent)
            .is_some_and(|v| v.deadflag != DEAD_DEAD)
    }

    pub(super) fn is_scared(&self) -> bool {
        !self.it.scared_timer.is_elapsed(self.now)
            || self.it.animate.performance == Performance::Afraid
    }

    pub(super) fn frighten(&mut self, scare: Scare) {
        if self.state.cvars.as_ref().is_some_and(|cvars| {
            self.eng.cvar_get_float(CvarRef::Handle(cvars.hostage_fear)) <= 0.0
        }) {
            return;
        }
        if !self.is_scared() {
            self.it.animate.reset();
            self.it.blink_timer.invalidate();
        }
        self.it.scare_intensity = scare;
        let duration = match scare {
            Scare::Nervous => self.eng.random_float(2.0, 4.0),
            Scare::Scared => self.eng.random_float(3.0, 8.0),
            Scare::Terrified => {
                self.it.ignore_terrorist_timer.start(self.now, 10.0);
                self.eng.random_float(5.0, 10.0)
            }
        };
        self.it.scared_timer.start(self.now, duration as f32);
    }

    /// CHostageImprov::GetScareIntensity.
    pub(super) fn scare_intensity(&self) -> Scare {
        self.it.scare_intensity
    }

    /// CHostageImprov::GetAggression.
    pub(super) fn aggression(&self) -> f32 {
        self.it.aggression
    }

    /// An unseen team is infinitely long ago (99999.9 in the original), which lets Idle consider an
    /// escape after its normal delay. Every caller names a team.
    pub(super) fn time_since_last_saw(&self, team: Team) -> f32 {
        let last = match team {
            Team::CounterTerrorist => self.it.last_saw_ct,
            Team::Terrorist => self.it.last_saw_terrorist,
        };
        last.map_or(f32::INFINITY, |last| self.now - last)
    }

    /// The closest Terrorist by travel is within 2000 units exactly when any one is.
    /// The expensive travel-distance search runs at most every two seconds; a positive result
    /// remains true for ten seconds just as the source's nearby timer does.
    pub(super) fn is_terrorist_nearby(&mut self) -> bool {
        if !self.it.nearby_terrorist_timer.is_elapsed(self.now) {
            return true;
        }
        if !self.it.check_nearby_terrorist_timer.is_elapsed(self.now) {
            return self.it.is_terrorist_nearby;
        }
        self.it.check_nearby_terrorist_timer.start(self.now, 2.0);
        self.it.is_terrorist_nearby = false;

        let Some(start) = self.it.last_known_area else {
            return false;
        };
        for ent in 1..=self.eng.max_clients() {
            let Some(player) = self.actors.players.get(&ent) else {
                continue;
            };
            if player.netname.is_empty() || crate::multiplay::is_dormant(&*self.eng, ent) {
                continue;
            }
            let same_team = player.team == Some(Team::Terrorist);
            if !questions::asked_alive(self.actors.hooks, self.eng, ent) || !same_team {
                continue;
            }
            let Some(v) = self.eng.ent(ent) else {
                continue;
            };
            // CBaseEntity::Center(), passed to GetNearestNavArea.
            let center =
                [0, 1, 2].map(|i| ((f64::from(v.absmin[i]) + f64::from(v.absmax[i])) * 0.5) as f32);
            let center = questions::center(self.actors.hooks, self.eng, ent, center);
            let bots = &mut self.state.bots;
            let map = &mut bots.map;
            let mut level = Level::of(self.eng, &bots.phrases);
            let Some(goal) = map.nav.nearest_area(center, false, &mut level) else {
                continue;
            };
            let mut cost = |area, from| shortest_path_cost(&map.nav, area, from);
            let range = map.search.travel_distance(&map.nav, start, goal, &mut cost);
            if range > 0.0 && range < 2000.0 {
                self.it.is_terrorist_nearby = true;
                self.it.nearby_terrorist_timer.start(self.now, 10.0);
                break;
            }
        }
        self.it.is_terrorist_nearby
    }

    #[cfg(test)]
    pub(super) fn nearby_terrorist_search_has_started(&self) -> bool {
        self.it.check_nearby_terrorist_timer.has_started()
    }

    /// CHostageImprov::OnInjury.
    pub(super) fn on_injury(&mut self) {
        self.it.behavior.on_injury();
        self.it.last_injury = Some(self.now);
        self.frighten(Scare::Terrified);
    }

    /// The sound-table selection is
    /// added at the same boundary, so the timer and nearby-hostage policy stay independent.
    pub(super) fn chatter(&mut self, say: Chatter, must_speak: bool) {
        if !self.is_alive() && say != Chatter::DeathCry {
            return;
        }
        if self.is_nearby_hostage_talking() && !must_speak {
            return;
        }
        if self.it.chatter_timer.is_elapsed(self.now) || must_speak {
            let wait = self.eng.random_float(5.0, 15.0) as f32;
            self.it.chatter_timer.start(self.now, wait);
            let model = self
                .eng
                .ent(self.ent)
                .map_or(0, |v| match v.model.as_str() {
                    "models/hostageB.mdl" => 1,
                    "models/hostageC.mdl" => 2,
                    "models/hostageD.mdl" => 3,
                    _ => 0,
                });
            let duration = self
                .state
                .hostage_chatter
                .play(self.eng, self.ent, say, model);
            self.it.talking_timer.start(self.now, duration);
        }
    }

    pub(super) fn delayed_chatter(&mut self, delay: f32, say: Chatter, must_speak: bool) {
        if !self.is_alive() || self.it.is_delayed_chatter_pending && !must_speak {
            return;
        }
        self.it.is_delayed_chatter_pending = true;
        self.it.delayed_chatter_timer.start(self.now, delay);
        self.it.delayed_chatter_type = say;
        self.it.delayed_chatter_must_speak = must_speak;
    }

    fn update_delayed_chatter(&mut self) {
        if !self.it.is_delayed_chatter_pending
            || !self.it.delayed_chatter_timer.is_elapsed(self.now)
        {
            return;
        }
        self.it.is_delayed_chatter_pending = false;
        let (say, must_speak) = (
            self.it.delayed_chatter_type,
            self.it.delayed_chatter_must_speak,
        );
        let chance = match say {
            Chatter::ScaredOfGunfire => Some(25.0),
            Chatter::LookOut | Chatter::PleaseRescueMe | Chatter::ImpatientForRescue => Some(60.0),
            _ => None,
        };
        if chance.is_none_or(|chance| self.eng.random_float(0.0, 100.0) <= chance) {
            self.chatter(say, must_speak);
        }
    }

    /// The EVENT_WEAPON_FIRED part of CHostageImprov::OnGameEvent,
    pub(super) fn on_weapon_fired(&mut self, shooter: Vec3, audible_range: f32) {
        if length_f64(unrounded(self.feet(), shooter)) >= f64::from(audible_range * 0.4) {
            return;
        }
        self.frighten(Scare::Scared);
        let delay = self.eng.random_float(0.3, 1.0) as f32;
        self.delayed_chatter(delay, Chatter::ScaredOfGunfire, false);
    }

    /// The non-audibility switch arms of CHostageImprov::OnGameEvent. Callers pass entity numbers
    /// and impact positions separately because the original API uses a CBaseEntity pointer for both
    /// kinds of `pOther`.
    pub(super) fn on_bullet_impact(&mut self, impact: Vec3) {
        if length_f64(unrounded(self.centroid(), impact)) < 100.0 {
            self.frighten(Scare::Terrified);
        }
    }

    /// EVENT_PLAYER_DIED and EVENT_HOSTAGE_KILLED.
    pub(super) fn on_death_event(&mut self, victim: u16, is_player: bool) {
        let Some(origin) = self.eng.ent(victim).map(|v| v.origin) else {
            return;
        };
        if !self.is_visible(origin) {
            return;
        }
        self.frighten(Scare::Terrified);
        let victim_is_terrorist = self
            .actors
            .players
            .get(&victim)
            .is_some_and(|player| player.team == Some(Team::Terrorist));
        let hooks = self.actors.hooks;
        if !questions::is_player(hooks, self.eng, victim, is_player)
            || (questions::is_player(hooks, self.eng, victim, is_player) && !victim_is_terrorist)
        {
            let delay = self.eng.random_float(0.5, 0.7) as f32;
            self.delayed_chatter(delay, Chatter::ScaredOfMurder, true);
        }
        if !questions::is_player(hooks, self.eng, victim, is_player) {
            self.it.behavior.on_injury();
        }
    }

    /// EVENT_HOSTAGE_RESCUED.
    pub(super) fn on_hostage_rescued(&mut self, rescuer: Option<u16>, hostage: u16) {
        if hostage == self.ent && rescuer.is_some() {
            self.chatter(Chatter::Rescued, false);
        }
    }

    /// EVENT_TERRORISTS_WIN and EVENT_CTS_WIN.
    pub(super) fn on_round_win(&mut self, terrorists: bool) {
        self.it.is_delayed_chatter_pending = false;
        if terrorists {
            self.frighten(Scare::Scared);
            let delay = self.eng.random_float(1.0, 4.0) as f32;
            self.delayed_chatter(delay, Chatter::TerroristsWin, false);
        } else {
            self.it.scared_timer.invalidate();
            let delay = self.eng.random_float(1.0, 4.0) as f32;
            self.delayed_chatter(delay, Chatter::CtsWin, false);
        }
    }

    /// The hostile grenade and break-event arms after `IsGameEventAudible`.
    pub(super) fn on_hostile_noise(&mut self, source: Vec3, range: f32, chatter: Chatter) {
        if length_f64(unrounded(self.feet(), source)) >= f64::from(range * 0.4) {
            return;
        }
        self.it.last_noise = Some(self.now);
        self.frighten(Scare::Scared);
        let delay = self.eng.random_float(0.3, 1.0) as f32;
        self.delayed_chatter(delay, chatter, false);
    }

    /// EVENT_FLASHBANG_GRENADE_EXPLODED: the noise, heard from where the thrower stands, and then
    /// the final arm of OnGameEvent.
    pub(super) fn on_flashbang(&mut self, thrower: Option<Vec3>, impact: Vec3) {
        if thrower.is_some_and(|source| length_f64(unrounded(self.feet(), source)) < 400.0) {
            self.it.last_noise = Some(self.now);
            self.frighten(Scare::Scared);
        }
        if length_f64(unrounded(self.eyes(), impact)) < 1000.0 && self.is_visible(impact) {
            let delay = self.eng.random_float(0.0, 1.0) as f32;
            self.delayed_chatter(delay, Chatter::Blinded, true);
            self.frighten(Scare::Terrified);
        }
    }

    pub(super) fn on_update(&mut self) {
        let stopped = self
            .state
            .cvars
            .as_ref()
            .and_then(|cvars| cvars.hostage_stop)
            .is_some_and(|cvar| self.eng.cvar_get_float(CvarRef::Handle(cvar)) > 0.0);
        if !self.is_alive() || stopped {
            return;
        }
        if self.it.blink_timer.is_elapsed(self.now) {
            let is_calm = !self.is_scared() && self.it.animate.performance != Performance::Afraid;
            let (wait, count) = if is_calm {
                let wait = self.eng.random_float(3.0, 10.0);
                (wait, self.eng.random_long(2, 4))
            } else {
                let wait = self.eng.random_float(0.5, 2.0);
                (wait, self.eng.random_long(1, 2))
            };
            self.it.blink_timer.start(self.now, wait as f32);
            self.it.blink_counter = count;
        }
        let is_blinking = self.it.blink_counter != 0;
        self.it.blink_counter -= i32::from(is_blinking);
        if let Some(v) = self.eng.ent_mut(self.ent) {
            v.body = i32::from(is_blinking);
        }

        self.update_grenade_reactions();
        self.update_delayed_chatter();
        self.update_vision();
        self.update_behavior();

        let origin = self.feet();
        let last = self.it.last_position;
        self.it.actual_vel = flat(sub(origin, last));
        self.update_animation();

        // if we haven't collided with anything for a while, this is a good place
        let is_free = self
            .it
            .collision_time
            .is_none_or(|hit| f64::from(self.now) - f64::from(hit) > f64::from(0.4_f32));
        if is_free {
            self.set_known_good_position(last);
        }
        self.it.last_position = self.feet();
        if let Some(h) = self.state.hostages.get_mut(&self.ent) {
            self.it
                .animate
                .update(self.actors.hooks, self.eng, &mut h.anim, self.ent);
        }
    }

    fn update_grenade_reactions(&mut self) {
        if self.it.cough_timer.is_elapsed(self.now)
            && self.state.bots.smokes.contains(self.now, self.centroid())
        {
            let wait = self.eng.random_float(1.0, 3.0) as f32;
            self.it.cough_timer.start(self.now, wait);
            self.chatter(Chatter::Cough, true);
            self.frighten(Scare::Scared);
        }

        if !self.it.grenade_timer.is_elapsed(self.now) {
            return;
        }
        let wait = self.eng.random_float(0.4, 0.6) as f32;
        self.it.grenade_timer.start(self.now, wait);

        let here = self.centroid();
        let mut found = None;
        while let Some(ent) = self.eng.find_entity_in_sphere(found, here, 500.0) {
            found = Some(ent);
            let Some(grenade) = self.state.grenades.get(&ent) else {
                continue;
            };
            let smoke_puffs = grenade.smoke_puffs;
            let Some((classname, center, damage)) = self.eng.ent(ent).map(|v| {
                (
                    v.classname.clone(),
                    [0, 1, 2].map(|i| (v.absmin[i] + v.absmax[i]) * 0.5),
                    v.dmg,
                )
            }) else {
                continue;
            };
            if classname != "grenade" || smoke_puffs > 1 {
                continue;
            }
            let center = questions::center(self.actors.hooks, self.eng, ent, center);
            // UTIL_FindEntityInSphere orders by edict and tests the box; visibility is to Center.
            if !self.is_visible(center) {
                continue;
            }
            self.chatter(Chatter::SawHeGrenade, true);
            if damage > 50.0 {
                self.on_injury();
            } else {
                self.frighten(Scare::Scared);
            }
            self.it.grenade_timer.start(self.now, 10.0);
            break;
        }
    }

    /// The animation of the movement, the middle of OnUpdate.
    fn update_animation(&mut self) {
        const FOREVER: f32 = 99.9;
        let is_scared = !self.it.scared_timer.is_elapsed(self.now);
        let performance = self.it.animate.performance;
        let [x, y] = self.it.actual_vel.map(f64::from);
        let speed_squared = x * x + y * y;
        if !self.is_on_ground() {
            let fall = self.eng.ent(self.ent).map_or(0.0, |v| v.velocity[2]);
            if fall < -1000.0 && performance != Performance::Fall {
                self.perform(Performance::Fall, ACT_FALL, (FOREVER, 1.0));
            }
            return;
        }
        if self.it.is_crouching {
            if speed_squared > 9.0 {
                if performance != Performance::CrouchWalk {
                    self.it.view_goal = None;
                    let act = if is_scared {
                        ACT_CROUCH_WALK_SCARED
                    } else {
                        ACT_CROUCH_WALK
                    };
                    self.perform(Performance::CrouchWalk, act, (FOREVER, 2.0));
                }
            } else if performance != Performance::Crouch {
                if is_scared {
                    self.perform(Performance::Crouch, ACT_CROUCH_IDLE_SCARED, (-1.0, 1.0));
                } else {
                    self.perform(Performance::Crouch, ACT_CROUCH_IDLE, (FOREVER, 1.0));
                }
            }
            return;
        }
        let angles = self.eng.ent(self.ent).map_or([0.0; 3], |v| v.angles);
        let forward = crate::make_vectors(angles)[0];
        let ahead = (f64::from(forward[0]) * x + f64::from(forward[1]) * y) as f32;
        let is_fast = speed_squared > 289.0;
        let escaping = self.it.behavior.is_escaping();
        let (new, act, rate) = if ahead < -3.0 {
            (
                Performance::Walk,
                ACT_WALK_BACK,
                if is_fast { 2.0 } else { 1.0 },
            )
        } else if is_fast {
            (
                Performance::Run,
                if is_scared || escaping {
                    ACT_RUN_SCARED
                } else {
                    ACT_RUN
                },
                2.0,
            )
        } else if speed_squared > 9.0 {
            (
                Performance::Walk,
                if escaping {
                    ACT_WALK_SNEAKY
                } else if is_scared {
                    ACT_WALK_SCARED
                } else {
                    ACT_WALK
                },
                1.5,
            )
        } else {
            if matches!(performance, Performance::Walk | Performance::Run) {
                self.it.animate.reset();
            }
            return self.update_stationary_animation();
        };
        if performance != new {
            self.it.view_goal = None;
            self.perform(new, act, (FOREVER, rate));
        }
    }

    pub(super) fn update_idle_activity(&mut self, activity: i32, fidget: i32) {
        if self.it.animate.is_busy() {
            return;
        }
        self.it.animate.reset();
        if self.it.did_fidget || fidget == ACT_RESET {
            let rate = self.eng.random_float(0.9, 1.1) as f32;
            let hold = self.eng.random_float(1.0, 10.0) as f32;
            self.add_sequence(activity, hold, rate);
            self.it.did_fidget = false;
        } else {
            let rate = self.eng.random_float(0.9, 1.5) as f32;
            self.add_sequence(fidget, -1.0, rate);
            self.it.did_fidget = true;
        }
    }

    pub(super) fn afraid(&mut self) {
        if self.it.is_crouching
            || matches!(
                self.it.animate.performance,
                Performance::Flinching | Performance::Afraid
            )
            || self.is_moving()
        {
            return;
        }
        self.it.animate.reset();
        self.it.animate.performance = Performance::Afraid;
        let which = self.eng.random_long(0, 100) % 3 + 1;
        self.add_sequence_named(&format!("cower_into_{which}"), -1.0);
        let hold = self.eng.random_float(3.0, 10.0) as f32;
        self.add_sequence_named(&format!("cower_loop_{which}"), hold);
        self.add_sequence_named(&format!("cower_exit_{which}"), -1.0);
    }

    pub(super) fn flinch(&mut self, activity: i32) {
        self.chatter(Chatter::Pain, true);
        if !self.it.is_crouching && !self.is_moving() {
            self.perform(Performance::Flinching, activity, (-1.0, 1.0));
        }
    }

    /// True for a hostage that crouches.
    pub(super) fn crouch_die(&mut self) -> bool {
        if self.it.is_crouching {
            self.it.animate.reset();
            self.add_sequence(ACT_CROUCH_DIE, -1.0, 1.0);
        }
        self.it.is_crouching
    }

    pub(super) fn on_touch(&mut self, other: u16) {
        enum Hit {
            World,
            Breakable,
            Player,
            Body,
            Other,
        }

        let debug = self.hostage_debug() != 0.0;
        let Some((hit, other_origin, text)) = self.eng.ent(other).map(|v| {
            let hit = match v.classname.as_str() {
                "worldspawn" => Hit::World,
                "func_breakable" => Hit::Breakable,
                "player" => Hit::Player,
                "hostage_entity" => Hit::Body,
                _ => Hit::Other,
            };
            let text = debug.then(|| format!("{:5.1}: Hostage hit '{}'\n", self.now, v.classname));
            (hit, v.origin, text)
        }) else {
            return;
        };
        if let Some(text) = text {
            crate::bots::echo(self.eng, &text);
        }
        self.it.collision_time = Some(self.now);
        // The world and a breakable are dealt with before anything is asked.
        let hit = match hit {
            Hit::Player | Hit::Body | Hit::Other => {
                let own = matches!(hit, Hit::Player);
                let body = matches!(hit, Hit::Body);
                if questions::is_player(self.actors.hooks, self.eng, other, own) || body {
                    Hit::Body
                } else {
                    Hit::Other
                }
            }
            hit => hit,
        };
        match hit {
            Hit::World => self.touch_world(),
            Hit::Breakable => self.damage(other),
            Hit::Player | Hit::Body => {
                let (to, _) = direction_2d(flat_way(self.feet(), other_origin));
                self.apply_force(to.map(|c| c * 20.0));
            }
            Hit::Other => {}
        }
    }

    /// The world part of OnTouch: up a step, or off a seam.
    fn touch_world(&mut self) {
        let (feet, eyes) = (self.feet(), self.eyes());
        let angles = self.eng.ent(self.ent).map_or([0.0; 3], |v| v.angles);
        let right = crate::make_vectors(angles)[1];
        let Some((_, normal)) = self.ground_with_floor(eyes) else {
            return;
        };
        if self.hostage_debug() < 0.0 {
            self.draw_beam(debug_beam_start(feet, normal), feet, 2, [255, 255, 0]);
        }
        let along = cross(normal, right);
        let ahead = touch_ahead(normal, right);

        let mut is_step = false;
        let mut offset = 1.0_f32;
        while offset <= 18.0 && !is_step {
            let (from, to) = step_trace_points(feet, ahead, offset);
            let tr = self.trace(from, to, IGNORE_MONSTERS | DONT_IGNORE_GLASS);
            is_step = tr.fraction < 1.0 && tr.plane_normal[2] < MAX_UNIT_Z_SLOPE;
            offset += 3.0;
        }
        if is_step {
            // the follower would walk around the step
            self.it.inhibit_obstacle_avoidance.start(self.now, 0.5);
            let mut range = 1.0_f32;
            while range <= 30.5 {
                let step = step_point(feet, along, range, eyes[2]);
                if let Some((ground, _)) = self.ground_with_floor(step) {
                    let dz = f64::from(ground) - f64::from(feet[2]);
                    if dz > 0.0 && dz < f64::from(STEP_HEIGHT) {
                        return self.lift_to(ground + 3.0);
                    }
                }
                range += 5.0;
            }
        } else if !self.is_moving()
            && (self.is_seam(normal, along, -50.0) || self.is_seam(normal, along, 50.0))
        {
            if self.hostage_debug() != 0.0 {
                crate::bots::echo(self.eng, "Hostage stuck on seam.\n");
            }
            self.lift_to(feet[2] + 3.0);
        }
    }

    /// The ground is another plane `dist` along the floor from the eyes.
    fn is_seam(&mut self, normal: Vec3, along: Vec3, dist: f64) -> bool {
        let (from, to) = seam_points(self.eyes(), along, dist);
        let tr = self.trace(from, to, IGNORE_MONSTERS | DONT_IGNORE_GLASS);
        tr.fraction < 1.0 && dot(tr.plane_normal, normal) < 1.0
    }

    fn lift_to(&mut self, z: f32) {
        if let Some(v) = self.eng.ent_mut(self.ent) {
            v.origin[2] = z;
        }
    }

    /// Runs a callback while re-entrant game code can find this hostage's active improv. Nested
    /// damage and target chains use `with`, so their changes must come back into this runner.
    fn with_active_improv<R>(
        &mut self,
        f: impl FnOnce(&mut GameState, &mut Actors<'_>, &mut dyn EngineApi) -> R,
    ) -> R {
        let active = self.it.take();
        if let Some(hostage) = self.state.hostages.get_mut(&self.ent) {
            hostage.improv = Some(active);
        }
        let result = f(self.state, self.actors, self.eng);
        let row = self.state.hostages.get_mut(&self.ent);
        let improv = row.and_then(|hostage| hostage.improv.take());
        // The callback may remove the hostage; what is left of this move then works on a blank
        // improv, which `with` drops.
        self.it.0 = Some(improv.unwrap_or_default());
        result
    }

    /// Breaks a breakable in the way at the original call site, before the next movement probe.
    fn damage(&mut self, other: u16) {
        let ent = self.ent;
        self.with_active_improv(|state, actors, eng| {
            crate::combat::multidamage::take_damage(
                state, actors, eng, other, ent, ent, 9999.9, DMG_BULLET,
            );
        });
    }

    /// Opens a door while targets it fires can re-enter this hostage's improv.
    fn door_touch(&mut self, door: u16) {
        let ent = self.ent;
        self.with_active_improv(|state, actors, eng| {
            crate::doors::door_touch(state, actors, eng, door, ent);
        });
    }

    /// Pushes a stuck hostage in a random direction, and makes it jump.
    fn wiggle(&mut self) {
        if self.it.wiggle_timer.is_elapsed(self.now) {
            self.it.wiggle_direction = self.eng.random_long(0, 3);
            let wait = self.eng.random_float(0.3, 0.5) as f32;
            self.it.wiggle_timer.start(self.now, wait);
        }
        const FORCE: f64 = 15.0;
        let [x, y] = heading(self.it.move_angle).map(f64::from);
        self.apply_force(match self.it.wiggle_direction {
            0 => [x * FORCE, y * FORCE],
            1 => [-y * -FORCE, x * -FORCE],
            2 => [x * -FORCE, y * -FORCE],
            _ => [-y * FORCE, x * FORCE],
        });
        if self.it.follower.stuck_duration(self.now) > 0.5
            && self.it.wiggle_jump_timer.is_elapsed(self.now)
            && self.jump()
        {
            let wait = self.eng.random_float(0.75, 1.2) as f32;
            self.it.wiggle_jump_timer.start(self.now, wait);
        }
    }

    /// Opens the door and breaks the breakable ahead.
    fn clear_path(&mut self) {
        if !self.it.clear_path_timer.is_elapsed(self.now) {
            return;
        }
        let wait = self.eng.random_float(0.3, 0.5) as f32;
        self.it.clear_path_timer.start(self.now, wait);

        let angles = self.eng.ent(self.ent).map_or([0.0; 3], |v| v.angles);
        let forward = crate::make_vectors(angles)[0];
        let eyes = self.eyes();
        let ahead = [0, 1, 2].map(|i| (f64::from(forward[i]) * 64.0 + f64::from(eyes[i])) as f32);
        let tr = self.trace(eyes, ahead, IGNORE_MONSTERS | DONT_IGNORE_GLASS);
        if tr.fraction == 1.0 {
            return;
        }
        let Some(v) = self.eng.ent(tr.hit) else {
            return;
        };
        match v.classname.as_str() {
            "func_door" | "func_door_rotating" => self.door_touch(tr.hit),
            "func_breakable" if v.takedamage == DAMAGE_YES => self.damage(tr.hit),
            _ => {}
        }
    }

    pub(super) fn stand_up(&mut self) {
        let feet = self.feet();
        let mut level = Level::of(self.eng, &self.state.bots.phrases);
        if self.it.stand_up(feet, self.ent, self.now, &mut level) {
            self.eng
                .set_size(self.ent, VEC_HOSTAGE_HULL_MIN, VEC_HOSTAGE_HULL_MAX);
        }
    }
}

fn ground_with_floor(
    nav: &NavMesh,
    area: Option<AreaId>,
    pos: Vec3,
    world: &mut dyn NavWorld,
) -> Option<(f32, Vec3)> {
    let (height, normal) = simple_ground_height(world, pos)?;
    let floor = area.and_then(|area| nav.get(area));
    let floor = floor.filter(|area| area.is_overlapping_point(pos));
    let floor = floor.map_or(height, |area| area.z_at(pos[0], pos[1]) as f32);
    Some((height.max(floor), normal))
}

impl Improv {
    /// CHostageImprov::Walk
    fn walk(&mut self) {
        self.move_type = MoveType::Walking.min(self.move_limit);
    }

    /// The decision of StandUp. True when the hostage stands now and needs its tall box.
    fn stand_up(&mut self, feet: Vec3, ent: u16, now: f32, world: &mut dyn NavWorld) -> bool {
        if !self.is_crouching || !self.min_crouch_timer.is_elapsed(now) {
            return false;
        }
        let start = [feet[0], feet[1], feet[2] + 3.0];
        for y in (-24..36).step_by(12) {
            for x in (-24..36).step_by(12) {
                let end = [
                    feet[0] + x as f32,
                    feet[1] + y as f32,
                    feet[2] + HUMAN_HEIGHT,
                ];
                let flags = IGNORE_MONSTERS | IGNORE_GLASS;
                if world.trace_line(start, end, flags, Some(ent)).fraction < 1.0 {
                    return false;
                }
            }
        }
        self.animate.reset();
        self.is_crouching = false;
        true
    }
}

/// The hostage as the follower of its path walks it. What must reach the entity is noted here:
/// the follower asks for it last, or does not look at it.
struct Legs<'a> {
    it: &'a mut Improv,
    mesh: &'a NavMesh,
    feet: Vec3,
    ent: u16,
    now: f32,
    /// Where TrackPath goes.
    track: Option<Vec3>,
    /// The speed on a ladder.
    climb: Option<f32>,
    /// The top of the new box.
    hull: Option<Vec3>,
    /// OnMoveToFailure with MOVE_FAILED_STUCK.
    is_lost: bool,
    /// Whether CNavPathFollower arrived at its endpoint this update.
    arrived: bool,
    /// The reported failure; the parent state machine needs the notification too.
    failure: Option<MoveFailure>,
}

impl gs_nav::Improv for Legs<'_> {
    fn feet(&self) -> Vec3 {
        self.feet
    }

    fn centroid(&self) -> Vec3 {
        centroid(self.feet)
    }

    fn eyes(&self) -> Vec3 {
        eyes(self.feet)
    }

    fn move_angle(&self) -> f32 {
        self.it.move_angle
    }

    fn is_running(&self) -> bool {
        self.it.move_type == MoveType::Running
    }

    fn is_crouching(&self) -> bool {
        self.it.is_crouching
    }

    fn is_jumping(&self) -> bool {
        !self.it.jump_timer.is_elapsed(self.now)
    }

    fn is_using_ladder(&self) -> bool {
        false
    }

    fn last_known_area(&self) -> Option<AreaId> {
        self.it.last_known_area
    }

    fn ground_with_floor(&mut self, pos: Vec3, world: &mut dyn NavWorld) -> Option<(f32, Vec3)> {
        ground_with_floor(self.mesh, self.it.last_known_area, pos, world)
    }

    fn crouch(&mut self) {
        if !self.it.is_crouching {
            self.it.is_crouching = true;
            // don't stand up again at once
            self.it.min_crouch_timer.start(self.now, 1.0);
            self.hull = Some([10.0, 10.0, 30.0]);
        }
    }

    fn stand_up(&mut self, world: &mut dyn NavWorld) {
        if self.it.stand_up(self.feet, self.ent, self.now, world) {
            self.hull = Some(VEC_HOSTAGE_HULL_MAX);
        }
    }

    fn track_path(&mut self, goal: Vec3, _: f32) {
        self.track = Some(goal);
    }

    fn start_ladder(&mut self, _: LadderId, _: Traverse, _: Option<Vec3>, _: Option<Vec3>) {
        self.it.is_traversing_ladder = true;
    }

    fn traverse_ladder(
        &mut self,
        ladder: LadderId,
        how: Traverse,
        _: Option<Vec3>,
        depart: Option<Vec3>,
        _: f32,
    ) -> bool {
        let mesh = self.mesh;
        let ladder = &mesh[ladder];
        let feet = self.feet;
        let range_2d = |goal: Vec3| crate::toggle::length_2d_f64(unrounded(feet, goal));
        let mut goal = [0.0; 3];
        if how == Traverse::LadderDown {
            goal = ladder.bottom;
            add_direction_vector(&mut goal, ladder.dir, 16.0);
            if f64::from(ladder.top[2]) - 36.0 > f64::from(feet[2]) && range_2d(goal) < 50.0 {
                self.climb = Some(-100.0);
            }
            if f64::from(ladder.bottom[2]) + 36.0 > f64::from(feet[2]) {
                return true;
            }
        } else if self.it.is_traversing_ladder {
            goal = ladder.top;
            add_direction_vector(&mut goal, ladder.dir, 16.0);
            let range = range_2d(goal);
            if range < 100.0 {
                self.it.walk();
            }
            if range < 40.0 {
                self.climb = Some(150.0);
            }
            if feet[2] > ladder.top[2] {
                self.it.is_traversing_ladder = false;
            }
        } else {
            if let Some(depart) = depart {
                // the area at the top that is the closest to where the path goes on
                let mut close = 1.0e6_f32;
                let areas = [ladder.top_forward, ladder.top_left, ladder.top_right];
                for (i, area) in areas.into_iter().enumerate() {
                    let Some(area) = area.and_then(|area| mesh.get(area)) else {
                        continue;
                    };
                    let [x, y, z] = unrounded(depart, area.center);
                    let range = (x * x + y * y + z * z) as f32;
                    if range < close {
                        // the original forgets the range of the left one
                        if i == 0 {
                            close = range;
                        }
                        goal = area.center;
                        if area.attributes & ATTR_CROUCH != 0 {
                            gs_nav::Improv::crouch(self);
                        }
                    }
                }
            }
            if range_2d(goal) < 20.0 {
                return true;
            }
        }
        self.track = Some(goal);
        false
    }

    fn on_move_to_success(&mut self, _: Vec3) {
        self.arrived = true;
    }

    fn on_move_to_failure(&mut self, _: Vec3, reason: MoveFailure) {
        self.is_lost = reason == MoveFailure::Stuck;
        self.failure = Some(reason);
    }
}

#[cfg(test)]
mod movement_tests {
    use super::*;

    use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};

    use crate::actors::Actors;
    use crate::consts::{FL_ONGROUND, SVC_TEMPENTITY};
    use crate::double::Double;
    use crate::hostage::tests::{started, HOSTAGE};
    use crate::Game;

    type Asked = std::sync::Arc<std::sync::Mutex<Vec<u16>>>;

    /// A started round with one manually enabled improved hostage on the floor.
    fn improved_hostage() -> (Game, Double) {
        let (mut game, mut eng) = (Game::default(), Double::new(64));
        eng.cvar_register("hostage_ai_enable", "1", 0);
        started(&mut game, &mut eng);
        eng.cvar_set_float(CvarRef::Name("hostage_ai_enable"), 1.0);
        let v = eng.ent_mut(HOSTAGE).expect("the first hostage");
        v.origin = [0.0; 3];
        v.flags |= FL_ONGROUND;
        game.state
            .hostages
            .get_mut(&HOSTAGE)
            .expect("the first hostage")
            .improv = Some(Box::default());
        (game, eng)
    }

    fn act(game: &mut Game, eng: &mut Double, f: impl FnOnce(&mut Runner<'_, '_>)) {
        let mut actors = Actors {
            players: &mut game.players,
            rules: &mut game.rules,
            ids: &game.ids,
            hooks: crate::combat_of(&mut game.combat_hooks),
        };
        with(&mut game.state, &mut actors, eng, HOSTAGE, f).expect("the improved hostage");
    }

    fn area(game: &mut Game, attributes: u8) -> AreaId {
        let nav = &mut game.state.bots.map.nav;
        let mut area = nav.new_flat_area([-200.0, -200.0, 0.0], [200.0, 200.0, 0.0]);
        area.attributes = attributes;
        nav.add_area(area)
    }

    /// Keeps the entities that the listeners of `$hook` are asked about.
    macro_rules! asked {
        ($game:ident, $hook:ident) => {{
            let asked = Asked::default();
            let log = asked.clone();
            crate::combat_of(&mut $game.combat_hooks).$hook.on_pre(
                gs_hooks::PRIORITY_DEFAULT,
                move |_, _, a| {
                    log.lock().expect("the log").push(a.ent);
                    gs_hooks::Status::Ignored
                },
            );
            asked
        }};
    }

    /// The centre is asked only of a grenade that is no smoke.
    #[test]
    fn only_a_grenade_that_counts_is_asked_for_its_centre() {
        for (puffs, asks) in [(0, 1), (2, 0)] {
            let (mut game, mut eng) = improved_hostage();
            let grenade = crate::grenade::spawn(&mut game.state, &mut eng, 0).expect("an edict");
            eng.set_origin(grenade, [50.0, 0.0, 0.0]);
            let row = game.state.grenades.get_mut(&grenade).expect("the row");
            row.smoke_puffs = puffs;
            let asked = asked!(game, center);

            act(&mut game, &mut eng, |it| it.update_grenade_reactions());

            let asked = asked.lock().expect("the log");
            let of_the_grenade = asked.iter().filter(|&&ent| ent == grenade).count();
            assert_eq!(of_the_grenade, asks, "{puffs} puffs: {asked:?}");
        }
    }

    /// The eyes are asked for only of a player that faces the hostage.
    #[test]
    fn only_a_player_that_faces_the_hostage_is_asked_for_its_eyes() {
        let mut seen = Vec::new();
        for yaw in [0.0, 180.0] {
            let (mut game, mut eng) = improved_hostage();
            let ct = crate::hostage::tests::CT;
            eng.set_origin(ct, [100.0, 0.0, 0.0]);
            eng.ent_mut(ct).expect("the player").v_angle = [0.0, yaw, 0.0];
            let asked = asked!(game, eye_position);

            let mut looks = false;
            act(&mut game, &mut eng, |it| {
                looks = it.is_player_looking_at_me(ct, 0.99);
            });

            let asks = asked.lock().expect("the log").len();
            assert_eq!(asks, usize::from(looks), "{yaw}");
            seen.push(looks);
        }
        assert_ne!(seen[0], seen[1], "one of the two faces the hostage");
    }

    /// BotCOS/BotSIN and HostagePathCost: the zero degree heading is forward, and an ordinary area
    /// has no crouch or jump penalty.
    #[test]
    fn heading_and_path_cost_keep_the_cxx_direction_and_penalties() {
        assert_eq!(heading(0.0)[0], 1.0);

        let (mut game, _) = improved_hostage();
        let from = area(&mut game, 0);
        let to = {
            let nav = &mut game.state.bots.map.nav;
            let area = nav.new_flat_area([100.0, -10.0, 0.0], [120.0, 10.0, 0.0]);
            nav.add_area(area)
        };
        assert_eq!(
            path_cost(
                &game.state.bots.map.nav,
                to,
                Some(From {
                    area: from,
                    cost_so_far: 5.0,
                    ladder: None,
                }),
            ),
            115.0,
            "a plain area costs its 100-unit center distance plus the old five"
        );
    }

    /// DrawAxes sends the three signed ten-unit beams at debug level one.
    #[test]
    fn debug_axes_draw_the_three_signed_axes() {
        let (mut game, mut eng) = improved_hostage();
        eng.cvar_set_float(CvarRef::Name("hostage_debug"), 1.0);

        act(&mut game, &mut eng, |it| {
            it.draw_axes([1.0, 2.0, 3.0], [4, 5, 6])
        });

        let beam = |from, to| {
            let mut body = vec![0]; // TE_BEAMPOINTS
            for point in [from, to] {
                for axis in point {
                    body.extend(crate::decal::coord(axis));
                }
            }
            body.extend(0_u16.to_le_bytes());
            body.extend([0, 0, 2, 10, 0, 4, 5, 6, 255, 0]);
            (MsgDest::Pvs(from), SVC_TEMPENTITY, body)
        };
        assert_eq!(
            eng.sent,
            vec![
                beam([-9.0, 2.0, 3.0], [11.0, 2.0, 3.0]),
                beam([1.0, -8.0, 3.0], [1.0, 12.0, 3.0]),
                beam([1.0, 2.0, 13.0], [1.0, 2.0, -7.0]),
            ]
        );
    }

    /// OnReset leaves traversal state intact, and MoveTo records the first known-good position.
    #[test]
    fn reset_keeps_air_traversal_and_move_to_records_its_start() {
        let (mut game, mut eng) = improved_hostage();
        act(&mut game, &mut eng, |it| {
            it.it.has_jumped_into_air = true;
            it.on_reset();
            assert!(
                it.it.has_jumped_into_air,
                "a reset keeps the airborne traversal flag"
            );

            it.it.has_known_good_pos = false;
            it.move_to([100.0, 0.0, 0.0]);
            assert!(it.it.has_known_good_pos);
            assert_eq!(it.it.known_good_pos, [0.0; 3]);
        });
    }

    /// OnReset keeps the state that has an independent lifetime: a current conversation,
    /// nearby/ignore-terrorist fear, a delayed line, and recent injury/noise.
    #[test]
    fn reset_keeps_talking_fear_and_recent_event_state() {
        let (mut game, mut eng) = improved_hostage();
        eng.set_time(10.0);
        act(&mut game, &mut eng, |it| {
            it.it.talking_timer.start(it.now, 1.0);
            it.it.nearby_terrorist_timer.start(it.now, 2.0);
            it.it.ignore_terrorist_timer.start(it.now, 3.0);
            it.it.delayed_chatter_timer.start(it.now, 4.0);
            it.it.delayed_chatter_type = Chatter::Retreat;
            it.it.delayed_chatter_must_speak = true;
            it.it.scare_intensity = Scare::Terrified;
            it.it.last_injury = Some(7.0);
            it.it.last_noise = Some(8.0);

            it.on_reset();

            assert!(!it.it.talking_timer.is_elapsed(10.5));
            assert!(!it.it.nearby_terrorist_timer.is_elapsed(11.5));
            assert!(!it.it.ignore_terrorist_timer.is_elapsed(12.5));
            assert!(!it.it.delayed_chatter_timer.is_elapsed(13.5));
            assert_eq!(it.it.delayed_chatter_type, Chatter::Retreat);
            assert!(it.it.delayed_chatter_must_speak);
            assert_eq!(it.it.scare_intensity, Scare::Terrified);
            assert_eq!(it.it.last_injury, Some(7.0));
            assert_eq!(it.it.last_noise, Some(8.0));
            assert!(
                !it.it.is_delayed_chatter_pending,
                "the pending bit is reset"
            );
        });
    }

    /// Jump resets its animation and marks the jump performance.
    #[test]
    fn jump_sets_the_visible_jump_performance_and_uses_squared_speed() {
        let (mut game, mut eng) = improved_hostage();
        eng.ent_mut(HOSTAGE).expect("the hostage").velocity = [0.6, 0.6, 0.0];

        act(&mut game, &mut eng, |it| {
            assert!(it.jump());
            assert_eq!(it.it.animate.performance, Performance::Jump);
        });
        assert_eq!(
            eng.ent(HOSTAGE).unwrap().origin[2],
            2.0,
            "the low squared speed gets Jump's fudge"
        );
    }

    /// The fast look-ahead accepts a floor whose normal is exactly upright. A floor at the feet
    /// does not start a jump.
    #[test]
    fn fast_look_ahead_accepts_an_upright_floor() {
        let (mut game, mut eng) = improved_hostage();
        let area = area(&mut game, 0);
        eng.trace_once.push(crate::double::TraceBlock {
            normal: [0.0, 0.0, 1.0],
            ..Default::default()
        });

        act(&mut game, &mut eng, |it| {
            it.it.last_known_area = Some(area);
            assert_eq!(it.jumps_at([1.0, 0.0, 0.0], 80.0, true), Some(false));
        });
    }

    /// MoveTowards only probes for jumps while standing on the ground and uncrouched, then adds a
    /// walking acceleration.
    #[test]
    fn move_towards_gates_jump_probes_and_adds_walking_acceleration() {
        let (mut game, mut eng) = improved_hostage();
        eng.set_time(1.0);
        eng.ent_mut(HOSTAGE).expect("the hostage").flags &= !FL_ONGROUND;
        eng.trace_lines.clear();

        act(&mut game, &mut eng, |it| {
            it.it.clear_path_timer.start(it.now, 1.0);
            it.it.move_type = MoveType::Walking;
            it.move_towards([100.0, 0.0, 0.0], 0.1);
            assert_eq!(it.it.vel, [40.0, 0.0]);
            assert!(
                it.it.jump_timer.is_elapsed(it.now),
                "an airborne hostage does not jump"
            );
        });

        let (mut game, mut eng) = improved_hostage();
        eng.set_time(1.0);
        eng.trace_lines.clear();
        act(&mut game, &mut eng, |it| {
            it.it.clear_path_timer.start(it.now, 1.0);
            it.it.is_crouching = true;
            it.move_towards([100.0, 0.0, 0.0], 0.1);
        });
        assert!(
            eng.trace_lines.is_empty(),
            "a crouching hostage does not make the jump look-ahead traces"
        );
    }

    /// MoveTowards makes the far probe only while running, the close and edge probes only after the
    /// earlier probe did not jump, and none at all in a NAV_NO_JUMP area.
    #[test]
    fn move_towards_keeps_its_look_ahead_order_and_no_jump_gate() {
        let run = |attributes, move_type| {
            let (mut game, mut eng) = improved_hostage();
            let area = area(&mut game, attributes);
            eng.set_time(1.0);
            eng.trace_lines.clear();
            act(&mut game, &mut eng, |it| {
                it.it.clear_path_timer.start(it.now, 1.0);
                it.it.last_known_area = Some(area);
                it.it.move_type = move_type;
                it.move_towards([100.0, 0.0, 0.0], 0.1);
            });
            eng.trace_lines.len()
        };

        assert_eq!(
            run(0, MoveType::Walking),
            2,
            "walking skips the 80-unit probe"
        );
        assert_eq!(
            run(0, MoveType::Running),
            3,
            "running checks 80, 30, then 10 units"
        );
        assert_eq!(
            run(ATTR_NO_JUMP, MoveType::Running),
            0,
            "NAV_NO_JUMP skips all probes"
        );

        let (mut game, mut eng) = improved_hostage();
        eng.set_time(1.0);
        eng.trace_lines.clear();
        act(&mut game, &mut eng, |it| {
            it.it.clear_path_timer.start(it.now, 1.0);
            it.it.jump_timer.start(it.now, 3.0);
            it.move_towards([100.0, 0.0, 0.0], 0.1);
        });
        assert!(
            eng.trace_lines.is_empty(),
            "an existing jump skips all new jump probes"
        );
    }

    /// FaceTowards turns at the full rate toward a target behind us, leaves a nearly forward target
    /// alone, and turns 300 degrees a second.
    #[test]
    fn face_towards_uses_the_cxx_dot_product_and_turn_boundaries() {
        let (mut game, mut eng) = improved_hostage();
        act(&mut game, &mut eng, |it| {
            assert!(!it.face_towards([-100.0, 0.0, 0.0], 0.1));
            assert_eq!(
                it.it.move_angle, -30.0,
                "the behind case chooses the table's negative side"
            );

            it.it.move_angle = 0.0;
            assert!(it.face_towards([100.0, 2.0, 0.0], 0.1));
            assert_eq!(
                it.it.move_angle, 0.0,
                "a side error below 0.05 already faces the goal"
            );

            assert!(!it.face_towards([0.0, 100.0, 0.0], 0.1));
            assert_eq!(
                it.it.move_angle, 30.0,
                "the side dot turns by delta times 300"
            );
        });
        assert_eq!(eng.ent(HOSTAGE).unwrap().angles[1], 30.0);
    }

    /// Nearby-hostage checks exclude ourselves and dead hostages, while CheckAhead uses the center,
    /// 60-unit range, and 0.95 forward tolerance.
    #[test]
    fn nearby_hostages_and_ahead_friend_use_the_living_other_hostage() {
        let (mut game, mut eng) = improved_hostage();
        let other = super::super::tests::HOSTAGE_2;
        game.state.hostages.get_mut(&other).unwrap().improv = Some(Box::default());
        let v = eng.ent_mut(other).expect("the other hostage");
        v.origin = [60.0, 0.0, 0.0];
        v.absmin = [50.0, -10.0, 0.0];
        v.absmax = [70.0, 10.0, 72.0];

        act(&mut game, &mut eng, |it| {
            assert!(it.is_hostage_near(60.0, |_| true));
            assert!(
                it.is_friend_in_the_way(),
                "a hostage exactly 60 units ahead blocks us"
            );
        });

        let v = eng.ent_mut(other).expect("the other hostage");
        v.origin = [0.0, 60.0, 0.0];
        v.absmin = [-10.0, 50.0, 0.0];
        v.absmax = [10.0, 70.0, 72.0];
        act(&mut game, &mut eng, |it| {
            assert!(!it.is_friend_in_the_way(), "a hostage at our side");
            it.it.move_angle = 90.0;
            assert!(it.is_friend_in_the_way(), "the same one when we turn to it");
        });

        eng.ent_mut(other).expect("the other hostage").deadflag = DEAD_DEAD;
        act(&mut game, &mut eng, |it| {
            assert!(!it.is_hostage_near(100.0, |_| true));
            assert!(!it.is_friend_in_the_way(), "a dead hostage blocks nobody");
        });
    }

    /// IsPlayerLookingAtMe uses both components of the two-dimensional dot product, and
    /// UpdateVision retains a living visible player.
    #[test]
    fn looking_and_vision_keep_a_living_diagonal_player() {
        let (mut game, mut eng) = improved_hostage();
        let ct = super::super::tests::CT;
        let player = eng.ent_mut(ct).expect("the CT");
        player.origin = [100.0, 100.0, 36.0];
        player.v_angle = [0.0, 225.0, 0.0];
        player.health = 100.0;
        player.deadflag = DEAD_NO;
        game.players.get_mut(&ct).unwrap().netname = "Ann".to_string();

        act(&mut game, &mut eng, |it| {
            assert!(it.is_player_looking_at_me(ct, 0.8));
            it.update_vision();
            assert_eq!(it.it.visible_players, vec![ct]);
        });
    }

    /// UpdateVision treats a valid player without a team as the non-terrorist side, rather than
    /// dropping it from vision.
    #[test]
    fn vision_keeps_a_named_living_player_without_a_team() {
        let (mut game, mut eng) = improved_hostage();
        let player = super::super::tests::CT;
        game.players.get_mut(&player).unwrap().team = None;
        game.players.get_mut(&player).unwrap().netname = "waiting".to_string();
        eng.ent_mut(player).unwrap().deadflag = DEAD_NO;
        eng.ent_mut(player).unwrap().health = 100.0;

        act(&mut game, &mut eng, |it| {
            it.update_vision();
            assert_eq!(it.it.visible_players, vec![player]);
            assert_eq!(it.it.last_saw_ct, Some(it.now));
        });
    }

    /// Visibility traces skip both monsters and glass, rather than retaining only their empty
    /// bitwise intersection.
    #[test]
    fn visibility_trace_combines_the_monster_and_glass_flags() {
        let (mut game, mut eng) = improved_hostage();
        eng.trace_flags.clear();

        act(&mut game, &mut eng, |it| {
            assert!(it.is_visible([10.0, 0.0, 0.0]))
        });

        assert_eq!(eng.trace_flags, vec![IGNORE_MONSTERS | IGNORE_GLASS]);
    }

    /// GetClosestVisiblePlayer compares all three squared components before it keeps the closest
    /// player.
    #[test]
    fn closest_visible_player_squares_each_axis() {
        let (mut game, mut eng) = improved_hostage();
        for ent in [super::super::tests::CT, super::super::tests::T] {
            game.players.get_mut(&ent).unwrap().team = Some(Team::Terrorist);
        }
        let pairs = [
            ([1.0, 10.0, 37.0], [-10.0, 2.0, 38.0]),
            ([10.0, 1.0, 37.0], [2.0, -10.0, 38.0]),
            ([10.0, 1.0, 37.0], [2.0, 2.0, 26.0]),
        ];
        for (near, far) in pairs {
            eng.ent_mut(super::super::tests::CT).unwrap().origin = near;
            eng.ent_mut(super::super::tests::T).unwrap().origin = far;
            act(&mut game, &mut eng, |it| {
                it.it.visible_players = vec![super::super::tests::CT, super::super::tests::T];
                assert_eq!(
                    it.closest_visible_player(Team::Terrorist),
                    Some(super::super::tests::CT)
                );
            });
        }
    }

    /// CHostage::IsAtHome includes the exact twenty-unit boundary.
    #[test]
    fn at_home_includes_the_twenty_unit_edge() {
        let (mut game, mut eng) = improved_hostage();
        let start = game.state.hostages[&HOSTAGE].start_origin;
        eng.set_origin(HOSTAGE, [start[0] + 20.0, start[1], start[2]]);

        act(&mut game, &mut eng, |it| assert!(it.is_at_home()));
    }

    /// Movement chooses its activity after changing performance. An expired fear timer must
    /// therefore select the calm run even when the old cower performance is Afraid.
    #[test]
    fn expired_fear_does_not_keep_the_scared_run_animation() {
        let (mut game, mut eng) = improved_hostage();
        eng.studio.insert(
            "models/hostageA.mdl".to_string(),
            super::super::tests::activity_model(&[
                crate::player::anim::ACT_RUN,
                super::super::animate::ACT_RUN_SCARED,
            ]),
        );
        let model = eng.precache_model("models/hostageA.mdl") as u16;
        eng.ent_mut(HOSTAGE).unwrap().modelindex = model;

        act(&mut game, &mut eng, |it| {
            it.it.animate.performance = Performance::Afraid;
            it.it.actual_vel = [20.0, 0.0];
            it.update_animation();
        });

        assert_eq!(
            eng.ent(HOSTAGE).unwrap().sequence,
            0,
            "the first model activity is the calm ACT_RUN"
        );
    }

    /// The improved hostage alone on an empty floor: everybody else is far away.
    fn alone() -> (Game, Double) {
        use super::super::tests::{CT, HOSTAGE_2, T};
        let (game, mut eng) = improved_hostage();
        for ent in [CT, T, HOSTAGE_2] {
            eng.set_origin(ent, [5000.0, 0.0, 0.0]);
        }
        eng.ent_mut(HOSTAGE).expect("the hostage").angles = [0.0; 3];
        (game, eng)
    }

    #[track_caller]
    fn assert_near(value: [f32; 2], expected: [f32; 2], why: &str) {
        let is_near = (0..2).all(|i| (value[i] - expected[i]).abs() < 1e-3);
        assert!(is_near, "{why}: {value:?} and not {expected:?}");
    }

    /// Friction takes three times the velocity a second, and then the speed stops at 285.
    #[test]
    fn upkeep_dampens_the_velocity_and_caps_the_speed() {
        for (vel, expected) in [
            ([30.0, 40.0], [21.0, 28.0]),
            ([300.0, 400.0], [171.0, 228.0]),
            ([0.0, 0.0], [0.0, 0.0]),
        ] {
            let (mut game, mut eng) = alone();
            act(&mut game, &mut eng, |it| {
                it.it.vel = vel;
                it.on_upkeep(0.1);
                assert_near(it.it.vel, expected, "a tenth of a second of friction");
            });
        }
    }

    /// A hostage that stands at its goal turns its body to what it looks at beyond 45 degrees,
    /// unless it has something to face.
    #[test]
    fn a_standing_hostage_turns_its_body_beyond_45_degrees() {
        let ahead = [100.0, 0.0, 0.0];
        for (view, move_goal, face_goal, turned, why) in [
            ([0.0, 100.0], [0.0; 3], None, 30.0, "90 degrees"),
            ([0.0, -100.0], [0.0; 3], None, -30.0, "the other side"),
            ([100.0, 100.0], [0.0; 3], None, 0.0, "exactly 45 degrees"),
            ([100.0, 50.0], [0.0; 3], None, 0.0, "a small angle"),
            ([0.0, 100.0], ahead, None, 0.0, "not at the goal"),
            (
                [0.0, 100.0],
                [0.0; 3],
                Some(ahead),
                0.0,
                "something to face",
            ),
        ] {
            let (mut game, mut eng) = alone();
            act(&mut game, &mut eng, |it| {
                it.it.move_goal = move_goal;
                it.it.face_goal = face_goal;
                it.it.view_goal = Some([view[0], view[1], it.eyes()[2]]);
                it.on_upkeep(0.1);
                let angle = it.it.move_angle;
                assert!((angle - turned).abs() < 0.1, "{why}: {angle}");
            });
        }
    }

    /// The head turns to the left for a point exactly behind: 180 degrees do not wrap.
    #[test]
    fn the_head_does_not_wrap_at_180_degrees() {
        let (mut game, mut eng) = alone();
        // one controller, index 0, type STUDIO_ZR, from -60 to 60 degrees
        let mut bytes = vec![0_u8; 244];
        let controller = [0, 0x20, (-60.0_f32).to_bits(), 60.0_f32.to_bits(), 0, 0];
        for (at, value) in [(0, 0x5453_4449), (4, 10), (148, 1), (152, 244)] {
            bytes[at..at + 4].copy_from_slice(&u32::to_le_bytes(value));
        }
        bytes.extend(controller.into_iter().flat_map(u32::to_le_bytes));
        let model = gs_studio::Model::parse(&bytes).expect("a model with a head");
        eng.studio.insert(
            "models/scientist.mdl".to_string(),
            std::sync::Arc::new(model),
        );
        let index = eng.precache_model("models/scientist.mdl") as u16;
        eng.ent_mut(HOSTAGE).expect("the hostage").modelindex = index;

        act(&mut game, &mut eng, |it| {
            it.it.view_goal = Some([-100.0, 0.0, it.eyes()[2]]);
            it.on_upkeep(0.1);
        });

        assert_eq!(eng.ent(HOSTAGE).expect("the hostage").controller[0], 255);
    }

    /// Who is closer than 50 units pushes by what is missing, and a tenth of our own speed is the
    /// drag.
    #[test]
    fn personal_space_pushes_by_the_missing_distance_and_drags() {
        for (other, actual_vel, expected) in [
            ([18.0, 24.0, 36.0], [6.0, 8.0], [-12.6, -16.8]),
            ([18.0, 24.0, 36.0], [0.0, 0.0], [-12.0, -16.0]),
            ([30.0, 40.0, 36.0], [6.0, 8.0], [0.0, 0.0]),
        ] {
            let (mut game, mut eng) = alone();
            eng.set_origin(super::super::tests::HOSTAGE_2, other);
            act(&mut game, &mut eng, |it| {
                it.it.actual_vel = actual_vel;
                it.keep_personal_space();
                assert_near(it.it.vel, expected, "a push");
            });
        }
    }

    /// A CT who looks at a hostage without a leader may come close to use it. Everybody else
    /// pushes, but for the dead.
    #[test]
    fn personal_space_lets_a_ct_come_to_use_the_hostage() {
        use super::super::tests::CT;
        const CT_TEAM: Team = Team::CounterTerrorist;
        // (team, looks at us, we follow, deadflag, health, pushes)
        for (team, looks, follows, deadflag, health, pushes) in [
            (CT_TEAM, true, false, DEAD_NO, 100.0, false),
            (CT_TEAM, false, false, DEAD_NO, 100.0, true),
            (CT_TEAM, true, true, DEAD_NO, 100.0, true),
            (Team::Terrorist, true, false, DEAD_NO, 100.0, true),
            (CT_TEAM, false, false, DEAD_DEAD, 100.0, false),
            (CT_TEAM, false, false, DEAD_NO, 0.0, false),
        ] {
            let (mut game, mut eng) = alone();
            let player = game.players.get_mut(&CT).expect("the CT");
            player.team = Some(team);
            player.netname = "Ann".to_string();
            eng.set_origin(CT, [30.0, 0.0, 36.0]);
            let v = eng.ent_mut(CT).expect("the CT");
            v.v_angle = [0.0, if looks { 180.0 } else { 0.0 }, 0.0];
            (v.deadflag, v.health) = (deadflag, health);
            act(&mut game, &mut eng, |it| {
                if follows {
                    it.follow(CT);
                }
                it.it.vel = [0.0; 2];
                it.it.actual_vel = [0.0; 2];
                it.keep_personal_space();
                let expected = if pushes { [-20.0, 0.0] } else { [0.0; 2] };
                let why = format!("{team:?} {looks} {follows} {deadflag} {health}");
                assert_near(it.it.vel, expected, &why);
            });
        }
    }

    /// `hostage_stop` and death end the think before anything in it.
    #[test]
    fn a_stopped_or_dead_hostage_does_not_think() {
        for (stop, deadflag, thinks) in [
            (0.0, DEAD_NO, true),
            (1.0, DEAD_NO, false),
            (0.0, DEAD_DEAD, false),
        ] {
            let (mut game, mut eng) = alone();
            eng.cvar_set_float(CvarRef::Name("hostage_stop"), stop);
            eng.ent_mut(HOSTAGE).expect("the hostage").deadflag = deadflag;
            act(&mut game, &mut eng, |it| {
                it.on_update();
                let has_blinked = !it.it.blink_timer.is_elapsed(it.now);
                assert_eq!(has_blinked, thinks, "stop {stop}, deadflag {deadflag}");
            });
        }
    }

    /// A calm hostage uses the long blink/count range, while both a scared one and a hostage in the
    /// Afraid performance use the short range.
    #[test]
    fn blink_uses_the_cxx_calm_and_afraid_conditions() {
        let blink = |scared, performance| {
            let (mut game, mut eng) = improved_hostage();
            eng.set_time(10.0);
            let mut result = (0, false);
            act(&mut game, &mut eng, |it| {
                if scared {
                    it.it.scared_timer.start(it.now, 1.0);
                }
                it.it.animate.performance = performance;
                it.on_update();
                result = (
                    it.it.blink_counter,
                    it.it.blink_timer.is_elapsed(it.now + 2.1),
                );
            });
            result
        };
        let (count, elapsed) = blink(false, Performance::Afraid);
        assert!(
            (0..=1).contains(&count),
            "Afraid gets the short count range"
        );
        assert!(elapsed, "Afraid gets the short blink range");
    }

    /// The speed picks the walk or the run, and a move against the view is a walk backwards at any
    /// speed.
    #[test]
    fn the_movement_picks_the_walk_or_the_run() {
        for (actual_vel, performance) in [
            ([20.0, 0.0], Performance::Run),
            ([10.0, 0.0], Performance::Walk),
            ([-20.0, 0.0], Performance::Walk),
        ] {
            let (mut game, mut eng) = alone();
            act(&mut game, &mut eng, |it| {
                it.it.actual_vel = actual_vel;
                it.update_animation();
                assert_eq!(it.it.animate.performance, performance, "{actual_vel:?}");
            });
        }
    }

    /// MoveTowards skips its gap probes in a NAV_NO_JUMP area.
    #[test]
    fn no_jump_area_leaves_the_hostage_on_the_floor() {
        let (mut game, mut eng) = improved_hostage();
        let area = area(&mut game, ATTR_NO_JUMP);
        game.state
            .hostages
            .get_mut(&HOSTAGE)
            .unwrap()
            .improv
            .as_mut()
            .unwrap()
            .last_known_area = Some(area);
        eng.set_time(1.0);

        act(&mut game, &mut eng, |it| {
            it.move_towards([100.0, 0.0, 0.0], 0.1)
        });

        let improv = game.state.hostages[&HOSTAGE].improv.as_ref().unwrap();
        assert!(improv.jump_timer.is_elapsed(eng.time()));
        assert_eq!(eng.ent(HOSTAGE).unwrap().origin[2], 0.0);
    }

    /// The empty test world puts the ground far below the look-ahead probe, so a live hostage jumps
    /// the gap.
    #[test]
    fn a_gap_ahead_makes_the_hostage_jump() {
        let (mut game, mut eng) = improved_hostage();
        eng.set_time(1.0);

        act(&mut game, &mut eng, |it| {
            it.move_towards([100.0, 0.0, 0.0], 0.1)
        });

        let improv = game.state.hostages[&HOSTAGE].improv.as_ref().unwrap();
        assert!(!improv.jump_timer.is_elapsed(eng.time()));
        assert_eq!(eng.ent(HOSTAGE).unwrap().origin[2], 2.0, "Jump's fudge");
    }

    /// Following a path without moving fills the follower's velocity samples. After the stuck grace
    /// period Wiggle makes the live hostage jump.
    #[test]
    fn a_stuck_hostage_wiggles_then_jumps() {
        let (mut game, mut eng) = improved_hostage();
        let area = area(&mut game, 0);
        let improv = game
            .state
            .hostages
            .get_mut(&HOSTAGE)
            .unwrap()
            .improv
            .as_mut()
            .unwrap();
        improv.last_known_area = Some(area);
        improv.move_goal = [100.0, 0.0, 0.0];
        improv.move_type = MoveType::Walking;

        for tick in 1..=15 {
            eng.set_time(tick as f32 / 10.0);
            act(&mut game, &mut eng, |it| it.on_upkeep(0.1));
        }

        let improv = game.state.hostages[&HOSTAGE].improv.as_ref().unwrap();
        assert!(
            !improv.jump_timer.is_elapsed(eng.time()),
            "Wiggle started a jump"
        );
        assert_eq!(
            eng.ent(HOSTAGE).unwrap().velocity[2],
            300.0,
            "the next upkeep launches it"
        );
    }

    /// The follower lowers the real entity's hull in a crouch area, and MoveTowards then leaves its
    /// jump velocity alone.
    #[test]
    fn crouching_lowers_the_hull_and_blocks_jump_velocity() {
        let (mut game, mut eng) = improved_hostage();
        let area = area(&mut game, ATTR_CROUCH);
        let improv = game
            .state
            .hostages
            .get_mut(&HOSTAGE)
            .unwrap()
            .improv
            .as_mut()
            .unwrap();
        improv.last_known_area = Some(area);
        improv.move_goal = [100.0, 0.0, 0.0];
        eng.set_time(1.0);

        act(&mut game, &mut eng, |it| it.on_upkeep(0.1));

        let improv = game.state.hostages[&HOSTAGE].improv.as_ref().unwrap();
        let hostage = eng.ent(HOSTAGE).unwrap();
        assert!(improv.is_crouching);
        assert_eq!(hostage.maxs, [10.0, 10.0, 30.0]);
        assert!(improv.jump_timer.is_elapsed(eng.time()));
        assert_eq!(hostage.velocity[2], 0.0);
    }

    /// A re-entrant callback may remove its hostage. The rest of the move must not panic, and no
    /// improv comes back.
    #[test]
    fn a_removed_hostage_stays_removed_after_the_active_callback() {
        let (mut game, mut eng) = improved_hostage();

        act(&mut game, &mut eng, |it| {
            it.with_active_improv(|state, _, _| state.forget(HOSTAGE));
            it.track_path([100.0, 0.0, 0.0], 0.1);
        });

        assert!(
            !game.state.hostages.contains_key(&HOSTAGE),
            "the removed hostage gets no improv back"
        );
    }

    #[test]
    fn movement_boundaries_keep_the_runner_state_and_force() {
        let (mut game, mut eng) = improved_hostage();
        eng.ent_mut(super::super::tests::HOSTAGE_2)
            .expect("the second hostage")
            .origin = [25.0, 0.0, 0.0];

        act(&mut game, &mut eng, |it| {
            it.it.actual_vel = [6.0, 8.0];
            assert!(!it.is_moving(), "a speed of exactly ten stands still");
            assert!(
                !it.discontinuity_jump(STEP_HEIGHT, false),
                "a step-height rise is not a jump"
            );

            it.it.vel = [1.0, 2.0];
            it.apply_force([3.0, 4.0]);
            assert_eq!(it.it.vel, [4.0, 6.0], "forces add to the saved velocity");

            it.it.has_known_good_pos = false;
            it.it.has_prior_known_good_pos = false;
            it.set_known_good_position([20.0, 0.0, 0.0]);
            assert!(it.it.has_known_good_pos);
            assert!(
                !it.it.has_prior_known_good_pos,
                "the first good position has no prior position"
            );

            it.it.vel = [0.0; 2];
            it.keep_personal_space();
            assert!(
                it.it.vel[0] < 0.0,
                "the nearby second hostage pushes this one back"
            );
        });
    }

    #[test]
    fn closest_visible_player_uses_squared_distance() {
        let (mut game, mut eng) = improved_hostage();
        for ent in [super::super::tests::CT, super::super::tests::T] {
            game.players.get_mut(&ent).expect("a player").team = Some(Team::Terrorist);
        }
        eng.ent_mut(super::super::tests::CT)
            .expect("the far player")
            .origin = [-100.0, 0.0, 0.0];
        eng.ent_mut(super::super::tests::T)
            .expect("the near player")
            .origin = [10.0, 0.0, 0.0];

        act(&mut game, &mut eng, |it| {
            it.it.visible_players = vec![super::super::tests::CT, super::super::tests::T];
            assert_eq!(
                it.closest_visible_player(Team::Terrorist),
                Some(super::super::tests::T)
            );
        });
    }

    /// GetClosestVisiblePlayer starts at `1e8f`, so a player at 10000 units (whose squared range is
    /// exactly that value) is outside its strict comparison.
    #[test]
    fn closest_visible_player_keeps_the_ten_thousand_unit_limit() {
        let (mut game, mut eng) = improved_hostage();
        game.players.get_mut(&super::super::tests::CT).unwrap().team = Some(Team::Terrorist);
        eng.ent_mut(super::super::tests::CT).unwrap().origin = [10000.0, 0.0, 36.0];

        act(&mut game, &mut eng, |it| {
            it.it.visible_players = vec![super::super::tests::CT];
            assert_eq!(it.closest_visible_player(Team::Terrorist), None);
            assert_eq!(it.closest_visible_any_player(), None);
            it.it.visible_players = vec![super::super::tests::T];
            assert_eq!(
                it.closest_visible_any_player(),
                Some(super::super::tests::T),
                "no team takes every player in range"
            );
        });
    }

    /// `m_lastNoiseTimer.Start` runs for the audible flashbang too.
    #[test]
    fn a_flashbang_is_a_noise_only_near_its_thrower() {
        for (thrower, heard) in [(399.0, Some(5.0)), (400.0, None)] {
            let (mut game, mut eng) = improved_hostage();
            eng.set_time(5.0);
            act(&mut game, &mut eng, |it| {
                it.on_flashbang(Some([thrower, 0.0, 0.0]), [2000.0, 0.0, 0.0]);
                assert_eq!(it.it.last_noise, heard);
                assert_eq!(it.it.scared_timer.has_started(), heard.is_some());
            });
        }
    }
}
