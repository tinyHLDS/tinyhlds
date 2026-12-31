//! Player movement, a port of pm_shared (the original game) for the ground walk and the air move of
//! a living player on the standing hull, with water. The traces run over a `Physents` list of brush
//! entities. The step, swim and water sounds go through a `PmHost` (sound.rs).
//!
//! The published 32-bit game works on the x87 unit, so an expression keeps 64 bits of
//! mantissa until it is stored in a float. `x87!` (exact.rs) gives that float; where the
//! compiled code stores an intermediate value, so does tinyhlds. Plain `f32` arithmetic is
//! left where the original rounds after each single operation.

mod exact;
mod physents;
mod sound;
mod trace;

pub use sound::{
    map_texture_type_step_type, PmHost, PmStatics, Silent, TextureTypes, ATTN_NORM, CHAN_BODY,
    PITCH_NORM,
};

pub use gs_hooks::surface::{MovementVersion, PmoveSettings};
pub use physents::{
    Physent, PhysentBuffers, Physents, PmTouch, PmTrace, MAX_MOVEENTS, MAX_PHYSENTS, SOLID_BSP,
    SOLID_NOT,
};

use exact::{x87, x87_is_negative, Register, Registers};
use gs_bsp::{
    Trace, CONTENTS_CURRENT_0, CONTENTS_CURRENT_DOWN, CONTENTS_EMPTY, CONTENTS_SOLID,
    CONTENTS_TRANSLUCENT, CONTENTS_WATER,
};

/// The traces and contents the movement needs, over the physents of the map.
pub trait World {
    /// Sweeps the origin of the player hull `usehull` (0 standing, 1 ducked,
    /// 2 the point hull) from `start` to `end` against every physent.
    fn trace(&self, usehull: usize, start: [f32; 3], end: [f32; 3]) -> PmTrace;
    /// Whether the origin `pos` of the player hull `usehull` is inside solid in any physent.
    fn point_solid(&self, usehull: usize, pos: [f32; 3]) -> bool;
    /// The return value of PM_TestPlayerPosition: the index of the first physent
    /// whose hull holds `pos` in solid, or None.
    fn test_position(&self, usehull: usize, pos: [f32; 3]) -> Option<usize>;
    /// `pmove->physents[i].player`: whether physent `i` is a client.
    fn is_player(&self, index: usize) -> bool;
    /// PM_PointContents at `pos`: the value it returns, and the true contents
    /// it writes to `truecontents`.
    fn point_contents(&self, pos: [f32; 3]) -> (i32, i32);
    /// PM_TruePointContents at `pos`: the world's contents, with no water mapping.
    fn true_point_contents(&self, pos: [f32; 3]) -> i32;
    /// PM_Ladder: the ladder moveent that holds the player hull `usehull` at `origin`.
    fn ladder(&self, usehull: usize, origin: [f32; 3]) -> Option<Physent>;
    /// PM_TraceModel: the sweep of a moveent's point hull from `start` to `end`.
    fn trace_model(&self, pe: &Physent, start: [f32; 3], end: [f32; 3]) -> Trace;
    /// PM_GetModelBounds of a submodel: its mins and maxs.
    fn model_bounds(&self, model: usize) -> ([f32; 3], [f32; 3]);
    /// `pmove->physents[0..numphysent]`: the list a tracking observer finds its target in.
    fn physents(&self) -> &[Physent];
}

/// The `movevars_t` fields the movement reads. The engine converts its
/// svc_newmovevars values into this, so both use one source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveVars {
    pub gravity: f32,
    pub stopspeed: f32,
    pub maxspeed: f32,
    pub accelerate: f32,
    pub airaccelerate: f32,
    pub friction: f32,
    pub edgefriction: f32,
    pub bounce: f32,
    pub stepsize: f32,
    pub maxvelocity: f32,
    pub rollangle: f32,
    pub rollspeed: f32,
    /// `movevars->footsteps` (mp_footsteps): in multiplayer, 0 silences the steps.
    pub footsteps: bool,
    /// `movevars->spectatormaxspeed` (sv_spectatormaxspeed): the speed cap of a roaming observer.
    pub spectatormaxspeed: f32,
}

/// `usercmd_t`: one client movement command.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UserCmd {
    pub msec: u8,
    pub viewangles: [f32; 3],
    pub forwardmove: f32,
    pub sidemove: f32,
    pub upmove: f32,
    pub lightlevel: u8,
    pub buttons: u16,
    pub impulse: u8,
}

/// The `playermove_t` state the ground walk reads and writes, with the player
/// entity's fields it is copied from and back to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerMove {
    pub origin: [f32; 3],
    pub velocity: [f32; 3],
    pub basevelocity: [f32; 3],
    /// `pmove->angles`: the view angles, roll included, the move ends with.
    pub angles: [f32; 3],
    /// `pmove->onground`: -1 in the air, otherwise the ground entity (0 is the world).
    pub onground: i32,
    pub movetype: u8,
    /// `pmove->maxspeed`, clamped by the client's maxspeed in `player_move`.
    pub maxspeed: f32,
    /// `ent->v.maxspeed` of the player.
    pub clientmaxspeed: f32,
    /// `pmove->frametime`, in seconds.
    pub frametime: f32,
    /// `pmove->oldbuttons`: the buttons of the last command, with IN_JUMP set
    /// while a jump is held. The engine writes back `cmd.buttons` instead, so
    /// this carry is the engine's (see gs-engine user_cmd.rs).
    pub oldbuttons: i32,
    /// `pmove->fuser2`: the stamina jump penalty, in msec. Counts down in `reduce_timers`.
    pub fuser2: f32,
    /// `pmove->usehull`: 0 for the standing hull, 1 for the ducked hull.
    pub usehull: usize,
    /// `pmove->flags`: FL_DUCKING is the one the movement reads and sets.
    pub flags: i32,
    /// `pmove->bInDuck`: the duck is in progress, the hull not yet changed.
    pub in_duck: bool,
    /// `pmove->flDuckTime`: the duck's clock, in msec, counted down from 1000.
    pub fl_duck_time: f32,
    /// `pmove->view_ofs`: the eye height above the origin, set by the duck.
    pub view_ofs: [f32; 3],
    /// `pmove->dead`: a dead player does not duck or jump.
    pub dead: bool,
    /// `pmove->waterlevel`: 0 dry, 1 feet, 2 waist, 3 eyes under water.
    pub waterlevel: i32,
    /// `pmove->watertype`: the contents of the water, or CONTENTS_EMPTY.
    pub watertype: i32,
    /// `pmove->waterjumptime`: the msec left in a water jump, 0 when none.
    pub waterjumptime: f32,
    /// `pmove->movedir`: the horizontal velocity of a water jump.
    pub movedir: [f32; 3],
    /// `pmove->punchangle`: the view punch, degrees. PM_DropPunchAngle decays it each
    /// command and the move adds it to the view angles.
    pub punchangle: [f32; 3],
    /// `pmove->oldangles`: the view angles before this command, read by the dead branch
    /// of PM_CheckParameters.
    pub oldangles: [f32; 3],
    /// `pmove->flFallVelocity`: the speed the player fell at, carried between commands.
    pub fl_fall_velocity: f32,
    /// The stuck-check state of this player (rgStuckLast, rgStuckCheckTime), carried
    /// between commands by the engine.
    pub stuck: StuckState,
    /// `pmove->Sys_FloatTime()`, the clock PM_CheckStuck spaces its nudges by, in seconds.
    pub realtime: f64,
    /// `pmove->flTimeStepSound`: the msec until the next step sound.
    pub fl_time_step_sound: i32,
    /// `pmove->iStepLeft`: the foot of the last step, flipped by each step sound.
    pub i_step_left: i32,
    /// `pmove->flSwimTime`: the msec until the next swim stroke sound.
    pub fl_swim_time: f32,
    /// `pmove->oldwaterlevel`: the water level the move started at.
    pub oldwaterlevel: i32,
    /// `pmove->chtexturetype`: the texture type PM_CatagorizeTextureType found last.
    pub chtexturetype: u8,
    /// `pmove->multiplayer`: the server has more than one slot.
    pub multiplayer: bool,
    /// `pmove->touchindex` with `numtouch` as its length: the physents the move
    /// touched, each once, in the order they were hit. Cleared each command.
    pub touches: Vec<PmTouch>,
    /// `pmove->spectator`: SV_SetupPMove always clears it.
    pub spectator: bool,
    /// `pmove->deadflag`, from `ent->v.deadflag`.
    pub deadflag: i32,
    /// `pmove->iuser1` to `iuser4`, from the edict. For an observer, iuser1 is the observer mode
    /// and iuser2 the edict number of its target.
    pub iuser1: i32,
    pub iuser2: i32,
    pub iuser3: i32,
    pub iuser4: i32,
    /// `pmove->fuser3`: the run/spectator acceleration multiplier.
    pub fuser3: f32,
    /// `pmove->fuser4`: milliseconds remaining before another long jump.
    pub fuser4: f32,
    /// The game's movement cvars and the player's movement version.
    pub settings: PmoveSettings,
    /// `pmove->gravity`, from `ent->v.gravity`: the player's gravity factor, read as 1 when zero.
    /// PM_LadderMove zeroes it; SV_FinishPMove does not copy it back.
    pub gravity: f32,
    /// `pmove->friction`, from `ent->v.friction` and back.
    pub friction: EntFriction,
}

/// `pmove->friction`: the player's friction factor. A spawned player has 1, so 1 is the default; 0
/// is a real value (no friction at all).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EntFriction(pub f32);

impl Default for EntFriction {
    fn default() -> Self {
        Self(1.0)
    }
}

/// The stuck state of one player, the server side. `last` is `rgStuckLast[player][1]`, the next
/// offset to try; `check_time` is `rgStuckCheckTime[player][0]`, the time of the last nudge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StuckState {
    pub last: i32,
    pub check_time: f32,
}

/// `PM_CHECKSTUCK_MINTIME`: the nudge is not tried again sooner.
const PM_CHECKSTUCK_MINTIME: f64 = 0.05;

/// `rgv3tStuckTable`, filled once by PM_CreateStuckTable: 53 offsets, the last of the 54 zero.
pub const STUCK_TABLE: [[f32; 3]; 54] = create_stuck_table();

/// The same float loops, run at compile time: 17 little moves (z, y, x, then the eight
/// corners of +-0.125), then 36 big moves (z in 0, 1, 6; y and x in -2, 0, 2; then for
/// each z of 0, 1, 6 the nine of x and y in -2, 0, 2, x outer). Entry 53 stays zero.
const fn create_stuck_table() -> [[f32; 3]; 54] {
    let mut t = [[0.0f32; 3]; 54];
    let mut idx = 0;

    // Little Moves.
    // Z moves
    let mut z: f32 = -0.125;
    while z <= 0.125 {
        t[idx] = [0.0, 0.0, z];
        idx += 1;
        z += 0.125;
    }
    // Y moves
    let mut y: f32 = -0.125;
    while y <= 0.125 {
        t[idx] = [0.0, y, 0.0];
        idx += 1;
        y += 0.125;
    }
    // X moves
    let mut x: f32 = -0.125;
    while x <= 0.125 {
        t[idx] = [x, 0.0, 0.0];
        idx += 1;
        x += 0.125;
    }
    // Remaining multi axis nudges.
    let mut x: f32 = -0.125;
    while x <= 0.125 {
        let mut y: f32 = -0.125;
        while y <= 0.125 {
            let mut z: f32 = -0.125;
            while z <= 0.125 {
                t[idx] = [x, y, z];
                idx += 1;
                z += 0.250;
            }
            y += 0.250;
        }
        x += 0.250;
    }

    // Big Moves.
    let zi: [f32; 3] = [0.0, 1.0, 6.0];
    let mut i = 0;
    while i < 3 {
        // Z moves
        t[idx] = [0.0, 0.0, zi[i]];
        idx += 1;
        i += 1;
    }
    // Y moves; `y += 2.0` is a double add of exact values, stored back to float.
    let mut y: f32 = -2.0;
    while y <= 2.0 {
        t[idx] = [0.0, y, 0.0];
        idx += 1;
        y += 2.0;
    }
    // X moves
    let mut x: f32 = -2.0;
    while x <= 2.0 {
        t[idx] = [x, 0.0, 0.0];
        idx += 1;
        x += 2.0;
    }
    // Remaining multi axis nudges.
    let mut i = 0;
    while i < 3 {
        let z = zi[i];
        let mut x: f32 = -2.0;
        while x <= 2.0 {
            let mut y: f32 = -2.0;
            while y <= 2.0 {
                t[idx] = [x, y, z];
                idx += 1;
                y += 2.0;
            }
            x += 2.0;
        }
        i += 1;
    }
    t
}

/// `MOVETYPE_NONE`, `MOVETYPE_WALK`, `MOVETYPE_FLY`, `MOVETYPE_TOSS`, `MOVETYPE_NOCLIP` and
/// `MOVETYPE_BOUNCE`.
pub const MOVETYPE_NONE: u8 = 0;
pub const MOVETYPE_WALK: u8 = 3;
pub const MOVETYPE_FLY: u8 = 5;
pub const MOVETYPE_TOSS: u8 = 6;
pub const MOVETYPE_NOCLIP: u8 = 8;
pub const MOVETYPE_BOUNCE: u8 = 10;

/// `OBS_ROAMING`: the observer mode that flies freely.
pub const OBS_ROAMING: i32 = 3;
/// `DEAD_DEAD`.
pub const DEAD_DEAD: i32 = 2;

/// `IN_JUMP`.
pub const IN_JUMP: i32 = 1 << 1;
/// `FL_WATERJUMP`.
pub const FL_WATERJUMP: i32 = 1 << 11;
/// `CONTENTS_SLIME`.
const CONTENTS_SLIME: i32 = -4;
/// `WJ_HEIGHT`: how high the water jump probe starts.
const WJ_HEIGHT: f32 = 8.0;
/// `IN_DUCK`.
pub const IN_DUCK: i32 = 1 << 2;
/// `IN_RUN`.
pub const IN_RUN: i32 = 1 << 12;
const IN_FORWARD: i32 = 1 << 3;
/// `IN_ATTACK`.
const IN_ATTACK: i32 = 1 << 0;
const IN_BACK: i32 = 1 << 4;
const IN_MOVELEFT: i32 = 1 << 9;
const IN_MOVERIGHT: i32 = 1 << 10;

/// `MAX_CLIMB_SPEED`, the speed a player climbs a ladder at.
const MAX_CLIMB_SPEED: f32 = 200.0;
/// `FL_DUCKING`.
pub const FL_DUCKING: i32 = 1 << 14;
/// `FL_FROZEN`: the player is frozen, and its moves are zeroed.
pub const FL_FROZEN: i32 = 1 << 12;
/// `FL_ONTRAIN`: the player controls a train, and its moves are zeroed.
pub const FL_ONTRAIN: i32 = 1 << 24;
/// `PLAYER_PREVENT_DUCK`, `PLAYER_PREVENT_CLIMB`, `PLAYER_PREVENT_JUMP` and `PLAYER_PREVENT_DDUCK`.
pub const PLAYER_PREVENT_DUCK: i32 = 1 << 4;
pub const PLAYER_PREVENT_CLIMB: i32 = 1 << 5;
pub const PLAYER_PREVENT_JUMP: i32 = 1 << 6;
pub const PLAYER_PREVENT_DDUCK: i32 = 1 << 7;
/// `PLAYER_DUCKING_MULTIPLIER`.
const PLAYER_DUCKING_MULTIPLIER: f64 = 0.333;
/// `TIME_TO_DUCK`.
const TIME_TO_DUCK: f64 = 0.4;
/// `STUCK_MOVEUP`.
const STUCK_MOVEUP: i32 = 1;
/// `PM_VEC_DUCK_HULL_MIN`, `PM_VEC_HULL_MIN`, `PM_VEC_DUCK_VIEW` and `PM_VEC_VIEW`.
const PM_VEC_DUCK_HULL_MIN: i32 = -18;
const PM_VEC_HULL_MIN: i32 = -36;
const PM_VEC_DUCK_VIEW: i32 = 12;
const PM_VEC_VIEW: i32 = 17;
/// `PM_DEAD_VIEWHEIGHT`: the view height of a dead player.
const PM_DEAD_VIEWHEIGHT: f32 = -8.0;
/// `PM_PLAYER_FALL_PUNCH_THRESHHOLD`: the fall speed that punches the view.
const PM_PLAYER_FALL_PUNCH_THRESHHOLD: f32 = 250.0;
/// `PM_PLAYER_MAX_SAFE_FALL_SPEED`.
const PM_PLAYER_MAX_SAFE_FALL_SPEED: f32 = 580.0;
/// `PM_PLAYER_MIN_BOUNCE_SPEED`.
const PM_PLAYER_MIN_BOUNCE_SPEED: f32 = 350.0;
/// `HalfHumanHeight`: how far `fix_player_crouch_stuck` looks up.
const HALF_HUMAN_HEIGHT: i32 = 36;
/// `BUNNYJUMP_MAX_SPEED_FACTOR`.
const BUNNYJUMP_MAX_SPEED_FACTOR: f32 = 1.2;

