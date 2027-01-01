//! Lag compensation: before a client's usercmds run, the other players are moved back to where that
//! client saw them, and put back after. SV_SetupMove and SV_RestoreMove with their helpers (the
//! original engine).

use gs_bsp::x87::F80;
use gs_bsp::Bsp;
use gs_hooks::surface::{CvarRef, EntVars, EntityState};

use crate::cvars::Cvars;
use crate::edict::EdictTable;
use crate::studio_trace::View;
use crate::world::link_edict;

/// MAX_CLIENTS.
pub const MAX_CLIENTS: usize = 32;

/// A set of player slots, one bit for each of the `MAX_CLIENTS` slots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slots(u32);

impl Slots {
    pub fn has(self, slot: usize) -> bool {
        slot < MAX_CLIENTS && self.0 & (1 << slot) != 0
    }

    pub fn set(&mut self, slot: usize, on: bool) {
        debug_assert!(slot < MAX_CLIENTS);
        self.0 = self.0 & !(1 << slot) | u32::from(on) << slot;
    }

    /// The slots that are in both sets.
    pub fn both(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

impl FromIterator<bool> for Slots {
    /// The slots whose item is true. Items after the last slot do not count.
    fn from_iter<I: IntoIterator<Item = bool>>(slots: I) -> Self {
        let bits = slots.into_iter().take(MAX_CLIENTS).enumerate();
        Self(bits.fold(0, |set, (slot, on)| set | u32::from(on) << slot))
    }
}
/// SV_UPDATE_BACKUP, the MULTIPLAYER_BACKUP.
pub const SV_UPDATE_BACKUP: usize = 64;
/// DEAD_NO.
const DEAD_NO: i32 = 0;
/// DEAD_DYING.
const DEAD_DYING: i32 = 1;
/// EF_NOINTERP.
const EF_NOINTERP: i32 = 32;

/// The three lag compensation cvars and sv_unlagsamples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LagCvars {
    pub unlag: f32,
    pub maxunlag: f32,
    pub unlagpush: f32,
    pub unlagsamples: f32,
}

impl Default for LagCvars {
    /// The registered defaults: sv_unlag 1, sv_maxunlag 0.5, sv_unlagpush 0, sv_unlagsamples 1.
    fn default() -> Self {
        Self {
            unlag: 1.0,
            maxunlag: 0.5,
            unlagpush: 0.0,
            unlagsamples: 1.0,
        }
    }
}

impl LagCvars {
    /// The four cvars read from the engine's list.
    pub fn read(cvars: &Cvars) -> Self {
        Self {
            unlag: cvars.float(CvarRef::Name("sv_unlag")),
            maxunlag: cvars.float(CvarRef::Name("sv_maxunlag")),
            unlagpush: cvars.float(CvarRef::Name("sv_unlagpush")),
            unlagsamples: cvars.float(CvarRef::Name("sv_unlagsamples")),
        }
    }
}

/// client_frame_t's timing and entities for one sent frame.
#[derive(Clone, Copy, Debug)]
pub struct SentFrame<'a> {
    /// `senttime`, the clock the datagram was built at; 0 for a frame never sent.
    pub senttime: f64,
    /// `ping_time`, -1 until the client's ack gives one.
    pub ping_time: f32,
    /// `entities`, the packet entities the frame carried, sorted by entity number.
    pub entities: &'a [EntityState],
}

/// The client's sent frames. `seq` is a netchan sequence: client_frame_t is
/// frames[SV_UPDATE_MASK & seq], so a sequence `SV_UPDATE_BACKUP` back is the same slot.
pub trait SentFrames {
    fn frame(&self, seq: u32) -> SentFrame<'_>;

    /// SV_UPDATE_BACKUP: how many frames are kept, 8 with one slot.
    fn backup(&self) -> usize {
        SV_UPDATE_BACKUP
    }

    /// The frame's `ping_time` alone, so the latency does not touch the frame's entities.
    fn ping_time(&self, seq: u32) -> f32 {
        self.frame(seq).ping_time
    }
}

/// sv_adjusted_positions_t, one per player slot: where the other players were before the rewind
/// (`oldorg`, `oldabsmin`, `oldabsmax`) and where the rewind put them. `sv_drawn_hitboxes` rewinds
/// the box (`mins`, `maxs`) too: that of a player who crouched or stood up in between.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AdjustedPosition {
    pub active: bool,
    pub needrelink: bool,
    pub deadflag: i32,
    pub temp_org_setflag: bool,
    pub oldorg: [f32; 3],
    pub oldabsmin: [f32; 3],
    pub oldabsmax: [f32; 3],
    pub neworg: [f32; 3],
    pub initial_correction_org: [f32; 3],
    pub temp_org: [f32; 3],
    pub oldbox: [[f32; 3]; 2],
    pub newbox: [[f32; 3]; 2],
}

/// The time on a client's screen, for `sv_drawn_hitboxes`. `LagInput::latency` stays the same until
/// the client has the next update, so the original moves the targets in steps. This goes on with the
/// client's commands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ScreenClock {
    /// The newest update that the client has had.
    acked: u32,
    /// On the clock of `LagInput::realtime`. 0 before the first update.
    time: f64,
    /// The seconds of commands since that update.
    since: f64,
    /// How much longer than its commands the client's time is, less 1: a command has whole
    /// milliseconds, rounded down.
    longer: f64,
    /// The latency of the last command, and the most that those of this packet can have.
    latency: f32,
    most: f32,
}

/// The pings of the original can differ by this much before it stops moving the targets back. So
/// one packet makes the latency at most this much longer: a client can hold its commands back.
const MAX_RISE: f32 = 0.2;

