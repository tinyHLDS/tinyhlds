//! The server frame's physics: SV_Physics, the movetypes it runs, and the helpers they share.
//!
//! The engine does this maths on the x87 stack: a value has full precision until C stores it
//! in a float. The f64 steps below stand for the values it keeps there, and each `as f32`
//! for a store. That is enough while every operand is a float. An expression with a double
//! in it, the frame time or the server time, needs the stack's 64-bit mantissa: `F80`.

use gs_bsp::mathlib::{angle_vectors, angle_vectors_transpose, cross, dot, vector_ma};
use gs_bsp::x87::F80;
use gs_bsp::{
    Bsp, CONTENTS_CURRENT_0, CONTENTS_CURRENT_DOWN, CONTENTS_EMPTY, CONTENTS_SOLID,
    CONTENTS_TRANSLUCENT, CONTENTS_WATER,
};
use gs_hooks::surface::{EngineApi, EntVars, GameDll, GameView, PlayerCmd, TraceResult};

use crate::edict::{
    EdictTable, FL_BASEVELOCITY, FL_CLIENT, FL_CONVEYOR, FL_KILLME, FL_MONSTER, FL_MONSTERCLIP,
    FL_ONGROUND, MOVETYPE_BOUNCE, MOVETYPE_BOUNCEMISSILE, MOVETYPE_FLY, MOVETYPE_FLYMISSILE,
    MOVETYPE_FOLLOW, MOVETYPE_NOCLIP, MOVETYPE_NONE, MOVETYPE_PUSH, MOVETYPE_PUSHSTEP,
    MOVETYPE_STEP, MOVETYPE_TOSS, MOVETYPE_WALK, SOLID_BSP, SOLID_NOT, SOLID_SLIDEBOX,
    SOLID_TRIGGER,
};
use crate::monster_move;
use crate::movevars::Movevars;
use crate::signon::{test_entity_position, SignonApi, Touching};
use crate::spawn::GameRef;
use crate::user_cmd::{movevars_for_pm, run_player_move, MoveCtx};
use crate::world::{
    self, link_edict, link_with_touch, LinkEngine, WorldTrace, MOVE_MISSILE, MOVE_NOMONSTERS,
    MOVE_NORMAL,
};

/// CHAN_AUTO, CHAN_BODY and PITCH_NORM, as SV_StartSound is called with them.
const CHAN_AUTO: i32 = 0;
const CHAN_BODY: i32 = 4;
const PITCH_NORM: i32 = 100;
/// ATTN_NORM.
const ATTN_NORM: f32 = 0.8;
/// STOP_EPSILON.
const STOP_EPSILON: f32 = 0.1;
/// FL_ALWAYSTHINK: a brush entity thinks every frame.
const FL_ALWAYSTHINK: u32 = 1 << 21;
/// FL_FLY, FL_SWIM and FL_FLOAT.
const FL_FLY: u32 = 1 << 0;
const FL_SWIM: u32 = 1 << 1;
const FL_FLOAT: u32 = 1 << 15;
const FL_INWATER: u32 = 1 << 4;
const FL_GODMODE: u32 = 1 << 6;
const FL_WATERJUMP: u32 = 1 << 11;
const FL_IMMUNE_WATER: u32 = 1 << 17;
const FL_IMMUNE_SLIME: u32 = 1 << 18;
const FL_IMMUNE_LAVA: u32 = 1 << 19;
/// Contents codes which gs-bsp does not otherwise need.
const CONTENTS_SLIME: i32 = -4;
const CONTENTS_LAVA: i32 = -5;
/// MAX_CLIP_PLANES.
const MAX_CLIP_PLANES: usize = 5;
/// The unit vectors of the six currents, in SV_CheckWater.
const CURRENT_TABLE: [[f32; 3]; 6] = [
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
];

/// One edict a pusher moved, with the origin it had before the move (the original's g_moved_edict
/// and g_moved_from pair).
#[derive(Clone, Copy, Debug)]
pub(crate) struct MovedEdict {
    ent: usize,
    origin: [f32; 3],
}

/// The buffer the pushers reuse across frames. The caller keeps one for the whole
/// server; PushMove and PushRotate clear it on entry, so it keeps its capacity.
#[derive(Default)]
pub(crate) struct PhysScratch {
    moved: Vec<MovedEdict>,
}

/// The turn SV_PushRotate makes: `amove` is the change of the angles. The vectors are those
/// of the angles before the turn (forward, right, up) and after it (the transposed ones).
#[derive(Clone, Copy)]
struct Turn {
    amove: [f32; 3],
    forward: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    forward_now: [f32; 3],
    right_now: [f32; 3],
    up_now: [f32; 3],
}

/// How a pusher moves in one step: SV_PushMove's translation, with the box the pusher ends
/// in, or SV_PushRotate's turn.
#[derive(Clone, Copy)]
enum Motion {
    Linear {
        push: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
    },
    Rotate(Turn),
}

/// `time` is g_psv.time, `realtime` the host clock and `frametime` host_frametime. The
/// game's StartFrame runs first, with the moves of the fake clients, then every edict in turn. Clients
/// (1..=max_clients) skip the movement but still take the force_retouch relink.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sv_physics<G: GameDll + GameView>(
    eng: &mut SignonApi<'_>,
    game: GameRef<'_, G>,
    bsp: &Bsp,
    movevars: &Movevars,
    scratch: &mut PhysScratch,
    time: f64,
    realtime: f64,
    frametime: f64,
) -> Option<gs_proto::bits::BitError> {
    let max_clients = eng.max_clients;
    let mut p = Phys {
        eng,
        game,
        bsp,
        movevars,
        gravity: movevars.gravity,
        maxvelocity: movevars.maxvelocity,
        time,
        frametime,
        scratch,
    };
    // gGlobalVariables.time = g_psv.time, then pfnStartFrame.
    p.eng.gtime = time as f32;
    p.game.start_frame(&mut *p.eng);
    if let Some(error) = p.eng.take_pending_fatal() {
        return Some(error);
    }
    p.run_fake_clients(realtime);
    if let Some(error) = p.eng.take_pending_fatal() {
        return Some(error);
    }

    // `num_edicts` is read each time: a think may spawn an edict.
    let mut i = 0;
    while i < p.eng.edicts.num_edicts {
        if !p.eng.edicts.edicts[i].free {
            if *p.eng.force_retouch != 0.0 {
                // Force retouch even for stationary, clients included.
                p.link(i);
                if let Some(error) = p.eng.take_pending_fatal() {
                    return Some(error);
                }
            }
            if !(1..=max_clients).contains(&i) {
                p.check_moving_ground(i);
                p.run_movetype(i);
                if let Some(error) = p.eng.take_pending_fatal() {
                    return Some(error);
                }
            }
        }
        i += 1;
    }

    if *p.eng.force_retouch != 0.0 {
        *p.eng.force_retouch -= 1.0;
    }
    // The traces of this frame that did not go through `SignonApi::sv_move`.
    p.eng.cvars.trace_notices();
    p.eng.cvars.world_notices(p.eng.edicts);
    p.eng.take_pending_fatal()
}

/// `e1` and `e2` met along `trace`. Each side that is not SOLID_NOT gets its Touch, with the trace
/// globals set. The movement's touches (SV_ProcessImpacts) run it too.
pub(crate) fn sv_impact<G: GameDll + GameView>(
    t: &mut Touching<'_, '_, G>,
    e1: usize,
    e2: usize,
    trace: &WorldTrace,
) {
    // gGlobalVariables.time = g_psv.time.
    t.eng.gtime = t.eng.time as f32;
    let (v1, v2) = (&t.eng.edicts.edicts[e1].v, &t.eng.edicts.edicts[e2].v);
    if (v1.flags | v2.flags) & FL_KILLME != 0 {
        return;
    }
    let (g1, g2) = (v1.groupinfo, v2.groupinfo);
    if g1 != 0 && g2 != 0 && world::group_excludes(LinkEngine::trace_vars(t), g1, g2) {
        return;
    }

    if v1.solid != SOLID_NOT {
        t.eng.set_global_trace(TraceResult::from(*trace));
        t.game.touch(&mut *t.eng, e1 as u16, e2 as u16);
        let edicts = &t.eng.edicts.edicts;
        if (edicts[e1].v.flags | edicts[e2].v.flags) & FL_KILLME != 0 {
            return;
        }
    }
    if t.eng.edicts.edicts[e2].v.solid != SOLID_NOT {
        t.eng.set_global_trace(TraceResult::from(*trace));
        t.game.touch(&mut *t.eng, e2 as u16, e1 as u16);
    }
}

/// The frame's physics state: the map, the game, the cvars and the frame clock.
struct Phys<'a, 'e, G> {
    eng: &'a mut SignonApi<'e>,
    game: GameRef<'a, G>,
    bsp: &'a Bsp,
    /// The cvars the movetypes read: sv_friction, sv_stopspeed, sv_stepsize and sv_bounce
    /// come from here too.
    movevars: &'a Movevars,
    /// sv_gravity and sv_maxvelocity.
    gravity: f32,
    maxvelocity: f32,
    /// g_psv.time.
    time: f64,
    /// host_frametime, a double in the original.
    frametime: f64,
    /// The pushers' reused buffer.
    scratch: &'a mut PhysScratch,
}

impl<G: GameDll + GameView> monster_move::Ground for Phys<'_, '_, G> {
    fn table(&self) -> &EdictTable {
        self.eng.edicts
    }

    fn stepsize(&self) -> f32 {
        self.movevars.stepsize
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
        Phys::sv_move(self, ent, start, mins, maxs, end, typ, monster_clip)
    }

    fn point_contents(&mut self, ent: usize, p: [f32; 3]) -> i32 {
        Phys::point_contents(self, ent, p)
    }
}

impl<'a, 'e, G: GameDll + GameView> Phys<'a, 'e, G> {
    /// The part of StartFrame in which the bots think. The original game calls pfnRunPlayerMove
    /// from inside it; here it answers one command at a time, the engine runs it, and the next bot
    /// thinks after that.
    fn run_fake_clients(&mut self, realtime: f64) {
        while let Some(cmd) = self.game.game.next_player_move(&mut *self.eng) {
            self.run_fake_client(&cmd, realtime);
        }
    }

    fn run_fake_client(&mut self, cmd: &PlayerCmd, realtime: f64) {
        // The physent lists need the world's player hulls (pm_links.rs).
        if !gs_pm::Physents::has_world_hulls(self.bsp) {
            return;
        }
        let ctx = MoveCtx {
            movevars: &movevars_for_pm(self.movevars),
            bsp: self.bsp,
            time: self.time,
            realtime,
            host_frametime: self.frametime,
            lag: None,
        };
        run_player_move(cmd, &ctx, &mut self.touching());
    }

    fn touching(&mut self) -> Touching<'_, 'e, G> {
        Touching {
            eng: &mut *self.eng,
            game: self.game.reborrow(),
            new_movevars: None,
            sender: None,
        }
    }

    fn ent(&self, ent: usize) -> &EntVars {
        &self.eng.edicts.edicts[ent].v
    }

    fn ent_mut(&mut self, ent: usize) -> &mut EntVars {
        &mut self.eng.edicts.edicts[ent].v
    }

    /// SV_LinkEdict with touch.
    fn link(&mut self, ent: usize) {
        let bsp = self.bsp;
        link_with_touch(&mut self.touching(), ent, bsp);
    }

    /// Prints `text` and the edict's classname to the console (Con_Printf).
    fn report(&mut self, text: &str, ent: usize) {
        let line = format!("{text} {}\n", self.ent(ent).classname);
        self.eng.cvars.log_mut().print(&line);
    }

    /// `report` for a developer's console (Con_DPrintf).
    fn report_to_developer(&mut self, text: &str, ent: usize) {
        let line = format!("{text} {}\n", self.ent(ent).classname);
        self.eng.cvars.con_dprintf(&line);
    }

    fn free(&mut self, ent: usize) {
        let Self {
            eng, game, time, ..
        } = self;
        eng.ed_free(ent as u16, *time, |eng, e| {
            game.release_entity_private_data(eng, e)
        });
    }

    /// SV_PointContents for an entity probe. The original replaces g_groupmask with the probing
    /// entity's groupinfo before every such call.
    fn point_contents(&mut self, ent: usize, p: [f32; 3]) -> i32 {
        self.eng.msgs.groupmask = self.ent(ent).groupinfo;
        self.point_contents_at_current_group(p)
    }

    /// SV_PointContents with the current g_groupmask. SV_RecursiveWaterLevel does not
    /// replace that global itself.
    fn point_contents_at_current_group(&self, p: [f32; 3]) -> i32 {
        world::point_contents_with_vars(
            Some(self.bsp),
            self.eng.precache.models.model_refs(),
            &*self.eng.edicts,
            self.eng.trace_vars(),
            p,
        )
    }

    /// SV_StartSound(0, ent, CHAN_AUTO, sample, 255, 1.0, 0, PITCH_NORM) as the engine's
    /// emit_sound, with the full volume.
    fn start_sound(&mut self, ent: usize, sample: &str) {
        self.eng
            .engine_sound(ent as u16, CHAN_AUTO, sample, 1.0, 1.0, 0, PITCH_NORM);
    }

    /// The movetype switch of SV_Physics, then the FL_KILLME free that follows it.
    fn run_movetype(&mut self, ent: usize) {
        match self.ent(ent).movetype {
            MOVETYPE_NONE => self.physics_none(ent),
            MOVETYPE_FOLLOW => self.physics_follow(ent),
            MOVETYPE_NOCLIP => self.physics_noclip(ent),
            MOVETYPE_TOSS => self.physics_toss(ent),
            MOVETYPE_BOUNCE | MOVETYPE_BOUNCEMISSILE | MOVETYPE_FLY | MOVETYPE_FLYMISSILE => {
                self.physics_bounce(ent)
            }
            MOVETYPE_PUSH => self.physics_pusher(ent),
            MOVETYPE_STEP | MOVETYPE_PUSHSTEP => self.physics_step(ent),
            other => {
                let classname = &self.ent(ent).classname;
                panic!("SV_Physics: {classname} bad movetype {other}")
            }
        }
        if self.ent(ent).flags & FL_KILLME != 0 {
            self.free(ent);
        }
    }