/// `STOP_EPSILON`.
const STOP_EPSILON: f64 = 0.1;
/// `MAX_CLIP_PLANES`.
const MAX_CLIP_PLANES: usize = 5;
/// `pmove->player_mins` and `pmove->player_maxs` of the standing (0) and ducked (1) hulls. The
/// engine copies its own table into pmove at start-up (PM_Init, from SV_Init), before it loads the
/// game and asks it for the hulls (SV_GetPlayerHulls). So the movement keeps the engine's ducked
/// top of 18, while the engine's own traces use the game's 32 (GetHullBounds). Only the tops
/// differ, and only PM_CheckWater, PM_CheckWaterJump and PM_UpdateStepSound read them. The point
/// hull (2) is only traced, never measured. The hulls. The box hull is PM_InitBoxHull, and the rest
/// are the functions that pmove calls.
// The original engine
pub const PLAYER_MINS: [[f32; 3]; 2] = [[-16.0, -16.0, -36.0], [-16.0, -16.0, -18.0]];
pub const PLAYER_MAXS: [[f32; 3]; 2] = [[16.0, 16.0, 36.0], [16.0, 16.0, 18.0]];
/// The engine's own `player_maxs` after it wrote the game's ducked top of 32: its traces and
/// SV_FinishPMove's SetMinMaxSize read it.
pub const HULL_MAXS: [[f32; 3]; 2] = [PLAYER_MAXS[0], [16.0, 16.0, 32.0]];

/// The player's gravity factor: `pmove->gravity`, or 1 when it is zero. The server's chains of the
/// pm_shared functions. None for a movement no plugin can see.
pub type Chains<'a> = Option<&'a gs_hooks::movement::Hooks<()>>;

/// The host a chain hands down, as a type the movement is built for. With no handler on a
/// chain the movement is built for the caller's own host, whose calls it can inline.
pub(crate) struct Chained<'a>(&'a mut dyn PmHost);

impl PmHost for Chained<'_> {
    fn random_long(&mut self, low: i32, high: i32) -> i32 {
        self.0.random_long(low, high)
    }

    fn play_sound(&mut self, ch: i32, sample: &'static str, vol: f32, attn: f32, fl: i32, p: i32) {
        self.0.play_sound(ch, sample, vol, attn, fl, p);
    }

    fn trace_texture(
        &self,
        ground: i32,
        start: [f32; 3],
        end: [f32; 3],
    ) -> Option<std::borrow::Cow<'_, [u8]>> {
        self.0.trace_texture(ground, start, end)
    }

    fn texture_type(&mut self, name: &[u8]) -> u8 {
        self.0.texture_type(name)
    }

    fn skip_step(&mut self) -> &mut i32 {
        self.0.skip_step()
    }

    fn engine(&mut self) -> Option<&mut dyn gs_hooks::surface::EngineApi> {
        self.0.engine()
    }

    fn player(&self) -> u16 {
        self.0.player()
    }
}

/// Runs `$port` inside the chain `$field`, or alone when nothing is registered on it.
/// `$port` sees the host as `$h`.
macro_rules! chain {
    ($hooks:ident, $host:ident, $field:ident, |$h:ident| $port:expr) => {
        match $hooks {
            Some(chains) if !chains.$field.is_empty() => {
                let player = $host.player();
                chains
                    .$field
                    .dispatch(&mut (), $host, player, |_, host, _| {
                        let $h = &mut Chained(host);
                        $port
                    });
            }
            _ => {
                let $h = &mut *$host;
                $port
            }
        }
    };
}

fn ent_gravity(pm: &PlayerMove) -> f32 {
    if pm.gravity != 0.0 {
        pm.gravity
    } else {
        1.0
    }
}

/// Returns the table index used and the offset at it.
fn get_random_stuck_offsets(pm: &mut PlayerMove) -> (usize, [f32; 3]) {
    let idx = pm.stuck.last;
    pm.stuck.last = pm.stuck.last.wrapping_add(1);
    let i = idx.rem_euclid(STUCK_TABLE.len() as i32) as usize;
    (i, STUCK_TABLE[i])
}

fn reset_stuck_offsets(pm: &mut PlayerMove) {
    pm.stuck.last = 0;
}

/// The client nudge loop (`!pmove->server`) is left out: the server never runs it.
/// Returns true when the player is stuck and may not move this command.
fn check_stuck<W: World>(pm: &mut PlayerMove, buttons: i32, world: &W) -> bool {
    // If position is okay, exit.
    if world.test_position(pm.usehull, pm.origin).is_none() {
        reset_stuck_offsets(pm);
        return false;
    }
    let base = pm.origin;

    let f_time = pm.realtime as f32;
    // Too soon?
    if !x87_is_negative!(w(pm.stuck.check_time) - (w(f_time) - PM_CHECKSTUCK_MINTIME)) {
        return true;
    }
    pm.stuck.check_time = f_time;

    // With the server, the trace at the origin is a touch of the move. The physent index of that
    // trace is one of the list, which is the bound.
    let trace = world.trace(pm.usehull, pm.origin, pm.origin);
    let velocity = pm.velocity;
    add_to_touched(pm, trace, velocity);

    let (i, offset) = get_random_stuck_offsets(pm);
    let test = [
        base[0] + offset[0],
        base[1] + offset[1],
        base[2] + offset[2],
    ];
    let Some(hit) = world.test_position(pm.usehull, test) else {
        reset_stuck_offsets(pm);
        if i >= STUCK_TABLE.len() / 2 {
            pm.origin = test;
        }
        return false;
    };

    // A player flailing while stuck in another player (should never happen) is forced
    // out, if one of the nudges below is clear.
    if buttons & (IN_JUMP | IN_DUCK | IN_ATTACK) != 0 && world.is_player(hit) {
        let xystep: f32 = 8.0;
        let zstep: f32 = 18.0;
        let xyminmax = xystep;
        let zminmax = 4.0 * zstep;

        let mut z = 0.0f32;
        while z <= zminmax {
            let mut x = -xyminmax;
            while x <= xyminmax {
                let mut y = -xyminmax;
                while y <= xyminmax {
                    let test = [base[0] + x, base[1] + y, base[2] + z];
                    if world.test_position(pm.usehull, test).is_none() {
                        pm.origin = test;
                        return false;
                    }
                    y += xystep;
                }
                x += xystep;
            }
            z += zstep;
        }
    }

    true
}

/// Runs one movement command: PM_PlayerMove, then the friction reset of PM_Move.
/// FL_ONGROUND goes into the flags from `onground` in finish_pmove (SV_FinishPMove).
pub fn player_move<W: World, H: PmHost>(
    pm: &mut PlayerMove,
    cmd: UserCmd,
    mv: &MoveVars,
    world: &W,
    host: &mut H,
) {
    player_move_port(None, pm, cmd, mv, world, host);
}

/// `player_move` inside the server's chains: PM_Move's, and those of what it calls.
pub fn player_move_with<W: World, H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    cmd: UserCmd,
    mv: &MoveVars,
    world: &W,
    host: &mut H,
) {
    match hooks {
        Some(h) if !h.pm_move.is_empty() => {
            let player = host.player();
            h.pm_move
                .dispatch(&mut (), host, player, 1, |_, host, _, _| {
                    player_move_port(hooks, pm, cmd, mv, world, &mut Chained(host))
                });
        }
        _ => player_move_port(hooks, pm, cmd, mv, world, host),
    }
}

fn player_move_port<W: World, H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    cmd: UserCmd,
    mv: &MoveVars,
    world: &W,
    host: &mut H,
) {
    player_move_inner(hooks, pm, cmd, mv, world, host);
    // PM_Move: a single-player walker's friction is reset after the move. A multiplayer server
    // keeps it (a func_friction's factor stays on the player).
    if !pm.multiplayer && pm.movetype == MOVETYPE_WALK {
        pm.friction = EntFriction(1.0);
    }
}

fn player_move_inner<W: World, H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    cmd: UserCmd,
    mv: &MoveVars,
    world: &W,
    host: &mut H,
) {
    let mut cmd = cmd;
    // SV_RunCmd sets pmove->frametime before PM_Move; the punch drop reads it.
    pm.frametime = x87!(w(f32::from(cmd.msec)) * 0.001);
    // Adjust speeds and angles first, as the engine does.
    check_parameters(hooks, pm, &mut cmd, mv, world, host);
    // Assume we don't touch anything.
    pm.touches.clear();

    reduce_timers(pm, &cmd);

    let (forward, right, _) = angle_vectors(pm.angles);

    // Special handling for spectator and observers. (iuser1 is set if the player's in observer
    // mode).
    if (pm.spectator || pm.iuser1 > 0) && should_do_spect_mode(pm) {
        spectator_move(pm, &cmd, mv, world, forward, right);
        categorize_position(pm, world);
        return;
    }

    // Always try and unstick us unless we are in NOCLIP mode.
    if pm.movetype != MOVETYPE_NOCLIP
        && pm.movetype != MOVETYPE_NONE
        && check_stuck(pm, i32::from(cmd.buttons), world)
    {
        // Can't move, we're stuck.
        return;
    }

    categorize_position(pm, world);

    // Store off the starting water level.
    pm.oldwaterlevel = pm.waterlevel;

    // If we are not on ground, store off how fast we are moving down.
    if pm.onground == -1 {
        pm.fl_fall_velocity = -pm.velocity[2];
    }

    // Don't run ladder code if dead or on a train. PM_Ladder runs before PM_Duck, so it tests the
    // hull of the previous frame.
    let no_ladder = pm.dead || pm.flags & FL_ONTRAIN != 0 || pm.iuser3 & PLAYER_PREVENT_CLIMB != 0;
    let ladder = if no_ladder {
        None
    } else {
        world.ladder(pm.usehull, pm.origin)
    };
    let on_ladder = ladder.is_some();
    duck(hooks, pm, &mut cmd, world, host);
    sound::update_step_sound(hooks, pm, mv, world, host);
    if !pm.dead && pm.flags & FL_ONTRAIN == 0 {
        if let Some(pe) = ladder {
            match hooks {
                Some(h) if !h.pm_ladder_move.is_empty() => {
                    let player = host.player();
                    let ladder = u16::try_from(pe.info).unwrap_or(0);
                    h.pm_ladder_move
                        .dispatch(&mut (), host, player, ladder, |_, _, _, _| {
                            ladder_move(pm, &cmd, world, pe)
                        });
                }
                _ => ladder_move(pm, &cmd, world, pe),
            }
        } else if pm.movetype != MOVETYPE_WALK && pm.movetype != MOVETYPE_NOCLIP {
            // Clear ladder stuff unless player is noclipping.
            pm.movetype = MOVETYPE_WALK;
        }
    }

    // Handle movement. Only a dead player or one on a train reaches the switch with a movetype
    // other than WALK, FLY or NOCLIP: the reset above clears it.
    match pm.movetype {
        MOVETYPE_NONE => {}
        MOVETYPE_NOCLIP => no_clip(pm, &cmd, forward, right),
        MOVETYPE_TOSS | MOVETYPE_BOUNCE => physics_toss(pm, mv, world),
        MOVETYPE_FLY => fly_arm(hooks, pm, &cmd, mv, world, host, on_ladder),
        MOVETYPE_WALK => walk_branch(hooks, pm, &cmd, mv, world, host, forward, right, on_ladder),
        // A bogus movetype: the original prints it to the developer console and does not move.
        _ => {}
    }
}

/// Adds a full frame of gravity, and the vertical base velocity, to the velocity.
fn add_gravity(pm: &mut PlayerMove, mv: &MoveVars) {
    let ent_gravity = ent_gravity(pm);
    pm.velocity[2] = x87!(
        w(pm.velocity[2]) - w(ent_gravity) * mv.gravity * pm.frametime
            + w(pm.basevelocity[2]) * pm.frametime
    );
    pm.basevelocity[2] = 0.0;
    check_velocity(pm, mv);
}

/// Moves the origin by `push` with one player trace, and touches what it hit.
/// Does not change the velocity.
fn push_entity<W: World>(pm: &mut PlayerMove, world: &W, push: [f32; 3]) -> PmTrace {
    let end = [
        pm.origin[0] + push[0],
        pm.origin[1] + push[1],
        pm.origin[2] + push[2],
    ];
    let trace = world.trace(pm.usehull, pm.origin, end);
    pm.origin = trace.end_pos;
    // So we can run impact function afterwards.
    if trace.fraction < 1.0 && !trace.all_solid {
        add_to_touched(pm, trace, pm.velocity);
    }
    trace
}

/// The `MOVETYPE_TOSS` and `MOVETYPE_BOUNCE` arm of PM_PlayerMove: a dead player falls
/// under a full frame of gravity, slides or bounces off what it hits, and stops on a
/// floor (normal z over 0.7) once slower than 30 units/s, or at once when tossed.
/// The player switch sends only TOSS and BOUNCE here, so the FLY and missile branches of
/// the gravity test and the backoff are not taken: gravity is always added, and the
/// backoff is `2 - friction` for BOUNCE and 1 for TOSS.
fn physics_toss<W: World>(pm: &mut PlayerMove, mv: &MoveVars, world: &W) {
    check_water(pm, world);

    if pm.velocity[2] > 0.0 {
        pm.onground = -1;
    }

    // If on ground and not moving, return.
    if pm.onground != -1 && pm.basevelocity == [0.0; 3] && pm.velocity == [0.0; 3] {
        return;
    }

    check_velocity(pm, mv);

    // Add gravity.
    add_gravity(pm, mv);

    // Move origin. Base velocity is not properly accounted for since this entity will
    // move again after the bounce without taking it into account.
    for i in 0..3 {
        pm.velocity[i] += pm.basevelocity[i];
    }
    check_velocity(pm, mv);
    let mut push = pm.velocity.map(|v| v * pm.frametime);
    for i in 0..3 {
        pm.velocity[i] -= pm.basevelocity[i];
    }

    let trace = push_entity(pm, world, push);

    check_velocity(pm, mv);

    if trace.all_solid {
        // Entity is trapped in another solid.
        pm.onground = trace.ent;
        pm.velocity = [0.0; 3];
        return;
    }

    if trace.fraction == 1.0 {
        check_water(pm, world);
        return;
    }

    let (from, less) = if pm.movetype == MOVETYPE_BOUNCE {
        (2.0, pm.friction.0)
    } else {
        (1.0, 0.0)
    };
    pm.velocity = clip(pm.velocity, trace.plane_normal, from, less);

    // Stop if on ground.
    if trace.plane_normal[2] > 0.7 {
        if x87_is_negative!(w(pm.velocity[2]) - w(mv.gravity) * pm.frametime) {
            // We're rolling on the ground, add static friction.
            pm.onground = trace.ent;
            pm.velocity[2] = 0.0;
        }

        if pm.movetype != MOVETYPE_BOUNCE || x87_is_negative!(dot(pm.velocity, pm.velocity) - 900.0)
        {
            pm.onground = trace.ent;
            pm.velocity = [0.0; 3];
        } else {
            let scale = x87!((w(1.0) - trace.fraction) * pm.frametime * 0.9f32);
            push = pm.velocity.map(|v| v * scale);
            push_entity(pm, world, push);
        }
        // VectorSubtract of a cleared base: the velocity is unchanged.
    }

    // Check for in water.
    check_water(pm, world);
}

