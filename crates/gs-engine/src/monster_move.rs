//! The monster movement: the steps of a box that walks, swims or flies. The Counter-Strike game
//! code asks for none of them; an add-on's scripts do.

use gs_bsp::mathlib::vector_normalize;
use gs_bsp::x87::F80;
use gs_bsp::Bsp;

use crate::cvars::Cvars;
use crate::edict::EdictTable;
use crate::random::EngineRandom;
use crate::world::{
    self, LinkEngine, ModelRef, TraceVars, WorldTrace, MOVE_NOMONSTERS, MOVE_NORMAL,
};

const FL_FLY: u32 = 1 << 0;
const FL_SWIM: u32 = 1 << 1;
const FL_ONGROUND: u32 = 1 << 9;
const FL_PARTIALGROUND: u32 = 1 << 10;
const FL_MONSTERCLIP: u32 = 1 << 23;
const CONTENTS_EMPTY: i32 = -1;
const CONTENTS_SOLID: i32 = -2;

/// What SV_CheckBottom reads of the server.
pub(crate) trait Ground {
    fn table(&self) -> &EdictTable;
    /// `sv_stepsize`.
    fn stepsize(&self) -> f32;
    /// SV_Move with `ent` left out.
    // The arguments are SV_Move's.
    #[allow(clippy::too_many_arguments)]
    fn sv_move(
        &mut self,
        ent: usize,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        typ: i32,
        monster_clip: bool,
    ) -> WorldTrace;
    /// `g_groupmask = ent->v.groupinfo` and then SV_PointContents, as each probe does.
    fn point_contents(&mut self, ent: usize, p: [f32; 3]) -> i32;
}

/// false when any part of the bottom of `ent` is off an edge that is not a step.
pub(crate) fn check_bottom<G: Ground>(g: &mut G, ent: usize) -> bool {
    let v = &g.table().edicts[ent].v;
    let clip = v.flags & FL_MONSTERCLIP != 0;
    let mins: [f32; 3] = std::array::from_fn(|i| v.origin[i] + v.mins[i]);
    let maxs: [f32; 3] = std::array::from_fn(|i| v.origin[i] + v.maxs[i]);
    // `mins[2] - 1` without a rounding of `mins[2]` first.
    let floor = (f64::from(v.origin[2]) + f64::from(v.mins[2]) - 1.0) as f32;
    let stepsize = f64::from(g.stepsize());

    // If every point under the corners is solid world, the checks below are not needed.
    let corners = [
        [mins[0], mins[1]],
        [mins[0], maxs[1]],
        [maxs[0], mins[1]],
        [maxs[0], maxs[1]],
    ];
    if corners
        .iter()
        .all(|&[x, y]| g.point_contents(ent, [x, y, floor]) == CONTENTS_SOLID)
    {
        return true;
    }

    // The midpoint must be within two steps of the bottom.
    let top = f64::from(mins[2]) + stepsize;
    let (top, bottom) = (top as f32, (top - 2.0 * stepsize) as f32);
    let drop = |g: &mut G, x: f32, y: f32| {
        let (start, stop) = ([x, y, top], [x, y, bottom]);
        g.sv_move(ent, start, [0.0; 3], [0.0; 3], stop, MOVE_NOMONSTERS, clip)
    };
    let mid = [(mins[0] + maxs[0]) * 0.5, (mins[1] + maxs[1]) * 0.5];
    let trace = drop(g, mid[0], mid[1]);
    if trace.fraction == 1.0 {
        return false;
    }
    let mid_z = f64::from(trace.end_pos[2]);

    // The corners must be within a step of the midpoint.
    corners.iter().all(|&[x, y]| {
        let trace = drop(g, x, y);
        trace.fraction != 1.0 && mid_z - f64::from(trace.end_pos[2]) <= stepsize
    })
}

/// The server as the movement of a monster sees it, for one call. The triggers that a link
/// touches go to `touched` as (trigger, entity), for the caller to run the game's Touch.
pub(crate) struct MoveEnv<'a> {
    pub bsp: &'a Bsp,
    pub models: &'a [ModelRef],
    pub edicts: &'a mut EdictTable,
    pub cvars: &'a mut Cvars,
    pub random: &'a mut EngineRandom,
    pub group_op: i32,
    /// `g_groupmask`, which the probes of the ground replace.
    pub group_mask: &'a mut i32,
    /// `gGlobalVariables.trace_ent`.
    pub trace_ent: &'a mut u16,
    /// `pev->enemy` of the mover, which a flyer or swimmer rises and sinks towards.
    /// `EntVars` has no such field, so the engine's callers have None: nothing in the
    /// port can set the enemy of a monster.
    pub enemy: Option<u16>,
    pub touched: &'a mut Vec<(u16, u16)>,
}

