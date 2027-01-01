//! Runs the usercmds of a clc_move on the player edict: SV_RunCmd and the
//! backup commands of SV_RunDroppedCmds, through the ground-walk player movement.

use gs_proto::text::Text as _;
use std::sync::OnceLock;
use std::time::Instant;

use gs_bsp::x87::F80;
use gs_bsp::Bsp;
use gs_hooks::surface::{CvarHandle, CvarRef, EngineApi, GameDll, GameView, PlayerCmd};
use gs_pm::{
    EntFriction, MoveVars, Physent, PlayerMove, PmHost, PmStatics, PmTouch, PmTrace, StuckState,
    TextureTypes, UserCmd, HULL_MAXS, PLAYER_MINS,
};

use crate::clc_move::{decode, lerp_msec, ParsedMove, UserCmdImage, CMD_MAXBACKUP, USERCMD_EXTENT};
use crate::cvars::engine_cvar;
use crate::edict::{
    set_min_max_size, Edict, EdictTable, FL_BASEVELOCITY, FL_CONVEYOR, FL_DORMANT, FL_DUCKING,
    FL_KILLME, FL_ONGROUND, SOLID_NOT,
};
use crate::fs::GameFs;
use crate::movevars::Movevars;
use crate::pm_links;
use crate::signon::Touching;
use crate::unlag::{LagInput, ScreenClock, Unlag};
use crate::world::{self, Dropped, ModelRef, PmParts, PmSound, TouchEngine, WorldTrace};

/// `MAX_DROPPED_CMDS`.
const MAX_DROPPED_CMDS: i32 = 24;

const CUSTOM_RANDOM_SEED: CvarHandle = engine_cvar("sv_usercmd_custom_random_seed");

/// The seconds since the first call, at the time of the call. The original leaves the part of a
/// second that the clock of the machine had at the first call in there, so it starts anywhere
/// between 0 and 1. Its uses here are the seed of a random number and PF_Time, which the bots
/// only subtract, so the start does not matter.
pub(crate) fn process_seconds() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// The per-client state the usercmds carry from packet to packet: the last
/// command run (`lastcmd`), which replays for lost packets without a backup, and
/// the times of its commands.
#[derive(Clone, Debug, PartialEq)]
pub struct MoveState {
    pub lastcmd: UserCmdImage,
    pub clock: CmdClock,
}

/// The times of a client's commands, on the host clock but for the time base.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CmdClock {
    /// `svtimebase`: the server time the commands end at.
    pub svtimebase: f64,
    /// `connecttime`: when the client's commands began to count; 0 before that.
    connecttime: f64,
    /// `cmdtime`: how many seconds of commands the client has sent since.
    cmdtime: f64,
    /// `ignorecmdtime`: no command runs before this time.
    ignorecmdtime: f64,
    screen: ScreenClock,
}

impl CmdClock {
    /// SV_WriteSpawn's part: the commands of a client that enters the game count from now.
    pub(crate) fn connect(&mut self, realtime: f64) {
        self.connecttime = realtime;
        self.ignorecmdtime = 0.0;
        self.cmdtime = 0.0;
    }

    /// The part of SV_CheckCmdTimes for one client: one that sent more seconds of commands
    /// than have passed is ignored for `clockwindow` seconds.
    pub(crate) fn check(&mut self, realtime: f64, clockwindow: f32) {
        if self.connecttime == 0.0 {
            self.connecttime = realtime;
        }
        let passed = realtime - self.connecttime;
        let dif = (self.connecttime + self.cmdtime - realtime) as f32;
        if dif > clockwindow {
            self.ignorecmdtime = f64::from(clockwindow) + realtime;
            self.cmdtime = passed;
        }
        if dif < -clockwindow {
            self.cmdtime = passed;
        }
    }
}

impl CmdClock {
    /// Whether a command of `msec` is ignored, as the client is too far ahead of the clock.
    fn ignores(&mut self, msec: u8, realtime: f64) -> bool {
        if self.ignorecmdtime > realtime {
            self.cmdtime = (F80::from(i32::from(msec)) / 1000.0 + self.cmdtime).to_f64();
            return true;
        }
        self.ignorecmdtime = 0.0;
        false
    }
}

impl Default for MoveState {
    fn default() -> Self {
        Self {
            lastcmd: [0; USERCMD_EXTENT],
            clock: CmdClock::default(),
        }
    }
}

/// What a packet's commands run against.
#[derive(Clone, Copy)]
pub struct MoveCtx<'a> {
    /// The movevars the movement reads: the engine's, as sent to the client.
    pub movevars: &'a MoveVars,
    /// The map the player moves in: its physent lists are built per command (pm_links.rs).
    /// The same map as BSP, for the leaf list the player edict keeps (SV_LinkEdict).
    pub bsp: &'a Bsp,
    /// `g_psv.time`, the server time the packet is read at (SV_EstablishTimeBase).
    pub time: f64,
    /// The host clock PM_CheckStuck reads through `pmove->Sys_FloatTime`: seconds since the process
    /// started. Unlike `time`, it does not restart on a changelevel.
    pub realtime: f64,
    /// `host_frametime`, the frame's length in seconds.
    pub host_frametime: f64,
    /// The shooter's lag compensation input (SV_SetupMove), or None to skip the unlag for this
    /// packet.
    pub lag: Option<LagInput<'a>>,
}

/// The `movevars_t` fields the movement reads, from the engine's copy.
pub fn movevars_for_pm(m: &Movevars) -> MoveVars {
    MoveVars {
        gravity: m.gravity,
        stopspeed: m.stopspeed,
        maxspeed: m.maxspeed,
        accelerate: m.accelerate,
        airaccelerate: m.airaccelerate,
        friction: m.friction,
        edgefriction: m.edgefriction,
        bounce: m.bounce,
        stepsize: m.stepsize,
        maxvelocity: m.maxvelocity,
        rollangle: m.rollangle,
        rollspeed: m.rollspeed,
        footsteps: m.footsteps,
        spectatormaxspeed: m.spectatormaxspeed,
    }
}

/// The texture types of sound/materials.txt (PM_InitTextureTypes), read through COM_LoadFile from
/// the game folder, so cstrike's own materials.txt wins. The original reads it once per process
/// (Host_InitializeGameDLL, and the bTextureTypeInit latch), so the signon server calls this once,
/// at start. No file leaves the table empty, so every texture steps as concrete.
pub fn pm_init(files: &GameFs) -> PmStatics {
    const MATERIALS: &str = "sound/materials.txt";
    PmStatics {
        textures: files
            .read(MATERIALS)
            .map_or_else(|_| TextureTypes::default(), |f| TextureTypes::parse(&f)),
        skip_step: 0,
        water: (0, 0),
        onground: 0,
    }
}

/// What the movement's host reads of the engine during one move.
pub trait PmEngine {
    /// The edict table and the model table, for PM_TraceTexture.
    fn pm_view(&self) -> (&EdictTable, &[ModelRef]);
    /// The parts the movement's sounds change (see `PmParts`).
    fn pm_parts(&mut self) -> PmParts<'_>;
    /// The engine, for a plugin's handler of a `Movement` chain.
    fn pm_api(&mut self) -> Option<&mut dyn EngineApi>;
}

/// The engine's `pmove` callbacks the movement uses, over one command's physents.
/// The sounds wait in `sounds` until the move returns; nothing between the call and the
/// end of the move reads the messages or moves the player edict, so they go out as if
/// sent at the call.
struct SvPmove<'a> {
    physents: &'a [Physent],
    eng: &'a mut dyn PmEngine,
    bsp: &'a Bsp,
    player: u16,
    sounds: Vec<PmSound>,
}

impl PmHost for SvPmove<'_> {
    fn random_long(&mut self, low: i32, high: i32) -> i32 {
        self.eng.pm_parts().random.random_long(low, high)
    }

    fn play_sound(
        &mut self,
        channel: i32,
        sample: &'static str,
        volume: f32,
        attenuation: f32,
        flags: i32,
        pitch: i32,
    ) {
        self.sounds.push(PmSound {
            channel,
            sample,
            volume,
            attenuation,
            flags,
            pitch,
        });
    }

    /// The texture of the physent's edict, for a physent with a model and an edict in range.
    fn trace_texture(
        &self,
        ground: i32,
        start: [f32; 3],
        end: [f32; 3],
    ) -> Option<std::borrow::Cow<'_, [u8]>> {
        let pe = self.physents.get(usize::try_from(ground).ok()?)?;
        pe.model?;
        let (edicts, models) = self.eng.pm_view();
        let info = u16::try_from(pe.info)
            .ok()
            .filter(|&i| usize::from(i) < edicts.max_edicts)?;
        crate::texture::trace_texture(Some(self.bsp), models, edicts, info, start, end)
            .map(|name| name.raw())
    }

    fn texture_type(&mut self, name: &[u8]) -> u8 {
        let found = self.eng.pm_parts().statics.textures.find(name);
        match self.eng.pm_api() {
            Some(api) => api.find_texture_type(name, found),
            None => found,
        }
    }

    fn skip_step(&mut self) -> &mut i32 {
        &mut self.eng.pm_parts().statics.skip_step
    }

    fn engine(&mut self) -> Option<&mut dyn EngineApi> {
        self.eng.pm_api()
    }

    fn player(&self) -> u16 {
        self.player
    }
}

/// A conveyor under the player adds its speed to the base velocity; a base velocity not
/// renewed this frame is added to the velocity once, with half a frame more, and cleared.
fn check_moving_ground(edicts: &mut EdictTable, num: usize, frametime: f32) {
    let conveyor = match edicts.edicts[num].v.groundentity {
        Some(g) if edicts.edicts[num].v.flags & FL_ONGROUND != 0 => {
            let g = &edicts.edicts[usize::from(g)].v;
            (g.flags & FL_CONVEYOR != 0).then_some((g.speed, g.movedir))
        }
        _ => None,
    };
    let v = &mut edicts.edicts[num].v;
    if let Some((speed, movedir)) = conveyor {
        if v.flags & FL_BASEVELOCITY != 0 {
            v.basevelocity = [0, 1, 2].map(|i| v.basevelocity[i] + speed * movedir[i]);
        } else {
            v.basevelocity = movedir.map(|d| d * speed);
        }
        v.flags |= FL_BASEVELOCITY;
    }
    if v.flags & FL_BASEVELOCITY == 0 {
        let scale = frametime * 0.5 + 1.0;
        v.velocity = [0, 1, 2].map(|i| v.velocity[i] + scale * v.basevelocity[i]);
        v.basevelocity = [0.0; 3];
    }
    v.flags &= !FL_BASEVELOCITY;
}