fn should_do_spect_mode(pm: &PlayerMove) -> bool {
    pm.iuser3 <= 0 || pm.deadflag == DEAD_DEAD
}

fn in_water(pm: &PlayerMove) -> bool {
    pm.waterlevel > 1
}

/// A roaming observer flies through walls: its speed drops by one and a half times the
/// ground friction, the command accelerates it up to sv_spectatormaxspeed, and the origin
/// moves along the velocity with no trace. A command that adds no speed still
/// moves the origin, except for a client whose movement version is older than the server's.
/// Every other mode copies the origin and angles of the target's physent, if the target is
/// in the list, and clears the velocity. The run button doubles the speed limit.
fn spectator_move<W: World>(
    pm: &mut PlayerMove,
    cmd: &UserCmd,
    mv: &MoveVars,
    world: &W,
    mut forward: [f32; 3],
    mut right: [f32; 3],
) {
    if pm.iuser1 != OBS_ROAMING {
        // All other modes just track some kind of target, so spectator PVS = target PVS.
        if pm.iuser2 <= 0 {
            return;
        }
        // Find the client this player's targeting.
        let Some(target) = world.physents().iter().find(|pe| pe.info == pm.iuser2) else {
            return;
        };
        // Use the target's position as own origin for PVS, and no velocity.
        pm.angles = target.angles;
        pm.origin = target.origin;
        pm.velocity = [0.0; 3];
        return;
    }

    // Move around in normal spectator method.
    if x87_is_negative!(length(pm.velocity) - 1.0) {
        pm.velocity = [0.0; 3];
    } else {
        // Extra friction, then scale the velocity.
        let slow = x87_is_negative!(length(pm.velocity) - mv.stopspeed);
        let scale = x87!({
            let speed = length(pm.velocity);
            let control = if slow { w(mv.stopspeed) } else { speed };
            let drop = control * pm.frametime * (w(1.5) * mv.friction);
            (speed - drop).at_least_zero() / speed
        });
        pm.velocity = pm.velocity.map(|x| scale * x);
    }

    // Accelerate.
    let mut fmove = cmd.forwardmove;
    let mut smove = cmd.sidemove;
    let mut spectatormaxspeed = mv.spectatormaxspeed;
    if i32::from(cmd.buttons) & IN_RUN != 0 {
        let accel = if pm.fuser3 > 0.0 {
            pm.fuser3
        } else {
            x87!(w(mv.airaccelerate) / 100.0).max(7.0)
        };
        fmove *= accel;
        smove *= accel;
        spectatormaxspeed *= 2.0;
    }

    normalize(&mut forward);
    normalize(&mut right);

    let wishvel = wish(forward, fmove, right, smove, cmd.upmove);

    let mut wishdir = wishvel;
    normalize(&mut wishdir);

    // Clamp to server defined max speed. The scaled wishvel is not read again. Below the
    // maximum the speed stays on the stack.
    let capped = x87_is_negative!(w(spectatormaxspeed) - length(wishvel));

    if x87_is_negative!({
        let wishspeed = if capped {
            w(spectatormaxspeed)
        } else {
            length(wishvel)
        };
        dot(pm.velocity, wishdir) - wishspeed
    }) {
        pm.velocity = x87!({
            let wishspeed = if capped {
                w(spectatormaxspeed)
            } else {
                length(wishvel)
            };
            let addspeed = wishspeed - dot(pm.velocity, wishdir);
            let accelspeed = (w(mv.accelerate) * pm.frametime * wishspeed).least(addspeed);
            [0, 1, 2].map(|i| accelspeed * wishdir[i] + pm.velocity[i])
        });
    } else if pm.settings.movement_version < MovementVersion::SERVER {
        return;
    }

    // Move
    pm.origin = vector_ma(pm.origin, pm.frametime, pm.velocity);
}

/// The `MOVETYPE_FLY` arm of PM_PlayerMove. A player on a ladder
/// is flown by PM_LadderMove, and a jump on the ladder is not a PM_Jump.
fn fly_arm<W: World, H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    cmd: &UserCmd,
    mv: &MoveVars,
    world: &W,
    host: &mut H,
    on_ladder: bool,
) {
    check_water(pm, world);

    // Was jump button pressed? On a ladder the jump is the leap of PM_LadderMove.
    if i32::from(cmd.buttons) & IN_JUMP != 0 {
        if !on_ladder {
            jump(hooks, pm, cmd, mv, host);
        }
    } else {
        pm.oldbuttons &= !IN_JUMP;
    }

    // Perform the move accounting for any base velocity.
    for i in 0..3 {
        pm.velocity[i] += pm.basevelocity[i];
    }
    fly_move(pm, mv, world);
    for i in 0..3 {
        pm.velocity[i] -= pm.basevelocity[i];
    }
}

/// The `MOVETYPE_WALK` arm of PM_PlayerMove, minus ladders and sounds.
#[allow(clippy::too_many_arguments)]
fn walk_branch<W: World, H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    cmd: &UserCmd,
    mv: &MoveVars,
    world: &W,
    host: &mut H,
    forward: [f32; 3],
    right: [f32; 3],
    on_ladder: bool,
) {
    // PM_InWater is waterlevel > 1; the gravity is added out of the water only.
    if !in_water(pm) {
        add_correct_gravity(pm, mv);
    }

    // If we are leaping out of the water, just update the counters.
    if pm.waterjumptime != 0.0 {
        chain!(hooks, host, pm_water_jump, |_h| water_jump(pm, cmd));
        fly_move(pm, mv, world);
        // Make sure waterlevel is set correctly
        check_water(pm, world);
        return;
    }

    // If we are swimming in the water, see if we are nudging against a place we can jump up out
    // of, and, if so, start out jump. Otherwise, if we are not moving up, reset the jump timer.
    if pm.waterlevel >= 2 {
        if pm.waterlevel == 2 {
            chain!(hooks, host, pm_check_water_jump, |_h| check_water_jump(
                pm, world, forward
            ));
        }

        // If we are falling again, then we must not trying to jump out of water any more.
        if pm.velocity[2] < 0.0 && pm.waterjumptime != 0.0 {
            pm.waterjumptime = 0.0;
        }

        // Was jump button pressed?
        if i32::from(cmd.buttons) & IN_JUMP != 0 {
            jump(hooks, pm, cmd, mv, host);
        } else {
            pm.oldbuttons &= !IN_JUMP;
        }

        // Perform regular water movement
        water_move(pm, cmd, mv, world, forward, right);

        for i in 0..3 {
            pm.velocity[i] -= pm.basevelocity[i];
        }

        // Get a final position
        categorize_position(pm, world);
        // Did we enter or leave the water?
        sound::play_water_sounds(pm, host);
        return;
    }

    // Not underwater. Was jump button pressed? PM_PlayerMove
    if i32::from(cmd.buttons) & IN_JUMP != 0 {
        if !on_ladder {
            jump(hooks, pm, cmd, mv, host);
        }
    } else {
        pm.oldbuttons &= !IN_JUMP;
    }

    if pm.onground != -1 {
        pm.velocity[2] = 0.0;
        friction(pm, mv, world);
    }

    check_velocity(pm, mv);

    if pm.onground != -1 {
        walk_move(pm, cmd, mv, world, forward, right);
    } else {
        air_move(hooks, pm, cmd, mv, world, forward, right, host);
    }

    categorize_position(pm, world);

    // Pull the base velocity back out, as the engine does after the move.
    for i in 0..3 {
        pm.velocity[i] -= pm.basevelocity[i];
    }

    check_velocity(pm, mv);

    // Add any remaining gravitational component, out of the water only.
    if pm.waterlevel <= 1 {
        fixup_gravity_velocity(pm, mv);
    }

    if pm.onground != -1 {
        pm.velocity[2] = 0.0;
    }

    check_falling(hooks, pm, mv, host);
    // Did we enter or leave the water?
    sound::play_water_sounds(pm, host);
}

/// A landing fast enough plays the step of the ground, by fall speed, and punches the
/// view; the landing resets flFallVelocity.
fn check_falling<H: PmHost>(hooks: Chains, pm: &mut PlayerMove, mv: &MoveVars, host: &mut H) {
    if pm.onground != -1 && !pm.dead && pm.fl_fall_velocity >= PM_PLAYER_FALL_PUNCH_THRESHHOLD {
        let mut fvol: f32 = 0.5;

        if pm.waterlevel <= 0 {
            if pm.fl_fall_velocity > PM_PLAYER_MAX_SAFE_FALL_SPEED {
                fvol = 1.0;
            } else if pm.fl_fall_velocity > PM_PLAYER_MAX_SAFE_FALL_SPEED / 2.0 {
                fvol = 0.85;
            } else if pm.fl_fall_velocity < PM_PLAYER_MIN_BOUNCE_SPEED {
                fvol = 0.0;
            }
        }

        if fvol > 0.0 {
            sound::catagorize_texture_type(pm, host);
            // play step sound for current texture
            let step = map_texture_type_step_type(pm.chtexturetype);
            sound::play_step_sound(hooks, pm, mv, host, step, fvol);
            pm.fl_time_step_sound = 300;

            // Knock the screen around a little bit, temporary effect: punch z axis
            pm.punchangle[2] = x87!(w(pm.fl_fall_velocity) * 0.013);

            if pm.punchangle[0] > 8.0 {
                pm.punchangle[0] = 8.0;
            }
        }
    }

    if pm.onground != -1 {
        pm.fl_fall_velocity = 0.0;
    }
}

/// The noclip move: the view's forward and right, normalized, carry the command's
/// move, and the origin moves along the result for one frame. The velocity is cleared.
fn no_clip(pm: &mut PlayerMove, cmd: &UserCmd, mut forward: [f32; 3], mut right: [f32; 3]) {
    let mut fmove = cmd.forwardmove;
    let mut smove = cmd.sidemove;
    if i32::from(cmd.buttons) & IN_RUN != 0 && pm.fuser3 > 0.0 {
        fmove *= pm.fuser3;
        smove *= pm.fuser3;
    }

    normalize(&mut forward);
    normalize(&mut right);

    // Determine x and y parts of velocity, then the vertical part of the command.
    let wishvel = wish(forward, fmove, right, smove, cmd.upmove);
    pm.origin = vector_ma(pm.origin, pm.frametime, wishvel);

    // Zero out the velocity so that we don't accumulate a huge downward velocity from gravity.
    pm.velocity = [0.0; 3];
}

/// Clamps the command to the
/// maxspeed, and sets the view angles from the command.
fn check_parameters<W: World, H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    cmd: &mut UserCmd,
    mv: &MoveVars,
    world: &W,
    host: &mut H,
) {
    pm.maxspeed = mv.maxspeed;
    let moves = [cmd.sidemove, cmd.forwardmove, cmd.upmove];

    let maxspeed = pm.clientmaxspeed;
    if maxspeed != 0.0 {
        pm.maxspeed = maxspeed.min(pm.maxspeed);
    }

    if moves != [0.0; 3] && x87_is_negative!(w(pm.maxspeed) - length(moves)) {
        [cmd.sidemove, cmd.forwardmove, cmd.upmove] = x87!({
            let ratio = w(pm.maxspeed) / length(moves);
            moves.map(|x| ratio * x)
        });
    }

    // A frozen or train-bound or dead player does not move.
    if pm.flags & (FL_FROZEN | FL_ONTRAIN) != 0 || pm.dead {
        cmd.forwardmove = 0.0;
        cmd.sidemove = 0.0;
        cmd.upmove = 0.0;
    }

    drop_punch_angle(&mut pm.punchangle, pm.frametime);

    if !pm.dead {
        // Take angles from command, with the punch added.
        let v_angle = [
            cmd.viewangles[0] + pm.punchangle[0],
            cmd.viewangles[1] + pm.punchangle[1],
            cmd.viewangles[2] + pm.punchangle[2],
        ];
        let roll = calc_roll(v_angle, pm.velocity, mv.rollangle, mv.rollspeed) * 4.0;
        pm.angles = [v_angle[0], v_angle[1], roll];
    } else {
        // A dead player keeps the view it had.
        pm.angles = pm.oldangles;
    }

    // Set dead player view_offset. A player killed halfway into a duck stands up first, where the
    // standing hull fits.
    if pm.dead {
        if pm.in_duck {
            undruck(hooks, pm, world, host);
            pm.in_duck = false;
        }
        pm.view_ofs[2] = PM_DEAD_VIEWHEIGHT;
    }

    if pm.angles[1] > 180.0 {
        pm.angles[1] -= 360.0;
    }
}

/// The punch shrinks by `(10 + len * 0.5) * frametime` along its own direction,
/// and never past zero.
pub fn drop_punch_angle(punchangle: &mut [f32; 3], frametime: f32) {
    if *punchangle == [0.0; 3] {
        return;
    }
    let scale = x87!({
        let len = length(*punchangle);
        (len - (len * 0.5 + 10.0) * frametime).at_least_zero()
    });
    normalize(punchangle);
    *punchangle = punchangle.map(|x| scale * x);
}

#[doc(hidden)]
pub fn calc_roll(angles: [f32; 3], velocity: [f32; 3], rollangle: f32, rollspeed: f32) -> f32 {
    let (_, right, _) = angle_vectors(angles);
    let sign = if x87_is_negative!(dot(velocity, right)) {
        -1.0
    } else {
        1.0
    };
    if x87_is_negative!(dot(velocity, right) * sign - rollspeed) {
        // `+ 0.0` is the fabs of a speed of -0.
        (x87!(dot(velocity, right) * sign * rollangle / rollspeed) + 0.0) * sign
    } else {
        rollangle * sign
    }
}

/// forward, right and up of `angles`,
/// with the float trigonometry of the engine.
pub fn angle_vectors(angles: [f32; 3]) -> ([f32; 3], [f32; 3], [f32; 3]) {
    // Degrees to radians: 2 pi / 360, in double.
    let radians = angles.map(|deg| x87!(w(deg) * f64::from_bits(0x3f91_df46_a252_9d39)));
    let ([sp, sy, sr], [cp, cy, cr]) = gs_bsp::libm::sincosf3(radians);

    let forward = [cp * cy, cp * sy, -sp];
    // The compiled code stores this one product; the other sums round once.
    let tilted = x87!(w(sp) * -sr * cy);
    let [right0, right1, up0, up1] = x87!([
        w(sy) * cr + tilted,
        w(sp) * -sr * sy - w(cr) * cy,
        w(cr) * sp * cy + w(sr) * sy,
        w(cr) * sp * sy - w(sr) * cy,
    ]);
    let right = [right0, right1, -sr * cp];
    let up = [up0, up1, cr * cp];
    (forward, right, up)
}

/// Sets `onground` from a
/// trace one unit below the origin, and drops the player onto the ground.
#[doc(hidden)]
pub fn categorize_position<W: World>(pm: &mut PlayerMove, world: &W) {
    // Water first: the level and type, and the current's push on the base velocity.
    check_water(pm, world);

    if pm.settings.movement_version >= MovementVersion::SERVER
        && matches!(pm.movetype, MOVETYPE_NOCLIP | MOVETYPE_NONE)
    {
        pm.onground = -1;
        return;
    }

    let point = [pm.origin[0], pm.origin[1], pm.origin[2] - 2.0];

    // Shooting up really fast: definitely not on the ground.
    if pm.velocity[2] > 180.0 {
        pm.onground = -1;
        return;
    }

    let tr = world.trace(pm.usehull, pm.origin, point);

    // A steep plane, or no hit (a zero normal), is not ground. Otherwise the
    // ground is the physent under us, the world being physent 0.
    if tr.plane_normal[2] < 0.7 {
        pm.onground = -1;
    } else {
        pm.onground = tr.ent;
    }

    if pm.onground != -1 {
        // Then we are not in water jump sequence
        pm.waterjumptime = 0.0;

        // If we could make the move, drop us down that 1 pixel
        if pm.waterlevel < 2 && !tr.start_solid && !tr.all_solid {
            pm.origin = tr.end_pos;
        }
    }

    // Standing on an entity other than the world: signal that we are touching it.
    if tr.ent > 0 {
        add_to_touched(pm, tr, pm.velocity);
    }
}