    /// Thinks `ent` when its nextthink falls
    /// in this frame, with gpGlobals->time set to the think time. Returns true while the
    /// edict is in use.
    fn run_think(&mut self, ent: usize) -> bool {
        if self.ent(ent).flags & FL_KILLME == 0 {
            let nextthink = self.ent(ent).nextthink;
            // No think, or one due after this frame: nothing to do.
            if nextthink <= 0.0 || F80::from(self.time) + self.frametime < nextthink {
                return true;
            }
            // A think that is already in the past runs now.
            let thinktime = if f64::from(nextthink) < self.time {
                self.time as f32
            } else {
                nextthink
            };
            self.ent_mut(ent).nextthink = 0.0;
            self.eng.gtime = thinktime;
            self.game.think(&mut *self.eng, ent as u16);
        }
        if self.ent(ent).flags & FL_KILLME != 0 {
            self.free(ent);
        }
        !self.eng.edicts.edicts[ent].free
    }

    /// A component that is not a number becomes 0, and the speed on each axis stays in
    /// sv_maxvelocity.
    fn check_velocity(&mut self, ent: usize) {
        let max = self.maxvelocity;
        for i in 0..3 {
            if is_nan(self.ent(ent).velocity[i]) {
                self.report("Got a NaN velocity on", ent);
                self.ent_mut(ent).velocity[i] = 0.0;
            }
            if is_nan(self.ent(ent).origin[i]) {
                self.report("Got a NaN origin on", ent);
                self.ent_mut(ent).origin[i] = 0.0;
            }
            if self.ent(ent).velocity[i] > max {
                self.report_to_developer("Got a velocity too high on", ent);
                self.ent_mut(ent).velocity[i] = max;
            } else if self.ent(ent).velocity[i] < -max {
                self.report_to_developer("Got a velocity too low on", ent);
                self.ent_mut(ent).velocity[i] = -max;
            }
        }
    }

    fn add_gravity(&mut self, ent: usize) {
        let ft = self.frametime;
        let gravity = self.gravity;
        let v = self.ent_mut(ent);
        let ent_gravity = if v.gravity != 0.0 { v.gravity } else { 1.0 };
        let fall = F80::from(ent_gravity) * gravity * ft;
        v.velocity[2] = (F80::from(v.velocity[2]) - fall).to_f32();
        v.velocity[2] = (F80::from(v.basevelocity[2]) * ft + v.velocity[2]).to_f32();
        v.basevelocity[2] = 0.0;
        self.check_velocity(ent);
    }

    /// : moves `ent` by `push` as far as the world and
    /// the other edicts let it, relinks it with touch, and impacts what it hit.
    fn push_entity(&mut self, ent: usize, push: [f32; 3]) -> WorldTrace {
        let v = self.ent(ent);
        let origin = v.origin;
        let end = [
            push[0] + origin[0],
            push[1] + origin[1],
            push[2] + origin[2],
        ];
        let typ = if v.movetype == MOVETYPE_FLYMISSILE {
            MOVE_MISSILE
        } else if v.solid == SOLID_TRIGGER || v.solid == SOLID_NOT {
            // Only the brush models of these are clipped against.
            MOVE_NOMONSTERS
        } else {
            MOVE_NORMAL
        };
        let monster_clip = v.flags & FL_MONSTERCLIP != 0;
        let (mins, maxs) = (v.mins, v.maxs);
        let trace = self.sv_move(ent, origin, mins, maxs, end, typ, monster_clip);

        if trace.fraction != 0.0 {
            self.ent_mut(ent).origin = trace.end_pos;
        }
        self.link(ent);
        if let Some(hit) = trace.ent {
            self.impact(ent, usize::from(hit), &trace);
        }
        trace
    }

    /// SV_Impact (see `sv_impact`).
    fn impact(&mut self, e1: usize, e2: usize, trace: &WorldTrace) {
        sv_impact(&mut self.touching(), e1, e2, trace);
    }

    /// Sets the water level and type of `ent` from the contents at its feet and its middle.
    fn check_water_transition(&mut self, ent: usize) {
        let v = self.ent(ent);
        let mut point = [
            (v.absmax[0] + v.absmin[0]) * 0.5,
            (v.absmax[1] + v.absmin[1]) * 0.5,
            v.absmin[2] + 1.0,
        ];
        let cont = self.point_contents(ent, point);
        let v = self.ent(ent);
        if v.watertype == 0 {
            // Just spawned here.
            let v = self.ent_mut(ent);
            v.watertype = cont;
            v.waterlevel = 1;
            return;
        }

        if cont > CONTENTS_WATER || cont <= CONTENTS_TRANSLUCENT {
            if v.watertype != CONTENTS_EMPTY {
                // Just crossed out of water.
                self.start_sound(ent, "player/pl_wade2.wav");
            }
            let v = self.ent_mut(ent);
            v.watertype = CONTENTS_EMPTY;
            v.waterlevel = 0;
            return;
        }

        if v.watertype == CONTENTS_EMPTY {
            // Just crossed into water.
            self.start_sound(ent, "player/pl_wade1.wav");
            self.ent_mut(ent).velocity[2] *= 0.5;
        }

        let v = self.ent_mut(ent);
        v.watertype = cont;
        v.waterlevel = 1;
        if v.absmin[2] == v.absmax[2] {
            // A point entity.
            v.waterlevel = 3;
            return;
        }

        point[2] = (v.absmin[2] + v.absmax[2]) * 0.5;
        let cont = self.point_contents(ent, point);
        if cont <= CONTENTS_WATER && cont > CONTENTS_TRANSLUCENT {
            self.ent_mut(ent).waterlevel = 2;
            let view_ofs = self.ent(ent).view_ofs;
            point = [
                point[0] + view_ofs[0],
                point[1] + view_ofs[1],
                point[2] + view_ofs[2],
            ];
            let cont = self.point_contents(ent, point);
            if cont <= CONTENTS_WATER && cont > CONTENTS_TRANSLUCENT {
                self.ent_mut(ent).waterlevel = 3;
            }
        }
    }

    /// run before each non-client movetype.
    /// The base velocity of a conveyor is added to the velocity for this frame.
    fn check_moving_ground(&mut self, ent: usize) {
        let frametime = self.frametime as f32;
        let ground = self.ent(ent).groundentity;
        if self.ent(ent).flags & FL_ONGROUND != 0 {
            if let Some(g) = ground {
                let g = usize::from(g);
                if self.ent(g).flags & FL_CONVEYOR != 0 {
                    let (movedir, speed) = (self.ent(g).movedir, self.ent(g).speed);
                    let v = self.ent_mut(ent);
                    if v.flags & FL_BASEVELOCITY != 0 {
                        v.basevelocity = vector_ma(v.basevelocity, speed, movedir);
                    } else {
                        v.basevelocity =
                            [movedir[0] * speed, movedir[1] * speed, movedir[2] * speed];
                    }
                    v.flags |= FL_BASEVELOCITY;
                }
            }
        }

        let v = self.ent_mut(ent);
        if v.flags & FL_BASEVELOCITY == 0 {
            v.velocity = vector_ma(v.velocity, frametime * 0.5 + 1.0, v.basevelocity);
            v.basevelocity = [0.0; 3];
        }
        v.flags &= !FL_BASEVELOCITY;
    }

    /// Sets the water level and type of `ent`, and
    /// pushes its base velocity along a current. Returns true when `ent` is in water up to
    /// its waist (waterlevel > 1).
    fn check_water(&mut self, ent: usize) -> bool {
        let v = self.ent(ent);
        let mut point = [
            (v.absmax[0] + v.absmin[0]) * 0.5,
            (v.absmax[1] + v.absmin[1]) * 0.5,
            v.absmin[2] + 1.0,
        ];
        let v = self.ent_mut(ent);
        v.watertype = CONTENTS_EMPTY;
        v.waterlevel = 0;

        let cont = self.point_contents(ent, point);
        if cont <= CONTENTS_WATER && cont > CONTENTS_TRANSLUCENT {
            let v = self.ent_mut(ent);
            v.watertype = cont;
            v.waterlevel = 1;
            let (absmin, absmax, view_ofs) = (v.absmin, v.absmax, v.view_ofs);
            if absmin[2] == absmax[2] {
                self.ent_mut(ent).waterlevel = 3;
            } else {
                point[2] = (absmax[2] + absmin[2]) * 0.5;
                if in_water(self.point_contents(ent, point)) {
                    self.ent_mut(ent).waterlevel = 2;
                    point = [
                        point[0] + view_ofs[0],
                        point[1] + view_ofs[1],
                        point[2] + view_ofs[2],
                    ];
                    if in_water(self.point_contents(ent, point)) {
                        self.ent_mut(ent).waterlevel = 3;
                    }
                }
            }

            if (CONTENTS_CURRENT_DOWN..=CONTENTS_CURRENT_0).contains(&cont) {
                let level = self.ent(ent).waterlevel;
                let dir = CURRENT_TABLE[(CONTENTS_CURRENT_0 - cont) as usize];
                let v = self.ent_mut(ent);
                v.basevelocity = vector_ma(v.basevelocity, 150.0 * level as f32 / 3.0, dir);
            }
        }
        self.ent(ent).waterlevel > 1
    }

    /// SV_LinkEdict(ent, FALSE): relinks `ent` without the touch.
    fn link_no_touch(&mut self, ent: usize) {
        let bsp = self.bsp;
        if link_edict(ent, &mut *self.eng.edicts, bsp) {
            let classname = &self.eng.edicts.edicts[ent].v.classname;
            self.eng.cvars.no_model_notice(classname);
        }
    }

    /// : the pusher moves `movetime` along its velocity. The solid edicts it reaches, and those standing on it, move with it. When one cannot
    /// move, the pusher and everything already moved go back, and pfnBlocked runs.
    fn push_move(&mut self, pusher: usize, movetime: f32) {
        let velocity = self.ent(pusher).velocity;
        if is_zero(velocity) {
            self.ent_mut(pusher).ltime += movetime;
            return;
        }

        // Each use below rounds the product once, not the stored `push`.
        let mv = velocity.map(|x| f64::from(x) * f64::from(movetime));
        let moved = |from: [f32; 3]| -> [f32; 3] {
            std::array::from_fn(|i| (f64::from(from[i]) + mv[i]) as f32)
        };
        let motion = Motion::Linear {
            push: mv.map(|x| x as f32),
            mins: moved(self.ent(pusher).absmin),
            maxs: moved(self.ent(pusher).absmax),
        };
        let saved = (self.ent(pusher).origin, self.ent(pusher).angles);

        // Move the pusher to its final position.
        let v = self.ent_mut(pusher);
        v.origin = moved(v.origin);
        v.ltime += movetime;
        self.link_no_touch(pusher);
        if self.ent(pusher).solid == SOLID_NOT {
            return;
        }
        self.push_scan(pusher, movetime, motion, saved);
    }

    /// : the pusher turns by avelocity * movetime about its origin. Returns false when the
    /// turn was blocked and undone.
    fn push_rotate(&mut self, pusher: usize, movetime: f32) -> bool {
        let avelocity = self.ent(pusher).avelocity;
        if is_zero(avelocity) {
            self.ent_mut(pusher).ltime += movetime;
            return true;
        }

        let amove = vector_scale(avelocity, movetime);
        let saved = (self.ent(pusher).origin, self.ent(pusher).angles);
        let [forward, right, up] = angle_vectors(saved.1);

        // Move the pusher to its final position.
        let angles = vector_add(saved.1, amove);
        self.ent_mut(pusher).angles = angles;
        let [forward_now, right_now, up_now] = angle_vectors_transpose(angles);
        self.ent_mut(pusher).ltime += movetime;
        self.link_no_touch(pusher);

        // Non-solid pushers can't push anything.
        if self.ent(pusher).solid == SOLID_NOT {
            return true;
        }
        let turn = Turn {
            amove,
            forward,
            right,
            up,
            forward_now,
            right_now,
            up_now,
        };
        self.push_scan(pusher, movetime, Motion::Rotate(turn), saved)
    }