/// Runs one parsed clc_move for the player. The part of SV_ParseMove after the
/// read: the view angles, the lost commands, then the new commands oldest first.
/// `net_drop` is the netchan's for this packet, and keeps what is not replayed. `stuck` is the slot's
/// PM_CheckStuck state, which outlives the client (see `SlotInfo`). `paused` is g_psv.paused.
/// A frozen player's new commands are cleared in `parsed`.
#[allow(clippy::too_many_arguments)]
pub fn run_packet<E: TouchEngine>(
    state: &mut MoveState,
    stuck: &mut StuckState,
    net_drop: &mut i32,
    incoming_sequence: u32,
    parsed: &mut ParsedMove,
    ctx: &MoveCtx<'_>,
    eng: &mut E,
    num: usize,
    paused: bool,
) -> Result<(), Dropped> {
    let (numcmds, numbackup) = (parsed.numcmds, parsed.numbackup);
    // SV_ParseMove: each lost packet is one command to replay, less the extra
    // commands this packet carries beyond one.
    *net_drop = net_drop.saturating_add(1 - numcmds as i32);
    // On a paused server or for a frozen player the new commands (not the backups) are cleared and
    // no command is dropped; otherwise the view takes the newest angles.
    let v = &mut eng.edicts().edicts[num].v;
    let frozen = v.flags & gs_pm::FL_FROZEN as u32 != 0;
    if paused || frozen {
        clear_move_cmds(&mut parsed.cmds[..numcmds], v.v_angle, frozen);
        *net_drop = 0;
    } else {
        // cmds[CMD_MOSTRECENT] of a zero-filled array when the packet has no commands.
        v.v_angle = parsed
            .cmds
            .first()
            .map_or([0.0; 3], |c| decode(c).viewangles);
    }
    let lost = *net_drop;
    eng.moves_issued(num, numcmds as u32 + lost.max(0) as u32)?;

    // SV_EstablishTimeBase runs before the dropped commands, from the last command run so far.
    let cmds: &[UserCmdImage] = &parsed.cmds;
    let mut msecs = [0u8; CMD_MAXBACKUP];
    for (msec, cmd) in msecs.iter_mut().zip(cmds) {
        *msec = cmd[2];
    }
    let (lastcmd, clock) = (&state.lastcmd, &mut state.clock);
    eng.establish_time_base(
        num as u16,
        &msecs[..cmds.len().min(CMD_MAXBACKUP)],
        lost,
        numbackup as i32,
        numcmds as i32,
        &mut |msecs, lost, numbackup, numcmds| {
            let mut timed = [[0; USERCMD_EXTENT]; CMD_MAXBACKUP];
            let len = cmds.len().min(CMD_MAXBACKUP);
            timed[..len].copy_from_slice(&cmds[..len]);
            for (cmd, &msec) in timed.iter_mut().zip(msecs) {
                cmd[2] = msec;
            }
            // Counts past the packet's commands would index past them.
            let numcmds = usize::try_from(numcmds).unwrap_or(0).min(len);
            let numbackup = usize::try_from(numbackup).unwrap_or(0).min(len - numcmds);
            clock.svtimebase =
                establish_time_base_cmds(lastcmd, lost, &timed[..len], numcmds, numbackup, ctx);
        },
    );
    run_dropped(
        state,
        stuck,
        lost,
        incoming_sequence,
        cmds,
        numcmds,
        numbackup,
        ctx,
        eng,
        num,
    )?;
    if lost < MAX_DROPPED_CMDS {
        *net_drop = lost.min(0);
    }

    if let Some(lag) = &ctx.lag {
        let msec: u32 = cmds[..numcmds]
            .iter()
            .map(|c| u32::from(decode(c).msec))
            .sum();
        state.clock.screen.packet(lag, f64::from(msec) / 1000.0);
    }

    // The most recent command is at index 0, so the oldest new one runs first, with seed
    // `incoming_sequence - i`.
    for i in (0..numcmds).rev() {
        let seed = incoming_sequence.wrapping_sub(i as u32);
        run_cmd(&cmds[i], seed, true, &mut state.clock, stuck, ctx, eng, num)?;
    }

    // The oldest of the new commands is the one that is kept.
    if numcmds > 0 {
        state.lastcmd = cmds[numcmds - 1];
    } else if numbackup > 0 {
        state.lastcmd = cmds[0];
    }

    // The end of SV_ParseMove: no animation starts after the end of this frame.
    let frame_end = ctx.host_frametime + ctx.time;
    let v = &mut eng.edicts().edicts[num].v;
    if f64::from(v.animtime) > frame_end {
        v.animtime = frame_end as f32;
    }
    Ok(())
}

/// The command of a fake client, along the same path as a command from the network. Its
/// `lastcmd` is not kept: only lost packets and the unlag read it.
pub(crate) fn run_player_move<G: GameDll + GameView>(
    cmd: &PlayerCmd,
    ctx: &MoveCtx<'_>,
    eng: &mut Touching<'_, '_, G>,
) {
    let num = usize::from(cmd.ent);
    let info = &eng.eng.infos[num - 1];
    let (mut stuck, mut clock) = (info.stuck, info.clock);
    clock.svtimebase = (F80::from(ctx.host_frametime) + ctx.time
        - F80::from(i32::from(cmd.msec)) / 1000.0)
        .to_f64();
    let buttons = cmd.buttons;
    let usercmd = UserCmd {
        msec: cmd.msec,
        viewangles: cmd.viewangles,
        forwardmove: cmd.forwardmove,
        sidemove: cmd.sidemove,
        upmove: cmd.upmove,
        buttons,
        impulse: cmd.impulse,
        ..UserCmd::default()
    };
    if !clock.ignores(usercmd.msec, ctx.realtime) {
        run_half(usercmd, 0, &mut clock, &mut stuck, ctx, eng, num);
    }
    let info = &mut eng.eng.infos[num - 1];
    (info.stuck, info.clock) = (stuck, clock);
}

fn clear_move_cmds(cmds: &mut [UserCmdImage], viewangles: [f32; 3], frozen: bool) {
    for cmd in cmds {
        cmd[2] = 0;
        for (i, angle) in viewangles.into_iter().enumerate() {
            cmd[4 * i + 4..4 * i + 8].copy_from_slice(&angle.to_le_bytes());
        }
        cmd[16..28].fill(0);
        cmd[30..32].fill(0);
        if frozen {
            cmd[32] = 0;
        }
    }
}

/// The server time the packet's first new command starts at: the frame's end time
/// less the length of every command the packet runs. Lost commands count while they
/// are below MAX_DROPPED_CMDS: the last command run for each gap without a backup,
/// then the backups.
fn establish_time_base_cmds(
    lastcmd: &UserCmdImage,
    net_drop: i32,
    cmds: &[UserCmdImage],
    numcmds: usize,
    numbackup: usize,
    ctx: &MoveCtx<'_>,
) -> f64 {
    // The sums keep the x87 stack's precision until the time base is stored.
    let seconds = |cmd: &UserCmdImage| F80::from(i32::from(decode(cmd).msec)) / 1000.0;
    let mut runcmd_time = F80::from(0.0);
    let mut time_at_end = F80::from(0.0);
    if net_drop < MAX_DROPPED_CMDS {
        let mut dropped = net_drop;
        let numbackup = numbackup as i32;
        while dropped > numbackup {
            runcmd_time = runcmd_time + seconds(lastcmd);
            dropped -= 1;
        }
        while dropped > 0 {
            let cmdnum = numcmds + dropped as usize - 1;
            runcmd_time = runcmd_time + seconds(&cmds[cmdnum]);
            dropped -= 1;
        }
    }
    for cmd in cmds[..numcmds].iter().rev() {
        time_at_end = time_at_end + seconds(cmd);
    }
    (F80::from(ctx.host_frametime) + ctx.time - (time_at_end + runcmd_time)).to_f64()
}

/// The backups the client sent
/// for lost packets run now; without a backup, the last command repeats.
#[allow(clippy::too_many_arguments)]
fn run_dropped<E: TouchEngine>(
    state: &mut MoveState,
    stuck: &mut StuckState,
    mut net_drop: i32,
    incoming_sequence: u32,
    cmds: &[UserCmdImage],
    numcmds: usize,
    numbackup: usize,
    ctx: &MoveCtx<'_>,
    eng: &mut E,
    num: usize,
) -> Result<(), Dropped> {
    if net_drop >= MAX_DROPPED_CMDS {
        return Ok(());
    }
    let numbackup = numbackup as i32;
    while net_drop > numbackup {
        // SV_RunCmd(&host_client->lastcmd, 0, FALSE): seed 0.
        let last = state.lastcmd;
        run_cmd(&last, 0, false, &mut state.clock, stuck, ctx, eng, num)?;
        net_drop -= 1;
    }
    while net_drop > 0 {
        // The backup's seed is incoming_sequence - cmdnum.
        let cmdnum = numcmds + net_drop as usize - 1;
        let seed = incoming_sequence.wrapping_sub(cmdnum as u32);
        let cmd = &cmds[cmdnum];
        run_cmd(cmd, seed, true, &mut state.clock, stuck, ctx, eng, num)?;
        net_drop -= 1;
    }
    Ok(())
}

/// One command of a network client. `from_net`: it came in this packet, so the limits on the
/// time of the commands count it. The repeat of the last command does not count.
#[allow(clippy::too_many_arguments)]
fn run_cmd<E: TouchEngine>(
    img: &UserCmdImage,
    seed: u32,
    from_net: bool,
    clock: &mut CmdClock,
    stuck: &mut StuckState,
    ctx: &MoveCtx<'_>,
    eng: &mut E,
    num: usize,
) -> Result<(), Dropped> {
    let cmd = decode(img);
    let mut ctx = *ctx;
    if let Some(lag) = &mut ctx.lag {
        let latency = clock.screen.command(lag, f64::from(cmd.msec) / 1000.0);
        if eng.edicts().studio.draws() {
            lag.latency = latency;
            lag.acked = clock.screen.newest(lag);
        }
    }
    if clock.ignores(cmd.msec, ctx.realtime) {
        return Ok(());
    }
    if from_net && !eng.check_cmd(num, cmd.msec, lerp_msec(img))? {
        return Ok(());
    }
    run_half(cmd, seed, clock, stuck, &ctx, eng, num);
    Ok(())
}

/// The msec split of SV_RunCmd: a command over 50 ms runs as two halves, the second without its
/// impulse. Both halves carry the command's seed. SV_RunCmd (the split, to
/// RestoreMove; SV_SetupMove runs before CmdStart and SV_RestoreMove after CmdEnd).
fn run_half<E: TouchEngine>(
    mut cmd: UserCmd,
    seed: u32,
    clock: &mut CmdClock,
    stuck: &mut StuckState,
    ctx: &MoveCtx<'_>,
    eng: &mut E,
    num: usize,
) {
    if cmd.msec > 50 {
        let msec = (f64::from(cmd.msec) / 2.0) as u8;
        let mut half = UserCmd { msec, ..cmd };
        run_half(half, seed, clock, stuck, ctx, eng, num);
        half.impulse = 0;
        run_half(half, seed, clock, stuck, ctx, eng, num);
        return;
    }

    // SV_RunCmd: the players are rewound for this command before CmdStart.
    let mut unlag = Unlag::default();
    if let Some(lag) = &ctx.lag {
        let (edicts, cvars) = eng.edicts_and_cvars();
        unlag.setup_move(lag, edicts, cvars, ctx.bsp);
    }

    let (_, cvars) = eng.edicts_and_cvars();
    let seed = if cvars.float(CvarRef::Handle(CUSTOM_RANDOM_SEED)) != 0.0 {
        ((process_seconds() * 1000.0) as f32).to_bits()
    } else {
        seed
    };
    // SV_RunCmd: CmdStart with the command's seed. A plugin can change the command here; the move
    // runs on what it leaves.
    eng.cmd_start(num, seed, &mut cmd);
    // The frame of this command, and the time base moves past it.
    let frametime = (f64::from(cmd.msec) * 0.001) as f32;
    clock.svtimebase = (F80::from(clock.svtimebase) + frametime).to_f64();

    clock.cmdtime = (F80::from(i32::from(cmd.msec)) / 1000.0 + clock.cmdtime).to_f64();

    if cmd.impulse != 0 {
        eng.edicts().edicts[num].v.impulse = i32::from(cmd.impulse);
    }

    let v = &mut eng.edicts().edicts[num].v;
    v.clbasevelocity = [0.0; 3];
    v.button = i32::from(cmd.buttons);
    v.light_level = f32::from(cmd.lightlevel);
    // A conveyor under the player sets the base velocity, or an old one is spent on the velocity.
    check_moving_ground(eng.edicts(), num, frametime);
    let player = &mut eng.edicts().edicts[num];
    // The view angles before this command, read by the dead branch of PM_CheckParameters.
    let oldangles = player.v.v_angle;
    if player.v.fixangle == gs_hooks::surface::FIXANGLE_NONE {
        player.v.v_angle = cmd.viewangles;
    }

    // SV_PlayerRunPreThink: gpGlobals->time is the time base.
    eng.set_time(clock.svtimebase as f32);
    eng.pre_think(num);
    run_think(eng, num, frametime, clock.svtimebase);
    // A base velocity from a conveyor or a think goes to the client too.
    let v = &mut eng.edicts().edicts[num].v;
    // Length(basevelocity) > 0: the float sum of squares, as the original.
    let b = v.basevelocity;
    if (b[0] * b[0] + b[1] * b[1] + b[2] * b[2]).sqrt() > 0.0 {
        v.clbasevelocity = v.basevelocity;
    }

    // SV_SetupPMove: the physents within reach of the player, after the rewind of the other
    // players. signon's run_move checked the world's player hulls.
    let settings = eng.pmove_settings(num);
    let vars = eng.trace_vars();
    let refused = eng.refused_physents(num as u16, vars);
    let (edicts, models) = eng.edicts_and_models();
    let lag = ctx.lag.as_ref();
    let (mut list, full) =
        pm_links::build(edicts, models, vars, num, ctx.bsp, &unlag, lag, &refused)
            .expect("run_move checked the world's player hulls");
    for line in full {
        eng.edicts_and_cvars().1.con_dprintf(line);
    }

    // The walk reads only the fields below.
    let (engine, hooks) = eng.pm_env();
    let (edicts, _) = engine.pm_view();
    let mut pm = setup_pmove(&edicts.edicts[num]);
    // SV_SetupPMove.
    pm.multiplayer = edicts.max_clients > 1;
    pm.oldangles = oldangles;
    pm.settings = settings;
    // The stuck state is the slot's, carried between commands and clients; the clock is
    // the host's, which a changelevel does not restart.
    pm.stuck = *stuck;
    pm.realtime = ctx.realtime;
    // The touch list is the buffers' own, taken for the move and given back after it.
    pm.touches = std::mem::take(list.touches_mut());
    let statics = engine.pm_parts().statics;
    (pm.waterlevel, pm.watertype) = statics.water;
    pm.onground = statics.onground;
    let mut host = SvPmove {
        physents: list.list(),
        eng: engine,
        bsp: ctx.bsp,
        player: num as u16,
        sounds: Vec::new(),
    };
    gs_pm::player_move_with(hooks, &mut pm, cmd, ctx.movevars, &list, &mut host);
    let sounds = host.sounds;
    let statics = host.eng.pm_parts().statics;
    statics.water = (pm.waterlevel, pm.watertype);
    statics.onground = pm.onground;
    // The sounds go out from where the player stood before SV_FinishPMove moves it.
    for s in &sounds {
        eng.pm_sound(num, s);
    }
    eng.moved(num);
    *stuck = pm.stuck;
    let player = &mut eng.edicts().edicts[num];
    // SV_FinishPMove: the physent the move stood on is the ground entity. A stuck move's ground is
    // the previous mover's index into this list; past its end the original reads a stale physent,
    // and the world stands in for it here.
    let ground = usize::try_from(pm.onground)
        .ok()
        .map(|i| list.list().get(i).map_or(0, |p| p.info as u16));
    finish_pmove(&pm, player, cmd.buttons, ground);
    // SV_ProcessImpacts: the player is relinked and each touch runs its impact.
    process_impacts(eng, num, ctx.bsp, &pm.touches, list.list());
    *list.touches_mut() = pm.touches;
    eng.edicts().physents = list.into_buffers();

    // The time and frametime the post-think reads.
    eng.set_time(clock.svtimebase as f32);
    eng.set_frametime(frametime);
    eng.post_think(num);
    eng.cmd_end(num);

    // SV_RestoreMove: the players return to their true positions after CmdEnd.
    if let Some(lag) = &ctx.lag {
        unlag.restore_move(lag, eng.edicts(), ctx.bsp);
    }
}