/// Adds the trace to the touch list, unless its physent is already in it. The trace's deltavelocity
/// is `impactvelocity`. Returns whether it was added. The engine's copy does the same. Its message
/// and its bound for a full list are never reached, as one physent is in the list once.
#[doc(hidden)]
pub fn add_to_touched(pm: &mut PlayerMove, tr: PmTrace, impactvelocity: [f32; 3]) -> bool {
    // Already in the list: a physent is touched once per move.
    if pm.touches.iter().any(|t| t.tr.ent == tr.ent) {
        return false;
    }
    // One entry per physent, and a move sees at most MAX_PHYSENTS physents, so the
    // list never grows past MAX_PHYSENTS (the original's array has the same bound).
    pm.touches.push(PmTouch {
        tr,
        deltavelocity: impactvelocity,
    });
    true
}

/// Whether a point's contents are water, slime or lava: the test of PM_CheckWater.
fn is_water_contents(cont: i32) -> bool {
    cont <= CONTENTS_WATER && cont > CONTENTS_TRANSLUCENT
}

/// Sets `waterlevel` and `watertype` from the contents at the feet, the hull
/// midpoint and the eyes, and pushes the base velocity with a current.
/// The game-fix dead check is not taken.
#[doc(hidden)]
pub fn check_water<W: World>(pm: &mut PlayerMove, world: &W) {
    // Assume that we are not in water at all.
    pm.waterlevel = 0;
    pm.watertype = CONTENTS_EMPTY;

    // PM_CheckWater deliberately does not put corpses or dead observers in water.
    if pm.dead || pm.deadflag != 0 {
        return;
    }

    let mins = PLAYER_MINS[pm.usehull];
    let maxs = PLAYER_MAXS[pm.usehull];

    // Pick a spot just above the player's feet.
    let mut point = [
        pm.origin[0] + (mins[0] + maxs[0]) * 0.5,
        pm.origin[1] + (mins[1] + maxs[1]) * 0.5,
        x87!(w(pm.origin[2]) + mins[2] + 1.0),
    ];
    let (cont, truecont) = world.point_contents(point);

    // Are we under water? (not solid and not empty?)
    if !is_water_contents(cont) {
        return;
    }

    // Set water type. We are at least at level one.
    pm.watertype = cont;
    pm.waterlevel = 1;

    // Now check a point that is at the player hull midpoint.
    let height = mins[2] + maxs[2];
    let heightover2 = height * 0.5;
    point[2] = pm.origin[2] + heightover2;
    let (cont, _) = world.point_contents(point);

    // If that point is also under water, set a higher water level.
    if is_water_contents(cont) {
        pm.waterlevel = 2;

        // Now check the eye position. (view_ofs is relative to the origin)
        point[2] = pm.origin[2] + pm.view_ofs[2];
        let (cont, _) = world.point_contents(point);
        if is_water_contents(cont) {
            // In over our eyes
            pm.waterlevel = 3;
        }
    }

    // Adjust velocity based on water current, if any. The deeper we are, the stronger it is.
    if (CONTENTS_CURRENT_DOWN..=CONTENTS_CURRENT_0).contains(&truecont) {
        const CURRENT_TABLE: [[f32; 3]; 6] = [
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ];
        let dir = CURRENT_TABLE[(CONTENTS_CURRENT_0 - truecont) as usize];
        // VectorMA with the float scale 50 * waterlevel.
        let scale = 50.0 * pm.waterlevel as f32;
        for i in 0..3 {
            pm.basevelocity[i] += scale * dir[i];
        }
    }
}

/// Swimming: the wish velocity from the view vectors, the water friction, the
/// water acceleration, then the move, with a step up out of the water if the
/// move is blocked.
#[doc(hidden)]
pub fn water_move<W: World>(
    pm: &mut PlayerMove,
    cmd: &UserCmd,
    mv: &MoveVars,
    world: &W,
    forward: [f32; 3],
    right: [f32; 3],
) {
    // user intentions
    let idle = cmd.forwardmove == 0.0 && cmd.sidemove == 0.0 && cmd.upmove == 0.0;
    // Sinking after no other movement occurs: drift towards bottom. Else go straight up by
    // upmove amount.
    let up = if idle { -60.0 } else { cmd.upmove };
    let mut wishvel = wish(forward, cmd.forwardmove, right, cmd.sidemove, up);

    // Cap speed, and slow us down a bit.
    let wishspeed = if x87_is_negative!(w(pm.maxspeed) - length(wishvel)) {
        let scale = x87!(w(pm.maxspeed) / length(wishvel));
        wishvel = wishvel.map(|x| x * scale);
        x87!(w(pm.maxspeed) * 0.8)
    } else {
        x87!(length(wishvel) * 0.8)
    };
    for i in 0..3 {
        pm.velocity[i] += pm.basevelocity[i];
    }

    // Water friction
    let mut newspeed = 0.0;
    if pm.velocity != [0.0; 3] {
        let scale;
        [newspeed, scale] = x87!({
            let speed = length(pm.velocity);
            let drop = w(mv.friction) * pm.friction.0 * pm.frametime * speed;
            let newspeed = (speed - drop).at_least_zero();
            [newspeed, newspeed / speed]
        });
        pm.velocity = pm.velocity.map(|x| x * scale);
    }

    // water acceleration
    if wishspeed < 0.1 {
        return;
    }

    let addspeed = wishspeed - newspeed;
    if addspeed > 0.0 {
        normalize(&mut wishvel);
        pm.velocity = x87!({
            let accelspeed = w(mv.accelerate) * pm.friction.0 * pm.frametime * wishspeed;
            let accelspeed = accelspeed.least(w(addspeed));
            [0, 1, 2].map(|i| accelspeed * wishvel[i] + pm.velocity[i])
        });
    }

    // Now move
    // assume it is a stair or a slope, so press down from stepheight above
    let dest = vector_ma(pm.origin, pm.frametime, pm.velocity);
    let mut start = dest;
    start[2] = x87!(w(1.0) + mv.stepsize + dest[2]);
    let tr = world.trace(pm.usehull, start, dest);

    // FIXME: check steep slope?
    if !tr.start_solid && !tr.all_solid {
        // walked up the step, so just keep result and exit
        pm.origin = tr.end_pos;
        return;
    }

    // Try moving straight along out normal path.
    fly_move(pm, mv, world);
}

/// Carries the velocity of a water jump, and ends the jump when its time is up
/// or the player has left the water.
#[doc(hidden)]
pub fn water_jump(pm: &mut PlayerMove, cmd: &UserCmd) {
    if pm.waterjumptime > 10000.0 {
        pm.waterjumptime = 10000.0;
    }

    if pm.waterjumptime == 0.0 {
        return;
    }

    pm.waterjumptime -= f32::from(cmd.msec);

    if pm.waterjumptime < 0.0 || pm.waterlevel == 0 {
        pm.waterjumptime = 0.0;
        pm.flags &= !FL_WATERJUMP;
    }

    pm.velocity[0] = pm.movedir[0];
    pm.velocity[1] = pm.movedir[1];
}

/// Starts a water jump when a swimmer at the surface is moving at a ledge with
/// room above it. Traces with the point hull, usehull 2.
#[doc(hidden)]
pub fn check_water_jump<W: World>(pm: &mut PlayerMove, world: &W, forward: [f32; 3]) {
    // Already water jumping.
    if pm.waterjumptime != 0.0 {
        return;
    }

    // Don't hop out if we just jumped in: only hop out if we are moving up.
    if pm.velocity[2] < -180.0 {
        return;
    }

    // See if we are backing up. Must be moving.
    let mut flatvelocity = [pm.velocity[0], pm.velocity[1], 0.0];
    let curspeed = normalize(&mut flatvelocity);

    // See if near an edge.
    let mut flatforward = [forward[0], forward[1], 0.0];
    normalize(&mut flatforward);

    // Are we backing into water from steps or something? If so, don't pop forward.
    if curspeed != 0.0 && x87_is_negative!(dot(flatvelocity, flatforward)) {
        return;
    }

    let mut vecstart = pm.origin;
    vecstart[2] += WJ_HEIGHT;
    let mut vecend = vector_ma(vecstart, 24.0, flatforward);

    // Trace, this trace should use the point sized collision hull
    let tr = world.trace(2, vecstart, vecend);

    // Facing a near vertical wall?
    if tr.fraction < 1.0 && tr.plane_normal[2].abs() < 0.1 {
        vecstart[2] += PLAYER_MAXS[pm.usehull][2] - WJ_HEIGHT;
        vecend = vector_ma(vecstart, 24.0, flatforward);
        // VectorMA(vec3_origin, -50, normal, movedir): the 0 is added, so -0 becomes +0.
        pm.movedir = [0, 1, 2].map(|i| 0.0 + (-50.0 * tr.plane_normal[i]));

        let tr = world.trace(2, vecstart, vecend);
        if tr.fraction == 1.0 {
            pm.waterjumptime = 2000.0;
            pm.velocity[2] = 225.0;
            pm.oldbuttons |= IN_JUMP;
            pm.flags |= FL_WATERJUMP;
        }
    }
}

/// Ground friction, with the edge
/// friction when there is no ground under the leading edge.
#[doc(hidden)]
pub fn friction<W: World>(pm: &mut PlayerMove, mv: &MoveVars, world: &W) {
    // If we are in water jump cycle, don't apply friction
    if pm.waterjumptime != 0.0 {
        return;
    }

    let vel = pm.velocity;
    // Too slow to bother.
    if x87_is_negative!(length(vel) - 0.1f32) {
        return;
    }

    // The water friction term is commented out upstream, so a player in the air keeps its speed.
    if pm.onground == -1 {
        return;
    }

    let [x, y, speed] = x87!({
        let speed = length(vel);
        let ahead = |i: usize| w(vel[i]) / speed * 16.0 + pm.origin[i];
        [ahead(0), ahead(1), speed]
    });
    let [start_z, stop_z] = x87!({
        let feet = w(pm.origin[2]) + PLAYER_MINS[pm.usehull][2];
        [feet, feet - 34.0]
    });

    let tr = world.trace(pm.usehull, [x, y, start_z], [x, y, stop_z]);
    let edge = if tr.fraction == 1.0 {
        mv.edgefriction
    } else {
        1.0
    };
    let control = if speed < mv.stopspeed {
        mv.stopspeed
    } else {
        speed
    };
    pm.velocity = x87!({
        let drop = w(mv.friction) * edge * pm.friction.0 * (w(control) * pm.frametime);
        let newspeed = (w(speed) - drop).at_least_zero() / speed;
        vel.map(|v| newspeed * v)
    });
}

#[doc(hidden)]
pub fn accelerate(pm: &mut PlayerMove, wishdir: [f32; 3], wishspeed: f32, accel: f32) {
    // Dead player's don't accelerate. If waterjumping, don't accelerate.
    if pm.dead || pm.waterjumptime != 0.0 {
        return;
    }

    speed_up(
        pm,
        wishdir,
        wishspeed,
        [accel, pm.frametime, wishspeed, pm.friction.0],
    );
}

/// The end of PM_Accelerate and PM_AirAccelerate: raises the speed along `wishdir` towards
/// `wishspeed`, by at most the product of `accelspeed`.
fn speed_up(pm: &mut PlayerMove, wishdir: [f32; 3], wishspeed: f32, accelspeed: [f32; 4]) {
    // Nothing to add.
    if !x87_is_negative!(dot(pm.velocity, wishdir) - wishspeed) {
        return;
    }
    pm.velocity = x87!({
        let addspeed = w(wishspeed) - dot(pm.velocity, wishdir);
        let [a, b, c, d] = accelspeed;
        let accelspeed = (w(a) * b * c * d).least(addspeed);
        [0, 1, 2].map(|i| accelspeed * wishdir[i] + pm.velocity[i])
    });
}

/// Air acceleration, the air counterpart of `accelerate`. The wish speed is a
/// float and is capped at 30 units, so the air steering stays small.
#[doc(hidden)]
pub fn air_accelerate(pm: &mut PlayerMove, wishdir: [f32; 3], wishspeed: f32, accel: f32) {
    // Dead, or waterjumping: no air acceleration.
    if pm.dead || pm.waterjumptime != 0.0 {
        return;
    }

    let mut wishspd = wishspeed;
    if wishspd > 30.0 {
        wishspd = 30.0;
    }

    // The speed gained goes by wishspeed, not by the capped wishspd.
    speed_up(
        pm,
        wishdir,
        wishspd,
        [wishspeed, accel, pm.frametime, pm.friction.0],
    );
}

/// The air move: the wish direction from the view vectors and the command, the
/// air acceleration, the base velocity, then the slide move. It leaves
/// `onground` alone; the caller categorizes the position after it.
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn air_move<W: World, H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    cmd: &UserCmd,
    mv: &MoveVars,
    world: &W,
    forward: [f32; 3],
    right: [f32; 3],
    host: &mut H,
) {
    chain!(hooks, host, pm_air_move, |h| air_move_port(
        hooks, pm, cmd, mv, world, forward, right, h
    ));
}

#[allow(clippy::too_many_arguments)]
fn air_move_port<W: World, H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    cmd: &UserCmd,
    mv: &MoveVars,
    world: &W,
    forward: [f32; 3],
    right: [f32; 3],
    host: &mut H,
) {
    let fmove = cmd.forwardmove;
    let smove = cmd.sidemove;

    // Zero the z of the view vectors, then normalize them.
    let mut forward = [forward[0], forward[1], 0.0];
    let mut right = [right[0], right[1], 0.0];
    normalize(&mut forward);
    normalize(&mut right);

    let mut wishvel = wish(forward, fmove, right, smove, 0.0);
    wishvel[2] = 0.0;

    let mut wishdir = wishvel;
    let mut wishspeed = normalize(&mut wishdir);
    // The engine scales wishvel to maxspeed too; only wishdir and wishspeed are read after.
    if wishspeed > pm.maxspeed {
        wishspeed = pm.maxspeed;
    }

    let accel = mv.airaccelerate;
    match hooks {
        Some(h) if !h.pm_air_accelerate.is_empty() => {
            let player = host.player();
            h.pm_air_accelerate.dispatch(
                &mut (),
                host,
                player,
                wishdir,
                wishspeed,
                accel,
                |_, _, _, wishdir, wishspeed, accel| air_accelerate(pm, wishdir, wishspeed, accel),
            );
        }
        _ => air_accelerate(pm, wishdir, wishspeed, accel),
    }

    // Add in any base velocity to the current velocity.
    for i in 0..3 {
        pm.velocity[i] += pm.basevelocity[i];
    }

    fly_move(pm, mv, world);
}