    /// The entity scan shared by SV_PushMove and SV_PushRotate. The pusher is already at its final
    /// position. An edict standing on the pusher moves for certain; any other moves when its box is
    /// in the pusher's and it is in solid at its own origin. When one cannot move, the pusher (back
    /// to `saved`) and every edict already moved go back, and pfnBlocked runs once. Returns false
    /// in that case.
    fn push_scan(
        &mut self,
        pusher: usize,
        movetime: f32,
        motion: Motion,
        saved: ([f32; 3], [f32; 3]),
    ) -> bool {
        self.scratch.moved.clear();
        // num_edicts is read on each pass: a think may spawn an edict.
        let mut check = 1;
        while check < self.eng.edicts.num_edicts {
            let c = check;
            check += 1;
            {
                let e = &self.eng.edicts.edicts[c];
                if e.free
                    || matches!(
                        e.v.movetype,
                        MOVETYPE_PUSH | MOVETYPE_NONE | MOVETYPE_FOLLOW | MOVETYPE_NOCLIP
                    )
                {
                    continue;
                }
            }

            // An edict standing on the pusher moves for certain. Any other must have its box
            // in the pusher's final box, and be in solid at its own origin.
            let v = self.ent(c);
            let standing = v.flags & FL_ONGROUND != 0 && v.groundentity == Some(pusher as u16);
            if !standing {
                let (mins, maxs) = match motion {
                    Motion::Linear { mins, maxs, .. } => (mins, maxs),
                    // Read for each edict: a touch may have changed the pusher.
                    Motion::Rotate(_) => (self.ent(pusher).absmin, self.ent(pusher).absmax),
                };
                let v = self.ent(c);
                if v.absmin[0] >= maxs[0]
                    || v.absmin[1] >= maxs[1]
                    || v.absmin[2] >= maxs[2]
                    || v.absmax[0] <= mins[0]
                    || v.absmax[1] <= mins[1]
                    || v.absmax[2] <= mins[2]
                {
                    continue;
                }
                if !test_entity_position(self.eng, c) {
                    continue;
                }
            }

            // Remove the onground flag for everything but players.
            if self.ent(c).movetype != MOVETYPE_WALK {
                self.ent_mut(c).flags &= !FL_ONGROUND;
            }
            let entorig = self.ent(c).origin;
            self.scratch.moved.push(MovedEdict {
                ent: c,
                origin: entorig,
            });

            let push = match motion {
                Motion::Linear { push, .. } => push,
                Motion::Rotate(turn) => {
                    if self.scratch.moved.len() >= self.eng.edicts.max_edicts {
                        panic!("SV_PushRotate: Out of edicts in simulator!");
                    }
                    self.turn_push(c, pusher, &turn)
                }
            };

            // Try moving the contacted edict, with the pusher not solid.
            self.ent_mut(pusher).solid = SOLID_NOT;
            self.push_entity(c, push);
            self.ent_mut(pusher).solid = SOLID_BSP;

            if let Motion::Rotate(turn) = motion {
                if self.ent(c).movetype != MOVETYPE_PUSHSTEP {
                    let v = self.ent_mut(c);
                    if v.flags & FL_CLIENT != 0 {
                        v.fixangle = gs_hooks::surface::FIXANGLE_RELATIVE;
                        v.avelocity[1] += turn.amove[1];
                    } else {
                        v.angles[1] += turn.amove[1];
                    }
                }
            }

            // Still in solid after the move: the move fails.
            if !test_entity_position(self.eng, c) {
                continue;
            }
            let v = self.ent(c);
            if v.mins[0] == v.maxs[0] {
                continue;
            }
            if v.solid == SOLID_NOT || v.solid == SOLID_TRIGGER {
                // A corpse: flatten its box so it stops blocking.
                let v = self.ent_mut(c);
                v.mins[0] = 0.0;
                v.mins[1] = 0.0;
                v.maxs[0] = 0.0;
                v.maxs[1] = 0.0;
                v.maxs[2] = v.mins[2];
                continue;
            }

            self.ent_mut(c).origin = entorig;
            self.link(c);
            let p = self.ent_mut(pusher);
            match motion {
                Motion::Linear { .. } => p.origin = saved.0,
                Motion::Rotate(_) => p.angles = saved.1,
            }
            self.link_no_touch(pusher);
            self.ent_mut(pusher).ltime -= movetime;
            self.game.blocked(&mut *self.eng, pusher as u16, c as u16);

            // Move back every edict already moved.
            for k in 0..self.scratch.moved.len() {
                let m = self.scratch.moved[k];
                let v = self.ent_mut(m.ent);
                v.origin = m.origin;
                if let Motion::Rotate(turn) = motion {
                    if v.flags & FL_CLIENT != 0 {
                        v.avelocity[1] = 0.0;
                    } else if v.movetype != MOVETYPE_PUSHSTEP {
                        v.angles[1] -= turn.amove[1];
                    }
                }
                self.link_no_touch(m.ent);
            }
            return false;
        }
        true
    }

    /// The push that carries `c` round the pusher's turn: the offset of `c` from the pusher (from
    /// the centre of its box for PUSHSTEP) is turned by `turn`.
    fn turn_push(&self, c: usize, pusher: usize, turn: &Turn) -> [f32; 3] {
        let v = self.ent(c);
        let start = if v.movetype == MOVETYPE_PUSHSTEP {
            let origin = self.ent(pusher).origin;
            std::array::from_fn(|i| {
                let centre = (f64::from(v.absmax[i]) + f64::from(v.absmin[i])) * 0.5;
                (centre - f64::from(origin[i])) as f32
            })
        } else {
            vector_sub(v.origin, self.ent(pusher).origin)
        };
        let local = [
            dot(turn.forward, start),
            -dot(turn.right, start),
            dot(turn.up, start),
        ];
        let end = [
            dot(turn.forward_now, local),
            dot(turn.right_now, local),
            dot(turn.up_now, local),
        ];
        vector_sub(end, start)
    }

    /// : the brush moves for the part of the frame up to its think, and thinks when the
    /// think falls inside that move.
    fn physics_pusher(&mut self, ent: usize) {
        let thinktime = self.ent(ent).nextthink;
        let oldltime = self.ent(ent).ltime;
        let movetime = if F80::from(oldltime) + self.frametime > thinktime {
            (thinktime - oldltime).max(0.0)
        } else {
            self.frametime as f32
        };

        if movetime != 0.0 {
            if is_zero(self.ent(ent).avelocity) {
                self.push_move(ent, movetime);
            } else if is_zero(self.ent(ent).velocity) {
                self.push_rotate(ent, movetime);
            } else if self.push_rotate(ent, movetime) {
                // Turned and not blocked: now push, with the local time reset to what it was
                // before the turn, and keep the later of the two times.
                let savetime = self.ent(ent).ltime;
                self.ent_mut(ent).ltime = oldltime;
                self.push_move(ent, movetime);
                if self.ent(ent).ltime < savetime {
                    self.ent_mut(ent).ltime = savetime;
                }
            }
        }

        for i in 0..3 {
            let a = self.ent(ent).angles[i];
            if !(-3600.0..=3600.0).contains(&a) {
                self.ent_mut(ent).angles[i] = a % 3600.0;
            }
        }

        let v = self.ent(ent);
        if thinktime > oldltime
            && (v.flags & FL_ALWAYSTHINK != 0 || thinktime <= v.ltime)
            && v.flags & FL_KILLME == 0
        {
            self.ent_mut(ent).nextthink = 0.0;
            self.eng.gtime = self.time as f32;
            self.game.think(&mut *self.eng, ent as u16);
        }
    }