impl ScreenClock {
    /// A packet with `seconds` of new commands came. When it is the first after an update, the
    /// client drew that update during these commands.
    pub fn packet(&mut self, cl: &LagInput<'_>, seconds: f64) {
        self.most = self.latency + MAX_RISE;
        let sent = cl.frames.frame(cl.acked).senttime;
        if self.newest(cl) == self.acked || sent == 0.0 {
            return;
        }
        self.acked = cl.acked;
        let since = std::mem::take(&mut self.since);
        // With more than one update in these commands, this one came with the last of them.
        let drawn = seconds.min(cl.next_messageinterval) / 2.0;
        let mut off = sent + drawn - seconds * (1.0 + self.longer) - self.time;
        if self.time != 0.0 {
            // A client could hold its acks back to get a long rewind for one shot.
            off = off.max(-0.1);
        }
        if off.abs() >= 0.1 || seconds == 0.0 {
            self.time += off;
            return;
        }
        // One update can be late, so the clock takes a part of the difference.
        self.time += off / 4.0;
        self.longer = (self.longer + off / since.max(0.001) / 64.0).clamp(0.0, 1.0);
    }

    /// The newest update that the client has had. Only a changed client acks an older one, or one
    /// that was never sent.
    pub fn newest(&self, cl: &LagInput<'_>) -> u32 {
        let older = (self.acked.wrapping_sub(cl.acked) as i32) > 0;
        let never_sent = (cl.outgoing_sequence.wrapping_sub(cl.acked) as i32) <= 0;
        if self.time != 0.0 && older || never_sent {
            return self.acked;
        }
        cl.acked
    }

    /// A command of `seconds` runs. Returns the latency to its screen.
    pub fn command(&mut self, cl: &LagInput<'_>, seconds: f64) -> f32 {
        if self.time == 0.0 {
            return cl.latency;
        }
        self.since += seconds;
        self.time = (self.time + seconds * (1.0 + self.longer)).min(cl.realtime);
        if cl.frames.frame(cl.acked).senttime == 0.0 {
            // That update is no longer known.
            return cl.latency;
        }
        self.latency = ((cl.realtime - self.time) as f32).min(self.most);
        self.latency
    }
}

/// What the lag compensation reads of the shooting client (client_t), and of the server.
#[derive(Clone, Copy)]
pub struct LagInput<'a> {
    /// The client's slot: its player edict is slot + 1.
    pub slot: usize,
    /// `cl->lw` (cl_lw) and `cl->lc` (cl_lc), from the userinfo.
    pub lw: bool,
    pub lc: bool,
    /// `cl->active`. run_move reads moves only from a spawned client, so this is true there.
    pub active: bool,
    /// `cl->latency`, set by compute_latency.
    pub latency: f32,
    /// `cl->next_messageinterval`, in seconds.
    pub next_messageinterval: f64,
    /// `cl->lastcmd.lerp_msec`.
    pub lerp_msec: i16,
    /// `cl->netchan.outgoing_sequence`.
    pub outgoing_sequence: u32,
    /// `cl->active` of every slot, the others' flags read by the rewind.
    pub slots_active: Slots,
    /// The client's sent frames.
    pub frames: &'a dyn SentFrames,
    pub cvars: LagCvars,
    /// `realtime`: the clock the frames' `senttime` is stamped with (signon.rs `sh.realtime`).
    pub realtime: f64,
    /// The server time that goes with `realtime`.
    pub time: f64,
    /// `cl->netchan.incoming_acknowledged`: the newest frame the client has.
    pub acked: u32,
}

/// The lag compensation state of one usercmd: `truepositions` and `nofind`.
pub struct Unlag {
    positions: [AdjustedPosition; MAX_CLIENTS],
    nofind: bool,
}

impl Default for Unlag {
    /// Before SV_SetupMove, `nofind` is set: a restore with no setup does nothing.
    fn default() -> Self {
        Self {
            positions: [AdjustedPosition::default(); MAX_CLIENTS],
            nofind: true,
        }
    }
}

/// The client's latency: SV_CalcClientTime, over the last frames' pings.
pub fn compute_latency(frames: &dyn SentFrames, acked: u32, unlagsamples: f32) -> f32 {
    calc_client_time(frames, acked, unlagsamples)
}

/// The mean ping of the last `sv_unlagsamples` acked frames with a ping, and 0 while the
/// pings of the latest four scatter by more than 0.2 s.
fn calc_client_time(frames: &dyn SentFrames, acked: u32, unlagsamples: f32) -> f32 {
    let mut backtrack = unlagsamples as i32;
    // The C conversion makes the smallest int of a value that does not fit.
    if backtrack < 1 || backtrack == i32::MAX {
        backtrack = 1;
    }
    let maxsamples = frames.backup().min(16) as i32;
    if backtrack >= maxsamples {
        backtrack = maxsamples;
    }
    if backtrack <= 0 {
        return 0.0;
    }

    let mut ping = 0.0f64;
    let mut count = 0;
    for i in 0..backtrack as u32 {
        let ping_time = frames.ping_time(acked.wrapping_sub(i));
        if ping_time <= 0.0 {
            continue;
        }
        count += 1;
        ping += f64::from(ping_time);
    }
    if count == 0 {
        return 0.0;
    }
    let ping = (ping / f64::from(count)) as f32;

    let mut minping = 9999.0f32;
    let mut maxping = -9999.0f32;
    for i in 0..frames.backup().min(4) as u32 {
        let ping_time = frames.ping_time(acked.wrapping_sub(i));
        if ping_time <= 0.0 {
            continue;
        }
        if ping_time < minping {
            minping = ping_time;
        }
        if ping_time > maxping {
            maxping = ping_time;
        }
    }

    if maxping < minping || f64::from(maxping) - f64::from(minping) <= 0.2 {
        return ping;
    }
    0.0
}

/// A distance of more than 128 units on any axis is a teleport. The difference is compared
/// before it is rounded to a float.
pub fn unlag_check_teleport(v1: &[f32; 3], v2: &[f32; 3]) -> bool {
    (0..3).any(|i| (f64::from(v1[i]) - f64::from(v2[i])).abs() > 128.0)
}

/// The packet entity with this number. The list is sorted by number, so a binary search
/// finds the entity SV_FindEntInPack's linear scan would.
pub fn find_ent_in_pack(index: i32, pack: &[EntityState]) -> Option<&EntityState> {
    pack.binary_search_by_key(&index, |e| e.number)
        .ok()
        .map(|i| &pack[i])
}