impl Ground for MoveEnv<'_> {
    fn table(&self) -> &EdictTable {
        self.edicts
    }

    fn stepsize(&self) -> f32 {
        self.cvars
            .float(gs_hooks::surface::CvarRef::Name("sv_stepsize"))
    }

    fn sv_move(
        &mut self,
        ent: usize,
        start: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
        end: [f32; 3],
        typ: i32,
        monster_clip: bool,
    ) -> WorldTrace {
        let trace = world::sv_move_box_with_vars(
            self.bsp,
            self.models,
            self.edicts,
            self.vars(),
            start,
            mins,
            maxs,
            end,
            typ,
            ent,
            monster_clip,
        );
        self.cvars.trace_notices();
        // See `SignonApi::keep_trace_ent`.
        let hit = trace.ent.unwrap_or(0);
        if trace.fraction != 0.0 || hit != 0 {
            *self.trace_ent = hit;
        }
        trace
    }

    fn point_contents(&mut self, ent: usize, p: [f32; 3]) -> i32 {
        *self.group_mask = self.edicts.edicts[ent].v.groupinfo;
        world::point_contents_with_vars(Some(self.bsp), self.models, self.edicts, self.vars(), p)
    }
}

impl LinkEngine for MoveEnv<'_> {
    fn edicts(&mut self) -> &mut EdictTable {
        self.edicts
    }

    fn edicts_and_models(&mut self) -> (&mut EdictTable, &[ModelRef]) {
        (self.edicts, self.models)
    }

    fn edicts_and_cvars(&mut self) -> (&mut EdictTable, &mut Cvars) {
        (self.edicts, self.cvars)
    }

    fn trace_vars(&self) -> TraceVars {
        self.vars()
    }

    fn touch(&mut self, touched: u16, other: u16) {
        self.touched.push((touched, other));
    }
}

/// The float nearest to `yaw` turns of a circle of 360, as SV_StepDirection stores it.
fn radians(yaw: f32) -> f32 {
    (f64::from(yaw) * (std::f64::consts::PI * 2.0) / 360.0) as f32
}

/// `(int)` of a float on the x87: what does not fit is the smallest integer.
fn x87_int(x: f64) -> i32 {
    if x > -2_147_483_649.0 && x < 2_147_483_648.0 {
        x as i32
    } else {
        i32::MIN
    }
}

/// anglemod. The product stays on the x87 stack until it is cut to a whole number, so a multiple of
/// 45 lands where the engine puts it.
fn anglemod(a: f32) -> f32 {
    let steps = F80::from(65536.0 / 360.0_f64) * F80::from(a);
    let whole = i32::try_from(steps.to_i64()).unwrap_or(i32::MIN);
    ((360.0 / 65536.0) * f64::from(whole & 65535)) as f32
}