    /// SV_Move for `ent`: the trace of the box `mins`..`maxs` from `start` to `end`.
    // `monster_clip` is SV_Move's: a touch may change the flag while its mover goes on.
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
    ) -> WorldTrace {
        self.eng
            .sv_move(self.bsp, ent, start, mins, maxs, end, typ, monster_clip)
    }

    /// `ent` slides along its velocity for `time`,
    /// clipped by what it hits, and stops dead when it turns back against its original
    /// velocity.
    fn fly_move(&mut self, ent: usize, time: f32, bounce: f32) {
        let mut numplanes = 0;
        let mut time_left = time;
        let mut planes = [[0.0f32; 3]; MAX_CLIP_PLANES];
        let primal_velocity = self.ent(ent).velocity;
        let mut original_velocity = primal_velocity;

        let v = self.ent(ent);
        let typ = if v.solid == SOLID_TRIGGER || v.solid == SOLID_NOT {
            MOVE_NOMONSTERS
        } else {
            MOVE_NORMAL
        };
        let clip = v.flags & FL_MONSTERCLIP != 0;

        for _bumpcount in 0..MAX_CLIP_PLANES - 1 {
            if is_zero(self.ent(ent).velocity) {
                break;
            }

            // Assume we can move all the way from the current origin to the end point.
            let (origin, velocity) = (self.ent(ent).origin, self.ent(ent).velocity);
            let (mins, maxs) = (self.ent(ent).mins, self.ent(ent).maxs);
            let mv = vector_ma(origin, time_left, velocity);
            let trace = self.sv_move(ent, origin, mins, maxs, mv, typ, clip);

            // Started in a solid object, or in solid all the way: stop.
            if trace.all_solid {
                self.ent_mut(ent).velocity = [0.0; 3];
                break;
            }

            // Covered some distance: keep the end point and forget the planes.
            if trace.fraction > 0.0 {
                let end = trace.end_pos;
                let test = self.sv_move(ent, end, mins, maxs, end, typ, clip);
                if !test.all_solid {
                    self.ent_mut(ent).origin = trace.end_pos;
                    original_velocity = self.ent(ent).velocity;
                    numplanes = 0;
                }
            }

            // Covered the whole distance.
            if trace.fraction == 1.0 {
                break;
            }

            let Some(hit) = trace.ent else {
                panic!("SV_FlyMove: !trace.ent (Sys_Error in original)");
            };
            let hit = usize::from(hit);

            // Stop on the ground: a solid brush, a pushstep, or a client.
            if trace.plane_normal[2] > 0.7 {
                let hv = self.ent(hit);
                let solid_ground = hv.solid == SOLID_BSP
                    || hv.solid == SOLID_SLIDEBOX
                    || hv.movetype == MOVETYPE_PUSHSTEP
                    || hv.flags & FL_CLIENT != 0;
                let v = self.ent_mut(ent);
                if solid_ground {
                    v.flags |= FL_ONGROUND;
                    v.groundentity = Some(hit as u16);
                }
                if v.flags & FL_ONGROUND != 0 && v.movetype == MOVETYPE_TOSS {
                    v.velocity = [0.0; 3];
                    self.impact(ent, hit, &trace);
                    return;
                }
            }

            // Run the impact function.
            self.impact(ent, hit, &trace);

            // Removed by the impact function.
            if self.eng.edicts.edicts[ent].free {
                break;
            }

            // Reduce the time left by the part we covered.
            let left = f64::from(time_left);
            time_left = (left - left * f64::from(trace.fraction)) as f32;

            // Out of planes: this should not happen, so stop.
            if numplanes >= MAX_CLIP_PLANES {
                self.ent_mut(ent).velocity = [0.0; 3];
                break;
            }

            // Set up the next clipping plane.
            planes[numplanes] = trace.plane_normal;
            numplanes += 1;

            let (flags, movetype, friction) = {
                let v = self.ent(ent);
                (v.flags, v.movetype, v.friction)
            };
            if numplanes == 1
                && movetype == MOVETYPE_WALK
                && (flags & FL_ONGROUND == 0 || friction != 1.0)
            {
                let d = if planes[0][2] <= 0.7 {
                    let bounce = f64::from(self.movevars.bounce);
                    ((1.0 - f64::from(friction)) * bounce + 1.0) as f32
                } else {
                    1.0
                };
                let new_velocity = clip_velocity(original_velocity, planes[0], d);
                self.ent_mut(ent).velocity = new_velocity;
                original_velocity = new_velocity;
            } else {
                // Find a velocity that parallels every clip plane.
                let mut found = None;
                for i in 0..numplanes {
                    let new_velocity = clip_velocity(original_velocity, planes[i], bounce);
                    let ok = (0..numplanes).filter(|&j| j != i).all(|j| {
                        !matches!(
                            dot(new_velocity, planes[j]).partial_cmp(&0.0),
                            Some(std::cmp::Ordering::Less)
                        )
                    });
                    if ok {
                        found = Some(new_velocity);
                        break;
                    }
                }
                match found {
                    Some(new_velocity) => self.ent_mut(ent).velocity = new_velocity,
                    None => {
                        // Along the crease of two planes; with any other count, stop.
                        if numplanes != 2 {
                            break;
                        }
                        let (a, b) = (planes[0], planes[1]);
                        let dir = cross(a, b);
                        let d = dot(dir, self.ent(ent).velocity);
                        self.ent_mut(ent).velocity = vector_scale(dir, d);
                    }
                }

                // Turned back against the original velocity: stop dead, so a sloping corner
                // does not oscillate.
                let velocity = self.ent(ent).velocity;
                if dot(velocity, primal_velocity) <= 0.0 {
                    self.ent_mut(ent).velocity = [0.0; 3];
                    break;
                }
            }
        }
    }

    /// Sets FL_ONGROUND when the world is solid one unit under a corner of the box
    /// (SV_Physics_Toss, and SV_Physics_Step).
    fn check_solid_ground(&mut self, ent: usize) {
        let v = self.ent(ent);
        let corners = corners(vector_add(v.origin, v.mins), vector_add(v.origin, v.maxs));
        let floor = one_below(v.origin[2], v.mins[2]);
        for [x, y] in corners {
            if self.point_contents(ent, [x, y, floor]) == CONTENTS_SOLID {
                self.ent_mut(ent).flags |= FL_ONGROUND;
                break;
            }
        }
    }

    /// The height of the water surface above `origin` in the box from `mins` to `maxs`, found by halving up to five times.
    fn recursive_water_level(&mut self, origin: [f32; 3], mins: f64, maxs: f64, depth: u32) -> f64 {
        let waterlevel = (mins - maxs) * 0.5 + maxs;
        let depth = depth + 1;
        if depth > 5 {
            return waterlevel;
        }
        let z = (f64::from(origin[2]) + waterlevel) as f32;
        let waterlevel = f64::from(waterlevel as f32);
        if self.point_contents_at_current_group([origin[0], origin[1], z]) == CONTENTS_WATER {
            return self.recursive_water_level(origin, mins, waterlevel, depth);
        }
        self.recursive_water_level(origin, waterlevel, maxs, depth)
    }

    /// how far `ent` is under the water it is in,
    /// the buoyancy of a FL_FLOAT entity, per unit of its skin and of host_frametime.
    fn submerged(&mut self, ent: usize) -> f64 {
        let (absmin, absmax, mins, maxs, level) = {
            let v = self.ent(ent);
            (v.absmin, v.absmax, v.mins, v.maxs, v.waterlevel)
        };
        let center = [0, 1, 2].map(|i| (f64::from(absmax[i]) + f64::from(absmin[i])) * 0.5);
        let top = f64::from(absmax[2]);
        let waterlevel = f64::from((f64::from(absmin[2]) - center[2]) as f32);
        let point = center.map(|x| x as f32);
        match level {
            1 => self.recursive_water_level(point, 0.0, waterlevel, 0) - waterlevel,
            2 => self.recursive_water_level(point, top - center[2], 0.0, 0) - waterlevel,
            3 => {
                if self.point_contents(ent, [point[0], point[1], absmax[2]]) == CONTENTS_WATER {
                    return f64::from(maxs[2]) - f64::from(mins[2]);
                }
                let above = top - f64::from(point[2]);
                self.recursive_water_level(point, above, 0.0, 0) - waterlevel
            }
            _ => 0.0,
        }
    }

    fn water_move(&mut self, ent: usize) {
        let time = F80::from(self.time);
        if self.ent(ent).movetype == MOVETYPE_NOCLIP {
            self.ent_mut(ent).air_finished = (time + 12.0).to_f32();
            return;
        }
        if self.ent(ent).health < 0.0 {
            return;
        }

        let (deadflag, waterlevel, watertype, flags) = {
            let v = self.ent(ent);
            (v.deadflag, v.waterlevel, v.watertype, v.flags)
        };
        let drownlevel = if deadflag == 0 { 3 } else { 1 };
        if flags & (FL_IMMUNE_WATER | FL_GODMODE) == 0 {
            if (flags & FL_SWIM != 0 && waterlevel < drownlevel) || waterlevel >= drownlevel {
                let v = self.ent(ent);
                if time > v.air_finished && time > v.pain_finished {
                    let v = self.ent_mut(ent);
                    let dmg = f64::from(v.dmg) + 2.0;
                    v.dmg = if dmg > 15.0 { 10.0 } else { dmg as f32 };
                    v.pain_finished = (time + 1.0).to_f32();
                }
            } else {
                let v = self.ent_mut(ent);
                v.dmg = 2.0;
                v.air_finished = (time + 12.0).to_f32();
            }
        }

        if waterlevel == 0 {
            if flags & FL_INWATER != 0 {
                self.wade_sound(ent);
                self.ent_mut(ent).flags &= !FL_INWATER;
            }
            self.ent_mut(ent).air_finished = (time + 12.0).to_f32();
            return;
        }

        if watertype == CONTENTS_LAVA {
            let v = self.ent(ent);
            if flags & (FL_IMMUNE_LAVA | FL_GODMODE) == 0 && time > v.dmgtime {
                let next = if time <= v.radsuit_finished {
                    time + 1.0
                } else {
                    time + 0.2f32
                };
                self.ent_mut(ent).dmgtime = next.to_f32();
            }
        } else if watertype == CONTENTS_SLIME {
            let v = self.ent(ent);
            if flags & (FL_IMMUNE_SLIME | FL_GODMODE) == 0
                && time > v.dmgtime
                && time > v.radsuit_finished
            {
                self.ent_mut(ent).dmgtime = (time + 1.0).to_f32();
            }
        }

        if flags & FL_INWATER == 0 {
            if watertype == CONTENTS_WATER {
                self.wade_sound(ent);
            }
            let v = self.ent_mut(ent);
            v.dmgtime = 0.0;
            v.flags |= FL_INWATER;
        }

        if flags & FL_WATERJUMP == 0 {
            let scale = (F80::from(-0.8) * waterlevel * self.frametime).to_f32();
            let v = self.ent_mut(ent);
            v.velocity = vector_ma(v.velocity, scale, v.velocity);
        }
    }

    /// SV_StartSound for one PF_WaterMove enter or leave sound.
    fn wade_sound(&mut self, ent: usize) {
        // The engine's own draw, which the frame trace leaves out as the original does.
        let sample = match self.eng.random.random_long(0, 3) {
            0 => "player/pl_wade1.wav",
            1 => "player/pl_wade2.wav",
            2 => "player/pl_wade3.wav",
            3 => "player/pl_wade4.wav",
            _ => unreachable!("RandomLong(0, 3) returned outside its range"),
        };
        self.eng
            .engine_sound(ent as u16, CHAN_BODY, sample, 1.0, ATTN_NORM, 0, PITCH_NORM);
    }

    /// MOVETYPE_STEP and PUSHSTEP. A monster
    /// falls under gravity unless it flies, swims in water, or is in water. It slows by
    /// friction on the ground, slides with FlyMove, and rests on a solid floor.
    fn physics_step(&mut self, ent: usize) {
        self.water_move(ent);
        let ft = self.frametime;
        self.check_velocity(ent);

        let wasonground = self.ent(ent).flags & FL_ONGROUND != 0;
        let inwater = self.check_water(ent);

        let v = self.ent(ent);
        if v.flags & FL_FLOAT != 0 && v.waterlevel > 0 {
            let skin = v.skin;
            let buoyancy = (F80::from(self.submerged(ent)) * skin * ft).to_f32();
            self.add_gravity(ent);
            self.ent_mut(ent).velocity[2] += buoyancy;
        }

        // Add gravity, except for a flier, or a swimmer that is in water.
        let v = self.ent(ent);
        if !wasonground
            && v.flags & FL_FLY == 0
            && (v.flags & FL_SWIM == 0 || v.waterlevel <= 0)
            && !inwater
        {
            self.add_gravity(ent);
        }

        let v = self.ent(ent);
        if !is_zero(v.velocity) || !is_zero(v.basevelocity) {
            self.ent_mut(ent).flags &= !FL_ONGROUND;

            // Friction. A dead monster that is not fully on the ground slides.
            let mut slowed = F80::from(1.0);
            if wasonground && (self.ent(ent).health > 0.0 || monster_move::check_bottom(self, ent))
            {
                let [x, y, _] = self.ent(ent).velocity.map(f64::from);
                let speed = f64::from((x * x + y * y).sqrt() as f32);
                if speed != 0.0 {
                    let friction =
                        f64::from(self.movevars.friction) * f64::from(self.ent(ent).friction);
                    self.ent_mut(ent).friction = 1.0;
                    let stopspeed = f64::from(self.movevars.stopspeed);
                    let control = if speed < stopspeed { stopspeed } else { speed };
                    let drop = F80::from(ft) * control * friction;
                    let newspeed = (F80::from(speed) - drop).to_f32();
                    slowed = F80::from(if newspeed < 0.0 { 0.0 } else { newspeed }) / speed;
                }
            }

            // The base velocity is added before the slowed velocity is stored.
            let v = self.ent_mut(ent);
            for i in 0..2 {
                v.velocity[i] = (slowed * v.velocity[i] + v.basevelocity[i]).to_f32();
            }
            v.velocity[2] += v.basevelocity[2];
            self.check_velocity(ent);

            self.fly_move(ent, ft as f32, 1.0);
            self.check_velocity(ent);

            let v = self.ent_mut(ent);
            v.velocity = vector_sub(v.velocity, v.basevelocity);
            self.check_velocity(ent);

            self.check_solid_ground(ent);
            self.link(ent);
        } else if *self.eng.force_retouch != 0.0 {
            // Nothing moves, but a forced retouch still touches what the box is in.
            let v = self.ent(ent);
            let clip = v.flags & FL_MONSTERCLIP != 0;
            let trace = self.sv_move(ent, v.origin, v.mins, v.maxs, v.origin, MOVE_NORMAL, clip);
            if let (true, Some(hit)) = (trace.fraction < 1.0 || trace.start_solid, trace.ent) {
                self.impact(ent, usize::from(hit), &trace);
            }
        }

        // Regular thinking, then the water transition.
        self.run_think(ent);
        self.check_water_transition(ent);
    }

    /// an edict that does not move only thinks.
    fn physics_none(&mut self, ent: usize) {
        self.run_think(ent);
    }

    /// : the edict sits at its aiment's origin
    /// plus `v_angle`, and copies its angles.
    fn physics_follow(&mut self, ent: usize) {
        if !self.run_think(ent) {
            return;
        }
        let Some(parent) = self.ent(ent).aiment else {
            let classname = &self.ent(ent).classname;
            let line = format!("{classname} movetype FOLLOW with NULL aiment\n");
            self.eng.cvars.con_dprintf(&line);
            self.ent_mut(ent).movetype = MOVETYPE_NONE;
            return;
        };
        let parent = self.ent(usize::from(parent));
        let (origin, angles) = (parent.origin, parent.angles);
        let v = self.ent_mut(ent);
        v.origin = [
            origin[0] + v.v_angle[0],
            origin[1] + v.v_angle[1],
            origin[2] + v.v_angle[2],
        ];
        v.angles = angles;
        self.link(ent);
    }

    /// : moves with no collision, and relinks
    /// without touching triggers.
    fn physics_noclip(&mut self, ent: usize) {
        if !self.run_think(ent) {
            return;
        }
        let ft = self.frametime as f32;
        let v = self.ent_mut(ent);
        v.origin = vector_ma(v.origin, ft, v.velocity);
        v.angles = vector_ma(v.angles, ft, v.avelocity);
        self.link_no_touch(ent);
    }

    /// The start SV_Physics_Toss and SV_Physics_Bounce share: the water, the think, and the
    /// rest test. Returns false when the edict is gone or at rest.
    fn start_fall(&mut self, ent: usize) -> bool {
        self.check_water(ent);
        if !self.run_think(ent) {
            return false;
        }

        let v = self.ent(ent);
        let ground_blocks = match v.groundentity {
            None => true,
            Some(g) => self.ent(usize::from(g)).flags & (FL_MONSTER | FL_CLIENT) != 0,
        };
        if v.velocity[2] > 0.0 || ground_blocks {
            self.ent_mut(ent).flags &= !FL_ONGROUND;
        }

        // On the ground and not moving: nothing to do.
        let v = self.ent_mut(ent);
        if v.flags & FL_ONGROUND != 0 && is_zero(v.velocity) {
            v.avelocity = [0.0; 3];
            if is_zero(v.basevelocity) {
                return false;
            }
        }
        self.check_velocity(ent);
        true
    }

    /// Toss movement: the body slides with FlyMove until it lands on something.
    fn physics_toss(&mut self, ent: usize) {
        if !self.start_fall(ent) {
            return;
        }
        self.add_gravity(ent);

        let ft = self.frametime as f32;
        let v = self.ent_mut(ent);
        v.angles = vector_ma(v.angles, ft, v.avelocity);

        // The base velocity rides along for this move only.
        v.velocity = vector_add(v.velocity, v.basevelocity);
        self.check_velocity(ent);

        self.fly_move(ent, ft, 1.1);
        self.check_velocity(ent);

        let v = self.ent_mut(ent);
        v.velocity = vector_sub(v.velocity, v.basevelocity);
        self.check_velocity(ent);

        self.check_solid_ground(ent);
        self.link(ent);
        self.check_water_transition(ent);
    }

    /// which also serves FLY, FLYMISSILE
    /// and BOUNCEMISSILE. Bounce and fly movement; the body rests when it is on the ground.
    fn physics_bounce(&mut self, ent: usize) {
        if !self.start_fall(ent) {
            return;
        }
        if !matches!(
            self.ent(ent).movetype,
            MOVETYPE_FLY | MOVETYPE_FLYMISSILE | MOVETYPE_BOUNCEMISSILE
        ) {
            self.add_gravity(ent);
        }

        let ft = self.frametime as f32;
        let v = self.ent_mut(ent);
        v.angles = vector_ma(v.angles, ft, v.avelocity);

        // Move the origin. The base velocity rides along for this push only.
        v.velocity = vector_add(v.velocity, v.basevelocity);
        self.check_velocity(ent);
        let velocity = self.ent(ent).velocity;
        let mv = vector_scale(velocity, ft);
        let v = self.ent_mut(ent);
        v.velocity = vector_sub(v.velocity, v.basevelocity);

        let trace = self.push_entity(ent, mv);
        self.check_velocity(ent);

        // Trapped in solid: stop dead.
        if trace.all_solid {
            let v = self.ent_mut(ent);
            v.avelocity = [0.0; 3];
            v.velocity = [0.0; 3];
            return;
        }

        // Covered the whole distance.
        if trace.fraction == 1.0 {
            self.check_water_transition(ent);
            return;
        }

        if self.eng.edicts.edicts[ent].free {
            return;
        }

        let backoff = match self.ent(ent).movetype {
            MOVETYPE_BOUNCE => 2.0 - self.ent(ent).friction,
            MOVETYPE_BOUNCEMISSILE => 2.0,
            _ => 1.0,
        };
        let velocity = self.ent(ent).velocity;
        self.ent_mut(ent).velocity = clip_velocity(velocity, trace.plane_normal, backoff);

        // Stop if on the ground.
        if trace.plane_normal[2] > 0.7 {
            let velocity = self.ent(ent).velocity;
            let basevelocity = self.ent(ent).basevelocity;
            let mv = vector_add(velocity, basevelocity);
            let vel = dot(mv, mv);

            // Rolling on the ground: static friction.
            if F80::from(self.gravity) * self.frametime > mv[2] {
                let v = self.ent_mut(ent);
                v.flags |= FL_ONGROUND;
                v.velocity[2] = 0.0;
                v.groundentity = trace.ent;
            }

            let movetype = self.ent(ent).movetype;
            let bounces = movetype == MOVETYPE_BOUNCE || movetype == MOVETYPE_BOUNCEMISSILE;
            if vel < 900.0 || !bounces {
                let v = self.ent_mut(ent);
                v.flags |= FL_ONGROUND;
                v.groundentity = trace.ent;
                v.velocity = [0.0; 3];
                v.avelocity = [0.0; 3];
            } else {
                let left = F80::from(1.0) - trace.fraction;
                let scale = (left * self.frametime * 0.9f32).to_f32();
                let velocity = self.ent(ent).velocity;
                let basevelocity = self.ent(ent).basevelocity;
                let mv = vector_ma(vector_scale(velocity, scale), scale, basevelocity);
                self.push_entity(ent, mv);
                if self.eng.edicts.edicts[ent].free {
                    return;
                }
            }
        }

        self.check_water_transition(ent);
    }
}

/// IS_NAN: every exponent bit set, so an infinity counts too.
fn is_nan(x: f32) -> bool {
    !x.is_finite()
}

/// The (x, y) of the four corners of the box, in the order the engine's loops take them.
fn corners(mins: [f32; 3], maxs: [f32; 3]) -> [[f32; 2]; 4] {
    [
        [mins[0], mins[1]],
        [mins[0], maxs[1]],
        [maxs[0], mins[1]],
        [maxs[0], maxs[1]],
    ]
}

/// The height one unit under the box of an edict at `origin`, rounded once.
fn one_below(origin: f32, mins: f32) -> f32 {
    (f64::from(origin) + f64::from(mins) - 1.0) as f32
}

/// VectorIsZero.
fn is_zero(v: [f32; 3]) -> bool {
    v == [0.0; 3]
}

fn vector_add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn vector_sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn vector_scale(a: [f32; 3], scale: f32) -> [f32; 3] {
    [a[0] * scale, a[1] * scale, a[2] * scale]
}

/// True for the contents that count as water in SV_CheckWater.
fn in_water(cont: i32) -> bool {
    cont <= CONTENTS_WATER && cont > CONTENTS_TRANSLUCENT
}