/// The game module's AllowLagCompensation is 1 (reference game), so it is not asked here.
fn is_lag_compensation_active(cl: &LagInput<'_>, maxclients: usize) -> bool {
    if cl.cvars.unlag == 0.0 || maxclients <= 1 {
        return false;
    }
    cl.lw && cl.lc && cl.active
}

/// The time the other players are rewound to: the client's latency (at most 1.5 s, and at
/// most sv_maxunlag) plus its interpolation delay, plus sv_unlagpush, never past realtime.
/// The sum is rounded once, to the double SV_SetupMove keeps. A float would lose whole frames
/// once the server has been up for a day.
pub fn unlag_target_time(cl: &LagInput<'_>, cvars: &mut Cvars) -> f64 {
    unlag_times(cl, cvars).0
}

/// The time of `unlag_target_time`, and the latency in it.
fn unlag_times(cl: &LagInput<'_>, cvars: &mut Cvars) -> (f64, f32) {
    let mut latency = cl.latency;
    if latency > 1.5 {
        latency = 1.5;
    }

    if cl.cvars.maxunlag != 0.0 {
        // SV_GetUnlagTargetTime sets a negative sv_maxunlag to 0 through Cvar_SetValue, so the
        // engine's cvar reads 0 from then on.
        let maxunlag = if cl.cvars.maxunlag < 0.0 {
            let _ = cvars.set_float(CvarRef::Name("sv_maxunlag"), 0.0);
            0.0
        } else {
            cl.cvars.maxunlag
        };
        if latency >= maxunlag {
            latency = maxunlag;
        }
    }

    // lastcmd.lerp_msec / 1000, at most 0.1 s, and at least the client's update interval.
    let mut cl_interptime = F80::from(i32::from(cl.lerp_msec)) / 1000.0;
    if cl_interptime > 0.1 {
        cl_interptime = F80::from(0.1f32);
    }
    if cl_interptime < cl.next_messageinterval {
        cl_interptime = F80::from(cl.next_messageinterval as f32);
    }

    let targettime = F80::from(cl.realtime) - latency - cl_interptime + cl.cvars.unlagpush;
    if targettime > cl.realtime {
        return (cl.realtime, latency);
    }
    (targettime.to_f64(), latency)
}

/// VectorMA(a, frac, b - a)
pub(crate) fn between(a: [f32; 3], b: [f32; 3], frac: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + frac * (b[i] - a[i]))
}

/// Where `targettime` lies between the two frames: 0 at the older, 1 at the newer.
pub fn calc_unlag_fraction(older: &SentFrame<'_>, newer: &SentFrame<'_>, targettime: f64) -> f32 {
    let time_diff = (newer.senttime - older.senttime) as f32;
    if time_diff == 0.0 {
        return 0.0;
    }
    let frac = ((targettime - older.senttime) / f64::from(time_diff)) as f32;
    if frac > 1.0 {
        return 1.0;
    }
    if frac < 0.0 {
        return 0.0;
    }
    frac
}

/// The newest entities that the client had. With a latency over the limit, these are the ones it
/// would have had at the limit, as its targets are only moved back that far. The same when it has
/// acked nothing for a while.
fn latest_entities<'a>(cl: &LagInput<'a>, latency: f32) -> &'a [EntityState] {
    let seen = cl.realtime - f64::from(latency);
    let acked = cl.frames.frame(cl.acked);
    if latency == cl.latency && seen - acked.senttime < 0.2 {
        return acked.entities;
    }
    (1..=cl.frames.backup() as u32)
        .map(|i| cl.frames.frame(cl.outgoing_sequence.wrapping_sub(i)))
        .find(|frame| frame.senttime <= seen)
        .map_or(&[], |frame| frame.entities)
}

fn set_box(v: &mut EntVars, [mins, maxs]: [[f32; 3]; 2]) {
    v.mins = mins;
    v.maxs = maxs;
    v.size = std::array::from_fn(|i| maxs[i] - mins[i]);
}

impl Unlag {
    /// Remembers where the other active players are now.
    fn save_true_positions(&mut self, cl: &LagInput<'_>, edicts: &EdictTable, maxclients: usize) {
        for i in 0..maxclients {
            if i == cl.slot || !cl.slots_active.has(i) {
                continue;
            }
            let v = &edicts.edicts[i + 1].v;
            let pos = &mut self.positions[i];
            pos.oldorg = v.origin;
            pos.oldabsmin = v.absmin;
            pos.oldabsmax = v.absmax;
            pos.oldbox = [v.mins, v.maxs];
            pos.active = true;
        }
    }

    /// Marks the players of one frame that must not be interpolated: dead or dying, flagged
    /// EF_NOINTERP, or teleported since the frame after it.
    fn flag_non_interpolated_players(&mut self, frame: &SentFrame<'_>, maxclients: usize) {
        // The list is sorted by number, so the players come first.
        for state in frame.entities {
            if state.number <= 0 {
                continue;
            }
            if state.number as usize > maxclients {
                break;
            }
            let pos = &mut self.positions[state.number as usize - 1];
            if pos.deadflag != DEAD_NO {
                continue;
            }
            if state.health <= 0 || state.effects & EF_NOINTERP != 0 {
                pos.deadflag = DEAD_DYING;
            }
            if !pos.temp_org_setflag {
                pos.temp_org_setflag = true;
            } else if unlag_check_teleport(&state.origin, &pos.temp_org) {
                pos.deadflag = DEAD_DYING;
            }
            pos.temp_org = state.origin;
        }
    }