/// The player's think, when its time falls inside this command: the think runs at the later of its
/// nextthink and the time base, and the player is freed if it was marked FL_KILLME. A think that is
/// not due returns before the free, as the original does.
fn run_think<E: TouchEngine>(eng: &mut E, num: usize, frametime: f32, clienttimebase: f64) {
    if eng.edicts().edicts[num].v.flags & (FL_DORMANT | FL_KILLME) == 0 {
        let mut thinktime = eng.edicts().edicts[num].v.nextthink;
        if thinktime <= 0.0 || F80::from(clienttimebase) + frametime < thinktime {
            return;
        }
        if f64::from(thinktime) < clienttimebase {
            thinktime = clienttimebase as f32;
        }
        eng.edicts().edicts[num].v.nextthink = 0.0;
        eng.set_time(thinktime);
        eng.think(num);
    }
    if eng.edicts().edicts[num].v.flags & FL_KILLME != 0 {
        eng.free_edict(num);
    }
}

/// The playermove state from the player edict.
fn setup_pmove(player: &Edict) -> PlayerMove {
    PlayerMove {
        origin: player.v.origin,
        velocity: player.v.velocity,
        basevelocity: player.v.basevelocity,
        movetype: player.v.movetype,
        // SV_SetupPMove.
        clientmaxspeed: player.v.maxspeed,
        // SV_SetupPMove: a player with health <= 0 is dead.
        dead: player.v.health <= 0.0,
        oldbuttons: player.v.oldbuttons,
        fuser2: player.v.fuser2,
        // SV_SetupPMove. The water level is not copied in: the move categorizes the position first,
        // which sets it.
        waterjumptime: player.v.teleport_time,
        // SV_SetupPMove.
        movedir: player.v.movedir,
        // SV_SetupPMove: the ducked hull while FL_DUCKING is set.
        usehull: usize::from(player.v.flags & FL_DUCKING == FL_DUCKING),
        flags: player.v.flags as i32,
        in_duck: player.v.b_in_duck != 0,
        fl_duck_time: player.v.fl_duck_time as f32,
        view_ofs: player.v.view_ofs,
        // SV_SetupPMove.
        angles: player.v.v_angle,
        // SV_SetupPMove.
        punchangle: player.v.punchangle,
        // SV_SetupPMove: the speed of the fall, carried between commands.
        fl_fall_velocity: player.v.fall_velocity,
        // SV_SetupPMove: the step and swim timers and the foot.
        fl_time_step_sound: player.v.fl_time_step_sound,
        i_step_left: player.v.i_step_left,
        fl_swim_time: player.v.fl_swim_time as f32,
        // SV_SetupPMove: the observer state PM_SpectatorMove reads. The server never sets
        // `spectator`.
        deadflag: i32::from(player.v.deadflag),
        spectator: false,
        iuser1: player.v.iuser1,
        iuser2: player.v.iuser2,
        iuser3: player.v.iuser3,
        iuser4: player.v.iuser4,
        fuser3: player.v.fuser3,
        fuser4: player.v.fuser4,
        // SV_SetupPMove: the player's own gravity and friction.
        gravity: player.v.gravity,
        friction: EntFriction(player.v.friction),
        ..PlayerMove::default()
    }
}

/// The player is relinked (with its touches only when solid), then each touch of the move runs its impact
/// (SV_Impact, the edict of the physent against the player). The player's velocity
/// is the touch's deltavelocity during its impact, and the velocity the move ended
/// with is restored after the last one.
fn process_impacts<E: TouchEngine>(
    eng: &mut E,
    num: usize,
    bsp: &Bsp,
    touches: &[PmTouch],
    physents: &[Physent],
) {
    if eng.edicts().edicts[num].v.solid == SOLID_NOT {
        // SetMinMaxSize in SV_FinishPMove still relinks it, without touches.
        world::link_edict(num, eng.edicts(), bsp);
        return;
    }
    world::link_with_touch(eng, num, bsp);

    let oldvel = eng.edicts().edicts[num].v.velocity;
    for touch in touches {
        // EDICT_NUM(physents[tr->ent].info).
        let other = physents[touch.tr.ent as usize].info as u16;
        let trace = convert_pm_trace(&touch.tr, other);
        eng.edicts().edicts[num].v.velocity = touch.deltavelocity;
        eng.impact(other, num as u16, &trace);
    }
    eng.edicts().edicts[num].v.velocity = oldvel;
}

/// The engine's trace of a movement trace, with `ent` the edict it hit.
fn convert_pm_trace(tr: &PmTrace, ent: u16) -> WorldTrace {
    WorldTrace {
        ent: Some(ent),
        hitgroup: tr.hitgroup,
        ..WorldTrace::from(tr.trace)
    }
}