/// : `input` slid off the plane `normal`.
pub(crate) fn clip_velocity(input: [f32; 3], normal: [f32; 3], overbounce: f32) -> [f32; 3] {
    let backoff = f64::from(dot(input, normal)) * f64::from(overbounce);
    std::array::from_fn(|i| {
        let out = f64::from(input[i]) - f64::from(normal[i]) * backoff;
        if out > -f64::from(STOP_EPSILON) && out < f64::from(STOP_EPSILON) {
            0.0
        } else {
            out as f32
        }
    })
}

// The original build that these compare with is a Linux program.
#[cfg(test)]
#[cfg(unix)]
pub(crate) mod replay;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connect::SlotPool;
    use crate::edict::{EdictTable, FL_KILLME, MOVETYPE_NONE, SOLID_BBOX};
    use crate::messages::MsgQueues;
    use crate::precache::{precache_sound, Precache};
    use crate::sound::{build_sound_msg, Sound};
    use crate::spawn::{GameHooks, GameSide};
    use gs_hooks::surface::{ClientData, EngineApi};

    /// The map the world tests use.
    fn testroom() -> Bsp {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/maps/testroom.bsp"
        );
        Bsp::parse(&std::fs::read(path).expect("testroom.bsp")).expect("testroom parses")
    }

    /// A game whose Think records `(ent, gpGlobals->time)`, whose Touch records
    /// `(touched, other, trace fraction)`, whose Blocked records `(pusher, other)`, and
    /// which marks thinkers FL_KILLME when `kill`.
    #[derive(Default)]
    struct Recorder {
        thinks: Vec<(u16, f32)>,
        touches: Vec<(u16, u16, f32)>,
        blocks: Vec<(u16, u16)>,
        block_traces: Vec<TraceResult>,
        released: Vec<u16>,
        turn_pusher: Option<u16>,
        move_pusher: Option<u16>,
        turn_on: Option<u16>,
        kill: bool,
    }

    impl gs_hooks::surface::GameView for Recorder {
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

    impl gs_hooks::save::SaveGame for Recorder {}

    impl GameDll for Recorder {
        fn client_connect(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _name: &str) -> bool {
            true
        }
        fn touch(&mut self, eng: &mut dyn EngineApi, touched: u16, other: u16) {
            self.touches
                .push((touched, other, eng.global_trace().fraction));
            if let Some(pusher) = self.turn_pusher {
                eng.ent_mut(pusher).expect("the pusher is live").angles[1] = 42.0;
            }
            if let Some(pusher) = self.move_pusher {
                eng.ent_mut(pusher).expect("the pusher is live").origin[0] = 42.0;
            }
        }
        fn blocked(&mut self, eng: &mut dyn EngineApi, pusher: u16, other: u16) {
            self.blocks.push((pusher, other));
            self.block_traces.push(eng.global_trace());
        }
        fn client_command(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _cmd: &str) -> bool {
            false
        }
        fn client_data(
            &mut self,
            _eng: &mut dyn EngineApi,
            _ent: u16,
            _send_weapons: bool,
        ) -> ClientData {
            ClientData::default()
        }
        fn client_put_in_server(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
        fn release_entity_private_data(&mut self, _eng: &mut dyn EngineApi, ent: u16) {
            self.released.push(ent);
        }
        fn client_disconnect(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
        fn client_user_info_changed(
            &mut self,
            _eng: &mut dyn EngineApi,
            _ent: u16,
            _info: &str,
        ) -> Option<String> {
            None
        }
        fn think(&mut self, eng: &mut dyn EngineApi, ent: u16) {
            self.thinks.push((ent, eng.time()));
            if self.kill {
                if let Some(v) = eng.ent_mut(ent) {
                    v.flags |= FL_KILLME;
                }
            }
        }
        fn start_frame(&mut self, eng: &mut dyn EngineApi) {
            if let Some(trigger) = self.turn_on.take() {
                let origin = eng.ent(trigger).expect("the trigger is live").origin;
                eng.ent_mut(trigger).expect("the trigger is live").solid = SOLID_TRIGGER;
                eng.increment_force_retouch();
                eng.set_origin(trigger, origin);
            }
        }
        fn player_pre_think(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
        fn player_post_think(&mut self, _eng: &mut dyn EngineApi, _ent: u16) {}
        fn key_value(&mut self, _eng: &mut dyn EngineApi, _ent: u16, _key: &str, _value: &str) {}
        fn spawn(&mut self, _eng: &mut dyn EngineApi, _ent: u16) -> bool {
            true
        }
        fn server_activate(&mut self, _eng: &mut dyn EngineApi, _max_clients: u8) {}
        fn setup_visibility(
            &mut self,
            _eng: &mut dyn EngineApi,
            _view: u16,
            _client: u16,
        ) -> Option<[f32; 3]> {
            None
        }
    }

    fn side(kill: bool) -> GameSide<Recorder> {
        GameSide {
            engine_hooks: Default::default(),
            random: crate::random::EngineRandom::from_idum(-1),
            game: Recorder {
                kill,
                ..Recorder::default()
            },
            hooks: GameHooks::default(),
            cvars: crate::cvars::Cvars::engine(),
        }
    }

    /// Runs `f` on a physics state over `edicts` at server time `time`, with the test map.
    fn with_phys<R>(
        edicts: &mut EdictTable,
        game: &mut GameSide<Recorder>,
        time: f64,
        f: impl FnOnce(&mut Phys<'_, '_, Recorder>) -> R,
    ) -> R {
        with_phys_in(&testroom(), edicts, game, time, f)
    }

    fn with_phys_in<R>(
        bsp: &Bsp,
        edicts: &mut EdictTable,
        game: &mut GameSide<Recorder>,
        time: f64,
        f: impl FnOnce(&mut Phys<'_, '_, Recorder>) -> R,
    ) -> R {
        let mut msgs = MsgQueues::new(2);
        let mut precache = Precache::default();
        let mut force_retouch = 0.0;
        let mut active = [true, false];
        let mut eng = SignonApi {
            hooks: &Default::default(),
            random: &mut crate::random::EngineRandom::from_idum(-1),
            files: None,
            edicts,
            msgs: &mut msgs,
            precache: &mut precache,
            events: &mut crate::events::EventState::new(2, None),
            cvars: &mut crate::cvars::Cvars::engine(),
            user_msgs: &[],
            world: Some(bsp),
            max_clients: 2,
            infos: &mut [],
            server_cmds: &mut Vec::new(),
            execute: false,
            map: "",
            spawncount: 0,
            last_changelevel: &mut 0,
            server_active: true,
            pm: &mut gs_pm::PmStatics::default(),
            slots: &SlotPool::default(),
            active: &mut active,
            time,
            gtime: time as f32,
            force_retouch: &mut force_retouch,
            frametime: 0.0,
            global_trace: TraceResult::default(),
            paused: false,
        };
        let mut scratch = PhysScratch::default();
        let mut p = Phys {
            eng: &mut eng,
            game: game.by_ref(),
            bsp,
            movevars: &Movevars::defaults(),
            gravity: 800.0,
            maxvelocity: 2000.0,
            time,
            frametime: 0.1,
            scratch: &mut scratch,
        };
        f(&mut p)
    }

    /// One edict in slot 3 (after the two client slots) with MOVETYPE_NONE and `nextthink`.
    fn table_with(nextthink: f32) -> (EdictTable, usize) {
        let mut edicts = EdictTable::new(2, 16);
        let ent = edicts.alloc(10.0).expect("a slot");
        edicts.edicts[ent].v.movetype = MOVETYPE_NONE;
        edicts.edicts[ent].v.nextthink = nextthink;
        (edicts, ent)
    }

    /// One SV_Physics movetype step for `ent` at server time `time`.
    fn step(edicts: &mut EdictTable, game: &mut GameSide<Recorder>, ent: usize, time: f64) {
        with_phys(edicts, game, time, |p| p.run_movetype(ent));
    }

    #[test]
    fn think_runs_once_when_nextthink_falls_in_this_frame() {
        // Frame time 10.0, host_frametime 0.1: the window is (10.0, 10.1].
        let (mut edicts, ent) = table_with(10.05);
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);
        assert_eq!(game.game.thinks, vec![(ent as u16, 10.05)]);
        assert_eq!(edicts.edicts[ent].v.nextthink, 0.0, "the think is spent");
        step(&mut edicts, &mut game, ent, 10.1);
        assert_eq!(
            game.game.thinks.len(),
            1,
            "a spent think does not run again"
        );
    }

    #[test]
    fn think_later_than_this_frame_waits() {
        let (mut edicts, ent) = table_with(10.2);
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);
        assert!(game.game.thinks.is_empty());
        assert_eq!(edicts.edicts[ent].v.nextthink, 10.2);
    }

    #[test]
    fn no_nextthink_never_thinks() {
        let (mut edicts, ent) = table_with(0.0);
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);
        assert!(game.game.thinks.is_empty());
    }

    #[test]
    fn a_think_in_the_past_runs_at_the_frame_time() {
        let (mut edicts, ent) = table_with(9.5);
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);
        assert_eq!(game.game.thinks, vec![(ent as u16, 10.0)]);
    }

    #[test]
    fn fl_killme_after_think_frees_and_the_slot_is_reused() {
        let (mut edicts, ent) = table_with(10.05);
        let serial = edicts.edicts[ent].serial;
        let mut game = side(true);
        step(&mut edicts, &mut game, ent, 10.0);
        assert_eq!(game.game.thinks.len(), 1);
        assert!(edicts.edicts[ent].free, "FL_KILLME frees the edict");
        assert_eq!(
            game.game.released,
            vec![ent as u16],
            "ED_Free releases the game's private data before the edict is reused"
        );
        assert_ne!(
            edicts.edicts[ent].serial, serial,
            "the free bumps the serial"
        );
        // Two seconds on, the freed slot is handed out again (ED_Alloc_internal).
        assert_eq!(edicts.alloc(12.5).expect("a slot"), ent);
    }

    #[test]
    fn fl_killme_set_before_the_frame_frees_without_a_think() {
        let (mut edicts, ent) = table_with(10.05);
        edicts.edicts[ent].v.flags |= FL_KILLME;
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);
        assert!(game.game.thinks.is_empty());
        assert!(edicts.edicts[ent].free);
        assert_eq!(game.game.released, vec![ent as u16]);
    }

    #[test]
    fn check_velocity_clamps_to_sv_maxvelocity() {
        let (mut edicts, ent) = table_with(0.0);
        edicts.edicts[ent].v.velocity = [5000.0, -5000.0, 10.0];
        let mut game = side(false);
        with_phys(&mut edicts, &mut game, 10.0, |p| p.check_velocity(ent));
        assert_eq!(edicts.edicts[ent].v.velocity, [2000.0, -2000.0, 10.0]);
    }

    #[test]
    fn add_gravity_pulls_down_by_gravity_times_frametime() {
        // gravity 0 means 1.0; 800 * 0.1 s = 80 units of fall per frame.
        let (mut edicts, ent) = table_with(0.0);
        let mut game = side(false);
        with_phys(&mut edicts, &mut game, 10.0, |p| p.add_gravity(ent));
        assert_eq!(edicts.edicts[ent].v.velocity[2], -80.0);
    }

    #[test]
    fn base_velocity_adds_half_a_frame_plus_one_when_no_flag() {
        // SV_CheckMovingGround: velocity += basevelocity * (0.1 * 0.5 + 1.0) = 100 * 1.05.
        let (mut edicts, ent) = table_with(0.0);
        edicts.edicts[ent].v.basevelocity = [100.0, 0.0, 0.0];
        let mut game = side(false);
        with_phys(&mut edicts, &mut game, 10.0, |p| p.check_moving_ground(ent));
        let v = &edicts.edicts[ent].v;
        assert!((v.velocity[0] - 105.0).abs() < 1e-4);
        assert_eq!(v.basevelocity, [0.0; 3]);
        assert_eq!(v.flags & FL_BASEVELOCITY, 0);
    }

    #[test]
    fn clip_velocity_slides_off_the_plane() {
        // Falling straight down onto a slope with normal (0.6, 0, 0.8):
        // backoff = dot((0,0,-10), n) = -8, out = in - n * backoff = (4.8, 0, -3.6).
        let out = clip_velocity([0.0, 0.0, -10.0], [0.6, 0.0, 0.8], 1.0);
        assert!((out[0] - 4.8).abs() < 1e-5);
        assert_eq!(out[1], 0.0);
        assert!((out[2] + 3.6).abs() < 1e-5);
        // A flat floor stops a falling body dead (the STOP_EPSILON snap).
        assert_eq!(
            clip_velocity([0.0, 0.0, -10.0], [0.0, 0.0, 1.0], 1.0),
            [0.0; 3]
        );
    }

    #[test]
    fn impact_touches_both_sides_in_original_order_with_the_trace_set() {
        let (mut edicts, a) = table_with(0.0);
        let b = edicts.alloc(10.0).expect("a slot");
        for e in [a, b] {
            edicts.edicts[e].v.solid = SOLID_BBOX;
        }
        let trace = WorldTrace {
            all_solid: false,
            start_solid: false,
            in_open: false,
            in_water: false,
            fraction: 0.25,
            end_pos: [0.0; 3],
            plane_normal: [0.0, 0.0, 1.0],
            plane_dist: 0.0,
            ent: Some(b as u16),
            hitgroup: 0,
        };
        let mut game = side(false);
        with_phys(&mut edicts, &mut game, 10.0, |p| p.impact(a, b, &trace));
        assert_eq!(
            game.game.touches,
            vec![(a as u16, b as u16, 0.25), (b as u16, a as u16, 0.25)]
        );

        // SOLID_NOT on the second side: only the first touches.
        edicts.edicts[b].v.solid = SOLID_NOT;
        let mut game = side(false);
        with_phys(&mut edicts, &mut game, 10.0, |p| p.impact(a, b, &trace));
        assert_eq!(game.game.touches, vec![(a as u16, b as u16, 0.25)]);

        // An edict marked FL_KILLME before the impact touches nothing.
        edicts.edicts[b].v.solid = SOLID_BBOX;
        edicts.edicts[a].v.flags |= FL_KILLME;
        let mut game = side(false);
        with_phys(&mut edicts, &mut game, 10.0, |p| p.impact(a, b, &trace));
        assert!(game.game.touches.is_empty());
    }

    #[test]
    fn set_group_mask_changes_the_group_rule_seen_by_physics_touches() {
        let (mut edicts, a) = table_with(0.0);
        let b = edicts.alloc(10.0).expect("a slot");
        for e in [a, b] {
            let v = &mut edicts.edicts[e].v;
            v.solid = SOLID_BBOX;
            v.groupinfo = 1;
        }
        let trace = WorldTrace {
            all_solid: false,
            start_solid: false,
            in_open: false,
            in_water: false,
            fraction: 0.0,
            end_pos: [0.0; 3],
            plane_normal: [0.0; 3],
            plane_dist: 0.0,
            ent: Some(b as u16),
            hitgroup: 0,
        };
        let mut game = side(false);
        with_phys(&mut edicts, &mut game, 10.0, |p| {
            p.eng.set_group_mask(0x40, world::GROUP_OP_NAND);
            p.impact(a, b, &trace);
        });
        assert!(
            game.game.touches.is_empty(),
            "a NAND group mask suppresses the callers' Touch callbacks"
        );
    }

    /// The box every test body uses.
    const MINS: [f32; 3] = [-16.0, -16.0, -24.0];
    const MAXS: [f32; 3] = [16.0, 16.0, 32.0];

    /// A solid body with `movetype` at `origin` in a fresh slot.
    fn body(edicts: &mut EdictTable, movetype: u8, origin: [f32; 3]) -> usize {
        let ent = edicts.alloc(10.0).expect("a slot");
        let v = &mut edicts.edicts[ent].v;
        v.movetype = movetype;
        v.solid = SOLID_BBOX;
        v.mins = MINS;
        v.maxs = MAXS;
        v.origin = origin;
        ent
    }

    /// Where a body whose origin is at (x, y, 1000) comes to rest on the testroom floor,
    /// or None when a trace down from there finds no floor.
    fn floor_at(bsp: &Bsp, edicts: &EdictTable, ent: usize, x: f32, y: f32) -> Option<[f32; 3]> {
        let t = world::sv_move_box(
            bsp,
            &[],
            edicts,
            [x, y, 1000.0],
            MINS,
            MAXS,
            [x, y, -1000.0],
            MOVE_NORMAL,
            ent,
            false,
        );
        (t.fraction < 1.0 && !t.start_solid).then_some(t.end_pos)
    }

    /// The first floor point on a 64-unit grid around the map origin.
    fn open_floor(bsp: &Bsp, edicts: &EdictTable, ent: usize) -> [f32; 3] {
        (-512..=512)
            .step_by(64)
            .flat_map(|x| (-512..=512).step_by(64).map(move |y| (x, y)))
            .find_map(|(x, y)| floor_at(bsp, edicts, ent, x as f32, y as f32))
            .expect("testroom has a floor on the grid")
    }

    #[test]
    fn a_toss_body_falls_to_the_floor_and_lands() {
        let bsp = testroom();
        let mut edicts = EdictTable::new(2, 16);
        let ent = body(&mut edicts, MOVETYPE_TOSS, [0.0; 3]);
        let rest = open_floor(&bsp, &edicts, ent);
        edicts.edicts[ent].v.origin = [rest[0], rest[1], rest[2] + 200.0];

        let mut game = side(false);
        for frame in 1..=40 {
            step(&mut edicts, &mut game, ent, 10.0 + 0.1 * f64::from(frame));
        }
        let v = &edicts.edicts[ent].v;
        assert!(v.flags & FL_ONGROUND != 0, "the body lands");
        assert_eq!(v.velocity, [0.0; 3], "a landed body stops");
        assert!((v.origin[2] - rest[2]).abs() < 0.5, "it rests on the floor");
    }

    #[test]
    fn a_bounce_body_keeps_its_speed_scaled_by_the_friction_backoff() {
        // friction 0.5 gives backoff 2 - 0.5 = 1.5. A body 1 unit over the floor falling at
        // 100 (gravity makes it 180 by the time it moves) clips to 180 - 1.5 * 180 = -90
        // going down, so it bounces up at 90.
        let bsp = testroom();
        let mut edicts = EdictTable::new(2, 16);
        let ent = body(&mut edicts, MOVETYPE_BOUNCE, [0.0; 3]);
        let rest = open_floor(&bsp, &edicts, ent);
        {
            let v = &mut edicts.edicts[ent].v;
            v.origin = [rest[0], rest[1], rest[2] + 1.0];
            v.velocity = [0.0, 0.0, -100.0];
            v.friction = 0.5;
        }
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);
        let v = &edicts.edicts[ent].v;
        assert!(
            (v.velocity[2] - 90.0).abs() < 0.5,
            "bounced at {}",
            v.velocity[2]
        );
        assert_eq!(v.flags & FL_ONGROUND, 0, "a bounce is not a landing");
    }

    #[test]
    fn a_fly_body_moves_in_a_straight_line_without_gravity() {
        let bsp = testroom();
        let mut edicts = EdictTable::new(2, 16);
        let ent = body(&mut edicts, MOVETYPE_FLY, [0.0; 3]);
        let rest = open_floor(&bsp, &edicts, ent);
        let start = [rest[0], rest[1], rest[2] + 100.0];
        {
            let v = &mut edicts.edicts[ent].v;
            v.origin = start;
            v.velocity = [100.0, 0.0, 0.0];
        }
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);
        let origin = edicts.edicts[ent].v.origin;
        assert!(
            (origin[0] - (start[0] + 10.0)).abs() < 1e-3,
            "x moved 10: {origin:?}"
        );
        assert_eq!(origin[1..], start[1..], "y and z stay put");
    }

    /// The pool brush of watertest.bsp, centered on the origin, z from -80 to -16.
    fn watertest() -> Bsp {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/maps/watertest.bsp"
        );
        Bsp::parse(&std::fs::read(path).expect("watertest.bsp")).expect("watertest parses")
    }

    /// The map with a func_ladder brush submodel, used as a SOLID_NOT water volume below.
    fn laddertest() -> Bsp {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/maps/laddertest.bsp"
        );
        Bsp::parse(&std::fs::read(path).expect("laddertest.bsp")).expect("laddertest parses")
    }

    #[test]
    fn check_water_sets_the_level_and_type_from_the_pool_under_the_body() {
        let bsp = watertest();
        let mut edicts = EdictTable::new(2, 16);
        let sunk = body(&mut edicts, MOVETYPE_STEP, [0.0, 0.0, -48.0]);
        let dry = body(&mut edicts, MOVETYPE_STEP, [0.0, 0.0, 100.0]);
        for ent in [sunk, dry] {
            let v = &mut edicts.edicts[ent].v;
            let (absmin, absmax) = (vector_add(v.origin, v.mins), vector_add(v.origin, v.maxs));
            v.absmin = absmin;
            v.absmax = absmax;
        }

        let mut game = side(false);
        let (sunk_wet, dry_wet) = with_phys_in(&bsp, &mut edicts, &mut game, 10.0, |p| {
            (p.check_water(sunk), p.check_water(dry))
        });
        assert!(sunk_wet, "the sunk body is in water to its waist");
        let v = &edicts.edicts[sunk].v;
        assert_eq!((v.waterlevel, v.watertype), (3, CONTENTS_WATER));
        assert!(!dry_wet);
        let v = &edicts.edicts[dry].v;
        assert_eq!((v.waterlevel, v.watertype), (0, CONTENTS_EMPTY));
    }

    #[test]
    fn check_water_replaces_a_stale_group_mask_with_the_probing_entity_group() {
        let bsp = laddertest();
        let mut edicts = EdictTable::new(2, 16);
        // The func_ladder brush is in empty world space at this point. Treating it as a
        // SOLID_NOT water brush makes its group filter decide whether CheckWater sees water.
        let probe = body(&mut edicts, MOVETYPE_STEP, [0.0, 248.0, 104.0]);
        let water = edicts.alloc(10.0).expect("a slot");
        {
            let v = &mut edicts.edicts[probe].v;
            v.groupinfo = 1;
            v.absmin = vector_add(v.origin, v.mins);
            v.absmax = vector_add(v.origin, v.maxs);
        }
        {
            let v = &mut edicts.edicts[water].v;
            v.solid = SOLID_NOT;
            v.skin = CONTENTS_WATER;
            // Model slot 2 is func_ladder's brush submodel 1 (x -64..64, y 240..256,
            // z 0..160); skin below -1 keeps this SOLID_NOT edict linked.
            v.modelindex = 2;
            v.mins = [-64.0, 240.0, 0.0];
            v.maxs = [64.0, 256.0, 160.0];
            v.groupinfo = 1;
        }

        let mut game = side(false);
        with_phys_in(&bsp, &mut edicts, &mut game, 10.0, |p| {
            p.eng
                .precache
                .models
                .push_raw("maps/laddertest.bsp".into(), 0)
                .expect("world model slot");
            p.eng
                .precache
                .models
                .push_raw("*1".into(), 0)
                .expect("func_ladder model slot");
            p.link(water);

            p.eng.set_group_mask(0x40, 0);
            assert!(p.check_water(probe));
            let v = p.ent(probe);
            assert_eq!((v.waterlevel, v.watertype), (3, CONTENTS_WATER));
            assert_eq!(p.eng.msgs.groupmask, 1, "the probe replaced the stale mask");
        });
    }

    #[test]
    fn physics_step_uses_the_previous_waterlevel_for_wade_damping_before_check_water() {
        let bsp = testroom();
        let mut edicts = EdictTable::new(2, 16);
        let ent = body(&mut edicts, MOVETYPE_STEP, [0.0, 0.0, 100.0]);
        let start_velocity = f32::from_bits(0x3f80_d889);
        {
            let v = &mut edicts.edicts[ent].v;
            v.health = 100.0;
            v.waterlevel = 1;
            v.watertype = CONTENTS_WATER;
            v.velocity = [start_velocity, 0.0, 0.0];
            v.absmin = vector_add(v.origin, v.mins);
            v.absmax = vector_add(v.origin, v.maxs);
        }
        let mut game = side(false);
        with_phys_in(&bsp, &mut edicts, &mut game, 10.0, |p| {
            const WADES: [&str; 4] = [
                "player/pl_wade1.wav",
                "player/pl_wade2.wav",
                "player/pl_wade3.wav",
                "player/pl_wade4.wav",
            ];
            for sample in WADES {
                precache_sound(&mut p.eng.precache.sounds, true, sample).expect("precache wade");
            }
            p.eng.edicts.edicts[1].v.origin = p.ent(ent).origin;
            let mut expected_rng = p.eng.random.clone();
            let picked = expected_rng.random_long(0, 3) as usize;
            let next = expected_rng.random_long(-999, 999);

            p.physics_step(ent);

            let v = p.ent(ent);
            assert_ne!(v.flags & FL_INWATER, 0);
            assert_eq!(v.dmgtime, 0.0);
            // VectorMA receives a float scale in the original. Rounding that scale before the
            // multiply makes this differ by one ulp from the former f64 calculation.
            assert_eq!(v.velocity[0].to_bits(), 0x3f6d_138c);
            let f64_scale_result =
                (f64::from(start_velocity) + (-0.8 * 1.0 * 0.1) * f64::from(start_velocity)) as f32;
            assert_ne!(v.velocity[0], f64_scale_result);
            assert_eq!((v.waterlevel, v.watertype), (0, CONTENTS_EMPTY));
            let sound = p.eng.msgs.unreliable(0).expect("a sound");
            let expected = build_sound_msg(
                &Sound {
                    ent,
                    channel: CHAN_BODY,
                    sample: WADES[picked],
                    volume: 255,
                    attenuation: ATTN_NORM,
                    flags: 0,
                    pitch: PITCH_NORM,
                    origin: [0.0, 0.0, 104.0],
                },
                crate::sound::precached(&p.eng.precache.sounds),
            )
            .expect("the wade sound is precached");
            assert_eq!(sound, expected, "one CHAN_BODY wade sound is multicast");
            assert_eq!(
                p.eng.random_long(-999, 999),
                next,
                "exactly one random draw"
            );
        });
    }

    #[test]
    fn lava_damage_interval_uses_the_f32_literal() {
        // This is just below an f32 rounding boundary after adding 0.2.  The f32 literal
        // crosses it; a double 0.2 does not.
        let time = 0.8000000595;
        let (mut edicts, ent) = table_with(0.0);
        {
            let v = &mut edicts.edicts[ent].v;
            v.waterlevel = 1;
            v.watertype = CONTENTS_LAVA;
            v.flags |= FL_INWATER;
        }
        let mut game = side(false);
        with_phys(&mut edicts, &mut game, time, |p| {
            p.water_move(ent);
            let f32_literal = (time + f64::from(0.2f32)) as f32;
            let f64_literal = (time + 0.2) as f32;
            assert_eq!(p.ent(ent).dmgtime, f32_literal);
            assert_ne!(f32_literal, f64_literal);
        });
    }

    #[test]
    fn a_step_body_in_the_air_falls_and_lands_on_the_floor() {
        let bsp = testroom();
        let mut edicts = EdictTable::new(2, 16);
        let ent = body(&mut edicts, MOVETYPE_STEP, [0.0; 3]);
        edicts.edicts[ent].v.health = 100.0;
        let rest = open_floor(&bsp, &edicts, ent);
        edicts.edicts[ent].v.origin = [rest[0], rest[1], rest[2] + 200.0];

        let mut game = side(false);
        for frame in 1..=40 {
            step(&mut edicts, &mut game, ent, 10.0 + 0.1 * f64::from(frame));
        }
        let v = &edicts.edicts[ent].v;
        assert!(v.flags & FL_ONGROUND != 0, "the body lands");
        assert!(
            (v.origin[2] - rest[2]).abs() < 0.5,
            "it rests on the floor at {}",
            rest[2]
        );
    }

    #[test]
    fn a_step_body_on_the_ground_slows_by_friction_with_the_stop_speed_floor() {
        // speed 100 is at sv_stopspeed, so control is 100: 100 - 0.1 * 100 * (4 * 1.0) = 60.
        let bsp = testroom();
        let mut edicts = EdictTable::new(2, 16);
        let ent = body(&mut edicts, MOVETYPE_STEP, [0.0; 3]);
        let rest = open_floor(&bsp, &edicts, ent);
        {
            let v = &mut edicts.edicts[ent].v;
            v.origin = rest;
            v.health = 100.0;
            v.flags |= FL_ONGROUND;
            v.velocity = [100.0, 0.0, 0.0];
            v.friction = 1.0;
        }
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);
        let v = &edicts.edicts[ent].v;
        assert!(
            (v.velocity[0] - 60.0).abs() < 1e-3,
            "slowed to {}",
            v.velocity[0]
        );
        assert_eq!(v.friction, 1.0, "the entity friction is reset each frame");
    }

    #[test]
    fn a_fly_flagged_step_body_does_not_fall() {
        let bsp = testroom();
        let mut edicts = EdictTable::new(2, 16);
        let ent = body(&mut edicts, MOVETYPE_STEP, [0.0; 3]);
        let rest = open_floor(&bsp, &edicts, ent);
        let start = [rest[0], rest[1], rest[2] + 100.0];
        {
            let v = &mut edicts.edicts[ent].v;
            v.origin = start;
            v.health = 100.0;
            v.flags |= FL_FLY;
        }
        let mut game = side(false);
        for frame in 1..=10 {
            step(&mut edicts, &mut game, ent, 10.0 + 0.1 * f64::from(frame));
        }
        assert_eq!(edicts.edicts[ent].v.origin, start);
    }

    #[test]
    fn a_follow_body_sits_at_its_parents_origin_plus_v_angle() {
        let mut edicts = EdictTable::new(2, 16);
        let parent = body(&mut edicts, MOVETYPE_NONE, [100.0, 200.0, 300.0]);
        edicts.edicts[parent].v.angles = [0.0, 90.0, 0.0];
        let child = body(&mut edicts, MOVETYPE_FOLLOW, [0.0; 3]);
        {
            let v = &mut edicts.edicts[child].v;
            v.aiment = Some(parent as u16);
            v.v_angle = [1.0, 2.0, 3.0];
        }
        let mut game = side(false);
        step(&mut edicts, &mut game, child, 10.0);
        let v = &edicts.edicts[child].v;
        assert_eq!(v.origin, [101.0, 202.0, 303.0]);
        assert_eq!(v.angles, [0.0, 90.0, 0.0]);
    }

    #[test]
    fn a_follow_body_with_no_aiment_becomes_movetype_none() {
        let mut edicts = EdictTable::new(2, 16);
        let ent = body(&mut edicts, MOVETYPE_FOLLOW, [5.0, 6.0, 7.0]);
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);
        assert_eq!(edicts.edicts[ent].v.movetype, MOVETYPE_NONE);
        assert_eq!(edicts.edicts[ent].v.origin, [5.0, 6.0, 7.0]);
    }

    #[test]
    fn a_noclip_body_moves_through_solid_and_turns_at_avelocity() {
        // Far outside the map, where a traced move would be stopped by the rock.
        let mut edicts = EdictTable::new(2, 16);
        let ent = body(&mut edicts, MOVETYPE_NOCLIP, [5000.0, 5000.0, 5000.0]);
        {
            let v = &mut edicts.edicts[ent].v;
            v.velocity = [100.0, 0.0, 0.0];
            v.avelocity = [0.0, 90.0, 0.0];
        }
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);
        let v = &edicts.edicts[ent].v;
        assert_eq!(v.origin, [5010.0, 5000.0, 5000.0]);
        assert!((v.angles[1] - 9.0).abs() < 1e-3, "yaw {}", v.angles[1]);
    }

    /// One whole SV_Physics frame over `edicts` at server time `time`.
    fn sv_frame(
        edicts: &mut EdictTable,
        game: &mut GameSide<Recorder>,
        force_retouch: &mut f32,
        time: f64,
    ) {
        let bsp = testroom();
        let mut msgs = MsgQueues::new(2);
        let mut precache = Precache::default();
        let mut active = [false, false];
        let mut eng = SignonApi {
            hooks: &Default::default(),
            random: &mut crate::random::EngineRandom::from_idum(-1),
            files: None,
            edicts,
            msgs: &mut msgs,
            precache: &mut precache,
            events: &mut crate::events::EventState::new(2, None),
            cvars: &mut crate::cvars::Cvars::engine(),
            user_msgs: &[],
            world: Some(&bsp),
            max_clients: 2,
            infos: &mut [],
            server_cmds: &mut Vec::new(),
            execute: false,
            map: "",
            spawncount: 0,
            last_changelevel: &mut 0,
            server_active: true,
            pm: &mut gs_pm::PmStatics::default(),
            slots: &SlotPool::default(),
            active: &mut active,
            time,
            gtime: time as f32,
            force_retouch,
            frametime: 0.0,
            global_trace: TraceResult::default(),
            paused: false,
        };
        sv_physics(
            &mut eng,
            game.by_ref(),
            &bsp,
            &Movevars::defaults(),
            &mut PhysScratch::default(),
            time,
            1.0,
            0.1,
        );
    }

    /// A brush on MOVETYPE_PUSH at `origin`. It is not linked: an empty SOLID_BSP brush has
    /// no model, so nothing traces against it. Its box is set by hand.
    fn pusher(edicts: &mut EdictTable, origin: [f32; 3]) -> usize {
        let ent = body(edicts, MOVETYPE_PUSH, origin);
        let v = &mut edicts.edicts[ent].v;
        v.solid = SOLID_BSP;
        v.absmin = vector_add(origin, MINS);
        v.absmax = vector_add(origin, MAXS);
        v.nextthink = 100.0;
        v.ltime = 10.0;
        ent
    }

    #[test]
    fn a_pusher_moves_by_velocity_times_movetime_and_advances_ltime() {
        let mut edicts = EdictTable::new(2, 16);
        let ent = pusher(&mut edicts, [100.0, 200.0, 300.0]);
        edicts.edicts[ent].v.velocity = [100.0, 0.0, 0.0];
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);
        let v = &edicts.edicts[ent].v;
        // movetime is host_frametime, 0.1 s: 100 * 0.1 = 10 units.
        assert!((v.origin[0] - 110.0).abs() < 1e-3, "x {}", v.origin[0]);
        assert_eq!(v.origin[1..], [200.0, 300.0]);
        assert!((v.ltime - 10.1).abs() < 1e-5, "ltime {}", v.ltime);
        assert!(game.game.thinks.is_empty(), "the think is far off");
    }

    #[test]
    fn a_think_inside_the_move_runs_after_the_move_with_gtime_at_the_frame_time() {
        // nextthink 10.0625 falls inside this frame: the brush moves for movetime 0.0625
        // (exact in binary), so it ends at ltime 10.0625, where the think runs.
        let mut edicts = EdictTable::new(2, 16);
        let ent = pusher(&mut edicts, [100.0, 200.0, 300.0]);
        {
            let v = &mut edicts.edicts[ent].v;
            v.velocity = [64.0, 0.0, 0.0];
            v.nextthink = 10.0625;
        }
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);
        let v = &edicts.edicts[ent].v;
        assert_eq!(v.origin[0], 104.0);
        assert_eq!(v.ltime, 10.0625);
        assert_eq!(v.nextthink, 0.0, "the think is spent");
        // gpGlobals->time is g_psv.time, as the original sets it before pfnThink.
        assert_eq!(game.game.thinks, vec![(ent as u16, 10.0)]);
    }

    #[test]
    fn a_rider_standing_on_a_moving_pusher_moves_with_it() {
        let bsp = testroom();
        let mut edicts = EdictTable::new(2, 16);
        let ent = pusher(&mut edicts, [0.0; 3]);
        edicts.edicts[ent].v.velocity = [100.0, 0.0, 0.0];
        let rider = body(&mut edicts, MOVETYPE_STEP, [0.0; 3]);
        let rest = open_floor(&bsp, &edicts, rider);
        {
            let v = &mut edicts.edicts[rider].v;
            v.origin = rest;
            v.flags |= FL_ONGROUND;
            v.groundentity = Some(ent as u16);
        }
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);
        let r = &edicts.edicts[rider].v;
        assert!(
            (r.origin[0] - (rest[0] + 10.0)).abs() < 1e-3,
            "x {}",
            r.origin[0]
        );
        assert!((r.origin[1] - rest[1]).abs() < 1e-3);
        assert!((r.origin[2] - rest[2]).abs() < 1e-3);
        assert_eq!(
            r.flags & FL_ONGROUND,
            0,
            "a moved rider leaves the ground flag"
        );
        assert!(game.game.blocks.is_empty());
    }

    #[test]
    fn a_pusher_blocked_by_a_solid_edict_undoes_its_move_and_calls_blocked_once() {
        // A rider stands on the pusher and starts inside a solid box. After its move it is
        // still in solid, so the pusher and the rider go back and pfnBlocked runs once.
        // (testroom's floor is only 16 units across, so a second, freely moving rider
        // cannot fit beside this one: the move-back of earlier edicts is not covered here.)
        let bsp = testroom();
        let mut edicts = EdictTable::new(2, 16);
        let ent = pusher(&mut edicts, [0.0; 3]);
        edicts.edicts[ent].v.velocity = [100.0, 0.0, 0.0];
        edicts.edicts[ent].v.angles[1] = 10.0;
        let rest = open_floor(&bsp, &edicts, ent);
        let wedged = body(&mut edicts, MOVETYPE_STEP, rest);
        {
            let v = &mut edicts.edicts[wedged].v;
            v.flags |= FL_ONGROUND;
            v.groundentity = Some(ent as u16);
        }
        // A solid box whose near face is inside the rider's box.
        let blocker = body(
            &mut edicts,
            MOVETYPE_NONE,
            [rest[0] + 24.0, rest[1], rest[2]],
        );
        link_edict(blocker, &mut edicts, &bsp);
        link_edict(wedged, &mut edicts, &bsp);

        let mut game = side(false);
        game.game.turn_pusher = Some(ent as u16);
        step(&mut edicts, &mut game, ent, 10.0);

        assert_eq!(game.game.blocks, vec![(ent as u16, wedged as u16)]);
        assert_eq!(edicts.edicts[ent].v.origin, [0.0; 3], "the pusher is back");
        assert!(
            (edicts.edicts[ent].v.ltime - 10.0).abs() < 1e-4,
            "ltime is back"
        );
        assert_eq!(edicts.edicts[wedged].v.origin, rest, "the rider is back");
        assert_eq!(
            edicts.edicts[ent].v.angles[1], 42.0,
            "a linear rollback restores only the pusher origin"
        );
        assert!(
            game.game
                .block_traces
                .last()
                .is_some_and(|trace| trace.start_solid),
            "the blocked callback sees SV_TestEntityPosition's start-solid trace"
        );
    }

    #[test]
    fn a_rotating_pusher_rollback_restores_only_its_angles() {
        let bsp = testroom();
        let mut edicts = EdictTable::new(2, 16);
        let rider = body(&mut edicts, MOVETYPE_STEP, [0.0; 3]);
        let rest = open_floor(&bsp, &edicts, rider);
        let ent = pusher(&mut edicts, [rest[0] - 16.0, rest[1], rest[2]]);
        edicts.edicts[ent].v.avelocity = [0.0, 90.0, 0.0];
        {
            let v = &mut edicts.edicts[rider].v;
            v.origin = rest;
            v.flags |= FL_ONGROUND;
            v.groundentity = Some(ent as u16);
        }
        let blocker = body(
            &mut edicts,
            MOVETYPE_NONE,
            [rest[0] + 24.0, rest[1], rest[2]],
        );
        link_edict(blocker, &mut edicts, &bsp);
        link_edict(rider, &mut edicts, &bsp);

        let mut game = side(false);
        game.game.move_pusher = Some(ent as u16);
        step(&mut edicts, &mut game, ent, 10.0);

        assert_eq!(game.game.blocks, vec![(ent as u16, rider as u16)]);
        assert_eq!(
            edicts.edicts[ent].v.origin[0], 42.0,
            "a rotation rollback restores only the pusher angles"
        );
        assert_eq!(edicts.edicts[ent].v.angles[1], 0.0, "the turn is undone");
    }

    #[test]
    fn a_rotating_pusher_turns_by_avelocity_times_movetime_and_carries_its_rider() {
        // avelocity yaw 90 for movetime 0.1 turns the brush 9 degrees. The rider stands 16 units
        // from the axis, on the +x side. By the original formula: at yaw 0 AngleVectors gives
        // forward (1,0,0), right (0,-1,0), up (0,0,1), so start = (16,0,0) and move = (16,0,0). At
        // yaw 9 AngleVectorsTranspose gives forwardNow (cos 9, -sin 9, 0), rightNow (sin 9, cos 9,
        // 0), upNow (0,0,1), so end = (16 cos 9, 16 sin 9, 0) and push = end - start = (-0.196987,
        // 2.502951, 0).
        let bsp = testroom();
        let mut edicts = EdictTable::new(2, 16);
        let rider = body(&mut edicts, MOVETYPE_STEP, [0.0; 3]);
        let rest = open_floor(&bsp, &edicts, rider);
        let ent = pusher(&mut edicts, [rest[0] - 16.0, rest[1], rest[2]]);
        edicts.edicts[ent].v.avelocity = [0.0, 90.0, 0.0];
        {
            let v = &mut edicts.edicts[rider].v;
            v.origin = rest;
            v.flags |= FL_ONGROUND;
            v.groundentity = Some(ent as u16);
        }
        let mut game = side(false);
        step(&mut edicts, &mut game, ent, 10.0);

        let p = &edicts.edicts[ent].v;
        assert_eq!(
            p.origin,
            [rest[0] - 16.0, rest[1], rest[2]],
            "a turn does not translate"
        );
        assert!((p.angles[1] - 9.0).abs() < 1e-3, "yaw {}", p.angles[1]);
        assert!((p.ltime - 10.1).abs() < 1e-5, "ltime {}", p.ltime);
        let r = &edicts.edicts[rider].v;
        assert!(
            (r.origin[0] - (rest[0] - 0.196_987)).abs() < 1e-2,
            "x {}",
            r.origin[0]
        );
        assert!(
            (r.origin[1] - (rest[1] + 2.502_951)).abs() < 1e-2,
            "y {}",
            r.origin[1]
        );
        assert!((r.origin[2] - rest[2]).abs() < 1e-3);
        assert!((r.angles[1] - 9.0).abs() < 1e-3, "the rider turns with it");
        assert!(game.game.blocks.is_empty());
    }

    /// Perf: SV_Physics over one edict per entity in de_dust2, the 32 client slots first.
    /// Brush entities take MOVETYPE_PUSH and the rest MOVETYPE_NONE; no edict moves, so the
    /// frame is the dispatch loop alone. Ignored by default; run in release:
    ///
    ///     TINYHLDS_DE_DUST2=<path>/maps/de_dust2.bsp \
    ///         cargo test --release -p gs-engine sv_physics_perf -- --ignored --nocapture
    #[test]
    #[ignore = "perf: run in release with TINYHLDS_DE_DUST2 set"]
    fn sv_physics_perf() {
        use crate::edict::{MOVETYPE_WALK, SOLID_BSP};
        use std::time::Instant;

        let Some(path) = std::env::var_os("TINYHLDS_DE_DUST2") else {
            eprintln!("skipped: TINYHLDS_DE_DUST2 is not set");
            return;
        };
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read de_dust2.bsp")).expect("parses");
        const CLIENTS: usize = 32;
        const FRAMES: usize = 1000;
        const RUNS: usize = 5;

        let n = bsp.entities.len();
        let mut edicts = EdictTable::new(CLIENTS, 1 + CLIENTS + n);
        edicts.num_edicts = 1 + CLIENTS + n;
        edicts.edicts[0].v.movetype = MOVETYPE_PUSH;
        edicts.edicts[0].v.solid = SOLID_BSP;
        for client in &mut edicts.edicts[1..=CLIENTS] {
            client.v.movetype = MOVETYPE_WALK;
            client.v.solid = SOLID_BBOX;
        }
        for (i, ent) in bsp.entities.iter().enumerate() {
            let v = &mut edicts.edicts[1 + CLIENTS + i].v;
            if ent.get("model").is_some_and(|m| m.starts_with('*')) {
                v.movetype = MOVETYPE_PUSH;
                v.solid = SOLID_BSP;
            } else {
                v.movetype = MOVETYPE_NONE;
            }
        }

        let bsp_ref = &bsp;
        let mut per_frame = Vec::with_capacity(RUNS);
        for _ in 0..RUNS {
            let mut msgs = MsgQueues::new(CLIENTS);
            let mut precache = Precache::default();
            let mut active = [false; CLIENTS];
            let mut retouch = 0.0;
            let mut eng = SignonApi {
                hooks: &Default::default(),
                random: &mut crate::random::EngineRandom::from_idum(-1),
                files: None,
                edicts: &mut edicts,
                msgs: &mut msgs,
                precache: &mut precache,
                events: &mut crate::events::EventState::new(CLIENTS, None),
                cvars: &mut crate::cvars::Cvars::engine(),
                user_msgs: &[],
                world: Some(bsp_ref),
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
                active: &mut active,
                time: 10.0,
                gtime: 10.0,
                force_retouch: &mut retouch,
                frametime: 0.0,
                global_trace: TraceResult::default(),
                paused: false,
            };
            let mut game = side(false);
            let movevars = Movevars::defaults();
            let mut scratch = PhysScratch::default();
            let started = Instant::now();
            for f in 0..FRAMES {
                let time = 10.0 + 0.1 * f as f64;
                sv_physics(
                    &mut eng,
                    game.by_ref(),
                    bsp_ref,
                    &movevars,
                    &mut scratch,
                    time,
                    1.0,
                    0.1,
                );
            }
            per_frame.push(started.elapsed().as_secs_f64() * 1e6 / FRAMES as f64);
        }
        per_frame.sort_by(f64::total_cmp);
        println!(
            "sv_physics de_dust2: {n} entities + {CLIENTS} clients, median of {RUNS} runs of {FRAMES} frames: {:.2} us per frame",
            per_frame[RUNS / 2]
        );
    }

    /// The step-5 case: 20 pushers sliding along x, with 0 or 32 riders standing on them,
    /// on de_dust2. The testroom floor is too small for a 32-unit rider box, so the riders
    /// are not put there. Ignored by default; run in release:
    ///
    ///     TINYHLDS_DE_DUST2=<path>/maps/de_dust2.bsp \
    ///         cargo test --release -p gs-engine pushers_and_riders_perf -- --ignored --nocapture
    #[test]
    #[ignore = "perf: run in release with TINYHLDS_DE_DUST2 set"]
    fn pushers_and_riders_perf() {
        use std::time::Instant;

        const PUSHERS: usize = 20;
        const RIDERS: usize = 32;
        const FRAMES: usize = 1000;
        const RUNS: usize = 5;
        let Some(path) = std::env::var_os("TINYHLDS_DE_DUST2") else {
            eprintln!("skipped: TINYHLDS_DE_DUST2 is not set");
            return;
        };
        let bsp = Bsp::parse(&std::fs::read(&path).expect("read de_dust2.bsp")).expect("parses");
        let movevars = Movevars::defaults();

        for riders in [0, RIDERS] {
            let mut per_frame = Vec::with_capacity(RUNS);
            for _ in 0..RUNS {
                let mut edicts = EdictTable::new(2, 64);
                let pushers: Vec<usize> = (0..PUSHERS)
                    .map(|i| {
                        // Pushers 96 apart in y, so their 80-unit-wide boxes never overlap.
                        let origin = [0.0, -1000.0 + 96.0 * i as f32, 24.031221];
                        let p = pusher(&mut edicts, origin);
                        let v = &mut edicts.edicts[p].v;
                        v.absmin = [origin[0] - 40.0, origin[1] - 40.0, origin[2] - 24.0];
                        v.absmax = [origin[0] + 40.0, origin[1] + 40.0, origin[2] + 32.0];
                        // Past the 1000 frames, so the pusher never stops at its think time.
                        v.nextthink = 1.0e6;
                        p
                    })
                    .collect();
                // Rider i stands on pusher i % PUSHERS: the first 20 at -20 in x, the next 12
                // at +20 in x. Its feet are on the pusher's top (origin z + 32).
                for i in 0..riders {
                    let p = &edicts.edicts[pushers[i % PUSHERS]].v;
                    let x = if i < PUSHERS { -20.0 } else { 20.0 };
                    let origin = [p.origin[0] + x, p.origin[1], p.origin[2] + 56.5];
                    let r = body(&mut edicts, MOVETYPE_STEP, origin);
                    let v = &mut edicts.edicts[r].v;
                    v.health = 100.0;
                    v.flags |= FL_ONGROUND;
                    v.groundentity = Some(pushers[i % PUSHERS] as u16);
                }
                let rider_ents: Vec<usize> = (PUSHERS + 3..PUSHERS + 3 + riders).collect();

                let mut msgs = MsgQueues::new(2);
                let mut precache = Precache::default();
                let mut active = [false, false];
                let mut scratch = PhysScratch::default();
                let mut retouch = 0.0;
                let started = Instant::now();
                for f in 0..FRAMES {
                    let time = 10.0 + 0.1 * f as f64;
                    // A platform that slides 4 units one way, then 4 back, every 20 frames.
                    let speed = if (f / 20) % 2 == 0 { 2.0 } else { -2.0 };
                    for &p in &pushers {
                        edicts.edicts[p].v.velocity = [speed, 0.0, 0.0];
                    }
                    let mut eng = SignonApi {
                        hooks: &Default::default(),
                        random: &mut crate::random::EngineRandom::from_idum(-1),
                        files: None,
                        edicts: &mut edicts,
                        msgs: &mut msgs,
                        precache: &mut precache,
                        events: &mut crate::events::EventState::new(2, None),
                        cvars: &mut crate::cvars::Cvars::engine(),
                        user_msgs: &[],
                        world: Some(&bsp),
                        max_clients: 2,
                        infos: &mut [],
                        server_cmds: &mut Vec::new(),
                        execute: false,
                        map: "",
                        spawncount: 0,
                        last_changelevel: &mut 0,
                        server_active: true,
                        pm: &mut gs_pm::PmStatics::default(),
                        slots: &SlotPool::default(),
                        active: &mut active,
                        time,
                        gtime: time as f32,
                        force_retouch: &mut retouch,
                        frametime: 0.0,
                        global_trace: TraceResult::default(),
                        paused: false,
                    };
                    let mut game = side(false);
                    sv_physics(
                        &mut eng,
                        game.by_ref(),
                        &bsp,
                        &movevars,
                        &mut scratch,
                        time,
                        1.0,
                        0.1,
                    );
                }
                per_frame.push(started.elapsed().as_secs_f64() * 1e6 / FRAMES as f64);

                // Every pusher ran its move each frame and was never blocked (a blocked
                // move restores ltime), and the first rider moved with its pusher.
                let p0 = &edicts.edicts[pushers[0]].v;
                assert!(
                    (p0.ltime - (10.0 + 0.1 * FRAMES as f32)).abs() < 1e-2,
                    "the pusher ran every frame: ltime {}",
                    p0.ltime
                );
                if let Some(&r) = rider_ents.first() {
                    let rel = edicts.edicts[r].v.origin[0] - p0.origin[0];
                    assert!(
                        (rel + 20.0).abs() < 0.5,
                        "the rider stayed on the pusher: offset {rel}",
                    );
                }
            }
            per_frame.sort_by(f64::total_cmp);
            println!(
                "pushers {PUSHERS}, riders {riders}: median of {RUNS} runs of {FRAMES} frames: {:.2} us per frame",
                per_frame[RUNS / 2]
            );
        }
    }

    #[test]
    fn a_falling_body_follows_the_hand_computed_fall() {
        // Gravity 800 for host_frametime 0.1: the speed after frame n is -80n and the
        // move that frame is -8n, so after 3 frames the body has fallen 8 + 16 + 24 = 48.
        let bsp = testroom();
        let mut edicts = EdictTable::new(2, 16);
        let ent = body(&mut edicts, MOVETYPE_TOSS, [0.0; 3]);
        let rest = open_floor(&bsp, &edicts, ent);
        let start = rest[2] + 200.0;
        edicts.edicts[ent].v.origin = [rest[0], rest[1], start];

        let mut game = side(false);
        let mut retouch = 0.0;
        for frame in 1..=3 {
            sv_frame(
                &mut edicts,
                &mut game,
                &mut retouch,
                10.0 + 0.1 * f64::from(frame),
            );
        }
        let v = &edicts.edicts[ent].v;
        assert!(
            (v.origin[2] - (start - 48.0)).abs() < 1e-3,
            "z {}",
            v.origin[2]
        );
        assert!((v.velocity[2] + 240.0).abs() < 1e-3, "vz {}", v.velocity[2]);
    }

    #[test]
    fn force_retouch_relinks_every_edict_clients_included_and_counts_down() {
        let bsp = testroom();
        let mut edicts = EdictTable::new(2, 16);
        // Client slot 1: unlinked, and it would fly if the frame moved it.
        let client = 1;
        {
            let v = &mut edicts.edicts[client].v;
            v.movetype = MOVETYPE_FLY;
            v.solid = SOLID_BBOX;
            v.mins = MINS;
            v.maxs = MAXS;
            v.velocity = [100.0, 0.0, 0.0];
        }
        let floor = open_floor(&bsp, &edicts, client);
        let at = [floor[0], floor[1], floor[2] + 100.0];
        edicts.edicts[client].v.origin = at;
        // A stationary body in an ordinary slot.
        let prop = body(&mut edicts, MOVETYPE_NONE, floor);
        assert!(edicts.edicts[client].area.is_none() && edicts.edicts[prop].area.is_none());

        let mut game = side(false);
        let mut retouch = 2.0;
        sv_frame(&mut edicts, &mut game, &mut retouch, 10.0);
        assert_eq!(retouch, 1.0, "the countdown decrements once a frame");
        assert!(
            edicts.edicts[client].area.is_some(),
            "the client is relinked"
        );
        assert!(edicts.edicts[prop].area.is_some(), "the prop is relinked");
        assert_eq!(
            edicts.edicts[client].v.origin, at,
            "the client does not move"
        );

        sv_frame(&mut edicts, &mut game, &mut retouch, 10.1);
        assert_eq!(retouch, 0.0);

        // Without force_retouch a link is not refreshed and the countdown stays at 0.
        crate::world::unlink_edict(prop, &mut edicts);
        sv_frame(&mut edicts, &mut game, &mut retouch, 10.2);
        assert_eq!(retouch, 0.0);
        assert!(
            edicts.edicts[prop].area.is_none(),
            "no relink without force_retouch"
        );
    }

    #[test]
    fn an_enabled_trigger_retouches_a_stationary_player_in_the_same_frame() {
        let mut edicts = EdictTable::new(2, 16);
        let player = 1;
        {
            let v = &mut edicts.edicts[player].v;
            v.solid = SOLID_BBOX;
            v.mins = MINS;
            v.maxs = MAXS;
            v.origin = [0.0, 0.0, 64.0];
        }
        let trigger = body(&mut edicts, MOVETYPE_NONE, [0.0, 0.0, 64.0]);
        {
            let v = &mut edicts.edicts[trigger].v;
            v.solid = SOLID_NOT;
            v.mins = [-64.0, -64.0, -64.0];
            v.maxs = [64.0, 64.0, 64.0];
        }

        let mut game = side(false);
        game.game.turn_on = Some(trigger as u16);
        let mut retouch = 0.0;
        sv_frame(&mut edicts, &mut game, &mut retouch, 10.0);

        assert!(
            game.game
                .touches
                .iter()
                .any(|&(touched, other, _)| touched == trigger as u16 && other == player as u16),
            "the trigger touches the stationary player in the enabling frame"
        );
        assert_eq!(retouch, 0.0, "the one-frame retouch counter is consumed");
    }
}