impl MoveEnv<'_> {
    fn vars(&self) -> TraceVars {
        TraceVars::read(self.group_op, *self.group_mask, self.cvars)
    }

    /// SV_LinkEdict(ent, TRUE).
    fn link(&mut self, ent: usize) {
        let bsp = self.bsp;
        world::link_with_touch(self, ent, bsp);
    }

    fn sv_move_no_ents(&mut self, ent: usize, start: [f32; 3], end: [f32; 3]) -> WorldTrace {
        let v = &self.edicts.edicts[ent].v;
        let (trace, hit) = world::World {
            bsp: self.bsp,
            models: self.models,
            edicts: self.edicts,
            vars: self.vars(),
        }
        .sv_move_no_ents(start, v.mins, v.maxs, end);
        self.cvars.trace_notices();
        if let Some(hit) = hit {
            *self.trace_ent = hit;
        }
        trace
    }

    /// A walking step against the world only.
    fn movetest(&mut self, ent: usize, step: [f32; 3], relink: bool) -> bool {
        self.ground_step(ent, step, relink, false)
    }

    /// One step of `ent` by `step`: a flyer or swimmer straight, anything else up and down
    /// stairs and not off a ledge.
    fn movestep(&mut self, ent: usize, step: [f32; 3], relink: bool) -> bool {
        let flags = self.edicts.edicts[ent].v.flags;
        if flags & (FL_FLY | FL_SWIM) == 0 {
            return self.ground_step(ent, step, relink, true);
        }
        let clip = flags & FL_MONSTERCLIP != 0;
        // One try with a move up or down to the enemy, then one without.
        for attempt in 0..2 {
            let v = &self.edicts.edicts[ent].v;
            let (origin, mins, maxs, enemy) = (v.origin, v.mins, v.maxs, self.enemy);
            let mut new: [f32; 3] = std::array::from_fn(|i| origin[i] + step[i]);
            if let (0, Some(enemy)) = (attempt, enemy) {
                let enemy_z = self.edicts.edicts[usize::from(enemy)].v.origin[2];
                let dz = f64::from(origin[2]) - f64::from(enemy_z);
                // The sum of the height is still on the x87 stack: it is rounded once.
                let sum = f64::from(origin[2]) + f64::from(step[2]);
                if dz > 40.0 {
                    new[2] = (sum - 8.0) as f32;
                } else if dz < 30.0 {
                    new[2] = (sum + 8.0) as f32;
                }
            }
            let trace = self.sv_move(ent, origin, mins, maxs, new, MOVE_NORMAL, clip);
            if trace.fraction == 1.0 {
                *self.group_mask = self.edicts.edicts[ent].v.groupinfo;
                if flags & FL_SWIM != 0 && self.point_contents(ent, trace.end_pos) == CONTENTS_EMPTY
                {
                    // A swimmer would leave the water.
                    return false;
                }
                self.edicts.edicts[ent].v.origin = trace.end_pos;
                if relink {
                    self.link(ent);
                }
                return true;
            }
            if enemy.is_none() {
                break;
            }
        }
        false
    }

    /// The walking half that SV_movetest and SV_movestep share: they differ only in the
    /// trace, `ents` for SV_Move and not for SV_MoveNoEnts.
    fn ground_step(&mut self, ent: usize, step: [f32; 3], relink: bool, ents: bool) -> bool {
        let v = &self.edicts.edicts[ent].v;
        let (old, mins, maxs) = (v.origin, v.mins, v.maxs);
        let clip = v.flags & FL_MONSTERCLIP != 0;
        let stepsize = self.stepsize();
        // Down from a step above the wished position.
        let mut new: [f32; 3] = std::array::from_fn(|i| old[i] + step[i]);
        // The engine keeps the sum of the height on the x87 stack: `end` is taken from it,
        // not from the float that was stored.
        let top = f64::from(old[2]) + f64::from(step[2]) + f64::from(stepsize);
        new[2] = top as f32;
        let mut end = new;
        end[2] = (top - f64::from(stepsize) * 2.0) as f32;
        let trace_down = |env: &mut Self, from: [f32; 3]| {
            if ents {
                env.sv_move(ent, from, mins, maxs, end, MOVE_NORMAL, clip)
            } else {
                env.sv_move_no_ents(ent, from, end)
            }
        };
        let mut trace = trace_down(self, new);
        if trace.all_solid {
            return false;
        }
        if trace.start_solid {
            new[2] -= stepsize;
            trace = trace_down(self, new);
            if trace.all_solid || trace.start_solid {
                return false;
            }
        }
        if trace.fraction == 1.0 {
            // A monster whose ground was pulled away walks off the edge and falls.
            let v = &mut self.edicts.edicts[ent].v;
            if v.flags & FL_PARTIALGROUND == 0 {
                return false;
            }
            v.origin = std::array::from_fn(|i| v.origin[i] + step[i]);
            if relink {
                self.link(ent);
            }
            self.edicts.edicts[ent].v.flags &= !FL_ONGROUND;
            return true;
        }
        self.edicts.edicts[ent].v.origin = trace.end_pos;
        let stands = check_bottom(self, ent);
        let v = &mut self.edicts.edicts[ent].v;
        if stands {
            v.flags &= !FL_PARTIALGROUND;
            v.groundentity = trace.ent;
        } else if v.flags & FL_PARTIALGROUND == 0 {
            v.origin = old;
            return false;
        }
        if relink {
            self.link(ent);
        }
        true
    }

    fn step_direction(&mut self, ent: usize, yaw: f32, dist: f32) -> bool {
        let (sin, cos) = gs_bsp::libm::sincosf(radians(yaw));
        self.fly_direction(ent, [cos * dist, sin * dist, 0.0])
    }

    /// The link, with its touches, comes after the step whether it moved or not.
    fn fly_direction(&mut self, ent: usize, step: [f32; 3]) -> bool {
        let moved = self.movestep(ent, step, false);
        self.link(ent);
        moved
    }

    /// The step failed: tries the directions towards `goal`, then the others.
    fn new_chase_dir(&mut self, ent: usize, goal: [f32; 3], dist: f32) -> bool {
        const NONE: f32 = -1.0;
        let v = &self.edicts.edicts[ent].v;
        let eighths = x87_int(f64::from(v.ideal_yaw) / 45.0);
        let olddir = anglemod((45.0 * f64::from(eighths)) as f32);
        let turnaround = anglemod((f64::from(olddir) - 180.0) as f32);
        let delta = [0, 1].map(|i| f64::from(goal[i]) - f64::from(v.origin[i]));

        let mut x = match delta[0] {
            d if d > 10.0 => 0.0,
            d if d < -10.0 => 180.0,
            _ => NONE,
        };
        let mut y = match delta[1] {
            d if d < -10.0 => 270.0,
            d if d > 10.0 => 90.0,
            _ => NONE,
        };

        // The direct route.
        if x != NONE && y != NONE {
            let direct = match (x == 0.0, y == 90.0) {
                (true, true) => 45.0,
                (true, false) => 315.0,
                (false, true) => 135.0,
                // As the engine has it, not 225.
                (false, false) => 215.0,
            };
            if direct != turnaround && self.step_direction(ent, direct, dist) {
                return true;
            }
        }

        // The draw comes first. The deltas are compared as the floats they are stored as.
        if self.random.random_long(0, 1) != 0 || (delta[1] as f32).abs() > (delta[0] as f32).abs() {
            std::mem::swap(&mut x, &mut y);
        }
        for dir in [x, y] {
            if dir != NONE && dir != turnaround && self.step_direction(ent, dir, dist) {
                return true;
            }
        }
        if olddir != NONE && self.step_direction(ent, olddir, dist) {
            return true;
        }
        let up = self.random.random_long(0, 1) != 0;
        for i in 0..8u8 {
            let dir = 45.0 * f32::from(if up { i } else { 7 - i });
            if dir != turnaround && self.step_direction(ent, dir, dist) {
                return true;
            }
        }
        if turnaround != NONE && self.step_direction(ent, turnaround, dist) {
            return true;
        }

        // Stuck.
        self.edicts.edicts[ent].v.ideal_yaw = olddir;
        // A bridge pulled out from under it may leave no position that stands.
        if !check_bottom(self, ent) {
            self.fix_check_bottom(ent);
        }
        false
    }

    fn fix_check_bottom(&mut self, ent: usize) {
        self.edicts.edicts[ent].v.flags |= FL_PARTIALGROUND;
    }

    /// `mode` 1 is SV_movetest (the world only), 2 moves without a link, any other moves.
    pub(crate) fn walk_move(&mut self, ent: usize, yaw: f32, dist: f32, mode: i32) -> bool {
        if self.edicts.edicts[ent].v.flags & (FL_SWIM | FL_FLY | FL_ONGROUND) == 0 {
            return false;
        }
        let angle = f64::from(yaw) * 2.0 * std::f64::consts::PI / 360.0;
        let (sin, cos) = angle.sin_cos();
        let step = [
            (cos * f64::from(dist)) as f32,
            (sin * f64::from(dist)) as f32,
            0.0,
        ];
        match mode {
            1 => self.movetest(ent, step, true),
            2 => self.movestep(ent, step, false),
            _ => self.movestep(ent, step, true),
        }
    }

    /// One step towards `goal`: along `ideal_yaw` and else another way, or with `strafe`
    /// straight at it. The engine gives no result; here it says whether a step was taken.
    pub(crate) fn move_to_origin(
        &mut self,
        ent: usize,
        goal: [f32; 3],
        dist: f32,
        strafe: bool,
    ) -> bool {
        let v = &self.edicts.edicts[ent].v;
        let (flags, origin, ideal) = (v.flags, v.origin, v.ideal_yaw);
        if flags & (FL_FLY | FL_SWIM | FL_ONGROUND) == 0 {
            return false;
        }
        if !strafe {
            return self.step_direction(ent, ideal, dist) || self.new_chase_dir(ent, goal, dist);
        }
        let mut dir: [f32; 3] = std::array::from_fn(|i| goal[i] - origin[i]);
        if flags & (FL_SWIM | FL_FLY) == 0 {
            dir[2] = 0.0;
        }
        vector_normalize(&mut dir);
        self.fly_direction(ent, dir.map(|c| c * dist))
    }
}

// The original build that these compare with is a Linux program.
#[cfg(test)]
#[cfg(unix)]
mod replay;