/// The moved origin and velocity go back to the edict, and FL_ONGROUND and the ground
/// entity follow the ground the move found: `ground` is the physent's edict, None in the air.
///
/// `oldbuttons` is written from the command's buttons, not from `pm.oldbuttons`, as the original
/// engine does. So the IN_JUMP that PM_Jump sets is dropped here, and the next frame's pogo check
/// reads the buttons of the command before it.
fn finish_pmove(pm: &PlayerMove, player: &mut Edict, cmd_buttons: u16, ground: Option<u16>) {
    player.v.origin = pm.origin;
    player.v.velocity = pm.velocity;
    // SV_FinishPMove.
    player.v.basevelocity = pm.basevelocity;
    // SV_FinishPMove: the swim timer is truncated to an int.
    player.v.i_step_left = pm.i_step_left;
    player.v.fl_time_step_sound = pm.fl_time_step_sound;
    player.v.fl_swim_time = pm.fl_swim_time as i32;
    // SV_FinishPMove: the view angles, and the model shows a third of the pitch and the whole yaw
    // and roll.
    if player.v.fixangle == gs_hooks::surface::FIXANGLE_NONE {
        player.v.v_angle = pm.angles;
        player.v.angles = [
            (-f64::from(pm.angles[0]) / 3.0) as f32,
            pm.angles[1],
            pm.angles[2],
        ];
    }
    player.v.oldbuttons = i32::from(cmd_buttons);
    player.v.fuser2 = pm.fuser2;
    player.v.flags = pm.flags as u32;
    // SV_FinishPMove: the friction goes back; the gravity does not.
    player.v.friction = pm.friction.0;
    // SV_FinishPMove: a ladder sets MOVETYPE_FLY, and leaving it MOVETYPE_WALK.
    player.v.movetype = pm.movetype;
    player.v.view_ofs = pm.view_ofs;
    player.v.b_in_duck = i32::from(pm.in_duck);
    player.v.fl_duck_time = pm.fl_duck_time as i32;
    // SV_FinishPMove.
    player.v.teleport_time = pm.waterjumptime;
    // SV_FinishPMove.
    player.v.movedir = pm.movedir;
    // SV_FinishPMove.
    player.v.punchangle = pm.punchangle;
    // SV_FinishPMove.
    player.v.fall_velocity = pm.fl_fall_velocity;
    // SV_FinishPMove.
    player.v.maxspeed = pm.clientmaxspeed;
    player.v.waterlevel = pm.waterlevel;
    player.v.watertype = pm.watertype;
    // SV_FinishPMove.
    player.v.deadflag = pm.deadflag as u8;
    player.v.iuser1 = pm.iuser1;
    player.v.iuser2 = pm.iuser2;
    player.v.iuser3 = pm.iuser3;
    player.v.iuser4 = pm.iuser4;
    player.v.fuser3 = pm.fuser3;
    player.v.fuser4 = pm.fuser4;
    // SV_FinishPMove: the hull of the state the move ended in, from the engine's table (ducked top
    // 32), not pmove's copy.
    set_min_max_size(
        &mut player.v,
        PLAYER_MINS[pm.usehull],
        HULL_MAXS[pm.usehull],
    )
    .expect("player hull bounds");
    // SV_FinishPMove.
    match ground {
        None => player.v.flags &= !FL_ONGROUND,
        Some(ground) => {
            player.v.flags |= FL_ONGROUND;
            player.v.groundentity = Some(ground);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cvars::Cvars;
    use crate::edict::{SOLID_BBOX, SOLID_SLIDEBOX};
    use crate::random::EngineRandom;
    use crate::world::{LinkEngine, PmEnv};
    use gs_hooks::surface::{EntVars, PmoveSettings};

    /// The engine writes `cmd.buttons` back, so the IN_JUMP that PM_Jump set
    /// is dropped; the fuser2 penalty is carried both ways.
    #[test]
    fn finish_writes_command_buttons_not_pm_oldbuttons() {
        let mut player = Edict {
            v: EntVars {
                fuser2: 250.0,
                ..EntVars::default()
            },
            ..Edict::default()
        };
        let pm = PlayerMove {
            oldbuttons: gs_pm::IN_JUMP,
            fuser2: 1_315.789_4,
            ..PlayerMove::default()
        };
        finish_pmove(&pm, &mut player, 0, None);
        assert_eq!(player.v.oldbuttons, 0);
        assert_eq!(player.v.fuser2.to_bits(), 1_315.789_4f32.to_bits());

        let setup = setup_pmove(&player);
        assert_eq!(setup.oldbuttons, 0);
        assert_eq!(setup.fuser2.to_bits(), player.v.fuser2.to_bits());
    }

    /// SV_SetupPMove: the observer state PM_SpectatorMove reads comes from the edict (deadflag,
    /// iuser1 to iuser4, fuser3 and fuser4; `spectator` is always clear), and SV_FinishPMove,
    /// writes it back.
    #[test]
    fn the_observer_state_round_trips_through_the_pmove() {
        let player = Edict {
            v: EntVars {
                deadflag: 3,
                iuser1: gs_pm::OBS_ROAMING,
                iuser2: 7,
                iuser3: 0,
                iuser4: 9,
                fuser3: 2.5,
                fuser4: 750.0,
                ..EntVars::default()
            },
            ..Edict::default()
        };
        let pm = setup_pmove(&player);
        assert_eq!(
            (pm.deadflag, pm.iuser1, pm.iuser2, pm.iuser3, pm.iuser4),
            (3, gs_pm::OBS_ROAMING, 7, 0, 9)
        );
        assert_eq!((pm.fuser3, pm.fuser4), (2.5, 750.0));
        assert!(!pm.spectator);

        let mut back = Edict::default();
        finish_pmove(&pm, &mut back, 0, None);
        assert_eq!(
            (
                back.v.deadflag,
                back.v.iuser1,
                back.v.iuser2,
                back.v.iuser3,
                back.v.iuser4
            ),
            (3, gs_pm::OBS_ROAMING, 7, 0, 9)
        );
        assert_eq!((back.v.fuser3, back.v.fuser4), (2.5, 750.0));
    }

    /// SetMinMaxSize takes the hull the move ended in, so a ducked player's box is the 36-unit
    /// ducked hull, not the standing 72.
    #[test]
    fn duck_shrinks_the_player_box() {
        let mut player = Edict::default();
        let standing = PlayerMove::default();
        finish_pmove(&standing, &mut player, 0, None);
        assert_eq!(player.v.maxs[2], 36.0);
        assert_eq!(player.v.mins[2], -36.0);

        let ducked = PlayerMove {
            usehull: 1,
            ..PlayerMove::default()
        };
        finish_pmove(&ducked, &mut player, 0, None);
        assert_eq!(player.v.maxs[2], 32.0);
        assert_eq!(player.v.mins[2], -18.0);
        assert_eq!(player.v.size[2], 50.0);
    }

    /// The duck state crosses SV_SetupPMove and SV_FinishPMove: FL_DUCKING picks usehull 1, the
    /// timer comes back truncated to an int.
    #[test]
    fn duck_state_round_trips_through_the_edict() {
        let mut player = Edict {
            v: EntVars {
                flags: FL_DUCKING,
                b_in_duck: 1,
                fl_duck_time: 1_000,
                view_ofs: [0.0, 0.0, 12.0],
                ..EntVars::default()
            },
            ..Edict::default()
        };
        let setup = setup_pmove(&player);
        assert_eq!(setup.usehull, 1);
        assert!(setup.in_duck);
        assert_eq!(setup.fl_duck_time.to_bits(), 1_000f32.to_bits());
        assert_eq!(setup.view_ofs, [0.0, 0.0, 12.0]);
        assert_eq!(setup.flags, FL_DUCKING as i32);

        let pm = PlayerMove {
            flags: 0,
            in_duck: false,
            fl_duck_time: 987.9,
            view_ofs: [0.0, 0.0, 17.0],
            onground: 0,
            ..PlayerMove::default()
        };
        finish_pmove(&pm, &mut player, 0, None);
        assert_eq!(player.v.flags & FL_DUCKING, 0);
        assert_eq!(player.v.b_in_duck, 0);
        assert_eq!(player.v.fl_duck_time, 987);
        assert_eq!(player.v.view_ofs, [0.0, 0.0, 17.0]);
        assert_eq!(setup_pmove(&player).usehull, 0);
    }

    /// The table with a player in slot 1 at the 320 maxspeed the old MoveCtx carried, and the
    /// friction and gravity of a spawned player.
    fn player_table() -> EdictTable {
        let mut table = EdictTable::new(2, 4);
        table.edicts[1].v.maxspeed = 320.0;
        table.edicts[1].v.friction = 1.0;
        table.edicts[1].v.gravity = 1.0;
        table
    }

    /// A touch engine with no touches: the run only needs the edicts.
    struct Quiet {
        table: EdictTable,
        models: Vec<ModelRef>,
        cvars: Cvars,
        /// Each impact as (e1, e2, the velocity the player edict holds during the call).
        impacts: Vec<(u16, u16, [f32; 3])>,
        pm: PmSide,
    }

    /// The parts behind `pm_parts`, and each PM_SV_PlaySound as (player, sound).
    struct PmSide {
        random: EngineRandom,
        statics: PmStatics,
        sounds: Vec<(usize, PmSound)>,
    }

    impl Default for PmSide {
        fn default() -> Self {
            Self {
                random: EngineRandom::from_idum(-1),
                statics: PmStatics::default(),
                sounds: Vec::new(),
            }
        }
    }

    impl PmEngine for Quiet {
        fn pm_view(&self) -> (&EdictTable, &[ModelRef]) {
            (&self.table, &self.models)
        }
        fn pm_parts(&mut self) -> PmParts<'_> {
            PmParts {
                random: &mut self.pm.random,
                statics: &mut self.pm.statics,
            }
        }
        fn pm_api(&mut self) -> Option<&mut dyn EngineApi> {
            None
        }
    }

    impl LinkEngine for Quiet {
        fn edicts(&mut self) -> &mut EdictTable {
            &mut self.table
        }
        fn edicts_and_models(&mut self) -> (&mut EdictTable, &[ModelRef]) {
            (&mut self.table, &self.models)
        }
        fn edicts_and_cvars(&mut self) -> (&mut EdictTable, &mut Cvars) {
            (&mut self.table, &mut self.cvars)
        }
        fn touch(&mut self, _touched: u16, _other: u16) {}
    }

    impl TouchEngine for Quiet {
        fn impact(&mut self, e1: u16, e2: u16, _trace: &WorldTrace) {
            let velocity = self.table.edicts[usize::from(e2)].v.velocity;
            self.impacts.push((e1, e2, velocity));
        }
        fn pre_think(&mut self, _num: usize) {}
        fn post_think(&mut self, _num: usize) {}
        fn cmd_start(&mut self, _num: usize, _seed: u32, _cmd: &mut UserCmd) {}
        fn cmd_end(&mut self, _num: usize) {}
        fn think(&mut self, _num: usize) {}
        fn set_time(&mut self, _time: f32) {}
        fn set_frametime(&mut self, _frametime: f32) {}
        fn free_edict(&mut self, num: usize) {
            self.table.free(num, 0.0);
        }
        fn pm_env(&mut self) -> PmEnv<'_> {
            (self, None)
        }
        fn pm_sound(&mut self, num: usize, s: &PmSound) {
            self.pm.sounds.push((num, s.clone()));
        }
    }

    /// SV_RunCmd copies the command's buttons to the player before the move, so a run command
    /// leaves `button` at its IN_* bits.
    #[test]
    fn a_run_command_sets_the_player_button() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/maps/testroom.bsp"
        );
        let bsp = Bsp::parse(&std::fs::read(path).expect("testroom.bsp")).expect("parses");
        let movevars = MoveVars {
            gravity: 800.0,
            stopspeed: 100.0,
            maxspeed: 320.0,
            accelerate: 5.0,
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
        };
        let ctx = MoveCtx {
            movevars: &movevars,
            bsp: &bsp,
            time: 10.0,
            realtime: 10.0,
            host_frametime: 0.1,
            lag: None,
        };
        let mut eng = Quiet {
            table: player_table(),
            models: vec![ModelRef::Other, ModelRef::Brush(0)],
            cvars: Cvars::new(),
            impacts: Vec::new(),
            pm: PmSide::default(),
        };
        let cmd = UserCmd {
            msec: 10,
            buttons: 1 << 3,
            ..UserCmd::default()
        };
        let mut clock = CmdClock::default();
        run_half(
            cmd,
            0,
            &mut clock,
            &mut StuckState::default(),
            &ctx,
            &mut eng,
            1,
        );
        assert_eq!(eng.table.edicts[1].v.button, 1 << 3);
    }

    /// SV_CheckCmdTimes: a client half a second of commands ahead of the clock is ignored for
    /// `clockwindow` seconds, one that is behind only has its count set right.
    #[test]
    fn a_client_ahead_of_the_clock_is_ignored_for_the_window() {
        let mut clock = CmdClock {
            cmdtime: 0.6,
            ..CmdClock::default()
        };
        clock.check(2.0, 0.5);
        assert_eq!(
            (clock.connecttime, clock.ignorecmdtime, clock.cmdtime),
            (2.0, 2.5, 0.0)
        );
        clock.check(3.0, 0.5);
        assert_eq!((clock.ignorecmdtime, clock.cmdtime), (2.5, 1.0));
        clock.connect(4.0);
        clock.check(4.4, 0.5);
        assert_eq!((clock.ignorecmdtime, clock.cmdtime), (0.0, 0.0));
    }

    /// What the game saw, in order: one row per GameDll call the run makes on the player,
    /// with the time and frametime gpGlobals held at the call.
    #[derive(Debug, Clone, PartialEq)]
    enum Kind {
        CmdStart(u32),
        PreThink,
        Think,
        PostThink,
        CmdEnd,
    }

    #[derive(Debug, Clone, PartialEq)]
    struct Call {
        kind: Kind,
        ent: usize,
        time: f32,
        frametime: f32,
    }

    /// A touch engine that records the game calls of a run (the test game of
    /// SV_RunCmd). Its gpGlobals are the values the engine sets.
    struct Recording {
        table: EdictTable,
        models: Vec<ModelRef>,
        cvars: Cvars,
        time: f32,
        frametime: f32,
        log: Vec<Call>,
        settings: PmoveSettings,
        pm: PmSide,
    }

    impl Recording {
        fn new() -> Self {
            Self {
                table: player_table(),
                models: vec![ModelRef::Other, ModelRef::Brush(0)],
                cvars: Cvars::new(),
                time: 0.0,
                frametime: 0.0,
                log: Vec::new(),
                settings: PmoveSettings::default(),
                pm: PmSide::default(),
            }
        }

        fn record(&mut self, kind: Kind, ent: usize) {
            self.log.push(Call {
                kind,
                ent,
                time: self.time,
                frametime: self.frametime,
            });
        }
    }

    impl PmEngine for Recording {
        fn pm_view(&self) -> (&EdictTable, &[ModelRef]) {
            (&self.table, &self.models)
        }
        fn pm_parts(&mut self) -> PmParts<'_> {
            PmParts {
                random: &mut self.pm.random,
                statics: &mut self.pm.statics,
            }
        }
        fn pm_api(&mut self) -> Option<&mut dyn EngineApi> {
            None
        }
    }

    impl LinkEngine for Recording {
        fn edicts(&mut self) -> &mut EdictTable {
            &mut self.table
        }
        fn edicts_and_models(&mut self) -> (&mut EdictTable, &[ModelRef]) {
            (&mut self.table, &self.models)
        }
        fn edicts_and_cvars(&mut self) -> (&mut EdictTable, &mut Cvars) {
            (&mut self.table, &mut self.cvars)
        }
        fn touch(&mut self, _touched: u16, _other: u16) {}
    }

    impl TouchEngine for Recording {
        fn impact(&mut self, _e1: u16, _e2: u16, _trace: &WorldTrace) {}
        fn pre_think(&mut self, num: usize) {
            self.record(Kind::PreThink, num);
        }
        fn pmove_settings(&mut self, _num: usize) -> PmoveSettings {
            self.settings
        }
        fn post_think(&mut self, num: usize) {
            self.record(Kind::PostThink, num);
        }
        fn cmd_start(&mut self, num: usize, seed: u32, _cmd: &mut UserCmd) {
            self.record(Kind::CmdStart(seed), num);
        }
        fn cmd_end(&mut self, num: usize) {
            self.record(Kind::CmdEnd, num);
        }
        fn think(&mut self, num: usize) {
            self.record(Kind::Think, num);
        }
        fn set_time(&mut self, time: f32) {
            self.time = time;
        }
        fn set_frametime(&mut self, frametime: f32) {
            self.frametime = frametime;
        }
        fn free_edict(&mut self, num: usize) {
            self.table.free(num, 10.0);
        }
        fn pm_env(&mut self) -> PmEnv<'_> {
            (self, None)
        }
        fn pm_sound(&mut self, num: usize, s: &PmSound) {
            self.pm.sounds.push((num, s.clone()));
        }
    }

    /// The map the runs move in, and the movevars they read.
    fn with_testroom<R>(f: impl FnOnce(&Bsp, &MoveVars) -> R) -> R {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/maps/testroom.bsp"
        );
        let bsp = Bsp::parse(&std::fs::read(path).expect("testroom.bsp")).expect("parses");
        let movevars = MoveVars {
            gravity: 800.0,
            stopspeed: 100.0,
            maxspeed: 320.0,
            accelerate: 5.0,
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
        };
        f(&bsp, &movevars)
    }

    /// The packet of player 1 on a server that is not paused, with no limit in its way.
    fn run<E: TouchEngine>(
        state: &mut MoveState,
        stuck: &mut StuckState,
        packets_lost: i32,
        sequence: u32,
        parsed: &ParsedMove,
        ctx: &MoveCtx<'_>,
        eng: &mut E,
    ) {
        let mut parsed = parsed.clone();
        run_packet(
            state,
            stuck,
            &mut { packets_lost },
            sequence,
            &mut parsed,
            ctx,
            eng,
            1,
            false,
        )
        .expect("the player stays");
    }

    /// A command image with the given msec and impulse, and no movement.
    fn cmd_image(msec: u8, impulse: u8) -> UserCmdImage {
        let mut img = [0u8; USERCMD_EXTENT];
        img[2] = msec;
        img[32] = impulse;
        img
    }

    fn parsed_move(cmds: &[UserCmdImage], numcmds: usize, numbackup: usize) -> ParsedMove {
        ParsedMove {
            packet_loss: 0,
            numcmds,
            numbackup,
            cmds: cmds.to_vec(),
            checksum_ok: true,
        }
    }

    /// SV_ClearMoveCmds clears only the `numcmds` new commands: a frozen packet of backups alone
    /// keeps the newest backup as it came, for lastcmd.
    #[test]
    fn frozen_backups_are_not_cleared() {
        with_testroom(|bsp, movevars| {
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let mut backup = cmd_image(20, 4);
            backup[30] = 7;
            let parsed = parsed_move(&[backup], 0, 1);
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            let mut eng = Recording::new();
            eng.table.edicts[1].v.flags |= gs_pm::FL_FROZEN as u32;

            run(&mut state, &mut stuck, 0, 100, &parsed, &ctx, &mut eng);

            assert_eq!(state.lastcmd, backup);
        });
    }

    /// The game's movement settings reach the move of each command: with
    /// mp_freezetime_duck 0 a player does not start to duck in the freeze period.
    #[test]
    fn the_games_movement_settings_reach_the_move() {
        with_testroom(|bsp, movevars| {
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            for (freeze_period, ducks) in [(false, true), (true, false)] {
                let mut duck = cmd_image(10, 0);
                duck[30] = gs_pm::IN_DUCK as u8;
                let parsed = parsed_move(&[duck], 1, 0);
                let mut eng = Recording::new();
                eng.table.edicts[1].v.health = 100.0;
                eng.settings = PmoveSettings {
                    freezetime_duck: 0.0,
                    freeze_period,
                    ..PmoveSettings::default()
                };
                let (mut state, mut stuck) = (MoveState::default(), StuckState::default());
                run(&mut state, &mut stuck, 0, 100, &parsed, &ctx, &mut eng);
                let v = &eng.table.edicts[1].v;
                let ducked = v.b_in_duck != 0 || v.flags & FL_DUCKING == FL_DUCKING;
                assert_eq!(ducked, ducks);
            }
        });
    }

    /// The buttons and the light are those of the last command that ran, not of the packet, and
    /// `lastcmd` is the oldest new command, else the newest backup, else the one before.
    #[test]
    fn the_player_keeps_what_the_commands_set() {
        with_testroom(|bsp, movevars| {
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let cmd = |msec, light, buttons| {
                let mut img = cmd_image(msec, 0);
                (img[28], img[30]) = (light, buttons);
                img
            };
            let (newest, older) = (cmd(10, 30, 1), cmd(11, 60, 8));
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            let mut eng = Recording::new();
            eng.table.edicts[1].v.animtime = 11.0;
            let parsed = parsed_move(&[newest, older], 2, 0);
            run(&mut state, &mut stuck, 0, 100, &parsed, &ctx, &mut eng);
            let v = &eng.table.edicts[1].v;
            assert_eq!((v.button, v.light_level), (1, 30.0));
            assert_eq!(state.lastcmd, older);
            assert_eq!(v.animtime, 10.1, "not past the end of the frame");

            // A packet without commands takes a zero view, and repeats the last command for the
            // one it should have brought.
            eng.table.edicts[1].v.v_angle = [1.0, 2.0, 3.0];
            let parsed = parsed_move(&[], 0, 0);
            run(&mut state, &mut stuck, 0, 101, &parsed, &ctx, &mut eng);
            let v = &eng.table.edicts[1].v;
            assert_eq!((v.button, v.light_level, v.v_angle), (8, 60.0, [0.0; 3]));
            assert_eq!(state.lastcmd, older);
            let parsed = parsed_move(&[newest, older], 0, 2);
            run(&mut state, &mut stuck, 0, 102, &parsed, &ctx, &mut eng);
            assert_eq!(state.lastcmd, newest);
        });
    }

    /// A pause clears the movement of a command, and only a frozen player loses the impulse.
    #[test]
    fn a_paused_server_keeps_the_impulse() {
        with_testroom(|bsp, movevars| {
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            for (flags, impulse) in [(0, 201), (gs_pm::FL_FROZEN as u32, 0)] {
                let mut parsed = parsed_move(&[cmd_image(20, 201)], 1, 0);
                let mut state = MoveState::default();
                let mut stuck = StuckState::default();
                let mut eng = Recording::new();
                eng.table.edicts[1].v.flags |= flags;
                let ran = run_packet(
                    &mut state,
                    &mut stuck,
                    &mut 0,
                    100,
                    &mut parsed,
                    &ctx,
                    &mut eng,
                    1,
                    true,
                );
                assert_eq!(ran, Ok(()));
                assert_eq!(state.lastcmd, cmd_image(0, impulse));
                assert_eq!(eng.table.edicts[1].v.impulse, i32::from(impulse));
            }
        });
    }

    /// A second move that comes with the same packet does not replay the lost commands again.
    #[test]
    fn the_lost_commands_are_replayed_once() {
        with_testroom(|bsp, movevars| {
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            for (lost, paused, left) in [(3, false, 0), (30, false, 30), (30, true, 0)] {
                let mut net_drop = lost;
                let ran = run_packet(
                    &mut MoveState::default(),
                    &mut StuckState::default(),
                    &mut net_drop,
                    100,
                    &mut parsed_move(&[cmd_image(20, 0)], 1, 0),
                    &ctx,
                    &mut Recording::new(),
                    1,
                    paused,
                );
                assert_eq!((ran, net_drop), (Ok(()), left));
            }
        });
    }

    /// Frozen commands are cleared before their time base and movement run,
    /// while the player's existing view remains in every command.
    #[test]
    fn frozen_commands_are_cleared_before_running() {
        with_testroom(|bsp, movevars| {
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let cmd = UserCmd {
                msec: 20,
                viewangles: [30.0, 40.0, 50.0],
                forwardmove: 400.0,
                sidemove: 50.0,
                upmove: 25.0,
                lightlevel: 9,
                buttons: 7,
                impulse: 4,
            };
            let mut img = [0; USERCMD_EXTENT];
            img[2] = cmd.msec;
            for (i, angle) in cmd.viewangles.into_iter().enumerate() {
                img[4 + 4 * i..8 + 4 * i].copy_from_slice(&angle.to_le_bytes());
            }
            img[16..20].copy_from_slice(&cmd.forwardmove.to_le_bytes());
            img[20..24].copy_from_slice(&cmd.sidemove.to_le_bytes());
            img[24..28].copy_from_slice(&cmd.upmove.to_le_bytes());
            img[28] = cmd.lightlevel;
            img[30..32].copy_from_slice(&cmd.buttons.to_le_bytes());
            img[32] = cmd.impulse;
            let parsed = parsed_move(&[img], 1, 0);
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            let mut eng = Recording::new();
            let v = &mut eng.table.edicts[1].v;
            v.flags |= gs_pm::FL_FROZEN as u32;
            v.v_angle = [1.0, 2.0, 3.0];

            run(&mut state, &mut stuck, 0, 100, &parsed, &ctx, &mut eng);

            let v = &eng.table.edicts[1].v;
            assert_eq!(v.v_angle, [1.0, 2.0, 3.0]);
            assert_eq!(v.button, 0);
            assert_eq!(v.impulse, 0);
            assert_eq!(v.light_level, 9.0);
            assert_eq!(state.clock.svtimebase, 10.1);
        });
    }

    /// Checks SV_ParseMove: one packet with three new commands (msec 10, 20, 30, most recent first)
    /// and incoming_sequence 100. The oldest runs first with seed `incoming_sequence - i`, so the
    /// seeds run 98, 99, 100. svtimebase starts at host_frametime + sv.time - (sum of msecs) = 0.1
    /// + 10 - 0.06 and each command adds its own frametime.
    #[test]
    fn three_new_commands_seed_from_the_sequence_and_time_from_the_base() {
        with_testroom(|bsp, movevars| {
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let cmds = [cmd_image(10, 0), cmd_image(20, 0), cmd_image(30, 0)];
            let parsed = parsed_move(&cmds, 3, 0);
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            let mut eng = Recording::new();
            run(&mut state, &mut stuck, 0, 100, &parsed, &ctx, &mut eng);

            let starts: Vec<u32> = eng
                .log
                .iter()
                .filter_map(|c| match c.kind {
                    Kind::CmdStart(seed) => Some(seed),
                    _ => None,
                })
                .collect();
            assert_eq!(starts, vec![98, 99, 100]);

            let pre: Vec<(f32, f32)> = eng
                .log
                .iter()
                .filter(|c| c.kind == Kind::PreThink)
                .map(|c| (c.time, c.frametime))
                .collect();
            let post: Vec<(f32, f32)> = eng
                .log
                .iter()
                .filter(|c| c.kind == Kind::PostThink)
                .map(|c| (c.time, c.frametime))
                .collect();
            // PreThink sees the base after the command's own msec; PostThink sees the same
            // time, and frametime = msec / 1000.
            let times = [10.07f64, 10.09, 10.10];
            let frames = [0.03f32, 0.02, 0.01];
            for k in 0..3 {
                assert!(
                    (f64::from(pre[k].0) - times[k]).abs() < 1e-5,
                    "pre {k}: {pre:?}"
                );
                assert_eq!(post[k].0, pre[k].0);
                assert_eq!(post[k].1.to_bits(), frames[k].to_bits());
            }
            // The frametimes are f32, so the sum carries their rounding.
            assert!((state.clock.svtimebase - 10.10).abs() < 1e-6);
        });
    }

    /// Checks SV_RunCmd's split: a 60 ms command runs as two 30 ms halves, both with the command's
    /// seed. The second half has impulse 0, so its `impulse` is not written.
    #[test]
    fn a_long_command_runs_two_halves_with_one_seed() {
        with_testroom(|bsp, movevars| {
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let parsed = parsed_move(&[cmd_image(60, 5)], 1, 0);
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            let mut eng = Recording::new();
            run(&mut state, &mut stuck, 0, 100, &parsed, &ctx, &mut eng);

            let starts: Vec<&Call> = eng
                .log
                .iter()
                .filter(|c| matches!(c.kind, Kind::CmdStart(_)))
                .collect();
            assert_eq!(starts.len(), 2);
            assert!(starts.iter().all(|c| c.kind == Kind::CmdStart(100)));
            assert_eq!(eng.table.edicts[1].v.impulse, 5);
            // Each half is 30 ms: PreThink at 10.04 + 0.03, then 10.04 + 0.06.
            let pre: Vec<f32> = eng
                .log
                .iter()
                .filter(|c| c.kind == Kind::PreThink)
                .map(|c| c.time)
                .collect();
            assert!((f64::from(pre[0]) - 10.07).abs() < 1e-5);
            assert!((f64::from(pre[1]) - 10.10).abs() < 1e-5);
            let frames: Vec<f32> = eng
                .log
                .iter()
                .filter(|c| c.kind == Kind::PostThink)
                .map(|c| c.frametime)
                .collect();
            assert_eq!(frames, vec![0.03f32, 0.03]);
        });
    }

    /// Checks SV_RunDroppedCmds with net_drop 3 and numbackup 1: the last command runs twice with
    /// seed 0, then the backup at cmdnum 1 with seed incoming_sequence - 1, then the new command.
    #[test]
    fn dropped_packets_replay_the_last_command_then_the_backup() {
        with_testroom(|bsp, movevars| {
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let parsed = parsed_move(&[cmd_image(10, 0), cmd_image(20, 0)], 1, 1);
            let mut state = MoveState {
                lastcmd: cmd_image(40, 0),
                clock: CmdClock::default(),
            };
            let mut stuck = StuckState::default();
            let mut eng = Recording::new();
            // net_drop = packets_lost + 1 - numcmds = 3.
            run(&mut state, &mut stuck, 3, 100, &parsed, &ctx, &mut eng);

            // CmdStart runs before the command sets gpGlobals->frametime, so each start sees the
            // previous command's frametime: 0 for the first, then the lastcmd's 40 ms, and so on.
            let starts: Vec<(Kind, f32)> = eng
                .log
                .iter()
                .filter(|c| matches!(c.kind, Kind::CmdStart(_)))
                .map(|c| (c.kind.clone(), c.frametime))
                .collect();
            assert_eq!(
                starts,
                vec![
                    (Kind::CmdStart(0), 0.0),
                    (Kind::CmdStart(0), 0.04),
                    (Kind::CmdStart(99), 0.04),
                    (Kind::CmdStart(100), 0.02),
                ]
            );
        });
    }

    /// Checks SV_EstablishTimeBase_internal: with no drops the base is host_frametime + sv.time -
    /// the sum of the msecs; with drops, the lost commands count too (the last command per gap
    /// without a backup, then the backups).
    #[test]
    fn the_time_base_is_the_frame_end_less_the_commands() {
        with_testroom(|bsp, movevars| {
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let cmds = [cmd_image(10, 0), cmd_image(20, 0), cmd_image(30, 0)];
            let parsed = parsed_move(&cmds, 3, 0);
            let base = establish_time_base_cmds(
                &cmd_image(0, 0),
                -2,
                &parsed.cmds,
                parsed.numcmds,
                parsed.numbackup,
                &ctx,
            );
            assert!((base - (0.1 + 10.0 - 0.06)).abs() < 1e-12);

            // net_drop 3, numbackup 1, lastcmd 40 ms, backup 20 ms: 2 * 40 + 20 ms run
            // before the new 10 ms command.
            let parsed = parsed_move(&[cmd_image(10, 0), cmd_image(20, 0)], 1, 1);
            let base = establish_time_base_cmds(
                &cmd_image(40, 0),
                3,
                &parsed.cmds,
                parsed.numcmds,
                parsed.numbackup,
                &ctx,
            );
            assert!((base - (0.1 + 10.0 - (0.01 + 0.08 + 0.02))).abs() < 1e-12);
        });
    }

    /// Checks SV_PlayerRunThink: a player whose nextthink falls inside the command's window thinks
    /// once, with gpGlobals->time the later of nextthink and svtimebase, and nextthink is reset to
    /// 0. A think already past the base runs at its own time, and one not due yet keeps its
    /// nextthink.
    #[test]
    fn a_player_think_inside_the_command_runs_once_at_the_later_time() {
        with_testroom(|bsp, movevars| {
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            // The base after the 10 ms command is 10.10; the window ends at 10.11.
            let cmds = [cmd_image(10, 0)];
            let parsed = parsed_move(&cmds, 1, 0);

            let mut eng = Recording::new();
            eng.table.edicts[1].v.nextthink = 10.105;
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            run(&mut state, &mut stuck, 0, 100, &parsed, &ctx, &mut eng);
            let thinks: Vec<f32> = eng
                .log
                .iter()
                .filter(|c| c.kind == Kind::Think)
                .map(|c| c.time)
                .collect();
            assert_eq!(thinks.len(), 1);
            assert_eq!(thinks[0].to_bits(), 10.105f32.to_bits());
            assert_eq!(eng.table.edicts[1].v.nextthink, 0.0);

            // nextthink 10.05 is before the base: the think runs at 10.10.
            let mut eng = Recording::new();
            eng.table.edicts[1].v.nextthink = 10.05;
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            run(&mut state, &mut stuck, 0, 100, &parsed, &ctx, &mut eng);
            let thinks: Vec<f32> = eng
                .log
                .iter()
                .filter(|c| c.kind == Kind::Think)
                .map(|c| c.time)
                .collect();
            assert_eq!(thinks, vec![10.10f32]);

            // nextthink 10.5 is past the window: no think, and nextthink is kept.
            let mut eng = Recording::new();
            eng.table.edicts[1].v.nextthink = 10.5;
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            run(&mut state, &mut stuck, 0, 100, &parsed, &ctx, &mut eng);
            assert!(eng.log.iter().all(|c| c.kind != Kind::Think));
            assert_eq!(eng.table.edicts[1].v.nextthink, 10.5);
        });
    }

    fn quiet_player() -> Quiet {
        let mut table = player_table();
        table.edicts[1].v.health = 100.0;
        table.edicts[1].v.solid = SOLID_SLIDEBOX;
        table.clear_world([-4096.0; 3], [4096.0; 3]);
        Quiet {
            table,
            models: vec![ModelRef::Other, ModelRef::Brush(0)],
            cvars: Cvars::new(),
            impacts: Vec::new(),
            pm: PmSide::default(),
        }
    }

    /// Puts an edict at `origin` with `solid`, the given hull, and links it.
    fn place_solid(
        eng: &mut Quiet,
        bsp: &Bsp,
        num: usize,
        solid: u8,
        origin: [f32; 3],
        mins: [f32; 3],
        maxs: [f32; 3],
    ) {
        let v = &mut eng.table.edicts[num].v;
        v.solid = solid;
        v.origin = origin;
        crate::edict::set_min_max_size(v, mins, maxs).expect("test bounds");
        crate::world::link_edict(num, &mut eng.table, bsp);
    }

    fn forward_cmd(msec: u8, forward: f32) -> UserCmdImage {
        let mut img = [0u8; USERCMD_EXTENT];
        img[2] = msec;
        img[16..20].copy_from_slice(&forward.to_le_bytes());
        img
    }

    /// Runs `steps` forward commands of 20 msec for player 1, from x = -200 on the testroom
    /// floor, with a second client (slot 2) standing at x = `blocker_x` when it is set.
    /// Returns player 1's x at the end. The testroom has a wall near x = -48.
    fn walk_forward(blocker_x: Option<f32>, steps: u32) -> f32 {
        with_testroom(|bsp, movevars| {
            let mut eng = quiet_player();
            eng.table.edicts[1].v.origin = [-200.0, 0.0, 128.0];
            if let Some(x) = blocker_x {
                // A client box the size of a player (player_mins and player_maxs).
                let v = &mut eng.table.edicts[2].v;
                v.flags = crate::edict::FL_CLIENT;
                v.health = 100.0;
                v.solid = crate::edict::SOLID_SLIDEBOX;
                v.origin = [x, 0.0, 36.0];
                crate::edict::set_min_max_size(v, [-16.0, -16.0, -36.0], [16.0, 16.0, 36.0])
                    .expect("test bounds");
                crate::world::link_edict(2, &mut eng.table, bsp);
            }
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            for i in 0..steps {
                let parsed = parsed_move(&[forward_cmd(20, 400.0)], 1, 0);
                run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
            }
            eng.table.edicts[1].v.origin[0]
        })
    }

    /// A player walked into another player's box stops short of it (the box physent of). The same
    /// walk with no other player passes the spot, so the stop is the box's doing.
    #[test]
    fn a_player_walked_into_another_players_box_stops_short() {
        let free = walk_forward(None, 160);
        let blocked = walk_forward(Some(-100.0), 160);
        assert!(free > -100.0, "the free walk passes x = -100, got {free}");
        // The box's near face is 16 units from the blocker's centre and the player's
        // hull is 16 wide, so the origin stops 32 units short of the blocker at -132.
        assert!(
            blocked < -131.0 && blocked > -140.0,
            "the walk stops at the box, got {blocked}"
        );
    }

    /// Walking into a box (a SOLID_BBOX physent) stops the player, and the move reports the box
    /// once. PM_AddToTouched records the physent index with the velocity the trace saw, and
    /// SV_ProcessImpacts runs SV_Impact with v.velocity set to that deltavelocity. The Touch pair
    /// of each SV_Impact is checked in phys.rs.
    #[test]
    fn walking_into_a_box_touches_it_once_with_the_move_velocity() {
        with_testroom(|bsp, movevars| {
            let mut eng = quiet_player();
            eng.table.edicts[1].v.origin = [-200.0, 0.0, 128.0];
            place_solid(
                &mut eng,
                bsp,
                2,
                SOLID_BBOX,
                [-100.0, 0.0, 36.0],
                [-16.0, -16.0, -36.0],
                [16.0, 16.0, 36.0],
            );
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            for i in 0..160u32 {
                let parsed = parsed_move(&[forward_cmd(20, 400.0)], 1, 0);
                run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
                if eng.impacts.iter().any(|i| i.0 == 2) {
                    break;
                }
            }
            // The fall onto the floor also touches the world (entry 0), which the original sends
            // through SV_Impact too; the box is the entry to count.
            let box_touches: Vec<_> = eng.impacts.iter().filter(|i| i.0 == 2).collect();
            assert_eq!(box_touches.len(), 1, "one touch of the box in the command");
            let (e1, e2, velocity) = *box_touches[0];
            assert_eq!((e1, e2), (2, 1), "the box is touched with the player");
            assert!(velocity[0] > 0.0, "the walk's velocity, got {velocity:?}");
        });
    }

    /// A player who lands on a box stands on it: PM_CategorizePosition records the box, and
    /// SV_FinishPMove sets FL_ONGROUND and groundentity to it. Walking off the edge clears
    /// FL_ONGROUND, as PM_CategorizePosition finds nothing under the player.
    #[test]
    fn standing_on_a_box_sets_its_groundentity_until_the_player_walks_off() {
        with_testroom(|bsp, movevars| {
            let mut eng = quiet_player();
            eng.table.edicts[1].v.origin = [100.0, 0.0, 72.0];
            // The box spans z 0 to 32 and x and y 32 either side of its centre at x 100, so its
            // top is at z 32. The player stands with the feet on it at z 68.
            place_solid(
                &mut eng,
                bsp,
                2,
                SOLID_BBOX,
                [100.0, 0.0, 16.0],
                [-32.0, -32.0, -16.0],
                [32.0, 32.0, 16.0],
            );
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            for i in 0..40u32 {
                let parsed = parsed_move(&[forward_cmd(20, 0.0)], 1, 0);
                run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
            }
            let player = &eng.table.edicts[1].v;
            assert!(
                player.flags & crate::edict::FL_ONGROUND != 0,
                "standing on the box"
            );
            assert_eq!(eng.table.edicts[1].v.groundentity, Some(2));
            assert!(
                (player.origin[2] - 68.0).abs() < 0.5,
                "feet on the box top, got {}",
                player.origin[2]
            );

            for i in 40..120u32 {
                let parsed = parsed_move(&[forward_cmd(20, 400.0)], 1, 0);
                run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
                if eng.table.edicts[1].v.flags & crate::edict::FL_ONGROUND == 0 {
                    break;
                }
            }
            let player = &eng.table.edicts[1].v;
            assert!(
                player.flags & crate::edict::FL_ONGROUND == 0,
                "walking off clears FL_ONGROUND"
            );
            // The box edge is at x 132, and the hull reaches 16 back from the origin.
            assert!(
                player.origin[0] >= 147.0,
                "the player is past the box edge, got {}",
                player.origin[0]
            );
        });
    }

    /// A SOLID_NOT player (dead or observing) that moves still has its bounds follow it,
    /// as SV_FinishPMove's SetMinMaxSize relinks it.
    #[test]
    fn a_solid_not_player_keeps_its_bounds_on_the_move() {
        with_testroom(|bsp, movevars| {
            let mut eng = quiet_player();
            eng.table.edicts[1].v.origin = [100.0, 0.0, 72.0];
            eng.table.edicts[1].v.solid = SOLID_NOT;
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            for i in 0..20u32 {
                let parsed = parsed_move(&[forward_cmd(20, 400.0)], 1, 0);
                run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
            }
            let player = &eng.table.edicts[1].v;
            assert!(player.origin[0] > 110.0, "moved, got {}", player.origin[0]);
            let centre = (player.absmin[0] + player.absmax[0]) * 0.5;
            assert!(
                (centre - player.origin[0]).abs() < 0.01,
                "bounds centre {centre} follows origin {}",
                player.origin[0]
            );
        });
    }

    /// The physent buffers keep their capacity over 100 commands with three entities in
    /// the lists, so a command refills them without allocating (the list is built per half
    /// command).
    #[test]
    fn the_physent_lists_do_not_allocate_over_100_commands() {
        with_testroom(|bsp, movevars| {
            let mut eng = quiet_player();
            eng.table = EdictTable::new(2, 8);
            eng.table.clear_world([-4096.0; 3], [4096.0; 3]);
            eng.table.edicts[1].v.solid = SOLID_SLIDEBOX;
            eng.table.edicts[1].v.origin = [-200.0, 0.0, 128.0];
            place_solid(
                &mut eng,
                bsp,
                2,
                SOLID_BBOX,
                [-100.0, 0.0, 36.0],
                [-16.0, -16.0, -36.0],
                [16.0, 16.0, 36.0],
            );
            place_solid(
                &mut eng,
                bsp,
                3,
                SOLID_BBOX,
                [50.0, 100.0, 36.0],
                [-16.0, -16.0, -36.0],
                [16.0, 16.0, 36.0],
            );
            place_solid(
                &mut eng,
                bsp,
                4,
                SOLID_BBOX,
                [50.0, -100.0, 36.0],
                [-16.0, -16.0, -36.0],
                [16.0, 16.0, 36.0],
            );
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            let parsed = parsed_move(&[forward_cmd(20, 400.0)], 1, 0);
            run(&mut state, &mut stuck, 0, 100, &parsed, &ctx, &mut eng);
            let warm = eng.table.physents.capacities();
            assert!(warm.0 > 0, "the first command sized the list");
            for i in 1..100u32 {
                let parsed = parsed_move(&[forward_cmd(20, 400.0)], 1, 0);
                run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
                assert_eq!(eng.table.physents.capacities(), warm, "command {i}");
            }
        });
    }

    /// Runs `n` forward commands for player 1, the host clock moving 0.1 s a command from
    /// `realtime` while the server clock stays at 1 (as on a new map).
    fn run_forward(
        eng: &mut Quiet,
        stuck: &mut StuckState,
        bsp: &Bsp,
        movevars: &MoveVars,
        realtime: f64,
        n: u32,
    ) {
        let mut state = MoveState::default();
        for i in 0..n {
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 1.0,
                realtime: realtime + 0.1 * f64::from(i),
                host_frametime: 0.1,
                lag: None,
            };
            let parsed = parsed_move(&[forward_cmd(20, 400.0)], 1, 0);
            run(&mut state, stuck, 0, 100 + i, &parsed, &ctx, eng);
        }
    }

    /// A player standing in a box 128 units tall: its hull is inside the box, so no probe
    /// of the stuck table (none moves it more than 6 units) frees it.
    fn player_in_a_tall_box(bsp: &Bsp) -> Quiet {
        let mut eng = quiet_player();
        eng.table.edicts[1].v.origin = [150.0, 0.0, 36.0];
        // PM_CheckStuck runs for every move type but MOVETYPE_NONE and NOCLIP.
        eng.table.edicts[1].v.movetype = crate::edict::MOVETYPE_WALK;
        place_solid(
            &mut eng,
            bsp,
            2,
            SOLID_BBOX,
            [150.0, 0.0, 64.0],
            [-32.0, -32.0, -64.0],
            [32.0, 32.0, 64.0],
        );
        eng
    }

    /// A player whose hull is inside a box is held by PM_CheckStuck: each command runs one probe
    /// (the cursor counts them, and the check time is the clock of the last), none frees it,
    /// and the move does not run, so the origin is unchanged.
    #[test]
    fn a_player_inside_a_solid_is_held_by_the_stuck_check() {
        with_testroom(|bsp, movevars| {
            let mut eng = player_in_a_tall_box(bsp);
            let mut stuck = StuckState::default();
            run_forward(&mut eng, &mut stuck, bsp, movevars, 10.0, 20);
            assert_eq!(eng.table.edicts[1].v.origin, [150.0, 0.0, 36.0]);
            assert_eq!(stuck.last, 20, "one probe a command, none free");
            assert_eq!(stuck.check_time, (10.0 + 0.1 * 19.0) as f32);

            // Commands closer together than PM_CHECKSTUCK_MINTIME (0.05 s) run no probe.
            let mut eng = player_in_a_tall_box(bsp);
            let mut stuck = StuckState::default();
            let mut state = MoveState::default();
            for i in 0..5u32 {
                let ctx = MoveCtx {
                    movevars,
                    bsp,
                    time: 1.0,
                    realtime: 10.0 + 0.01 * f64::from(i),
                    host_frametime: 0.1,
                    lag: None,
                };
                let parsed = parsed_move(&[forward_cmd(20, 400.0)], 1, 0);
                run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
            }
            assert_eq!(eng.table.edicts[1].v.origin, [150.0, 0.0, 36.0]);
            assert_eq!(stuck.last, 1);
            assert_eq!(stuck.check_time, 10.0);
        });
    }

    /// A held move ends before PM_CatagorizePosition, so the player takes the water state the last
    /// move left in the engine's one pmove: SV_SetupPMove does not set it and SV_FinishPMove copies
    /// it back.
    #[test]
    fn a_held_player_takes_the_water_state_of_the_last_move() {
        with_testroom(|bsp, movevars| {
            let mut eng = player_in_a_tall_box(bsp);
            eng.pm.statics.water = (0, -1);
            let mut stuck = StuckState::default();
            run_forward(&mut eng, &mut stuck, bsp, movevars, 10.0, 1);
            assert_eq!(eng.table.edicts[1].v.origin, [150.0, 0.0, 36.0], "held");
            assert_eq!(eng.table.edicts[1].v.watertype, -1);
            assert_eq!(eng.pm.statics.water, (0, -1));
        });
    }

    /// A held move leaves `onground` as the last move did, for the same reason, and SV_FinishPMove
    /// sets FL_ONGROUND from it: the player's own flag is not read.
    #[test]
    fn a_held_player_takes_the_ground_of_the_last_move() {
        with_testroom(|bsp, movevars| {
            let mut eng = player_in_a_tall_box(bsp);
            eng.table.edicts[1].v.flags |= FL_ONGROUND;
            eng.pm.statics.onground = -1;
            let mut stuck = StuckState::default();
            run_forward(&mut eng, &mut stuck, bsp, movevars, 10.0, 1);
            assert_eq!(eng.table.edicts[1].v.origin, [150.0, 0.0, 36.0], "held");
            assert_eq!(eng.table.edicts[1].v.flags & FL_ONGROUND, 0);

            let mut eng = player_in_a_tall_box(bsp);
            eng.table.edicts[1].v.flags &= !FL_ONGROUND;
            eng.pm.statics.onground = 0;
            run_forward(&mut eng, &mut stuck, bsp, movevars, 11.0, 1);
            assert_ne!(eng.table.edicts[1].v.flags & FL_ONGROUND, 0);
            assert_eq!(eng.table.edicts[1].v.groundentity, Some(0));
        });
    }

    /// A free player that walks into the same box is blocked by it, not held: the stuck
    /// check finds its position free each command, so the cursor and the check time stay
    /// at zero, and the player stops against the box's face (x 118, less the hull's 16).
    #[test]
    fn a_free_player_walking_into_a_solid_is_blocked_not_held() {
        with_testroom(|bsp, movevars| {
            let mut eng = player_in_a_tall_box(bsp);
            eng.table.edicts[1].v.origin = [60.0, 0.0, 36.0];
            let mut stuck = StuckState::default();
            run_forward(&mut eng, &mut stuck, bsp, movevars, 10.0, 40);
            let origin = eng.table.edicts[1].v.origin;
            assert!(
                origin[0] < 102.0 && origin[0] > 101.9,
                "stopped at x {}",
                origin[0]
            );
            assert_eq!([origin[1], origin[2]], [0.0, 36.0]);
            assert_eq!(stuck, StuckState::default());

            // A free player on the testroom floor is not moved sideways by the check.
            let mut eng = quiet_player();
            eng.table.edicts[1].v.origin = [-200.0, 0.0, 64.0];
            eng.table.edicts[1].v.movetype = crate::edict::MOVETYPE_WALK;
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            for i in 0..5u32 {
                let parsed = parsed_move(&[cmd_image(20, 0)], 1, 0);
                run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
            }
            // Gravity still acts on the walking player, so only the horizontal position is checked.
            let origin = eng.table.edicts[1].v.origin;
            assert_eq!([origin[0], origin[1]], [-200.0, 0.0]);
        });
    }

    /// The stuck check reads the host clock, which a changelevel does not restart. A slot
    /// whose check time came from a long previous map (host clock 5000) is checked as usual
    /// on the new map, where the server clock is back at 1: had the check read the server
    /// clock, it would skip every probe until the new map reached 5000 s.
    #[test]
    fn a_changelevel_does_not_hold_back_the_stuck_check() {
        with_testroom(|bsp, movevars| {
            let mut eng = player_in_a_tall_box(bsp);
            let mut stuck = StuckState {
                last: 5,
                check_time: 5000.0,
            };
            run_forward(&mut eng, &mut stuck, bsp, movevars, 5000.5, 3);
            assert_eq!(stuck.last, 8, "one probe a command");
            assert_eq!(stuck.check_time, (5000.5 + 0.1 * 2.0) as f32);
        });
    }

    /// A player that drops onto the floor from far enough to pass the punch threshold is
    /// punched by fall speed times 0.013 on the landing command, its fall speed is cleared
    /// by the landing, and the fall speed reaches the edict while the player is in the air.
    #[test]
    fn a_hard_landing_punches_by_fall_speed_and_a_short_drop_does_not() {
        with_testroom(|bsp, movevars| {
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };

            let mut eng = quiet_player();
            eng.table.edicts[1].v.origin = [-200.0, 0.0, 180.0];
            // The floor is at z 28, so a player standing on it has its origin at z 64.
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            let mut landing_speed = None;
            for i in 0..200u32 {
                // PM_PlayerMove stores -velocity[2] at the start of each airborne frame, so that is
                // the fall speed the frame carries.
                let start_speed = -eng.table.edicts[1].v.velocity[2];
                let parsed = parsed_move(&[cmd_image(20, 0)], 1, 0);
                run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
                if eng.table.edicts[1].v.flags & FL_ONGROUND != 0 {
                    landing_speed = Some(start_speed);
                    break;
                }
                assert_eq!(
                    eng.table.edicts[1].v.fall_velocity, start_speed,
                    "the fall speed reaches the edict in the air"
                );
            }
            let landing_speed = landing_speed.expect("the player never landed");
            let v = &eng.table.edicts[1].v;
            assert!(
                landing_speed > 250.0,
                "fall speed {landing_speed} at the landing"
            );
            assert_eq!(v.fall_velocity, 0.0, "the landing clears the fall speed");
            // PM_CheckFalling punches by the fall speed of the landing frame.
            let expected = (f64::from(landing_speed) * 0.013) as f32;
            assert_eq!(v.punchangle[2], expected);
            assert!(v.punchangle[2] <= 8.0 + 1e-3);

            // A 20 unit drop lands at a speed under the threshold (sqrt(2 * 800 * 20) is 179).
            let mut eng = quiet_player();
            eng.table.edicts[1].v.origin = [-200.0, 0.0, 84.0];
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            for i in 0..200u32 {
                let parsed = parsed_move(&[cmd_image(20, 0)], 1, 0);
                run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
                if eng.table.edicts[1].v.flags & FL_ONGROUND != 0 {
                    break;
                }
            }
            assert!(eng.table.edicts[1].v.flags & FL_ONGROUND != 0);
            assert_eq!(eng.table.edicts[1].v.punchangle[2], 0.0);
        });
    }

    /// A frozen player (FL_FROZEN) does not move on its own commands.
    #[test]
    fn a_frozen_player_does_not_move_on_its_commands() {
        with_testroom(|bsp, movevars| {
            let mut eng = quiet_player();
            eng.table.edicts[1].v.origin = [-200.0, 0.0, 128.0];
            eng.table.edicts[1].v.flags |= gs_pm::FL_FROZEN as u32;
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            for i in 0..20u32 {
                let parsed = parsed_move(&[forward_cmd(20, 400.0)], 1, 0);
                run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
            }
            // Gravity still acts on a frozen player, so only the horizontal move is zero.
            let origin = eng.table.edicts[1].v.origin;
            assert_eq!([origin[0], origin[1]], [-200.0, 0.0]);
        });
    }

    /// A dead player (health at or below zero) has its view height set to PM_DEAD_VIEWHEIGHT (-8)
    /// and keeps its angles rather than taking the command's.
    #[test]
    fn a_dead_player_has_the_dead_view_height() {
        with_testroom(|bsp, movevars| {
            let mut eng = quiet_player();
            eng.table.edicts[1].v.origin = [-200.0, 0.0, 128.0];
            eng.table.edicts[1].v.health = 0.0;
            // A live player's view takes the punch; a dead one's does not.
            eng.table.edicts[1].v.punchangle = [4.0, 0.0, 0.0];
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            // SV_ParseMove sets the view angles from the command before it runs; the dead player
            // keeps those, without the punch or a roll.
            let mut img = cmd_image(20, 0);
            img[4..8].copy_from_slice(&30.0f32.to_le_bytes());
            img[8..12].copy_from_slice(&90.0f32.to_le_bytes());
            let parsed = parsed_move(&[img], 1, 0);
            run(&mut state, &mut stuck, 0, 100, &parsed, &ctx, &mut eng);
            let v = &eng.table.edicts[1].v;
            assert_eq!(v.view_ofs[2], -8.0);
            assert_eq!(v.v_angle, [30.0, 90.0, 0.0]);
            // SV_FinishPMove: the model shows a third of the pitch.
            assert_eq!(v.angles, [-10.0, 90.0, 0.0]);
        });
    }

    /// A noclip player walks through the wall that stops a walking player at x -48.
    #[test]
    fn a_noclip_player_passes_through_a_wall() {
        with_testroom(|bsp, movevars| {
            let mut eng = quiet_player();
            eng.table.edicts[1].v.origin = [-200.0, 0.0, 128.0];
            eng.table.edicts[1].v.movetype = crate::edict::MOVETYPE_NOCLIP;
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            for i in 0..40u32 {
                let parsed = parsed_move(&[forward_cmd(20, 400.0)], 1, 0);
                run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
            }
            // PM_NoClip: the command, cut to maxspeed 320, moves the origin 0.02 s of it a
            // command (VectorMA, rounded once when the origin is stored), and the velocity is
            // cleared.
            let mut x = -200.0f32;
            for _ in 0..40 {
                x = (f64::from(x) + f64::from(0.02f32) * 320.0) as f32;
            }
            let v = &eng.table.edicts[1].v;
            assert_eq!(v.origin, [x, 0.0, 128.0]);
            assert_eq!(v.velocity, [0.0; 3]);
        });
    }

    /// A player on a train (FL_ONTRAIN) has its moves zeroed and skips the ladder: on the
    /// laddertest ladder it stays put and walks, while the same player off the train takes
    /// the ladder (PM_LadderMove sets MOVETYPE_FLY, which SV_FinishPMove writes back).
    #[test]
    fn a_player_on_a_train_does_not_move_or_climb() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/maps/laddertest.bsp"
        );
        let bsp = Bsp::parse(&std::fs::read(path).expect("laddertest.bsp")).expect("parses");
        with_testroom(|_, movevars| {
            let run = |flags: u32| {
                let mut eng = quiet_player();
                // Model 2 is the func_ladder, brush submodel 1 (x -64 to 64, y 240 to 256).
                eng.models.push(ModelRef::Brush(1));
                let v = &mut eng.table.edicts[2].v;
                v.modelindex = 2;
                // CONTENTS_LADDER; a SOLID_NOT edict with skin -16 is a moveent (pm_links.rs).
                v.skin = -16;
                place_solid(
                    &mut eng,
                    &bsp,
                    2,
                    SOLID_NOT,
                    [0.0; 3],
                    [-64.0, 240.0, 0.0],
                    [64.0, 256.0, 160.0],
                );
                // On the ledge below the ladder (y 160 to 240, top z 128), the hull 6 units
                // into the ladder, facing it (yaw 90).
                let p = &mut eng.table.edicts[1].v;
                p.origin = [0.0, 230.0, 164.0];
                p.movetype = crate::edict::MOVETYPE_WALK;
                p.flags |= FL_ONGROUND | flags;
                let ctx = MoveCtx {
                    movevars,
                    bsp: &bsp,
                    time: 10.0,
                    realtime: 10.0,
                    host_frametime: 0.1,
                    lag: None,
                };
                let mut state = MoveState::default();
                let mut stuck = StuckState::default();
                let mut img = forward_cmd(20, 400.0);
                img[8..12].copy_from_slice(&90.0f32.to_le_bytes());
                for i in 0..3u32 {
                    let parsed = parsed_move(&[img], 1, 0);
                    run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
                }
                let v = &eng.table.edicts[1].v;
                (v.origin, v.velocity, v.movetype)
            };
            let (origin, velocity, movetype) = run(gs_pm::FL_ONTRAIN as u32);
            assert_eq!(origin, [0.0, 230.0, 164.0]);
            assert_eq!(velocity, [0.0; 3]);
            assert_eq!(movetype, crate::edict::MOVETYPE_WALK);
            let (_, _, movetype) = run(0);
            assert_eq!(
                movetype,
                crate::edict::MOVETYPE_FLY,
                "off the train it takes the ladder"
            );
        });
    }

    /// A separately precached BSP stays a brush moveent with model 0. PM_Ladder must not treat
    /// that slot as the world's null model: the player reaches the external ladder and enters
    /// MOVETYPE_FLY as `PM_LadderMove` does.
    #[test]
    fn a_player_climbs_a_ladder_from_a_separate_bsp() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/maps/laddertest.bsp"
        );
        let external = std::sync::Arc::new(
            Bsp::parse(&std::fs::read(path).expect("laddertest.bsp")).expect("parses"),
        );
        with_testroom(|bsp, movevars| {
            let point = (-1024..=1024)
                .step_by(32)
                .flat_map(|x| {
                    (-1024..=1024).step_by(32).flat_map(move |y| {
                        (-256..=512)
                            .step_by(32)
                            .map(move |z| [x as f32, y as f32, z as f32])
                    })
                })
                .find(|&point| {
                    external
                        .hull(0, 1)
                        .expect("external standing hull")
                        .point_contents(point)
                        != gs_bsp::CONTENTS_EMPTY
                        && bsp
                            .hull(0, 1)
                            .expect("testroom standing hull")
                            .point_contents(point)
                            == gs_bsp::CONTENTS_EMPTY
                })
                .expect("a separate map has collision outside the testroom");
            let mut eng = quiet_player();
            eng.models
                .push(ModelRef::ExternalBrush(std::sync::Arc::clone(&external)));
            let v = &mut eng.table.edicts[2].v;
            v.modelindex = 2;
            v.model = "models/external-ladder.bsp".to_string();
            v.skin = -16; // CONTENTS_LADDER; SOLID_NOT makes this a moveent.
            place_solid(
                &mut eng,
                bsp,
                2,
                SOLID_NOT,
                [0.0; 3],
                external.models[0].mins,
                external.models[0].maxs,
            );
            let p = &mut eng.table.edicts[1].v;
            p.origin = point;
            p.movetype = crate::edict::MOVETYPE_WALK;
            p.flags |= FL_ONGROUND;
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let mut state = MoveState::default();
            let mut stuck = StuckState::default();
            let mut img = forward_cmd(20, 400.0);
            img[8..12].copy_from_slice(&90.0f32.to_le_bytes());
            for i in 0..3u32 {
                let parsed = parsed_move(&[img], 1, 0);
                run(&mut state, &mut stuck, 0, 100 + i, &parsed, &ctx, &mut eng);
            }
            assert_eq!(eng.table.edicts[1].v.movetype, crate::edict::MOVETYPE_FLY);
        });
    }

    /// Runs `n` commands of 20 msec for player 1, standing on the testroom floor (TESTBLU,
    /// top at z 0) at x -220, y 128, facing +x, with a materials file that makes TESTBLU
    /// metal. Returns each PM_SV_PlaySound with the index of the command that played it.
    fn walk_on_metal(forward: f32, buttons: u16, n: u32) -> Vec<(u32, usize, PmSound)> {
        with_testroom(|bsp, movevars| {
            let mut eng = quiet_player();
            eng.pm.statics.textures = TextureTypes::parse(b"// test\nM TESTBLU\n");
            let v = &mut eng.table.edicts[1].v;
            v.origin = [-220.0, 128.0, 36.0];
            v.movetype = crate::edict::MOVETYPE_WALK;
            v.flags |= FL_ONGROUND;
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let mut clock = CmdClock {
                svtimebase: 10.0,
                ..CmdClock::default()
            };
            let mut heard = Vec::new();
            for i in 0..n {
                let cmd = UserCmd {
                    msec: 20,
                    forwardmove: forward,
                    buttons,
                    ..UserCmd::default()
                };
                run_half(
                    cmd,
                    100 + i,
                    &mut clock,
                    &mut StuckState::default(),
                    &ctx,
                    &mut eng,
                    1,
                );
                heard.extend(eng.pm.sounds.drain(..).map(|(ent, s)| (i, ent, s)));
            }
            assert!(
                eng.table.edicts[1].v.origin[0] < 200.0,
                "the walk stays clear of the east wall"
            );
            heard
        })
    }

    /// PM_UpdateStepSound, and PM_PlayStepSound: a player running on a metal texture plays the
    /// metal samples on CHAN_BODY at volume 0.5, one foot then the other (left first: iStepLeft
    /// flips to 1, samples 2 and 4), a step every 300 msec, which is 15 commands of 20 msec.
    #[test]
    fn a_runner_on_metal_plays_alternating_metal_steps_every_300_msec() {
        let heard = walk_on_metal(400.0, 0, 70);
        assert!(heard.len() >= 3, "steps heard: {heard:?}");
        let left = ["player/pl_metal2.wav", "player/pl_metal4.wav"];
        let right = ["player/pl_metal1.wav", "player/pl_metal3.wav"];
        for (k, (_, ent, s)) in heard.iter().enumerate() {
            assert_eq!(*ent, 1, "the walker's own edict is the source");
            let foot = if k % 2 == 0 { &left } else { &right };
            assert!(foot.contains(&s.sample), "step {k}: {}", s.sample);
            assert_eq!(
                (s.channel, s.volume, s.attenuation, s.flags, s.pitch),
                (
                    gs_pm::CHAN_BODY,
                    0.5,
                    gs_pm::ATTN_NORM,
                    0,
                    gs_pm::PITCH_NORM
                )
            );
        }
        for w in heard.windows(2) {
            assert_eq!(w[1].0 - w[0].0, 15, "steps at commands {heard:?}");
        }
    }

    /// PM_UpdateStepSound: at a speed of 150 or less no step plays, only the 400 msec wait is set.
    /// A slow walk (forward 140) and a ducked run (the speed cut to a third of 320 by PM_Duck) are
    /// silent.
    #[test]
    fn a_slow_walk_and_a_ducked_run_play_no_steps() {
        assert_eq!(walk_on_metal(140.0, 0, 70), Vec::new());
        assert_eq!(walk_on_metal(400.0, gs_pm::IN_DUCK as u16, 70), Vec::new());
    }

    /// SV_CheckMovingGround: a base velocity a trigger_push set with FL_BASEVELOCITY is kept for
    /// the frame that set it and the flag cleared; the next frame spends it on the velocity once,
    /// with half a frame more, and clears it. It does not accumulate.
    #[test]
    fn a_pushed_base_velocity_is_spent_once_and_cleared() {
        let mut table = player_table();
        let v = &mut table.edicts[1].v;
        v.velocity = [10.0, 0.0, 0.0];
        v.basevelocity = [0.0, 0.0, 100.0];
        v.flags |= FL_BASEVELOCITY;
        check_moving_ground(&mut table, 1, 0.02);
        let v = &table.edicts[1].v;
        assert_eq!(v.flags & FL_BASEVELOCITY, 0, "the flag lasts one frame");
        assert_eq!(
            v.basevelocity,
            [0.0, 0.0, 100.0],
            "kept the frame it was set"
        );
        assert_eq!(v.velocity, [10.0, 0.0, 0.0]);

        check_moving_ground(&mut table, 1, 0.02);
        let v = &table.edicts[1].v;
        let scale = 0.02f32 * 0.5 + 1.0;
        assert_eq!(v.basevelocity, [0.0; 3], "cleared the next frame");
        assert_eq!(v.velocity, [10.0, 0.0, scale * 100.0]);

        check_moving_ground(&mut table, 1, 0.02);
        let v = &table.edicts[1].v;
        assert_eq!(v.velocity, [10.0, 0.0, scale * 100.0], "spent only once");
    }

    /// SV_CheckMovingGround: a player standing on a conveyor (FL_CONVEYOR) takes its speed along
    /// its movedir as base velocity before the move, the client is sent it as clbasevelocity, and
    /// the move carries the player. Off the conveyor the base velocity is spent once and cleared,
    /// and clbasevelocity is cleared at the start of the command.
    #[test]
    fn a_player_on_a_conveyor_gets_its_base_velocity() {
        with_testroom(|bsp, movevars| {
            let mut eng = quiet_player();
            // A conveyor box under the player: x -264 to -136, y 64 to 192, top at z 16.
            place_solid(
                &mut eng,
                bsp,
                2,
                SOLID_BBOX,
                [-200.0, 128.0, 8.0],
                [-64.0, -64.0, -8.0],
                [64.0, 64.0, 8.0],
            );
            let belt = &mut eng.table.edicts[2].v;
            belt.flags |= FL_CONVEYOR;
            belt.speed = 100.0;
            belt.movedir = [1.0, 0.0, 0.0];
            let v = &mut eng.table.edicts[1].v;
            v.origin = [-200.0, 128.0, 52.0];
            v.movetype = crate::edict::MOVETYPE_WALK;
            v.flags |= FL_ONGROUND;
            v.groundentity = Some(2);
            let ctx = MoveCtx {
                movevars,
                bsp,
                time: 10.0,
                realtime: 10.0,
                host_frametime: 0.1,
                lag: None,
            };
            let mut clock = CmdClock {
                svtimebase: 10.0,
                ..CmdClock::default()
            };
            let mut run = |eng: &mut Quiet, i: u32| {
                let cmd = UserCmd {
                    msec: 20,
                    ..UserCmd::default()
                };
                run_half(
                    cmd,
                    100 + i,
                    &mut clock,
                    &mut StuckState::default(),
                    &ctx,
                    eng,
                    1,
                );
            };
            for i in 0..5 {
                run(&mut eng, i);
                let v = &eng.table.edicts[1].v;
                assert_eq!(v.groundentity, Some(2), "command {i} ends on the belt");
                assert_eq!(v.basevelocity, [100.0, 0.0, 0.0]);
                assert_eq!(v.clbasevelocity, [100.0, 0.0, 0.0]);
            }
            let x = eng.table.edicts[1].v.origin[0];
            assert!(
                x > -200.0 + 5.0 * 1.9,
                "the belt carried the player to x {x}"
            );

            // The belt stops being a conveyor: the next command spends the base velocity
            // once and clears it, and the client is sent none.
            eng.table.edicts[2].v.flags &= !FL_CONVEYOR;
            run(&mut eng, 5);
            let v = &eng.table.edicts[1].v;
            assert_eq!(v.basevelocity, [0.0; 3]);
            assert_eq!(v.clbasevelocity, [0.0; 3]);
        });
    }
}