/// Moves along the ground, with a
/// step up and back down, and picks the longer of the two moves.
#[doc(hidden)]
pub fn walk_move<W: World>(
    pm: &mut PlayerMove,
    cmd: &UserCmd,
    mv: &MoveVars,
    world: &W,
    forward: [f32; 3],
    right: [f32; 3],
) {
    jump_penalty(pm, pm.settings.stamina_restore_rate);

    let mut fmove = cmd.forwardmove;
    let mut smove = cmd.sidemove;
    let mut maxspeed = pm.maxspeed;
    if i32::from(cmd.buttons) & IN_RUN != 0 && pm.fuser3 > 0.0 {
        fmove *= pm.fuser3;
        smove *= pm.fuser3;
        maxspeed *= 2.0;
    }

    // Zero the z of the view vectors, then normalize them.
    let mut forward = [forward[0], forward[1], 0.0];
    let mut right = [right[0], right[1], 0.0];
    normalize(&mut forward);
    normalize(&mut right);

    let mut wishvel = wish(forward, fmove, right, smove, 0.0);
    wishvel[2] = 0.0;

    let mut wishdir = wishvel;
    let mut wishspeed = normalize(&mut wishdir);
    if wishspeed > maxspeed {
        // The engine also scales wishvel here; only wishspeed and wishdir are read after.
        wishspeed = maxspeed;
    }

    pm.velocity[2] = 0.0;
    accelerate(pm, wishdir, wishspeed, mv.accelerate);
    pm.velocity[2] = 0.0;

    for i in 0..3 {
        pm.velocity[i] += pm.basevelocity[i];
    }

    if x87_is_negative!(length(pm.velocity) - 1.0) {
        pm.velocity = [0.0; 3];
        return;
    }

    let oldonground = pm.onground;

    // First try the move straight to the next spot.
    let mut dest = vector_ma(pm.origin, pm.frametime, pm.velocity);
    dest[2] = pm.origin[2];
    let tr = world.trace(pm.usehull, pm.origin, dest);
    if tr.fraction == 1.0 {
        pm.origin = tr.end_pos;
        return;
    }

    // Don't walk up stairs if not on ground, unless in the water.
    if oldonground == -1 && pm.waterlevel == 0 {
        return;
    }

    // If we are jumping out of water, don't do anything more.
    if pm.waterjumptime != 0.0 {
        return;
    }

    // Slide along the walls, then try again one step up, and keep the farther move.
    let original = pm.origin;
    let originalvel = pm.velocity;

    fly_move(pm, mv, world);

    let down = pm.origin;
    let downvel = pm.velocity;

    pm.origin = original;
    pm.velocity = originalvel;

    // Start out one step up.
    let mut dest = pm.origin;
    dest[2] += mv.stepsize;
    let tr = world.trace(pm.usehull, pm.origin, dest);
    if !tr.start_solid && !tr.all_solid {
        pm.origin = tr.end_pos;
    }

    fly_move(pm, mv, world);

    // Then back down by the step height.
    let mut dest = pm.origin;
    dest[2] -= mv.stepsize;
    let tr = world.trace(pm.usehull, pm.origin, dest);

    let usedown = if tr.plane_normal[2] < 0.7 {
        // Not on the ground any more: the original move stands.
        true
    } else {
        if !tr.start_solid && !tr.all_solid {
            pm.origin = tr.end_pos;
        }
        let up = pm.origin;
        let [down_x, down_y] = [0, 1].map(|i| down[i] - original[i]);
        let [up_x, up_y] = [0, 1].map(|i| up[i] - original[i]);
        // downdist > updist
        if [down_x, down_y] != [up_x, up_y]
            && x87_is_negative!(
                (w(up_x) * up_x + w(up_y) * up_y) - (w(down_x) * down_x + w(down_y) * down_y)
            )
        {
            true
        } else {
            pm.velocity[2] = downvel[2];
            false
        }
    };

    if usedown {
        pm.origin = down;
        pm.velocity = downvel;
    }
}

/// The slide move: PM_FlyMove_New when mp_flymove_method is set, else the original.
#[doc(hidden)]
pub fn fly_move<W: World>(pm: &mut PlayerMove, mv: &MoveVars, world: &W) {
    if pm.settings.flymove_method != 0.0 {
        fly_move_new(pm, world);
    } else {
        fly_move_classic(pm, mv, world);
    }
}

/// `PM_FlyMove_New`, selected by `mp_flymove_method`.
///
/// `endVelocity` in the original function is read before it is ever written. It never reaches a
/// player field, so it is intentionally absent here.
fn fly_move_new<W: World>(pm: &mut PlayerMove, world: &W) {
    let mut planes = [[0.0; 3]; MAX_CLIP_PLANES];
    let mut numplanes = 1;
    planes[0] = pm.velocity;
    normalize(&mut planes[0]);
    let mut time_left = pm.frametime;
    for _ in 0..4 {
        let end = vector_ma(pm.origin, time_left, pm.velocity);
        let tr = world.trace(pm.usehull, pm.origin, end);
        if tr.all_solid {
            // Trapped in a solid: no falling damage builds up, sideways moves still work.
            pm.velocity[2] = 0.0;
            return;
        }
        if tr.fraction > 0.0 {
            pm.origin = tr.end_pos;
        }
        if tr.fraction == 1.0 {
            break;
        }
        add_to_touched(pm, tr, pm.velocity);
        time_left = x87!(w(time_left) - w(time_left) * tr.fraction);
        if numplanes >= MAX_CLIP_PLANES {
            pm.velocity = [0.0; 3];
            break;
        }
        // The same plane as before: push the velocity out along it.
        if planes[..numplanes]
            .iter()
            .any(|p| x87_is_negative!(w(0.99) - dot(tr.plane_normal, *p)))
        {
            for i in 0..3 {
                pm.velocity[i] += tr.plane_normal[i];
            }
            continue;
        }
        planes[numplanes] = tr.plane_normal;
        numplanes += 1;
        let planes = &planes[..numplanes];
        // The first plane the move enters; none leaves the velocity as it is.
        if let Some(i) =
            (0..numplanes).find(|&i| x87_is_negative!(dot(pm.velocity, planes[i]) - 0.1))
        {
            let clip = clip_to_planes::<exact::Near>(pm.velocity, planes, i).unwrap_or_else(|| {
                exact::slow(|| clip_to_planes::<gs_bsp::x87::F80>(pm.velocity, planes, i))
                    .expect("no doubt")
            });
            match clip {
                Some(clip) => pm.velocity = clip,
                None => {
                    // Stop dead at a triple plane interaction.
                    pm.velocity = [0.0; 3];
                    return;
                }
            }
        }
    }
}

/// The move goes into the plane: `DotProduct(v, plane) >= 0.1` does not, a double compare.
fn enters<R: Register>(v: [R; 3], plane: [f32; 3]) -> Option<bool> {
    (exact::dot(v, plane) - R::from(0.1)).negative()
}

/// PM_ClipVelocity on the stack, with an overbounce of 1.
fn slide<R: Register>(v: [R; 3], normal: [f32; 3]) -> Option<[R; 3]> {
    let backoff = exact::dot(v, normal);
    let mut out = v;
    for i in 0..3 {
        let change = v[i] - R::from(normal[i]) * backoff;
        let epsilon = R::from(STOP_EPSILON);
        let stops = (change - epsilon).negative()? && (-change - epsilon).negative()?;
        out[i] = if stops { R::from(0.0f32) } else { change };
    }
    Some(out)
}

/// The velocity slid along plane `i`, and along the crease with each second plane it still
/// enters. `Some(None)` when a third plane blocks the crease, None when `R` leaves a doubt.
/// The compiled code keeps the clipped velocity on the stack from plane to plane; only the x
/// of the first clip is stored on the way.
fn clip_to_planes<R: Register>(
    velocity: [f32; 3],
    planes: &[[f32; 3]],
    i: usize,
) -> Option<Option<[f32; 3]>> {
    let mut clip = slide(velocity.map(R::from), planes[i])?;
    clip[0] = R::from(clip[0].stored()?);
    for j in (0..planes.len()).filter(|&j| j != i) {
        if !enters(clip, planes[j])? {
            continue;
        }
        clip = slide(clip, planes[j])?;
        // It does not go back into the first plane.
        if !exact::dot(clip, planes[i]).negative()? {
            continue;
        }
        // Slide the original velocity along the crease.
        let mut dir = cross(planes[i], planes[j]);
        normalize(&mut dir);
        let d = x87!(dot(dir, velocity));
        clip = dir.map(|x| R::from(x * d));
        for k in (0..planes.len()).filter(|&k| k != i && k != j) {
            if enters(clip, planes[k])? {
                return Some(None);
            }
        }
    }
    Some(Some(clip.stored()?))
}

/// The original slide move, at most four bumps against the planes it hits.
#[doc(hidden)]
fn fly_move_classic<W: World>(pm: &mut PlayerMove, mv: &MoveVars, world: &W) {
    const NUMBUMPS: usize = 4;
    let mut numplanes = 0usize;
    let mut planes = [[0.0f32; 3]; MAX_CLIP_PLANES];
    let primal_velocity = pm.velocity;
    let mut original_velocity = pm.velocity;
    let mut all_fraction = 0.0f32;
    let mut time_left = pm.frametime;

    'bump: for _ in 0..NUMBUMPS {
        if pm.velocity == [0.0; 3] {
            break;
        }

        let end = vector_ma(pm.origin, time_left, pm.velocity);

        let tr = world.trace(pm.usehull, pm.origin, end);
        all_fraction += tr.fraction;

        // Trapped in solid space: stop dead.
        if tr.all_solid {
            pm.velocity = [0.0; 3];
            return;
        }

        if tr.fraction > 0.0 {
            pm.origin = tr.end_pos;
            original_velocity = pm.velocity;
            numplanes = 0;
        }

        if tr.fraction == 1.0 {
            break;
        }

        // Save entity that blocked us (since fraction was < 1.0) for contact.
        add_to_touched(pm, tr, pm.velocity);

        time_left = x87!(w(time_left) - w(time_left) * tr.fraction);

        if numplanes >= MAX_CLIP_PLANES {
            pm.velocity = [0.0; 3];
            break;
        }

        planes[numplanes] = tr.plane_normal;
        numplanes += 1;

        if numplanes == 1
            && pm.movetype == MOVETYPE_WALK
            && (pm.onground == -1 || pm.friction.0 != 1.0)
        {
            let mut new_velocity = [0.0f32; 3];
            for plane in &planes[..numplanes] {
                if plane[2] > 0.7 {
                    // A floor or a slope.
                    new_velocity = clip_velocity(original_velocity, *plane, 1.0);
                    original_velocity = new_velocity;
                } else {
                    let overbounce = x87!((w(1.0) - pm.friction.0) * mv.bounce + 1.0);
                    new_velocity = clip_velocity(original_velocity, *plane, overbounce);
                }
            }
            pm.velocity = new_velocity;
            original_velocity = new_velocity;
        } else {
            let mut i = 0;
            while i < numplanes {
                pm.velocity = clip_velocity(original_velocity, planes[i], 1.0);
                let mut j = 0;
                while j < numplanes {
                    if j != i && x87_is_negative!(dot(pm.velocity, planes[j])) {
                        break;
                    }
                    j += 1;
                }
                if j == numplanes {
                    break;
                }
                i += 1;
            }

            if i == numplanes {
                if numplanes != 2 {
                    pm.velocity = [0.0; 3];
                    break 'bump;
                }
                let dir = cross(planes[0], planes[1]);
                let d = x87!(dot(dir, pm.velocity));
                pm.velocity = [dir[0] * d, dir[1] * d, dir[2] * d];
            }

            if !x87_is_negative!(-dot(pm.velocity, primal_velocity)) {
                pm.velocity = [0.0; 3];
                break;
            }
        }
    }

    if all_fraction == 0.0 {
        pm.velocity = [0.0; 3];
    }
}

/// The engine's IS_NAN: an all-ones exponent, so infinities count too. A
/// velocity or origin that is infinite is cleared like a NaN.
fn is_nan(x: f32) -> bool {
    x.to_bits() & 0x7f80_0000 == 0x7f80_0000
}

/// Slides `input` off `normal`. The blocked flags it sets are not read by the
/// ground walk, so they are not returned.
#[doc(hidden)]
pub fn clip_velocity(input: [f32; 3], normal: [f32; 3], overbounce: f32) -> [f32; 3] {
    clip(input, normal, overbounce, 0.0)
}

/// PM_ClipVelocity with the overbounce `from - less`, which a toss leaves on the stack.
#[inline]
fn clip(input: [f32; 3], normal: [f32; 3], from: f32, less: f32) -> [f32; 3] {
    let mut out = x87!({
        let backoff = dot(input, normal) * (w(from) - less);
        [0, 1, 2].map(|i| w(input[i]) - backoff * normal[i])
    });
    for i in 0..3 {
        // The game compares before it rounds. That matters only next to the float 0.1, which
        // is above the double 0.1.
        let size = out[i].abs();
        if f64::from(size) < STOP_EPSILON
            || size == 0.1
                && x87_is_negative!({
                    let backoff = dot(input, normal) * (w(from) - less);
                    (w(input[i]) - backoff * normal[i]) * out[i].signum() - STOP_EPSILON
                })
        {
            out[i] = 0.0;
        }
    }
    out
}

/// Clears NaNs and bounds the velocity by the movevars' maxvelocity.
#[doc(hidden)]
pub fn check_velocity(pm: &mut PlayerMove, mv: &MoveVars) {
    for i in 0..3 {
        if is_nan(pm.velocity[i]) {
            pm.velocity[i] = 0.0;
        }
        if is_nan(pm.origin[i]) {
            pm.origin[i] = 0.0;
        }
        if pm.velocity[i] > mv.maxvelocity {
            pm.velocity[i] = mv.maxvelocity;
        } else if pm.velocity[i] < -mv.maxvelocity {
            pm.velocity[i] = -mv.maxvelocity;
        }
    }
}

/// Adds half a step of gravity before the move, so the move starts at the
/// middle of the frame.
#[doc(hidden)]
pub fn add_correct_gravity(pm: &mut PlayerMove, mv: &MoveVars) {
    if pm.waterjumptime != 0.0 {
        return;
    }
    let ent_gravity = ent_gravity(pm);
    pm.velocity[2] = x87!(
        w(pm.velocity[2]) - w(ent_gravity) * mv.gravity * 0.5 * pm.frametime
            + w(pm.basevelocity[2]) * pm.frametime
    );
    pm.basevelocity[2] = 0.0;
    check_velocity(pm, mv);
}

/// Takes the other half of the gravity, after the move.
#[doc(hidden)]
pub fn fixup_gravity_velocity(pm: &mut PlayerMove, mv: &MoveVars) {
    if pm.waterjumptime != 0.0 {
        return;
    }
    let ent_gravity = ent_gravity(pm);
    pm.velocity[2] = x87!(w(pm.velocity[2]) - w(mv.gravity) * pm.frametime * ent_gravity * 0.5);
    check_velocity(pm, mv);
}

/// Counts the stamina jump penalty down by the command's msec.
/// The step, duck and swim timers and the stamina penalty count down by the msec.
fn reduce_timers(pm: &mut PlayerMove, cmd: &UserCmd) {
    if pm.fl_time_step_sound > 0 {
        pm.fl_time_step_sound -= i32::from(cmd.msec);
        if pm.fl_time_step_sound < 0 {
            pm.fl_time_step_sound = 0;
        }
    }
    if pm.fl_swim_time > 0.0 {
        pm.fl_swim_time -= f32::from(cmd.msec);
        if pm.fl_swim_time < 0.0 {
            pm.fl_swim_time = 0.0;
        }
    }
    if pm.fuser2 > 0.0 {
        pm.fuser2 -= f32::from(cmd.msec);
        if pm.fuser2 < 0.0 {
            pm.fuser2 = 0.0;
        }
    }
    if pm.fuser4 > 0.0 {
        pm.fuser4 -= f32::from(cmd.msec);
        if pm.fuser4 < 0.0 {
            pm.fuser4 = 0.0;
        }
    }
    if pm.fl_duck_time > 0.0 {
        pm.fl_duck_time -= f32::from(cmd.msec);
        if pm.fl_duck_time < 0.0 {
            pm.fl_duck_time = 0.0;
        }
    }
}

/// Moves the origin up by `direction` at a time, until the hull fits. If no
/// place within the player's height fits, the origin is put back.
fn fix_player_crouch_stuck<W: World>(pm: &mut PlayerMove, world: &W, direction: i32) {
    if !world.point_solid(pm.usehull, pm.origin) {
        return;
    }
    let test = pm.origin;
    for _ in 0..HALF_HUMAN_HEIGHT {
        pm.origin[2] += direction as f32;
        if !world.point_solid(pm.usehull, pm.origin) {
            return;
        }
    }
    pm.origin = test;
}

/// PM_UnDuck inside its chain.
fn undruck<W: World, H: PmHost>(hooks: Chains, pm: &mut PlayerMove, world: &W, host: &mut H) {
    chain!(hooks, host, pm_un_duck, |_h| undruck_port(pm, world));
}