    /// Walks the sent frames back from the newest until one is not newer than `targettime`.
    /// That frame is the older, and the one sent after it the newer (None when the older is
    /// the newest). None when no frame is usable.
    fn find_unlag_frames<'a>(
        &mut self,
        cl: &LagInput<'a>,
        targettime: f64,
        maxclients: usize,
    ) -> Option<(SentFrame<'a>, Option<SentFrame<'a>>)> {
        let mut prev: Option<SentFrame<'a>> = None;
        for i in 0..SV_UPDATE_BACKUP {
            let frame = cl
                .frames
                .frame(cl.outgoing_sequence.wrapping_sub(i as u32 + 1));
            self.flag_non_interpolated_players(&frame, maxclients);
            if targettime > frame.senttime {
                // The packets are too old to predict from.
                if targettime - frame.senttime > 1.0 {
                    return None;
                }
                return Some((frame, prev));
            }
            prev = Some(frame);
        }
        None
    }

    /// Moves the other players to their interpolated positions between the two frames, and
    /// relinks each one that moved. A player in `latest` gets the box it has there, which goes
    /// with the pose that the client draws. Returns the players it has placed.
    #[allow(clippy::too_many_arguments)]
    fn apply_adjusted_positions(
        &mut self,
        cl: &LagInput<'_>,
        older: &SentFrame<'_>,
        newer: &SentFrame<'_>,
        frac: f32,
        latest: &[EntityState],
        edicts: &mut EdictTable,
        bsp: &Bsp,
    ) -> Slots {
        let mut placed = Slots::default();
        let maxclients = edicts.max_clients.min(MAX_CLIENTS);
        for state in older.entities {
            if state.number <= 0 {
                continue;
            }
            if state.number as usize > maxclients {
                break;
            }
            let slot = state.number as usize - 1;
            if slot == cl.slot || !cl.slots_active.has(slot) {
                continue;
            }
            if self.positions[slot].deadflag != DEAD_NO || !self.positions[slot].active {
                continue;
            }

            let origin = match find_ent_in_pack(state.number, newer.entities) {
                Some(next) => between(state.origin, next.origin, frac),
                None => state.origin,
            };

            let pos = &mut self.positions[slot];
            pos.neworg = origin;
            pos.initial_correction_org = origin;
            pos.newbox = find_ent_in_pack(state.number, latest)
                .map(|seen| [seen.mins, seen.maxs])
                .filter(|[mins, maxs]| mins != maxs)
                .unwrap_or(pos.oldbox);

            let num = state.number as usize;
            if origin != pos.oldorg || pos.newbox != pos.oldbox {
                let v = &mut edicts.edicts[num].v;
                v.origin = origin;
                if pos.newbox != pos.oldbox {
                    set_box(v, pos.newbox);
                    edicts.rewound_boxes.set(slot, true);
                }
                link_edict(num, edicts, bsp);
                self.positions[slot].needrelink = true;
            }
            placed.set(slot, true);
        }
        placed
    }

    /// Rewinds the other players to where the client saw them when it issued its usercmd. Called
    /// before the command runs.
    pub fn setup_move(
        &mut self,
        cl: &LagInput<'_>,
        edicts: &mut EdictTable,
        cvars: &mut Cvars,
        bsp: &Bsp,
    ) {
        let maxclients = edicts.max_clients.min(MAX_CLIENTS);
        self.positions = [AdjustedPosition::default(); MAX_CLIENTS];
        self.nofind = true;
        edicts.rewound_boxes = Slots::default();

        if !is_lag_compensation_active(cl, maxclients) {
            return;
        }
        self.nofind = false;

        self.save_true_positions(cl, edicts, maxclients);

        let (targettime, latency) = unlag_times(cl, cvars);
        let Some((older, newer)) = self.find_unlag_frames(cl, targettime, maxclients) else {
            self.positions = [AdjustedPosition::default(); MAX_CLIENTS];
            self.nofind = true;
            return;
        };

        let (newer, frac) = match newer {
            Some(newer) => (newer, calc_unlag_fraction(&older, &newer, targettime)),
            None => (older, 0.0),
        };
        let draws = edicts.studio.draws();
        let latest = if draws {
            latest_entities(cl, latency)
        } else {
            &[]
        };
        let placed = self.apply_adjusted_positions(cl, &older, &newer, frac, latest, edicts, bsp);
        if draws {
            edicts.studio.show(&View {
                viewer: cl.slot,
                time: cl.time - f64::from(latency),
                placed,
                older,
                newer,
                frac,
                latest,
            });
        }
    }

    /// Puts back the players SV_SetupMove moved, where the game module has not moved them since.
    /// Called after the command ends.
    pub fn restore_move(&mut self, cl: &LagInput<'_>, edicts: &mut EdictTable, bsp: &Bsp) {
        edicts.studio.stop_showing();
        if self.nofind {
            self.nofind = false;
            return;
        }

        let maxclients = edicts.max_clients.min(MAX_CLIENTS);
        if !is_lag_compensation_active(cl, maxclients) {
            return;
        }

        let rewound = edicts.rewound_boxes;
        for (i, &pos) in self.positions.iter().enumerate().take(maxclients) {
            if i == cl.slot || !cl.slots_active.has(i) {
                continue;
            }
            let moved = pos.neworg != pos.oldorg;
            let resized = pos.newbox != pos.oldbox;
            if !(moved || resized) || !pos.needrelink {
                continue;
            }
            if !pos.active {
                continue;
            }

            // Skip the players the game module has moved in the meantime, and the boxes it has
            // changed.
            let num = i + 1;
            let v = &mut edicts.edicts[num].v;
            let move_back = moved && pos.initial_correction_org == v.origin;
            let size_back = rewound.has(i) && pos.newbox == [v.mins, v.maxs];
            if move_back {
                v.origin = pos.oldorg;
            }
            if size_back {
                set_box(v, pos.oldbox);
            }
            if move_back || size_back {
                link_edict(num, edicts, bsp);
            }
        }
    }

    /// The saved position of a player this client's command moved, None when it was not moved.
    fn moved_position(
        &self,
        cl: &LagInput<'_>,
        player: usize,
        maxclients: usize,
    ) -> Option<&AdjustedPosition> {
        if !cl.lw || !cl.lc {
            return None;
        }
        if cl.cvars.unlag == 0.0 || maxclients <= 1 || !cl.active {
            return None;
        }
        if player >= maxclients {
            return None;
        }
        let pos = &self.positions[player];
        if !pos.active || !pos.needrelink {
            return None;
        }
        Some(pos)
    }

    /// The origin a player had before the rewind, if the rewind moved it.
    pub fn true_origin(
        &self,
        cl: &LagInput<'_>,
        player: usize,
        maxclients: usize,
    ) -> Option<[f32; 3]> {
        self.moved_position(cl, player, maxclients)
            .map(|pos| pos.oldorg)
    }

    /// The absolute bounds a player had before the rewind, if the rewind moved it.
    pub fn true_min_max(
        &self,
        cl: &LagInput<'_>,
        player: usize,
        maxclients: usize,
    ) -> Option<([f32; 3], [f32; 3])> {
        self.moved_position(cl, player, maxclients)
            .map(|pos| (pos.oldabsmin, pos.oldabsmax))
    }

    /// The `mins` and `maxs` a player had before the rewind, if the rewind changed them.
    pub fn true_box(
        &self,
        cl: &LagInput<'_>,
        player: usize,
        maxclients: usize,
    ) -> Option<[[f32; 3]; 2]> {
        self.moved_position(cl, player, maxclients)
            .filter(|pos| pos.newbox != pos.oldbox)
            .map(|pos| pos.oldbox)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sent-frame ring for the tests: (sequence, senttime, ping_time, packet entities).
    struct Frames(Vec<(u32, f64, f32, Vec<EntityState>)>);

    impl SentFrames for Frames {
        fn frame(&self, seq: u32) -> SentFrame<'_> {
            match self.0.iter().find(|f| f.0 == seq) {
                Some((_, senttime, ping_time, entities)) => SentFrame {
                    senttime: *senttime,
                    ping_time: *ping_time,
                    entities,
                },
                None => SentFrame {
                    senttime: 0.0,
                    ping_time: -1.0,
                    entities: &[],
                },
            }
        }
    }

    /// A player's packet entity at `origin`, with health and no effects.
    fn player(number: i32, origin: [f32; 3]) -> EntityState {
        EntityState {
            number,
            origin,
            health: 100,
            ..EntityState::default()
        }
    }

    /// The map the tests link players in: testroom, the committed map the gs-engine tests read.
    fn testroom() -> Bsp {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/maps/testroom.bsp"
        );
        Bsp::parse(&std::fs::read(path).expect("testroom.bsp")).expect("parses")
    }

    /// Two player slots: the shooter in slot 0 (edict 1) and the target in slot 1 (edict 2),
    /// the target standing at `target` and linked.
    fn table(bsp: &Bsp, target: [f32; 3]) -> EdictTable {
        let mut t = EdictTable::new(2, 4);
        t.clear_world([-1024.0; 3], [1024.0; 3]);
        t.edicts[1].v.origin = [-300.0, 0.0, 0.0];
        t.edicts[2].v.origin = target;
        link_edict(1, &mut t, bsp);
        link_edict(2, &mut t, bsp);
        t
    }

    /// The shooter's input: slot 0 with cl_lw and cl_lc set, 50 ms of latency, the target
    /// frames 100 ms apart at sequences 10 and 11, and realtime 1.0.
    fn shooter<'a>(frames: &'a Frames, slots: &[bool], cvars: LagCvars, lc: bool) -> LagInput<'a> {
        LagInput {
            slot: 0,
            lw: true,
            lc,
            active: true,
            latency: 0.05,
            next_messageinterval: 0.0,
            lerp_msec: 0,
            outgoing_sequence: 12,
            slots_active: slots.iter().copied().collect(),
            frames,
            cvars,
            realtime: 1.0,
            time: 1.0,
            acked: 11,
        }
    }

    /// The target seen at x=0 in the frame sent at 0.90 and at x=100 in the frame sent at 1.00.
    fn two_frames(target_older: f32, target_newer: f32) -> Frames {
        Frames(vec![
            (10, 0.90, 0.05, vec![player(2, [target_older, 0.0, 0.0])]),
            (11, 1.00, 0.05, vec![player(2, [target_newer, 0.0, 0.0])]),
        ])
    }

    /// The clock of the screen goes on with the commands, from the update that the client has. It
    /// follows a late update by a part, a far one at once, and never passes the server's.
    #[test]
    fn the_screen_clock_goes_on_with_the_commands() {
        let frames = Frames(vec![
            (10, 0.90, 0.05, Vec::new()),
            (11, 0.93, 0.05, Vec::new()),
            (12, 5.0, 0.05, Vec::new()),
            (14, 5.03, 0.05, Vec::new()),
        ]);
        let mut clock = ScreenClock::default();
        // `lost` commands run again before the new ones of a packet.
        let mut run = |acked, realtime, lost: u32, commands: u32, seconds: f64| {
            let cl = LagInput {
                acked,
                realtime,
                outgoing_sequence: 15,
                next_messageinterval: 0.03,
                ..shooter(&frames, &[true; 2], LagCvars::default(), true)
            };
            for _ in 0..lost {
                clock.command(&cl, seconds);
            }
            clock.packet(&cl, seconds * f64::from(commands));
            let screens = (0..commands).map(|_| realtime - f64::from(clock.command(&cl, seconds)));
            screens.last().expect("a command")
        };
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-3, "{a} is not {b}");
        near(run(10, 1.0, 0, 1, 0.01), 0.905);
        near(run(10, 1.01, 0, 1, 0.01), 0.915);
        // Two lost commands count, also with the next update in the same packet.
        near(run(11, 1.04, 2, 1, 0.01), 0.9425);
        near(run(12, 5.1, 0, 1, 0.01), 5.005);
        near(run(12, 5.1, 0, 200, 0.01), 5.1);
        // An update that the server does not know leaves the client's latency.
        near(run(13, 5.2, 0, 1, 0.01), 5.15);
        // The commands of a frozen player have no time.
        near(run(14, 5.2, 0, 1, 0.0), 5.03);
    }

    /// A client with 100 pictures and 33 updates a second, 25 ms away each way. Command `i` comes
    /// `late(i)` seconds late and acks the update that came `held(i)` before the newest. Gives for
    /// each command the real age of its picture, the original's latency and that of the clock.
    fn latencies(late: impl Fn(u32) -> f64, held: impl Fn(u32) -> u32) -> Vec<[f32; 3]> {
        let mut frames = Frames(
            (1..=400)
                .map(|s| (s, f64::from(s) * 0.03, -1.0, vec![]))
                .collect(),
        );
        let mut clock = ScreenClock::default();
        let (mut acked, mut arrived) = (0, 0.0f64);
        let mut out = Vec::new();
        for i in 100..1000 {
            let drawn = f64::from(i) * 0.01;
            // Packets come in order.
            arrived = arrived.max(drawn + 0.05 + late(i));
            let newest = ((drawn + 1e-9) / 0.03) as u32 - held(i);
            if newest != acked {
                acked = newest;
                let frame = &mut frames.0[acked as usize - 1];
                frame.2 = (arrived - frame.1) as f32;
            }
            let latency = compute_latency(&frames, acked, 1.0);
            let slots = [true, true];
            let cl = LagInput {
                latency,
                next_messageinterval: 0.03,
                realtime: arrived,
                outgoing_sequence: (arrived / 0.03) as u32 + 1,
                acked,
                ..shooter(&frames, &slots, LagCvars::default(), true)
            };
            clock.packet(&cl, 0.01);
            out.push([(arrived - drawn) as f32, latency, clock.command(&cl, 0.01)]);
        }
        out.split_off(100)
    }

    /// The original gives up the correction for four updates when one packet is late. The clock
    /// of `sv_drawn_hitboxes` does not use the pings.
    #[test]
    fn a_late_packet_does_not_end_the_correction() {
        let spikes = |i: u32| if i.is_multiple_of(50) { 0.25 } else { 0.0 };
        let got = latencies(spikes, |_| 0);
        let without = got.iter().filter(|l| l[1] == 0.0).count();
        let off: Vec<f32> = got.iter().map(|l| (l[2] - l[0]).abs()).collect();
        let worst = off.iter().copied().fold(0.0, f32::max);
        let far = off.iter().filter(|&&o| o > 0.02).count();
        eprintln!("no correction for {without} of 800, clock off for {far}, at most {worst}");
        assert!(without > got.len() / 10);
        // The first command after each of the 16 gaps of 0.25 s, for the 0.05 s over `MAX_RISE`.
        assert!(far <= 16 && worst < 0.06, "{far}, {worst}");
    }

    /// A client that chooses which update it acks is not moved back further than one whose ping is
    /// always as high, and only in steps. `sv_maxunlag` limits all of them.
    #[test]
    fn a_client_cannot_choose_its_rewind() {
        let most = |got: &[[f32; 3]]| got.iter().map(|l| l[2]).fold(0.0, f32::max);
        // The most that the latency of the next command is longer.
        let step = |got: &[[f32; 3]]| {
            let steps = got.windows(2).map(|l| l[1][2] - l[0][2]);
            steps.fold(0.0, f32::max)
        };
        let honest = most(&latencies(|_| 0.0, |_| 0));
        let steady = most(&latencies(|_| 0.0, |_| 15));
        // One old ack for one shot.
        for back in [1, 6, 10, 15] {
            let held = |i: u32| if i.is_multiple_of(50) { back } else { 0 };
            let got = most(&latencies(|_| 0.0, held));
            assert!(got <= honest + 0.01, "{back}: {got}, {honest}");
        }
        for every in [2, 7, 30, 90] {
            let held = |i: u32| if (i / every).is_multiple_of(2) { 15 } else { 0 };
            let got = latencies(|_| 0.0, held);
            assert!(most(&got) <= steady + 0.015, "{every}: {}", most(&got));
            assert!(step(&got) <= 0.101, "{every}: {}", step(&got));
        }
        // No new ack for 0.45 s, then one update further for one shot.
        let held = |i: u32| {
            let newest = |i: u32| i / 3;
            let since = i % 100;
            match since {
                0..45 => newest(i) - newest(i - since),
                45 => newest(i) - newest(i - since) - 1,
                _ => 0,
            }
        };
        let got = latencies(|_| 0.0, held);
        assert!(step(&got) <= 0.101, "{}", step(&got));

        // A client that acks an update that was never sent, and one that is silent for 0.45 s.
        let sent = (1..=64).map(|s| (s, f64::from(s) * 0.03, 0.05, vec![]));
        let frames = Frames(sent.chain([(1000, 0.3, 0.05, vec![])]).collect());
        for (wrong_ack, silent) in [(true, 0.0), (false, 0.45)] {
            let mut clock = ScreenClock::default();
            let mut out = Vec::new();
            for i in 20..140 {
                let gap = if i >= 80 { silent } else { 0.0 };
                let realtime = f64::from(i) * 0.01 + gap;
                let acked = match i {
                    80 if wrong_ack => 1000,
                    80 => 25,
                    _ => ((realtime - 0.05) / 0.03) as u32,
                };
                let cl = LagInput {
                    realtime,
                    acked,
                    outgoing_sequence: (realtime / 0.03) as u32 + 1,
                    next_messageinterval: 0.03,
                    ..shooter(&frames, &[true; 2], LagCvars::default(), true)
                };
                clock.packet(&cl, 0.01);
                out.push([0.0, 0.0, clock.command(&cl, 0.01)]);
                assert!(clock.newest(&cl) < cl.outgoing_sequence);
            }
            assert!(step(&out) <= 0.201, "{silent}: {}", step(&out));
            let end = out.last().expect("a command")[2];
            assert!(end < 0.07, "{wrong_ack}: {end}");
        }

        let frames = two_frames(0.0, 100.0);
        let slots = [true, true];
        let mut cl = shooter(&frames, &slots, LagCvars::default(), true);
        cl.latency = 9.0;
        assert_eq!(unlag_times(&cl, &mut Cvars::new()).1, 0.5);
    }

    /// The target is rewound to the position SV_CalcUnlagFraction gives between the two frames, and
    /// SV_RestoreMove puts it back at its true origin. The original: SV_SetupMove (the
    /// interpolation), SV_CalcUnlagFraction, SV_RestoreMove.
    #[test]
    fn the_target_is_lerped_during_the_move_and_restored_after() {
        let bsp = testroom();
        let true_origin = [500.0, 0.0, 0.0];
        let mut edicts = table(&bsp, true_origin);
        let mut cvars = Cvars::new();
        let frames = two_frames(0.0, 100.0);
        let slots = [true, true];
        let cl = shooter(&frames, &slots, LagCvars::default(), true);

        let mut unlag = Unlag::default();
        unlag.setup_move(&cl, &mut edicts, &mut cvars, &bsp);

        let target = unlag_target_time(&cl, &mut cvars);
        assert!(
            (target - 0.95).abs() < 1e-6,
            "50 ms before realtime 1.0: {target}"
        );
        let older = frames.frame(10);
        let newer = frames.frame(11);
        let frac = calc_unlag_fraction(&older, &newer, target);
        assert!(
            (frac - 0.5).abs() < 1e-3,
            "halfway between 0.90 and 1.00: {frac}"
        );
        let rewound = edicts.edicts[2].v.origin;
        assert!(
            (rewound[0] - 100.0 * frac).abs() < 1e-3 && rewound[1] == 0.0 && rewound[2] == 0.0,
            "the lerped origin: {rewound:?}"
        );
        assert_eq!(
            edicts.edicts[1].v.origin,
            [-300.0, 0.0, 0.0],
            "the shooter does not move"
        );

        unlag.restore_move(&cl, &mut edicts, &bsp);
        assert_eq!(
            edicts.edicts[2].v.origin, true_origin,
            "back at the true origin"
        );
    }

    /// The box goes back with the place, and only with `sv_drawn_hitboxes`. The movement of the
    /// shooter keeps the true one, and a box that the game changes in the command stays.
    #[test]
    fn a_target_that_has_crouched_since_has_its_standing_box() {
        const STAND: [[f32; 3]; 2] = [[-16.0, -16.0, -36.0], [16.0, 16.0, 36.0]];
        const DUCK: [[f32; 3]; 2] = [[-16.0, -16.0, -18.0], [16.0, 16.0, 32.0]];
        const DEAD: [[f32; 3]; 2] = [[-1.0; 3], [1.0; 3]];
        let bsp = testroom();
        let mut cvars = Cvars::new();
        let mut frames = two_frames(0.0, 0.0);
        for frame in &mut frames.0 {
            for state in &mut frame.3 {
                [state.mins, state.maxs] = STAND;
            }
        }
        let slots = [true, true];
        let cl = shooter(&frames, &slots, LagCvars::default(), true);
        // One that crouched on the spot, and one that fell 18 units with it.
        for z in [0.0, -18.0] {
            let origin = [0.0, 0.0, z];
            let mut edicts = table(&bsp, origin);
            set_box(&mut edicts.edicts[2].v, DUCK);
            link_edict(2, &mut edicts, &bsp);
            let look = |t: &EdictTable| {
                let v = &t.edicts[2].v;
                ([v.mins, v.maxs], v.size[2], v.absmin[2], v.absmax[2])
            };
            let before = look(&edicts);
            assert_eq!(before, (DUCK, 50.0, z - 19.0, z + 33.0));
            let mut unlag = Unlag::default();

            unlag.setup_move(&cl, &mut edicts, &mut cvars, &bsp);
            assert_eq!(look(&edicts).0, DUCK, "the original");
            unlag.restore_move(&cl, &mut edicts, &bsp);
            assert_eq!(look(&edicts), before);

            edicts.studio.pose_as_drawn();
            unlag.setup_move(&cl, &mut edicts, &mut cvars, &bsp);
            assert_eq!(look(&edicts), (STAND, 72.0, -37.0, 37.0));
            assert_eq!(unlag.true_box(&cl, 1, 2), Some(DUCK));
            unlag.restore_move(&cl, &mut edicts, &bsp);
            assert_eq!(look(&edicts), before);
            assert_eq!(edicts.edicts[2].v.origin, origin);

            unlag.setup_move(&cl, &mut edicts, &mut cvars, &bsp);
            set_box(&mut edicts.edicts[2].v, DEAD);
            link_edict(2, &mut edicts, &bsp);
            unlag.restore_move(&cl, &mut edicts, &bsp);
            assert_eq!(look(&edicts), (DEAD, 2.0, z - 2.0, z + 2.0));

            // After a long time without a new ack, the box is that of the time on the screen.
            let mut held = LagInput { acked: 10, ..cl };
            assert!(std::ptr::eq(
                latest_entities(&held, held.latency),
                frames.frame(10).entities
            ));
            held.realtime += 0.5;
            assert!(std::ptr::eq(
                latest_entities(&held, held.latency),
                frames.frame(11).entities
            ));

            // A respawn sets the box that the rewind has set too.
            set_box(&mut edicts.edicts[2].v, DUCK);
            link_edict(2, &mut edicts, &bsp);
            unlag.setup_move(&cl, &mut edicts, &mut cvars, &bsp);
            crate::spawn::set_size(&mut edicts, Some(&bsp), 2, STAND[0], STAND[1]).unwrap();
            unlag.restore_move(&cl, &mut edicts, &bsp);
            assert_eq!(look(&edicts).0, STAND);
        }
    }

    /// sv_unlag 0 and cl_lc 0 both leave every player where it is. The original:
    /// SV_IsLagCompensationActive, and SV_GetUnlagTargetTime is not reached when it is false
    /// (SV_SetupMove).
    #[test]
    fn sv_unlag_0_or_cl_lc_0_moves_nothing() {
        let bsp = testroom();
        let true_origin = [500.0, 0.0, 0.0];
        let frames = two_frames(0.0, 100.0);
        let slots = [true, true];

        let off = LagCvars {
            unlag: 0.0,
            ..LagCvars::default()
        };
        let mut edicts = table(&bsp, true_origin);
        let mut cvars = Cvars::new();
        let mut unlag = Unlag::default();
        let cl = shooter(&frames, &slots, off, true);
        unlag.setup_move(&cl, &mut edicts, &mut cvars, &bsp);
        assert_eq!(
            edicts.edicts[2].v.origin, true_origin,
            "sv_unlag 0 moves nothing"
        );

        let mut edicts = table(&bsp, true_origin);
        let mut cvars = Cvars::new();
        let mut unlag = Unlag::default();
        let cl = shooter(&frames, &slots, LagCvars::default(), false);
        unlag.setup_move(&cl, &mut edicts, &mut cvars, &bsp);
        assert_eq!(
            edicts.edicts[2].v.origin, true_origin,
            "cl_lc 0 moves nothing"
        );
        unlag.restore_move(&cl, &mut edicts, &bsp);
        assert_eq!(edicts.edicts[2].v.origin, true_origin);
    }

    /// A player that jumps more than 128 units between two frames is not interpolated: it is marked
    /// DEAD_DYING and stays at its true origin. The original: SV_UnlagCheckTeleport, the flag in
    /// SV_FlagNonInterpolatedPlayers, and the skip in SV_ApplyAdjustedPositions.
    #[test]
    fn a_teleport_is_not_interpolated() {
        let bsp = testroom();
        let true_origin = [500.0, 0.0, 0.0];
        let mut edicts = table(&bsp, true_origin);
        let mut cvars = Cvars::new();
        // 400 units between the frames: a teleport.
        let frames = two_frames(0.0, 400.0);
        let slots = [true, true];
        let cl = shooter(&frames, &slots, LagCvars::default(), true);

        let mut unlag = Unlag::default();
        unlag.setup_move(&cl, &mut edicts, &mut cvars, &bsp);
        assert_eq!(unlag.positions[1].deadflag, DEAD_DYING);
        assert_eq!(
            edicts.edicts[2].v.origin, true_origin,
            "no lerp across a teleport"
        );
        assert!(
            !unlag_check_teleport(&[0.0; 3], &[128.0, 0.0, 0.0]),
            "128 is not more than 128"
        );
        assert!(unlag_check_teleport(&[0.0; 3], &[0.0, 0.0, 128.5]));
        assert!(
            unlag_check_teleport(&[100.0, 0.0, 0.0], &[-28.000_002, 0.0, 0.0]),
            "a float rounds this distance to 128"
        );
    }

    /// The target time uses sv_maxunlag as the cap on the latency: a latency above the cap is cut
    /// to it, and one below it is kept. The original: SV_GetUnlagTargetTime (the latency clamp).
    #[test]
    fn the_sv_maxunlag_clamp_caps_the_target_time() {
        let frames = two_frames(0.0, 100.0);
        let slots = [true, true];
        let capped = LagCvars {
            maxunlag: 0.1,
            ..LagCvars::default()
        };

        let mut cvars = Cvars::new();
        let mut cl = shooter(&frames, &slots, capped, true);
        cl.latency = 1.0;
        assert!(
            (unlag_target_time(&cl, &mut cvars) - 0.9).abs() < 1e-6,
            "1.0 s latency is cut to 0.1 s"
        );

        cl.latency = 0.05;
        assert!(
            (unlag_target_time(&cl, &mut cvars) - 0.95).abs() < 1e-6,
            "0.05 s is under the cap"
        );

        let uncapped = LagCvars {
            maxunlag: 0.0,
            ..LagCvars::default()
        };
        cl.cvars = uncapped;
        cl.latency = 2.0;
        assert!(
            (unlag_target_time(&cl, &mut cvars) - (1.0 - 1.5)).abs() < 1e-6,
            "with no cap the latency is still at most 1.5 s"
        );
    }

    /// SV_GetUnlagTargetTime: a double, so that a day after the start the target is still 127 ms
    /// before 90000.123 and not on the 8 ms grid of a float.
    #[test]
    fn the_target_time_keeps_its_milliseconds_after_a_day() {
        let frames = two_frames(0.0, 100.0);
        let mut cl = shooter(&frames, &[true, true], LagCvars::default(), true);
        cl.realtime = 90000.123;
        cl.lerp_msec = 100;
        let target = unlag_target_time(&cl, &mut Cvars::new());
        assert_eq!(target, 89_999.972_999_999_26);
    }

    /// SV_CalcClientTime: the mean of 21, 80 and 53 ms.
    #[test]
    fn the_mean_latency_is_rounded_once() {
        let frame = |seq, ping| (seq, 1.0, ping, Vec::new());
        let frames = Frames(vec![frame(9, 0.053), frame(10, 0.08), frame(11, 0.021)]);
        assert_eq!(calc_client_time(&frames, 11, 3.0), 0.051_333_33);
        assert_eq!(
            calc_client_time(&frames, 11, 1e10),
            0.021,
            "a count that does not fit an int is one sample"
        );
    }

    /// The sv_maxunlag write-back of SV_GetUnlagTargetTime: a negative cvar is set to 0 by
    /// Cvar_SetValue, so the engine's cvar reads 0 after one target computation.
    #[test]
    fn a_negative_sv_maxunlag_is_written_back_as_zero() {
        let frames = two_frames(0.0, 100.0);
        let slots = [true, true];
        let negative = LagCvars {
            maxunlag: -1.0,
            ..LagCvars::default()
        };
        let mut cvars = Cvars::new();
        cvars.register("sv_maxunlag", "-1", 0);

        let mut cl = shooter(&frames, &slots, negative, true);
        cl.latency = 0.5;
        assert!(
            (unlag_target_time(&cl, &mut cvars) - 1.0).abs() < 1e-6,
            "a negative cap clamps the 0.5 s latency to 0, so the target is the realtime"
        );
        assert_eq!(cvars.float(CvarRef::Name("sv_maxunlag")), 0.0);
    }
}