fn undruck_port<W: World>(pm: &mut PlayerMove, world: &W) {
    if (pm.settings.unduck_method != 0.0 || pm.iuser3 & PLAYER_PREVENT_DDUCK != 0)
        && (pm.in_duck || pm.flags & FL_DUCKING == 0)
    {
        pm.usehull = 0;
        pm.fl_duck_time = 0.0;
        pm.in_duck = false;
        pm.view_ofs[2] = PM_VEC_VIEW as f32;
        return;
    }
    let mut new_origin = pm.origin;
    if pm.onground != -1 {
        new_origin[2] = (f64::from(new_origin[2]) + 18.0) as f32;
    }

    let trace = world.trace(pm.usehull, new_origin, new_origin);
    if trace.start_solid {
        return;
    }
    pm.usehull = 0;

    // Changing the hull can leave us stuck in something: stay ducked until we are clear.
    let trace = world.trace(pm.usehull, new_origin, new_origin);
    if trace.start_solid {
        pm.usehull = 1;
        return;
    }

    pm.flags &= !FL_DUCKING;
    pm.in_duck = false;
    pm.view_ofs[2] = PM_VEC_VIEW as f32;
    pm.fl_duck_time = 0.0;
    pm.fl_time_step_sound -= 100;
    if pm.fl_time_step_sound < 0 {
        pm.fl_time_step_sound = 0;
    }
    pm.origin = new_origin;
    categorize_position(pm, world);
}

/// Ducks the player while the duck is held, and stands it up when it is not.
/// The duck scales the command, takes about 0.4 seconds to finish on the
/// ground, and changes the hull and eye height once it is finished.
#[doc(hidden)]
pub fn duck<W: World, H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    cmd: &mut UserCmd,
    world: &W,
    host: &mut H,
) {
    chain!(hooks, host, pm_duck, |h| duck_port(
        hooks, pm, cmd, world, h
    ));
}

fn duck_port<W: World, H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    cmd: &mut UserCmd,
    world: &W,
    host: &mut H,
) {
    let buttons = i32::from(cmd.buttons);
    let buttons_changed = pm.oldbuttons ^ buttons;
    let n_button_pressed = buttons_changed & buttons;

    if buttons & IN_DUCK != 0 {
        pm.oldbuttons |= IN_DUCK;
    } else {
        pm.oldbuttons &= !IN_DUCK;
    }

    if pm.iuser3 & PLAYER_PREVENT_DUCK != 0
        || (pm.settings.freezetime_duck == 0.0 && pm.settings.freeze_period)
    {
        if pm.flags & FL_DUCKING != 0 {
            undruck(hooks, pm, world, host);
        }
        return;
    }

    if pm.dead || (buttons & IN_DUCK == 0 && !pm.in_duck && pm.flags & FL_DUCKING == 0) {
        return;
    }

    cmd.forwardmove *= PLAYER_DUCKING_MULTIPLIER as f32;
    cmd.sidemove *= PLAYER_DUCKING_MULTIPLIER as f32;
    cmd.upmove *= PLAYER_DUCKING_MULTIPLIER as f32;

    if buttons & IN_DUCK == 0 {
        undruck(hooks, pm, world, host);
        return;
    }

    if n_button_pressed & IN_DUCK != 0 && pm.flags & FL_DUCKING == 0 {
        // Use 1 second so super long jump will work
        pm.fl_duck_time = 1000.0;
        pm.in_duck = true;
    }
    if !pm.in_duck {
        return;
    }

    // Finish ducking at once if the duck time is over, or if we are not on the ground.
    if pm.onground == -1 || !x87_is_negative!(w(1.0 - TIME_TO_DUCK) - w(pm.fl_duck_time) / 1000.0) {
        pm.usehull = 1;
        pm.view_ofs[2] = PM_VEC_DUCK_VIEW as f32;
        pm.flags |= FL_DUCKING;
        pm.in_duck = false;

        // HACKHACK - Fudge for collision bug - no time to fix this properly
        if pm.onground != -1 {
            pm.origin[2] = (f64::from(pm.origin[2]) - 18.0) as f32;
            fix_player_crouch_stuck(pm, world, STUCK_MOVEUP);
            categorize_position(pm, world);
        }
    } else {
        let time = x87!(w(1.0) - w(pm.fl_duck_time) / 1000.0);
        let f_more = (PM_VEC_DUCK_HULL_MIN - PM_VEC_HULL_MIN) as f32;
        pm.view_ofs[2] = x87!({
            let duck_fraction = if time >= 0.0 {
                let value = w(2.5) * time;
                let squared = value * value;
                squared * 3.0 - squared * 2.0 * value
            } else {
                w(PM_VEC_VIEW as f32)
            };
            (w(1.0) - duck_fraction) * PM_VEC_VIEW as f32
                + duck_fraction * (PM_VEC_DUCK_VIEW as f32 - f_more)
        });
    }
}

/// The velocity factor of the stamina jump penalty.
fn fuser2_ratio(fuser2: f32) -> f32 {
    x87!((w(100.0) - w(fuser2) * 0.001 * 19.0) * 0.01)
}

/// Scales the horizontal velocity by the stamina jump penalty.
fn jump_penalty(pm: &mut PlayerMove, stamina_restore_rate: f32) {
    if pm.fuser2 > 0.0 {
        let mut ratio = fuser2_ratio(pm.fuser2);
        if stamina_restore_rate > 0.0 {
            let frames = x87!(w(pm.frametime) / (w(1.0) / stamina_restore_rate));
            ratio = gs_bsp::libm::powf(ratio, frames);
        }
        pm.velocity[0] *= ratio;
        pm.velocity[1] *= ratio;
    }
}

/// The height of a jump, sqrt(2 * gravity * 45) with the 800 of the default gravity.
fn jump_height(longjump: bool, setting: f32) -> f64 {
    (2.0 * 800.0
        * if longjump {
            56.0
        } else {
            f64::from(setting.max(0.0))
        })
    .sqrt()
}

/// Caps the horizontal speed after a jump, once it is over BUNNYJUMP_MAX_SPEED_FACTOR times maxspeed.
fn prevent_mega_bunny_jumping(pm: &mut PlayerMove) {
    let maxscaledspeed = BUNNYJUMP_MAX_SPEED_FACTOR * pm.maxspeed;
    if maxscaledspeed <= 0.0 {
        return;
    }
    if !x87_is_negative!(w(maxscaledspeed) - length(pm.velocity)) {
        return;
    }
    let fraction = x87!(w(maxscaledspeed) / length(pm.velocity) * 0.8);
    for v in pm.velocity.iter_mut() {
        *v *= fraction;
    }
}

/// Starts a jump from the ground, flags a held jump in the air, or swims up in
/// the water. The water jump counts down by the command's msec.
/// A swim stroke plays a wade at most once a second; a jump at 150 or faster plays
/// the step of the ground.
#[doc(hidden)]
pub fn jump<H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    cmd: &UserCmd,
    mv: &MoveVars,
    host: &mut H,
) {
    chain!(hooks, host, pm_jump, |h| jump_port(hooks, pm, cmd, mv, h));
}

fn jump_port<H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    cmd: &UserCmd,
    mv: &MoveVars,
    host: &mut H,
) {
    // A dead player does not jump until the button is released.
    if pm.dead {
        pm.oldbuttons |= IN_JUMP;
        return;
    }

    // See if we are waterjumping. If so, decrement count and return.
    if pm.waterjumptime != 0.0 {
        pm.waterjumptime -= f32::from(cmd.msec);
        if pm.waterjumptime < 0.0 {
            pm.waterjumptime = 0.0;
        }
        return;
    }

    // If we are in the water most of the way, we swim up at the water's rate.
    if pm.waterlevel >= 2 {
        // swimming, not jumping
        pm.onground = -1;
        pm.velocity[2] = match pm.watertype {
            CONTENTS_WATER => 100.0,
            CONTENTS_SLIME => 80.0,
            // LAVA
            _ => 50.0,
        };
        // play swiming sound
        if pm.fl_swim_time <= 0.0 {
            // Don't play sound again for 1 second
            pm.fl_swim_time = 1000.0;
            sound::play_wade(host);
        }
        return;
    }

    if pm.iuser3 & PLAYER_PREVENT_JUMP != 0
        || (pm.settings.freezetime_jump == 0.0 && pm.settings.freeze_period)
    {
        return;
    }

    // In the air now, so no jump: flag it held until the button is released.
    if pm.onground == -1 {
        pm.oldbuttons |= IN_JUMP;
        return;
    }

    // Don't pogo stick: the jump was held in the last command.
    if pm.oldbuttons & IN_JUMP != 0 && pm.settings.autobunnyhopping <= 0.0 {
        return;
    }

    // Still ducking: the jump waits until the duck is finished.
    if pm.in_duck && pm.flags & FL_DUCKING != 0 {
        return;
    }

    sound::catagorize_texture_type(pm, host);

    // In the air now.
    pm.onground = -1;

    if pm.settings.enablebunnyhopping <= 0.0 {
        prevent_mega_bunny_jumping(pm);
    }

    if !x87_is_negative!(length(pm.velocity) - 150.0) {
        let step = map_texture_type_step_type(pm.chtexturetype);
        sound::play_step_sound(hooks, pm, mv, host, step, 1.0);
    }

    if (pm.in_duck || pm.flags & FL_DUCKING != 0)
        && pm.settings.longjump
        && i32::from(cmd.buttons) & IN_DUCK != 0
        && pm.fl_duck_time > 0.0
        && x87_is_negative!(w(50.0) - length(pm.velocity))
        && pm.fuser4 <= 0.0
    {
        pm.punchangle[0] = -5.0;
        let (forward, _, _) = angle_vectors(pm.angles);
        pm.velocity[0] = forward[0] * 560.0;
        pm.velocity[1] = forward[1] * 560.0;
        pm.velocity[2] = jump_height(true, pm.settings.jump_height) as f32;
        if pm.settings.longjump_cooldown > 0.0 {
            pm.fuser4 = pm.settings.longjump_cooldown * 1000.0;
        }
    } else {
        pm.velocity[2] = jump_height(false, pm.settings.jump_height) as f32;
    }

    if pm.fuser2 > 0.0 {
        pm.velocity[2] *= fuser2_ratio(pm.fuser2);
    }

    // Same f32 as the original 1315.789429f literal.
    pm.fuser2 = 1_315.789_4;

    // Decay it for simulation.
    fixup_gravity_velocity(pm, mv);

    // Flag that we jumped: don't jump again until released.
    pm.oldbuttons |= IN_JUMP;
}

/// The player flies on the ladder relative to its face: the speed along the ladder
/// comes from the keys, and a jump leaps off the face.
fn ladder_move<W: World>(pm: &mut PlayerMove, cmd: &UserCmd, world: &W, ladder: Physent) {
    if pm.movetype == MOVETYPE_NOCLIP {
        return;
    }

    let Some(model) = ladder.model else {
        return;
    };
    let (mins, maxs) = match ladder.model_bsp.as_deref() {
        Some(bsp) => {
            let Some(model) = bsp.models.get(model) else {
                return;
            };
            (model.mins, model.maxs)
        }
        None => world.model_bounds(model),
    };
    let center = [0, 1, 2].map(|k| (mins[k] + maxs[k]) * 0.5);

    pm.movetype = MOVETYPE_FLY;

    // On ladder, convert movement to be relative to the ladder
    let mut floor = pm.origin;
    floor[2] += PLAYER_MINS[pm.usehull][2] - 1.0;
    let on_floor = world.point_contents(floor).0 == CONTENTS_SOLID;

    // The ladder zeroes the gravity, which reads as 1 for the rest of the move. SV_FinishPMove does
    // not copy it back to the edict.
    pm.gravity = 0.0;
    let trace = world.trace_model(&ladder, pm.origin, center);

    if trace.fraction == 1.0 {
        return;
    }

    let mut forward = 0.0f32;
    let mut right = 0.0f32;
    let mut fl_speed = MAX_CLIMB_SPEED;

    // they shouldn't be able to move faster than their maxspeed
    if fl_speed > pm.maxspeed {
        fl_speed = pm.maxspeed;
    }

    let (vpn, v_right, _) = angle_vectors(pm.angles);

    if pm.flags & FL_DUCKING != 0 {
        fl_speed = x87!(w(fl_speed) * PLAYER_DUCKING_MULTIPLIER);
    }

    let buttons = i32::from(cmd.buttons);
    if buttons & IN_BACK != 0 {
        forward -= fl_speed;
    }
    if buttons & IN_FORWARD != 0 {
        forward += fl_speed;
    }
    if buttons & IN_MOVELEFT != 0 {
        right -= fl_speed;
    }
    if buttons & IN_MOVERIGHT != 0 {
        right += fl_speed;
    }

    let normal = trace.plane_normal;
    if buttons & IN_JUMP != 0 {
        pm.movetype = MOVETYPE_WALK;
        pm.velocity = normal.map(|n| n * 270.0);
    } else if forward != 0.0 || right != 0.0 {
        // velocity = vpn * forward + v_right * right
        let velocity = vector_ma(vpn.map(|x| x * forward), right, v_right);

        let tmp = [0.0, 0.0, 1.0];
        let mut perp = cross(tmp, normal);
        normalize(&mut perp);

        // decompose velocity into ladder plane
        let normal_speed = x87!(dot(velocity, normal));
        // This is the velocity into the face of the ladder
        let into_face = normal.map(|n| n * normal_speed);
        // This is the player's additional velocity
        let lateral = [0, 1, 2].map(|k| velocity[k] - into_face[k]);

        // This turns the velocity into the face of the ladder into velocity that is roughly
        // vertically perpendicular to the face of the ladder.
        let tmp = cross(normal, perp);
        pm.velocity = vector_ma(lateral, -normal_speed, tmp);

        // On ground moving away from the ladder
        if on_floor && normal_speed > 0.0 {
            pm.velocity = vector_ma(pm.velocity, MAX_CLIMB_SPEED, normal);
        }
    } else {
        pm.velocity = [0.0; 3];
    }
}

/// `forward * fmove + right * smove`, with `up` added to the z before it is stored.
#[inline]
fn wish(forward: [f32; 3], fmove: f32, right: [f32; 3], smove: f32, up: f32) -> [f32; 3] {
    x87!({
        let [x, y, z] = [0, 1, 2].map(|i| w(forward[i]) * fmove + w(right[i]) * smove);
        [x, y, z + up]
    })
}

#[inline]
fn vector_ma(start: [f32; 3], scale: f32, dir: [f32; 3]) -> [f32; 3] {
    x87!([0, 1, 2].map(|i| w(scale) * dir[i] + start[i]))
}

/// Scales `v` to unit length and returns the length it had, as it is stored. Where the game
/// goes on with the length on the stack, the caller uses `length` in an `x87!`.
fn normalize(v: &mut [f32; 3]) -> f32 {
    if *v == [0.0; 3] {
        return 0.0;
    }
    let len;
    [v[0], v[1], v[2], len] = x87!({
        let len = length(*v);
        let ilen = w(1.0) / len;
        [ilen * v[0], ilen * v[1], ilen * v[2], len]
    });
    len
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    x87!([
        w(a[1]) * b[2] - w(a[2]) * b[1],
        w(a[2]) * b[0] - w(a[0]) * b[2],
        w(a[0]) * b[1] - w(a[1]) * b[0],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physents::CONTENTS_LADDER;
    use gs_bsp::mathlib::dot;

    /// Half the standing hull's extents: 16 across, 36 high.
    const HALF: [f32; 3] = [16.0, 16.0, 36.0];
    /// Half the ducked hull's extents: 16 across, 18 high.
    const DUCKED_HALF: [f32; 3] = [16.0, 16.0, 18.0];

    /// A world of half-spaces. Each plane is solid where `dot(n, p) < d`, and the
    /// player hull is grown by its extents against the normal. The free space is
    /// the intersection of the free sides, so the first crossing is the hit.
    /// `open` is the contents of the free space, as PM_PointContents and as its true contents,
    /// and `ent` is the physent of the planes.
    struct Planes {
        planes: Vec<([f32; 3], f32)>,
        open: (i32, i32),
        ent: i32,
        /// Water fills the free space below this height.
        water_below: Option<f32>,
        /// The func_ladder around every point, whose face looks along +x.
        ladder: Option<Physent>,
    }

    fn planes(planes: Vec<([f32; 3], f32)>) -> Planes {
        Planes {
            planes,
            open: (CONTENTS_EMPTY, CONTENTS_EMPTY),
            ent: 0,
            water_below: None,
            ladder: None,
        }
    }

    impl World for Planes {
        fn point_contents(&self, pos: [f32; 3]) -> (i32, i32) {
            if self.planes.iter().any(|&(n, d)| dot(n, pos) < d) {
                (CONTENTS_SOLID, CONTENTS_SOLID)
            } else if self.water_below.is_some_and(|z| pos[2] < z) {
                (CONTENTS_WATER, CONTENTS_WATER)
            } else {
                self.open
            }
        }

        fn true_point_contents(&self, pos: [f32; 3]) -> i32 {
            self.point_contents(pos).1
        }

        fn ladder(&self, _usehull: usize, _origin: [f32; 3]) -> Option<Physent> {
            self.ladder.clone()
        }

        fn trace_model(&self, _pe: &Physent, _start: [f32; 3], _end: [f32; 3]) -> Trace {
            assert!(self.ladder.is_some(), "the planes have no moveents");
            Trace {
                all_solid: false,
                start_solid: false,
                in_open: true,
                in_water: false,
                fraction: 0.5,
                end_pos: _start,
                plane_normal: [1.0, 0.0, 0.0],
                plane_dist: 0.0,
            }
        }

        fn model_bounds(&self, _model: usize) -> ([f32; 3], [f32; 3]) {
            assert!(self.ladder.is_some(), "the planes have no moveents");
            ([-4.0, -16.0, -64.0], [4.0, 16.0, 64.0])
        }

        fn physents(&self) -> &[Physent] {
            &[]
        }

        fn point_solid(&self, usehull: usize, pos: [f32; 3]) -> bool {
            let half = if usehull == 1 { DUCKED_HALF } else { HALF };
            self.planes.iter().any(|&(n, d)| {
                let lim = d + n[0].abs() * half[0] + n[1].abs() * half[1] + n[2].abs() * half[2];
                dot(n, pos) - lim < 0.0
            })
        }

        fn test_position(&self, usehull: usize, pos: [f32; 3]) -> Option<usize> {
            self.point_solid(usehull, pos).then_some(0)
        }

        fn is_player(&self, _index: usize) -> bool {
            true
        }

        fn trace(&self, usehull: usize, start: [f32; 3], end: [f32; 3]) -> PmTrace {
            let half = if usehull == 1 { DUCKED_HALF } else { HALF };
            let mut best = gs_bsp::Trace {
                all_solid: false,
                start_solid: false,
                in_open: false,
                in_water: false,
                fraction: 1.0,
                end_pos: end,
                plane_normal: [0.0; 3],
                plane_dist: 0.0,
            };
            for &(n, d) in &self.planes {
                let lim = d + n[0].abs() * half[0] + n[1].abs() * half[1] + n[2].abs() * half[2];
                let f0 = dot(n, start) - lim;
                let f1 = dot(n, end) - lim;
                if f0 < 0.0 {
                    best.start_solid = true;
                    best.fraction = 0.0;
                    best.end_pos = start;
                    best.plane_normal = n;
                    best.plane_dist = d;
                    return PmTrace {
                        trace: best,
                        ent: self.ent,
                        hitgroup: 0,
                    };
                }
                if f1 < 0.0 && f0 / (f0 - f1) < best.fraction {
                    let t = f0 / (f0 - f1);
                    best.fraction = t;
                    best.end_pos = [
                        start[0] + (end[0] - start[0]) * t,
                        start[1] + (end[1] - start[1]) * t,
                        start[2] + (end[2] - start[2]) * t,
                    ];
                    best.plane_normal = n;
                    best.plane_dist = d;
                }
            }
            PmTrace {
                trace: best,
                ent: if best.fraction < 1.0 { self.ent } else { -1 },
                hitgroup: 0,
            }
        }
    }

    fn movevars() -> MoveVars {
        MoveVars {
            gravity: 800.0,
            stopspeed: 100.0,
            maxspeed: 320.0,
            accelerate: 10.0,
            airaccelerate: 10.0,
            friction: 4.0,
            edgefriction: 2.0,
            bounce: 1.0,
            stepsize: 18.0,
            maxvelocity: 2000.0,
            rollangle: 0.0,
            rollspeed: 0.0,
            footsteps: true,
            spectatormaxspeed: 500.0,
        }
    }

    fn standing(origin: [f32; 3]) -> PlayerMove {
        PlayerMove {
            origin,
            movetype: MOVETYPE_WALK,
            clientmaxspeed: 250.0,
            onground: -1,
            ..PlayerMove::default()
        }
    }

    /// A corrupt external moveent cannot make PM_LadderMove abort while looking up model 0.
    /// This state is rejected before a real physent is made, but the defensive early return
    /// keeps a stale external physent recoverable too.
    #[test]
    fn an_invalid_external_ladder_submodel_is_ignored() {
        let external = std::sync::Arc::new(
            gs_bsp::Bsp::parse(
                &std::fs::read(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../testdata/maps/testroom.bsp"
                ))
                .expect("test map"),
            )
            .expect("test map parses"),
        );
        let ladder = Physent {
            model: Some(external.models.len()),
            model_bsp: Some(external),
            origin: [0.0; 3],
            angles: [0.0; 3],
            solid: SOLID_NOT,
            skin: CONTENTS_LADDER,
            info: 0,
            mins: [0.0; 3],
            maxs: [0.0; 3],
            studio: false,
            player: false,
        };
        let before = standing([0.0; 3]);
        let mut pm = before.clone();
        ladder_move(&mut pm, &UserCmd::default(), &planes(vec![]), ladder);
        assert_eq!(pm, before);
    }

    /// A view punch of (10, 0, 0) decays by `(10 + len * 0.5) * frametime` in one command, and the
    /// move's pitch includes what is left (PM_DropPunchAngle, PM_CheckParameters adds the punch to
    /// v_angle).
    #[test]
    fn a_view_punch_decays_and_tilts_the_view() {
        let world = floor();
        let mut pm = standing([0.0, 0.0, 36.0]);
        pm.punchangle = [10.0, 0.0, 0.0];
        let mv = movevars();
        player_move(&mut pm, walk(0.0, 10), &mv, &world, &mut Silent::default());
        let left = 10.0 - (10.0 + 10.0 * 0.5) * 0.01;
        assert!(
            (pm.punchangle[0] - left).abs() < 1e-4,
            "punch {:?}",
            pm.punchangle
        );
        assert!((pm.angles[0] - left).abs() < 1e-4, "pitch {:?}", pm.angles);
    }

    fn walk(forward: f32, msec: u8) -> UserCmd {
        UserCmd {
            msec,
            forwardmove: forward,
            ..UserCmd::default()
        }
    }

    /// A flat floor at z = 0: the standing origin rests at z = 36.
    fn floor() -> Planes {
        planes(vec![([0.0, 0.0, 1.0], 0.0)])
    }

    #[test]
    fn a_walk_on_a_flat_floor_covers_the_distance_at_maxspeed() {
        let world = floor();
        let mut pm = standing([0.0, 0.0, 36.0]);
        let mv = movevars();
        for _ in 0..50 {
            player_move(
                &mut pm,
                walk(400.0, 10),
                &mv,
                &world,
                &mut Silent::default(),
            );
        }
        assert!(
            (100.0..=125.0).contains(&pm.origin[0]),
            "walked to {:?}",
            pm.origin
        );
        assert!(
            pm.origin[1].abs() < 1e-3,
            "drifted sideways: {:?}",
            pm.origin
        );
        assert!(
            (pm.origin[2] - 36.0).abs() < 1e-3,
            "left the floor: {:?}",
            pm.origin
        );
        assert_eq!(pm.onground, 0, "not on the ground after the walk");
        assert!(
            pm.velocity[0] <= 250.0 + 1e-3,
            "over maxspeed: {:?}",
            pm.velocity
        );
    }

    /// PM_AddCorrectGravity and PM_FixupGravityVelocity each take half a frame of `ent_gravity *
    /// sv_gravity`: 4 units/s in a 10 msec frame under player gravity 0.5, 8 under 1, and a zero
    /// gravity reads as 1.
    #[test]
    fn a_player_under_half_gravity_falls_at_half_the_rate() {
        let world = floor();
        let mv = movevars();
        let fall = |gravity: f32| {
            let mut pm = standing([0.0, 0.0, 500.0]);
            pm.gravity = gravity;
            player_move(&mut pm, walk(0.0, 10), &mv, &world, &mut Silent::default());
            assert_eq!(pm.onground, -1, "still in the air");
            pm.velocity[2]
        };
        assert!((fall(0.5) + 4.0).abs() < 1e-4, "gravity 0.5: {}", fall(0.5));
        assert!((fall(1.0) + 8.0).abs() < 1e-4, "gravity 1: {}", fall(1.0));
        assert_eq!(fall(0.0), fall(1.0), "a zero gravity reads as 1");
    }

    /// PM_Friction scales the ground friction by the player's: a slide at 200 loses `4 * 200 * 0.01 *
    /// friction`, so 2 under friction 0.25 and 8 under 1. A multiplayer move keeps the friction;
    /// a single-player walker's is reset to 1 (PM_Move).
    #[test]
    fn friction_a_quarter_slows_the_slide_a_quarter_as_much() {
        let world = floor();
        let mv = movevars();
        let slide = |friction: f32, multiplayer: bool| {
            let mut pm = standing([0.0, 0.0, 36.0]);
            pm.onground = 0;
            pm.velocity = [200.0, 0.0, 0.0];
            pm.friction = EntFriction(friction);
            pm.multiplayer = multiplayer;
            player_move(&mut pm, walk(0.0, 10), &mv, &world, &mut Silent::default());
            (pm.velocity[0], pm.friction.0)
        };
        let (quarter, kept) = slide(0.25, true);
        assert!((quarter - 198.0).abs() < 1e-3, "friction 0.25: {quarter}");
        assert_eq!(kept, 0.25, "multiplayer keeps the friction");
        let (full, _) = slide(1.0, true);
        assert!((full - 192.0).abs() < 1e-3, "friction 1: {full}");
        let (_, reset) = slide(0.25, false);
        assert_eq!(reset, 1.0, "single player resets a walker's friction");
    }

    #[test]
    fn a_walk_into_a_wall_stops_at_the_wall() {
        // A wall at x = 100 facing -x. The standing hull is 16 wide, so the origin stops at 84.
        let world = planes(vec![([0.0, 0.0, 1.0], 0.0), ([-1.0, 0.0, 0.0], -100.0)]);
        let mut pm = standing([0.0, 0.0, 36.0]);
        let mv = movevars();
        for _ in 0..100 {
            player_move(
                &mut pm,
                walk(400.0, 10),
                &mv,
                &world,
                &mut Silent::default(),
            );
        }
        assert!(
            (83.0..=84.01).contains(&pm.origin[0]),
            "stopped at {:?}, want the wall at 84",
            pm.origin
        );
        assert!(
            pm.velocity[0].abs() < 1e-3,
            "still moving into the wall: {:?}",
            pm.velocity
        );
    }

    #[test]
    fn a_ducked_hull_fits_under_a_ceiling_the_standing_hull_does_not() {
        // A ceiling at z = 50 facing down. The standing hull reaches 36 above its
        // origin, so the origin stops at 14; the ducked hull reaches 18, so it stops at 32.
        let world = planes(vec![([0.0, 0.0, -1.0], -50.0)]);
        let up = ([0.0, 0.0, 0.0], [0.0, 0.0, 100.0]);
        let standing = world.trace(0, up.0, up.1);
        let ducked = world.trace(1, up.0, up.1);
        assert!(
            (standing.fraction - 0.14).abs() < 1e-5,
            "standing fraction {}",
            standing.fraction
        );
        assert!(
            (ducked.fraction - 0.32).abs() < 1e-5,
            "ducked fraction {}",
            ducked.fraction
        );
    }

    /// The nudges of the stuck table: the first 27 only end the stuck state when their place is
    /// free, the others move the player there.
    #[test]
    fn the_second_half_of_the_stuck_table_moves_the_player() {
        let wall = planes(vec![([-1.0, 0.0, 0.0], 0.0)]);
        for (last, moved) in [(26, [0.0; 3]), (27, STUCK_TABLE[27])] {
            let start = [-15.0, 0.0, 0.0];
            let mut pm = standing(start);
            (pm.realtime, pm.stuck.last) = (1.0, last);
            assert!(!check_stuck(&mut pm, 0, &wall), "{last}");
            assert_eq!(pm.origin, [0, 1, 2].map(|i| start[i] + moved[i]), "{last}");
            assert_eq!(pm.stuck.last, 0);
        }
    }

    /// Who attacks, jumps or ducks while stuck in another player is put at the first free place of
    /// a grid, 8 units apart and 18 high. Others stay stuck.
    #[test]
    fn a_player_who_flails_in_another_is_lifted_out_by_steps_of_18() {
        for (buttons, deep, origin) in [
            (IN_ATTACK, 50.0, Some([-8.0, -8.0, 4.0 + 36.0])),
            (IN_JUMP, 72.0, Some([-8.0, -8.0, 36.0])),
            (IN_DUCK, 73.0, None),
            (0, 50.0, None),
        ] {
            let start = [0.0, 0.0, 36.0 - deep];
            let mut pm = standing(start);
            pm.realtime = 1.0;
            let stuck = check_stuck(&mut pm, buttons, &floor());
            assert_eq!(pm.origin, origin.unwrap_or(start), "{deep} deep");
            assert_eq!(stuck, origin.is_none(), "{deep} deep");
        }
    }

    /// A dead player with `movetype`, `friction` and `velocity` at `origin`, in the air.
    fn dead(movetype: u8, origin: [f32; 3], velocity: [f32; 3], friction: f32) -> PlayerMove {
        PlayerMove {
            movetype,
            dead: true,
            velocity,
            friction: EntFriction(friction),
            ..standing(origin)
        }
    }

    /// PM_Physics_Toss adds a full frame of gravity (PM_AddGravity): 8 units/s in a 10 msec frame.
    /// A tossed body falls, stops dead on the floor with onground set, and the next frames return
    /// before the move.
    #[test]
    fn a_tossed_dead_player_falls_under_gravity_and_stops_on_the_ground() {
        let world = floor();
        let mv = movevars();
        let mut pm = dead(MOVETYPE_TOSS, [0.0, 0.0, 100.0], [0.0; 3], 1.0);
        player_move(&mut pm, walk(0.0, 10), &mv, &world, &mut Silent::default());
        assert_eq!(pm.velocity, [0.0, 0.0, -8.0], "one frame of gravity");
        assert_eq!(
            pm.origin,
            [0.0, 0.0, 100.0 - 0.08],
            "moved by the new velocity"
        );
        assert_eq!(pm.onground, -1);
        for _ in 0..200 {
            player_move(&mut pm, walk(0.0, 10), &mv, &world, &mut Silent::default());
        }
        assert_eq!(pm.onground, 0, "on the floor");
        assert_eq!(pm.velocity, [0.0; 3], "stopped dead");
        assert!(
            (pm.origin[2] - 36.0).abs() < 1e-3,
            "rests on the floor: {:?}",
            pm.origin
        );
        assert_eq!(
            pm.movetype, MOVETYPE_TOSS,
            "a dead player keeps its movetype"
        );
        let rest = pm.origin;
        player_move(&mut pm, walk(0.0, 10), &mv, &world, &mut Silent::default());
        assert_eq!((pm.origin, pm.velocity), (rest, [0.0; 3]), "stays at rest");
    }

    /// A bouncing body reflects with backoff `2 - friction`: falling at 300, the 308 after gravity
    /// comes back as 308 under friction 0 and as 154 under friction 0.5, and it keeps flying. Under
    /// friction 1 the backoff is 1, the floor takes all the fall, and it stops as a tossed body
    /// does.
    #[test]
    fn a_bouncing_dead_player_bounces_by_two_minus_its_friction() {
        let world = floor();
        let mv = movevars();
        let bounce = |movetype: u8, friction: f32| {
            // 3 units up: over the 2 PM_CategorizePosition reaches down, under the 3.08 of
            // the frame's move.
            let mut pm = dead(movetype, [0.0, 0.0, 39.0], [0.0, 0.0, -300.0], friction);
            player_move(&mut pm, walk(0.0, 10), &mv, &world, &mut Silent::default());
            pm
        };
        let pm = bounce(MOVETYPE_BOUNCE, 0.0);
        assert_eq!(pm.velocity, [0.0, 0.0, 308.0], "full bounce");
        assert_eq!(pm.onground, -1, "still flying");
        assert!(
            pm.origin[2] > 36.0,
            "pushed up off the floor: {:?}",
            pm.origin
        );
        let pm = bounce(MOVETYPE_BOUNCE, 0.5);
        assert_eq!(pm.velocity, [0.0, 0.0, 154.0], "half bounce");
        assert_eq!(pm.onground, -1);
        for movetype in [MOVETYPE_BOUNCE, MOVETYPE_TOSS] {
            let pm = bounce(movetype, 1.0);
            assert_eq!(pm.velocity, [0.0; 3], "movetype {movetype}: stopped");
            assert_eq!(pm.onground, 0, "movetype {movetype}: on the floor");
        }
    }

    /// The MOVETYPE_NONE arm does nothing: a dead player keeps its origin and velocity, in the air.
    /// A living player's NONE is reset to WALK before the switch and falls.
    #[test]
    fn a_dead_player_with_movetype_none_does_not_move() {
        let world = floor();
        let mv = movevars();
        let mut pm = dead(MOVETYPE_NONE, [0.0, 0.0, 100.0], [50.0, 0.0, -20.0], 1.0);
        player_move(&mut pm, walk(0.0, 10), &mv, &world, &mut Silent::default());
        assert_eq!(pm.origin, [0.0, 0.0, 100.0]);
        assert_eq!(pm.velocity, [50.0, 0.0, -20.0]);
        assert_eq!(pm.movetype, MOVETYPE_NONE);

        let mut pm = dead(MOVETYPE_NONE, [0.0, 0.0, 100.0], [0.0; 3], 1.0);
        pm.dead = false;
        player_move(&mut pm, walk(0.0, 10), &mv, &world, &mut Silent::default());
        assert_eq!(pm.movetype, MOVETYPE_WALK);
        assert!(pm.origin[2] < 100.0, "the walker fell: {:?}", pm.origin);
    }

    #[test]
    fn the_angle_vectors_face_forward_on_yaw_zero() {
        let (f, r, u) = angle_vectors([0.0, 0.0, 0.0]);
        assert_eq!(f, [1.0, 0.0, -0.0]);
        assert_eq!(r, [-0.0, -1.0, -0.0]);
        assert_eq!(u, [0.0, 0.0, 1.0]);
    }

    /// The original game's jump cvars and iuser3 restriction are applied to the caller-visible
    /// jump: freeze may leave a grounded player grounded, and a zero mp_jump_height starts the
    /// gravity-adjusted jump at -4 in 10 ms.
    #[test]
    fn game_jump_controls_apply_per_move() {
        let mv = movevars();
        let cmd = UserCmd {
            msec: 10,
            ..UserCmd::default()
        };
        let mut pm = standing([0.0, 0.0, 36.0]);
        pm.onground = 0;
        let frozen = PmoveSettings {
            freezetime_jump: 0.0,
            freeze_period: true,
            ..PmoveSettings::default()
        };
        pm.settings = frozen;
        jump(None, &mut pm, &cmd, &mv, &mut Silent::default());
        assert_eq!(pm.onground, 0, "freeze-period cvar blocks jumping");

        let mut pm = standing([0.0, 0.0, 36.0]);
        pm.onground = 0;
        pm.frametime = 0.01;
        let flat = PmoveSettings {
            jump_height: 0.0,
            ..PmoveSettings::default()
        };
        pm.settings = flat;
        jump(None, &mut pm, &cmd, &mv, &mut Silent::default());
        assert_eq!(
            pm.velocity[2], -4.0,
            "zero jump height is still gravity-fixed"
        );
    }

    /// A held jump is one jump: the button must be up for one command before the next.
    #[test]
    fn the_jump_button_must_be_released_before_the_next_jump() {
        let (world, mv) = (floor(), movevars());
        let mut pm = standing([0.0, 0.0, 36.0]);
        let mut run = |buttons| {
            let cmd = UserCmd {
                buttons,
                ..walk(0.0, 100)
            };
            player_move(&mut pm, cmd, &mv, &world, &mut Silent::default());
            pm.velocity[2] > 0.0
        };
        let jump = IN_JUMP as u16;
        assert!(run(jump));
        for _ in 0..20 {
            run(jump);
        }
        assert!(!run(jump), "held since the last jump");
        assert!(!run(0));
        assert!(run(jump));
    }

    /// In water a jump is a stroke up at the speed of its kind, and in a water jump it only counts
    /// that down to zero.
    #[test]
    fn a_jump_in_water_is_a_stroke_and_counts_a_water_jump_down() {
        for (watertype, speed) in [
            (CONTENTS_WATER, 100.0),
            (CONTENTS_SLIME, 80.0),
            (CONTENTS_SLIME - 1, 50.0),
        ] {
            let mut pm = standing([0.0; 3]);
            (pm.waterlevel, pm.watertype) = (2, watertype);
            jump(
                None,
                &mut pm,
                &walk(0.0, 10),
                &movevars(),
                &mut Silent::default(),
            );
            assert_eq!(pm.velocity, [0.0, 0.0, speed]);
        }
        for (before, after) in [(15.0, 5.0), (5.0, 0.0)] {
            let mut pm = standing([0.0; 3]);
            pm.waterjumptime = before;
            jump(
                None,
                &mut pm,
                &walk(0.0, 10),
                &movevars(),
                &mut Silent::default(),
            );
            assert_eq!((pm.waterjumptime, pm.velocity), (after, [0.0; 3]));
        }
    }

    /// A current of the map pushes by 50 a level of water, each kind in its own direction.
    #[test]
    fn a_current_pushes_a_swimmer_its_own_way() {
        let mut world = floor();
        for (truecont, push) in [
            (CONTENTS_CURRENT_0, [150.0, 0.0, 0.0]),
            (CONTENTS_CURRENT_0 - 1, [0.0, 150.0, 0.0]),
            (CONTENTS_CURRENT_0 - 2, [-150.0, 0.0, 0.0]),
            (CONTENTS_CURRENT_0 - 3, [0.0, -150.0, 0.0]),
            (CONTENTS_CURRENT_0 - 4, [0.0, 0.0, 150.0]),
            (CONTENTS_CURRENT_DOWN, [0.0, 0.0, -150.0]),
            (CONTENTS_WATER, [0.0; 3]),
        ] {
            world.open = (CONTENTS_WATER, truecont);
            let mut pm = standing([0.0, 0.0, 100.0]);
            check_water(&mut pm, &world);
            assert_eq!((pm.waterlevel, pm.basevelocity), (3, push), "{truecont}");
        }
    }

    /// A yaw over 180 is turned back by 360, 180 itself is not.
    #[test]
    fn a_yaw_of_180_stays_and_one_over_it_is_turned_back() {
        for (yaw, kept) in [(180.0, 180.0), (181.0, -179.0)] {
            let mut pm = standing([0.0, 0.0, 36.0]);
            let mut cmd = walk(0.0, 10);
            cmd.viewangles[1] = yaw;
            check_parameters(
                None,
                &mut pm,
                &mut cmd,
                &movevars(),
                &floor(),
                &mut Silent::default(),
            );
            assert_eq!(pm.angles[1], kept);
        }
    }

    /// Standing on an entity touches it, and on the world nothing. A body touches what it falls on
    /// and not the air.
    #[test]
    fn the_ground_is_touched_when_it_is_an_entity() {
        let touched = |pm: &mut PlayerMove, ent| {
            let world = Planes { ent, ..floor() };
            let mv = movevars();
            player_move(pm, walk(0.0, 10), &mv, &world, &mut Silent::default());
            pm.touches.iter().map(|t| t.tr.ent).collect::<Vec<_>>()
        };
        assert_eq!(touched(&mut standing([0.0, 0.0, 36.0]), 3), [3]);
        assert_eq!(touched(&mut standing([0.0, 0.0, 36.0]), 0), [0; 0]);
        let body = |z| dead(MOVETYPE_TOSS, [0.0, 0.0, z], [0.0, 0.0, -400.0], 1.0);
        assert_eq!(touched(&mut body(80.0), 0), [0; 0]);
        assert_eq!(touched(&mut body(38.5), 0), [0]);
    }

    /// A fall at PM_PLAYER_FALL_PUNCH_THRESHHOLD tilts the view on landing in water to the feet, a
    /// slower one does not.
    #[test]
    fn a_landing_at_250_in_shallow_water_tilts_the_view() {
        for (speed, tilt) in [(249.0, 0.0), (250.0, 3.25)] {
            let mut pm = standing([0.0, 0.0, 36.0]);
            (pm.onground, pm.waterlevel, pm.fl_fall_velocity) = (0, 1, speed);
            check_falling(None, &mut pm, &movevars(), &mut Silent::default());
            assert_eq!((pm.punchangle[2], pm.fl_fall_velocity), (tilt, 0.0));
        }
    }

    /// The fall of a body in a place of low gravity, where a product rounded early gives another
    /// last bit: the exact 0.1f * 800 * 0.01f and 0.4f * 800 * 0.01f.
    #[test]
    fn the_gravity_of_a_body_is_rounded_once() {
        for (gravity, speed) in [(0.1, -0.8), (0.4, -3.2), (0.0, -8.0)] {
            let mut pm = standing([0.0; 3]);
            (pm.gravity, pm.frametime) = (gravity, 0.01);
            add_gravity(&mut pm, &movevars());
            assert_eq!(pm.velocity[2], speed);
        }
    }

    /// In the air of a ladder the jump button counts as released when it is up, and no other button
    /// does.
    #[test]
    fn a_climber_releases_only_the_jump_button() {
        let mut pm = standing([0.0, 0.0, 100.0]);
        pm.oldbuttons = IN_JUMP | IN_DUCK;
        let (world, mv) = (floor(), movevars());
        let cmd = walk(0.0, 10);
        fly_arm(
            None,
            &mut pm,
            &cmd,
            &mv,
            &world,
            &mut Silent::default(),
            true,
        );
        assert_eq!(pm.oldbuttons, IN_DUCK);
    }

    /// PM_ReduceTimers carries the long-jump cooldown in fuser4 alongside
    /// stamina; its remaining value is what the engine copies back to entvars.
    #[test]
    fn longjump_cooldown_counts_down() {
        let mut pm = PlayerMove {
            fuser4: 15.0,
            ..PlayerMove::default()
        };
        reduce_timers(
            &mut pm,
            &UserCmd {
                msec: 10,
                ..UserCmd::default()
            },
        );
        assert_eq!(pm.fuser4, 5.0);
        reduce_timers(
            &mut pm,
            &UserCmd {
                msec: 10,
                ..UserCmd::default()
            },
        );
        assert_eq!(pm.fuser4, 0.0);
    }

    /// Every movement hook fires once a move where the original calls its chain, with the arguments
    /// below, and Supercede skips the part it stands for.
    #[test]
    fn movement_hooks_fire_once_and_block() {
        use gs_hooks::{movement::Hooks, Status, PRIORITY_DEFAULT};
        use std::sync::{Arc, Mutex};

        type Log = Arc<Mutex<Vec<String>>>;
        type Register = fn(&mut Hooks<()>, bool, Log);
        type Setup = fn(&mut Planes, &mut PlayerMove, &mut UserCmd);

        macro_rules! probe {
            ($hook:ident, |$a:ident| $args:expr) => {
                |hooks: &mut Hooks<()>, block: bool, log: Log| {
                    hooks.$hook.on_pre(PRIORITY_DEFAULT, move |_, _, $a| {
                        log.lock().expect("the log").push(format!("{:?}", $args));
                        if block {
                            Status::Supercede(())
                        } else {
                            Status::Ignored
                        }
                    });
                }
            };
        }

        fn air(_: &mut Planes, pm: &mut PlayerMove, _: &mut UserCmd) {
            pm.origin[2] = 200.0;
        }
        fn running(_: &mut Planes, pm: &mut PlayerMove, _: &mut UserCmd) {
            pm.velocity = [250.0, 0.0, 0.0];
        }
        let cases: [(&str, Setup, Register, &str); 11] = [
            (
                "pm_move",
                |_, _, _| {},
                probe!(pm_move, |a| (a.player, a.server)),
                "(0, 1)",
            ),
            ("pm_air_move", air, probe!(pm_air_move, |a| a.player), "0"),
            (
                "pm_air_accelerate",
                air,
                probe!(pm_air_accelerate, |a| (
                    a.player,
                    a.wishdir,
                    a.wishspeed,
                    a.accel
                )),
                "(0, [1.0, 0.0, 0.0], 250.0, 10.0)",
            ),
            (
                "pm_update_step_sound",
                running,
                probe!(pm_update_step_sound, |a| a.player),
                "0",
            ),
            (
                "pm_play_step_sound",
                running,
                probe!(pm_play_step_sound, |a| (a.player, a.step, a.fvol)),
                "(0, 0, 0.5)",
            ),
            (
                "pm_jump",
                |_, pm, cmd| {
                    pm.onground = 0;
                    cmd.buttons = IN_JUMP as u16;
                },
                probe!(pm_jump, |a| a.player),
                "0",
            ),
            (
                "pm_duck",
                |_, _, cmd| cmd.buttons = IN_DUCK as u16,
                probe!(pm_duck, |a| a.player),
                "0",
            ),
            (
                "pm_un_duck",
                |_, pm, _| {
                    pm.flags |= FL_DUCKING;
                    pm.usehull = 1;
                    pm.origin[2] = 18.0;
                },
                probe!(pm_un_duck, |a| a.player),
                "0",
            ),
            (
                // Off the ground, which would end the water jump.
                "pm_water_jump",
                |_, pm, _| {
                    pm.origin[2] = 200.0;
                    pm.waterjumptime = 100.0;
                },
                probe!(pm_water_jump, |a| a.player),
                "0",
            ),
            (
                // Waist deep, with a ledge ahead to jump out on.
                "pm_check_water_jump",
                |world, pm, _| {
                    world.water_below = Some(40.0);
                    pm.view_ofs = [0.0, 0.0, 28.0];
                    world.planes.push(([-1.0, 0.0, 0.0], -30.0));
                    pm.velocity = [10.0, 0.0, 0.0];
                },
                probe!(pm_check_water_jump, |a| a.player),
                "0",
            ),
            (
                "pm_ladder_move",
                |world, _, cmd| {
                    world.ladder = Some(Physent {
                        model: Some(1),
                        model_bsp: None,
                        origin: [0.0; 3],
                        angles: [0.0; 3],
                        solid: SOLID_NOT,
                        skin: CONTENTS_LADDER,
                        info: 7,
                        mins: [0.0; 3],
                        maxs: [0.0; 3],
                        studio: false,
                        player: false,
                    });
                    cmd.forwardmove = 400.0;
                },
                probe!(pm_ladder_move, |a| (a.player, a.ladder)),
                "(0, 7)",
            ),
        ];

        for (name, setup, register, args) in cases {
            let play = |block: bool| {
                let mut hooks = Hooks::<()>::default();
                let log = Log::default();
                register(&mut hooks, block, log.clone());
                let mut world = floor();
                let mut pm = standing([0.0, 0.0, 36.0]);
                let mut cmd = walk(400.0, 10);
                setup(&mut world, &mut pm, &mut cmd);
                let mut host = Silent::default();
                player_move_with(Some(&hooks), &mut pm, cmd, &movevars(), &world, &mut host);
                let calls = log.lock().expect("the log").clone();
                assert_eq!(calls, [args], "{name}");
                pm
            };
            assert_ne!(play(false), play(true), "{name} is not blocked");
        }
    }
}
