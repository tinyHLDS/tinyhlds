//! The animation of a player: CBasePlayer::SetAnimation and the gait, and the sequence helpers and
//! that read the model's sequence table.

use gs_hooks::CombatHooks;
use gs_proto::text::Text as _;
use std::f64::consts::PI;
use std::sync::Arc;

use gs_bsp::x87::F80;
use gs_hooks::surface::{EngineApi, EntVars, PlayerBlend};
use gs_studio::{Model, SeqDesc, StudioEvent};

use super::{FL_FROZEN, FL_ONGROUND};
use crate::actors::Actors;
use crate::bots::events::{self, Deed};
use crate::bots::BotManager;
use crate::consts::{EF_NOINTERP, FL_DUCKING};
use crate::entity::GameState;
use crate::toggle::{length_2d_f64, length_f64};

/// STUDIO_LOOPING: the sequence loops, so its frame wraps.
const STUDIO_LOOPING: i32 = 0x0001;

// Activities. The values are the enum's, starting from ACT_RESET = 0.
pub(crate) const ACT_INVALID: i32 = -1;
pub(crate) const ACT_IDLE: i32 = 1;
pub(crate) const ACT_FLY: i32 = 5;
pub(crate) const ACT_WALK: i32 = 3;
pub(crate) const ACT_RUN: i32 = 4;
const ACT_SWIM: i32 = 6;
const ACT_HOP: i32 = 7;
const ACT_LEAP: i32 = 8;
const ACT_CROUCH: i32 = 17;
const ACT_CROUCHIDLE: i32 = 18;
const ACT_RANGE_ATTACK1: i32 = 28;
const ACT_RANGE_ATTACK2: i32 = 29;
const ACT_RELOAD: i32 = 32;
pub(crate) const ACT_SMALL_FLINCH: i32 = 26;
pub(crate) const ACT_DIESIMPLE: i32 = 36;
pub(crate) const ACT_DIEBACKWARD: i32 = 37;
pub(crate) const ACT_DIEFORWARD: i32 = 38;
const ACT_HOVER: i32 = 50;
pub(crate) const ACT_DIE_HEADSHOT: i32 = 66;
const ACT_DIE_CHESTSHOT: i32 = 67;
const ACT_DIE_GUTSHOT: i32 = 68;
const ACT_DIE_BACKSHOT: i32 = 69;
pub(crate) const ACT_FLINCH: i32 = 77;
pub(crate) const ACT_LARGE_FLINCH: i32 = 78;
const ACT_HOLDBOMB: i32 = 79;

// HITGROUP_*.
const HITGROUP_GENERIC: i32 = 0;
const HITGROUP_HEAD: i32 = 1;
const HITGROUP_CHEST: i32 = 2;
const HITGROUP_STOMACH: i32 = 3;
const HITGROUP_LEFTARM: i32 = 4;
const HITGROUP_RIGHTARM: i32 = 5;
const HITGROUP_SHIELD: i32 = 8;

/// PLAYER_ANIM: the animations PlayerAnim asks SetAnimation for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlayerAnim {
    Idle,
    Walk,
    Jump,
    Superjump,
    Die,
    Attack1,
    Attack2,
    Flinch,
    LargeFlinch,
    Reload,
    HoldBomb,
}

impl PlayerAnim {
    /// The animation of a number a plugin gives; an unknown number is `Idle`.
    pub(crate) fn from_i32(number: i32) -> Self {
        use PlayerAnim::*;
        const ALL: [PlayerAnim; 11] = [
            Idle,
            Walk,
            Jump,
            Superjump,
            Die,
            Attack1,
            Attack2,
            Flinch,
            LargeFlinch,
            Reload,
            HoldBomb,
        ];
        usize::try_from(number)
            .ok()
            .and_then(|i| ALL.get(i).copied())
            .unwrap_or(Idle)
    }
}

/// THROW: how a killed player is thrown (m_iThrowDirection).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Throw {
    #[default]
    Nothing,
    Forward,
    Backward,
    HitVel,
    Bomb,
    Grenade,
    HitVelMinusAirVel,
}

/// The hit a death or a flinch reads: m_LastHitGroup and the kill flags.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Hit {
    /// m_LastHitGroup, a HITGROUP_* value. Zero is HITGROUP_GENERIC.
    pub(crate) group: i32,
    /// m_bKilledByBomb.
    pub(crate) killed_by_bomb: bool,
    /// m_bKilledByGrenade.
    pub(crate) killed_by_grenade: bool,
    /// m_vBlastVector, the blast's push on the player.
    pub(crate) blast_vector: [f32; 3],
    /// HasShield of the player: a flinch with a shield is cancelled.
    pub(crate) has_shield: bool,
}

/// The animation fields of a player.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Anim {
    /// `m_iGaitsequence`: the gait sequence PostThink stores.
    pub(crate) gaitsequence: i32,
    /// `m_flGaitframe`: the gait's frame, which StudioProcessGait advances.
    pub(crate) gait_frame: f32,
    /// `m_flGaityaw`: the yaw the gait follows.
    pub(crate) gait_yaw: f32,
    /// `m_flGaitMovement`: the speed the gait estimated from the origin.
    pub(crate) gait_movement: f32,
    /// `m_prevgaitorigin`: the origin the gait estimate last saw.
    pub(crate) prev_gait_origin: [f32; 3],
    /// `m_flYaw`: the yaw blend, which is also the record's yaw.
    pub(crate) yaw: f32,
    /// `m_flPitch`: the pitch blend, which is also the record's pitch.
    pub(crate) pitch: f32,
    /// `m_flYawModifier`: how fast the gait turns to a standing player's facing.
    pub(crate) yaw_modifier: f32,
    /// `m_Activity`: the activity the player's sequence is playing.
    pub(crate) activity: i32,
    /// `m_IdealActivity`: the activity SetAnimation is moving to.
    pub(crate) ideal_activity: i32,
    /// `m_fSequenceFinished`: the sequence reached its end on the last frame advance.
    pub(crate) sequence_finished: bool,
    /// `m_fSequenceLoops`: the sequence's STUDIO_LOOPING flag, read by ResetSequenceInfo.
    pub(crate) sequence_loops: bool,
    /// `m_flFrameRate`: the frames a second the sequence plays at.
    pub(crate) frame_rate: f32,
    /// `m_flGroundSpeed`: the ground speed of the sequence.
    pub(crate) ground_speed: f32,
    /// `m_flLastEventCheck`: the time the sequence's events were last checked.
    pub(crate) last_event_check: f32,
    /// `m_flLastFired`: the last time the player fired; a fire holds the walk pose.
    pub(crate) last_fired: f32,
    /// `m_flFlinchTime`: a flinch holds the other animations off until this time.
    pub(crate) flinch_time: f32,
    /// `m_flDeathThrowTime`: when the death throw was last armed.
    pub(crate) death_throw_time: f32,
    /// `m_iThrowDirection`: how the death throws the body. Read by the death throw.
    pub(crate) throw_direction: Throw,
    /// `m_bHeadshotKilled`: the last death was a headshot. Read by the scoring.
    pub(crate) headshot_killed: bool,
    /// `m_bHighDamage`: the last small flinch came from more than 60 damage at the head or 20
    /// elsewhere. Nothing clears it.
    pub(crate) high_damage: bool,
    /// `m_bKilledByBomb`: the last blast that hurt the player was a bomb's.
    pub(crate) killed_by_bomb: bool,
    /// `m_bKilledByGrenade`: the last blast that hurt the player was a grenade's.
    pub(crate) killed_by_grenade: bool,
    /// `m_vBlastVector`: the victim's origin minus the blast's inflictor. The death throws a
    /// blast-killed body along it.
    pub(crate) blast_vector: [f32; 3],
    /// `m_szAnimExtention`: the weapon's sequence-name suffix, set by the weapon's deploy.
    pub(crate) anim_ext: &'static str,
    /// `m_modelIndexPlayer`: the model index CheckPowerups restores. Zero until Spawn sets it.
    pub(crate) model_index_player: u16,
}

/// The first sequence labelled `label`, compared without case. No model is 0; no match is
/// ACT_INVALID.
pub(crate) fn lookup_sequence(model: Option<&Model>, label: &str) -> i32 {
    let Some(model) = model else {
        return 0;
    };
    model
        .sequences()
        .iter()
        .position(|s| s.is_labelled(label))
        .map_or(ACT_INVALID, |i| i as i32)
}

/// The sequence with the most actweight for `activity`.
#[allow(dead_code)] // The original never calls it either.
pub(crate) fn lookup_activity_heaviest(model: Option<&Model>, activity: i32) -> i32 {
    let Some(model) = model else {
        return 0;
    };
    let mut weight = 0;
    let mut seq = ACT_INVALID;
    for (i, s) in model.sequences().iter().enumerate() {
        if s.activity == activity && s.actweight > weight {
            weight = s.actweight;
            seq = i as i32;
        }
    }
    seq
}

/// A sequence for `activity`, picked by actweight. A weighted pick draws once from the engine
/// stream with the total weight; an unweighted pick draws a position among the matches. The draws
/// are the original ones, in the same order.
pub(crate) fn lookup_activity(
    eng: &mut dyn EngineApi,
    model: Option<&Model>,
    activity: i32,
) -> i32 {
    let Some(model) = model else {
        return 0;
    };
    let seqs = model.sequences();
    let (count, total) = seqs
        .iter()
        .filter(|s| s.activity == activity)
        .fold((0i32, 0i32), |(c, t), s| (c + 1, t + s.actweight));
    if count == 0 {
        return ACT_INVALID;
    }
    if total != 0 {
        let which = eng.random_long(0, total - 1);
        let mut weight = 0;
        for (i, s) in seqs.iter().enumerate() {
            if s.activity == activity {
                weight += s.actweight;
                if weight > which {
                    return i as i32;
                }
            }
        }
    } else {
        let mut select = eng.random_long(0, count - 1);
        for (i, s) in seqs.iter().enumerate() {
            if s.activity == activity {
                if select == 0 {
                    return i as i32;
                }
                select -= 1;
            }
        }
    }
    ACT_INVALID
}

/// The sequence `sequence` of the model, or None when it is not one of the model's.
fn sequence_at(model: &Model, sequence: i32) -> Option<&SeqDesc> {
    usize::try_from(sequence)
        .ok()
        .and_then(|i| model.sequences().get(i))
}

/// The frame rate and the ground speed of `sequence`. None when there is no model, which leaves
/// the caller's values as they were.
fn sequence_info(model: Option<&Model>, sequence: i32) -> Option<(f32, f32)> {
    let model = model?;
    let Some(seq) = sequence_at(model, sequence) else {
        return Some((0.0, 0.0));
    };
    if seq.numframes <= 1 {
        return Some((256.0, 0.0));
    }
    let frames = (seq.numframes - 1) as f32;
    let [x, y, z] = seq.linearmovement;
    // The length, its product and its quotient are rounded once, in the stored speed.
    let speed = length_f64([x, y, z]) * f64::from(seq.fps) / f64::from(frames);
    Some((seq.fps * 256.0 / frames, speed as f32))
}

/// The frame rate that GetSequenceInfo gives for the entity's sequence, 0 without a model.
pub(crate) fn sequence_rate(eng: &dyn EngineApi, ent: u16) -> f32 {
    sequence_info(model_of(eng, ent).as_deref(), cur_sequence(eng, ent)).map_or(0.0, |i| i.0)
}

/// The length in seconds of `ent`'s sequence, numframes / fps. No model or a sequence the model
/// does not have is 0. The x87 quotient is kept unrounded.
pub(crate) fn sequence_duration(eng: &dyn EngineApi, ent: u16) -> f64 {
    let Some(model) = model_of(eng, ent) else {
        return 0.0;
    };
    sequence_at(&model, cur_sequence(eng, ent))
        .map_or(0.0, |s| f64::from(s.numframes) / f64::from(s.fps))
}

/// The flags of `sequence`. No model or sequence is 0.
fn sequence_flags(model: Option<&Model>, sequence: i32) -> i32 {
    let Some(model) = model else {
        return 0;
    };
    sequence_at(model, sequence).map_or(0, |s| s.flags)
}

/// Writes the pieces of a sequence label into `buf`, cut at its length as the `Q_snprintf` of
/// GetAnimDesired is, without allocating.
fn join_label<'a>(buf: &'a mut [u8; 128], parts: &[&str]) -> std::borrow::Cow<'a, str> {
    let mut n = 0;
    'parts: for part in parts {
        for &b in part.raw().iter() {
            if n == buf.len() - 1 {
                break 'parts;
            }
            buf[n] = b;
            n += 1;
        }
    }
    let buf: &'a [u8; 128] = buf;
    gs_proto::text::decode(&buf[..n])
}

/// The sequence named `ref_<anim>_<ext>`, or `crouch_<anim>_<ext>` for a crouched player's
/// crouch animation.
fn get_anim_desired(model: Option<&Model>, flags: u32, ext: &str, anim: &str, crouch: bool) -> i32 {
    let ref_anim = if crouch && flags & FL_DUCKING != 0 {
        "crouch_"
    } else {
        "ref_"
    };
    let mut buf = [0u8; 128];
    let label = join_label(&mut buf, &[ref_anim, anim, "_", ext]);
    lookup_sequence(model, &label)
}

/// The sequence of `ent`'s model, read from the entity (0 for a missing entity).
fn model_of(eng: &dyn EngineApi, ent: u16) -> Option<Arc<Model>> {
    let index = eng.ent(ent)?.modelindex;
    eng.studio_model(index)
}

/// The entity's `sequence`.
fn cur_sequence(eng: &dyn EngineApi, ent: u16) -> i32 {
    eng.ent(ent).map_or(0, |v| v.sequence)
}

/// Applies `f` to the entity's fields, when it exists.
fn with_ent(eng: &mut dyn EngineApi, ent: u16, f: impl FnOnce(&mut EntVars)) {
    if let Some(v) = eng.ent_mut(ent) {
        f(v);
    }
}

/// A lookup's -1 becomes sequence 0, as SetAnimation does after each lookup.
fn or_zero(sequence: i32) -> i32 {
    if sequence == -1 {
        0
    } else {
        sequence
    }
}

/// The forward vector of `angles`, the engine's AngleVectors (UTIL_MakeVectors).
pub(crate) fn forward_of(angles: [f32; 3]) -> [f32; 3] {
    crate::make_vectors(angles)[0]
}

/// The frame rate, the ground speed and the loop flag come from the sequence, and the frame
/// clock restarts at the current time.
pub(crate) fn reset_sequence_info(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    anim: &mut Anim,
    ent: u16,
) {
    hooks
        .reset_sequence_info
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            reset_sequence_info_port(eng, anim, ent)
        });
}

fn reset_sequence_info_port(eng: &mut dyn EngineApi, anim: &mut Anim, ent: u16) {
    let model = model_of(eng, ent);
    let time = eng.time();
    let sequence = cur_sequence(eng, ent);
    if let Some((rate, speed)) = sequence_info(model.as_deref(), sequence) {
        anim.frame_rate = rate;
        anim.ground_speed = speed;
    }
    anim.sequence_loops = sequence_flags(model.as_deref(), sequence) & STUDIO_LOOPING != 0;
    with_ent(eng, ent, |v| {
        v.animtime = time;
        v.framerate = 1.0;
    });
    anim.sequence_finished = false;
    anim.last_event_check = time;
}

/// PostThink calls it with the default interval of 0, which means the time since the last
/// advance. The frame moves by the sequence's rate and the entity's framerate, and it wraps
/// for a looping sequence or stops at the end of one that does not.
pub(crate) fn studio_frame_advance(eng: &mut dyn EngineApi, anim: &mut Anim, ent: u16) {
    studio_frame_advance_by(eng, anim, ent, 0.0);
}

/// Its result is the next matching server event and the index the next call resumes at.  A
/// client event (5000 or higher) is invisible to game-DLL animation handlers.
fn get_animation_event(
    model: &Model,
    sequence: i32,
    start: f32,
    end: f32,
    index: usize,
) -> Option<(usize, StudioEvent)> {
    const EVENT_CLIENT: i32 = 5000;
    let sequence = usize::try_from(sequence).ok()?;
    let seq = model.sequences().get(sequence)?;
    let count = usize::try_from(seq.numevents).ok()?;
    if count == 0 || index > count {
        return None;
    }
    // The x87 build stores both scaled arguments before GetAnimationEvent receives them.
    let (start, end) = if seq.numframes > 1 {
        let scale = F80::from(seq.numframes - 1) * (1.0 / 256.0);
        ((scale * start).to_f32(), (scale * end).to_f32())
    } else {
        (0.0, 1.0)
    };
    for event_index in index..count {
        let event = model.animation_event(sequence, event_index)?;
        if event.event >= EVENT_CLIENT {
            continue;
        }
        let in_range =
            (event.frame as f64) >= f64::from(start) && (event.frame as f64) < f64::from(end);
        let wrapped = seq.flags & STUDIO_LOOPING != 0
            && f64::from(end) >= f64::from(seq.numframes - 1)
            && (event.frame as f64) < f64::from(end) - f64::from(seq.numframes) + 1.0;
        if in_range || wrapped {
            return Some((event_index + 1, event));
        }
    }
    None
}

/// The original deliberately checks 100 ms ahead, rather than the interval passed by its caller. It
/// clears `m_fSequenceFinished` before callbacks and only sets it again when that future window
/// crosses an end. `handle` models the virtual `HandleAnimEvent` call without allocating a
/// per-frame event list.
pub(crate) fn dispatch_anim_events(
    eng: &mut dyn EngineApi,
    anim: &mut Anim,
    ent: u16,
    mut handle: impl FnMut(StudioEvent),
) {
    let Some(model) = model_of(eng, ent) else {
        return;
    };
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (frame, animtime, framerate) = (v.frame, v.animtime, v.framerate);
    let interval = F80::from(0.1_f32);
    let start = (F80::from(frame)
        + (F80::from(anim.last_event_check) - animtime) * anim.frame_rate * framerate)
        .to_f32();
    let end = F80::from(frame) + interval * anim.frame_rate * framerate;

    anim.sequence_finished = false;
    anim.last_event_check = (F80::from(animtime) + interval).to_f32();
    if end >= F80::from(256.0) || end <= F80::from(0.0) {
        anim.sequence_finished = true;
    }

    let end = end.to_f32();
    let mut index = 0;
    while let Some((next, event)) = eng
        .ent(ent)
        .map(|v| v.sequence)
        .and_then(|sequence| get_animation_event(&model, sequence, start, end, index))
    {
        index = next;
        handle(event);
    }
}

/// StudioFrameAdvance with its flInterval argument: a nonzero interval is used as given, as
/// CCycler::TakeDamage passes 0.1. The release build rounds only the frame that it stores.
pub(crate) fn studio_frame_advance_by(
    eng: &mut dyn EngineApi,
    anim: &mut Anim,
    ent: u16,
    interval: f32,
) {
    let time = eng.time();
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    let mut interval = f64::from(interval);
    if interval == 0.0 {
        interval = f64::from(time) - f64::from(v.animtime);
        if interval <= 0.001 {
            v.animtime = time;
            return;
        }
    }
    if v.animtime == 0.0 {
        interval = 0.0;
    }
    let frame = interval * f64::from(anim.frame_rate) * f64::from(v.framerate) + f64::from(v.frame);
    v.frame = frame as f32;
    v.animtime = time;
    if frame < 0.0 || frame >= 256.0 {
        v.frame = if anim.sequence_loops {
            (frame - f64::from((frame / 256.0) as i32) * 256.0) as f32
        } else if frame < 0.0 {
            0.0
        } else {
            255.0
        };
        anim.sequence_finished = true;
    }
}

/// A living player wears the model it was given (m_modelIndexPlayer), so the eye model does
/// not stick. An anim with no model index yet (before Spawn) keeps the entity's model.
pub(crate) fn check_powerups(eng: &mut dyn EngineApi, anim: &Anim, ent: u16) {
    with_ent(eng, ent, |v| {
        if v.health <= 0.0 || anim.model_index_player == 0 {
            return;
        }
        v.modelindex = anim.model_index_player;
    });
}

/// The bits a `PlayerAnim` reads from the entity in SetAnimation, at one moment.
#[derive(Clone, Copy)]
struct Snap {
    modelindex: u16,
    flags: u32,
    health: f32,
    waterlevel: i32,
    velocity: [f32; 3],
    angles: [f32; 3],
}

/// set_animation: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn set_animation(
    bots: &mut BotManager,
    eng: &mut dyn EngineApi,
    anim: &mut Anim,
    ent: u16,
    player_anim: PlayerAnim,
    hit: &Hit,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks.set_animation.dispatch(
        &mut (),
        eng,
        ent,
        player_anim as i32,
        |_, eng, a_player, a_anim| {
            set_animation_port(
                hooks,
                bots,
                eng,
                anim,
                a_player,
                PlayerAnim::from_i32(a_anim),
                hit,
            )
        },
    )
}

/// The player's ideal activity follows the animation asked for (the first switch), and the
/// sequence and gait follow the ideal activity (the second switch and the gait block). The
/// death and flinch sequences read `hit`, which the caller passes from the hit that caused it.
///
/// A flinch of a shield owner is cancelled first. The second HasShield cancel in the flinch case
/// (`#ifndef` game fixes) never fires: the same test returned before, so it is not repeated.
fn set_animation_port(
    hooks: &gs_hooks::CombatHooks,
    bots: &mut BotManager,
    eng: &mut dyn EngineApi,
    anim: &mut Anim,
    ent: u16,
    player_anim: PlayerAnim,
    hit: &Hit,
) {
    let mut tell = |eng: &mut dyn EngineApi, deed| bots.on_player_event(hooks, eng, ent, deed);
    animate(hooks, &mut tell, eng, anim, ent, player_anim, hit);
}

/// SetAnimation(PLAYER_WALK). A bot that hears the step may change its weapon, and that comes
/// before the random numbers that the rest of the animation draws. So the bots get the whole
/// game here, and the animation is out of its player meanwhile.
pub(crate) fn walk(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(player) = actors.players.get_mut(&ent) else {
        return;
    };
    let mut anim = std::mem::take(&mut player.anim);
    let hooks = actors.hooks;
    let mut tell = |eng: &mut dyn EngineApi, deed| events::on_step(state, actors, eng, ent, deed);
    let walk = PlayerAnim::Walk;
    animate(hooks, &mut tell, eng, &mut anim, ent, walk, &Hit::default());
    if let Some(player) = actors.players.get_mut(&ent) {
        player.anim = anim;
    }
}

fn animate(
    hooks: &gs_hooks::CombatHooks,
    tell: &mut dyn FnMut(&mut dyn EngineApi, Deed),
    eng: &mut dyn EngineApi,
    anim: &mut Anim,
    ent: u16,
    player_anim: PlayerAnim,
    hit: &Hit,
) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let snap = Snap {
        modelindex: v.modelindex,
        flags: v.flags,
        health: v.health,
        waterlevel: v.waterlevel,
        velocity: v.velocity,
        angles: v.angles,
    };
    if snap.modelindex == 0 {
        return;
    }
    let time = eng.time();
    let flinch = matches!(player_anim, PlayerAnim::Flinch | PlayerAnim::LargeFlinch);
    if flinch && hit.has_shield {
        return;
    }
    if !flinch && anim.flinch_time > time && snap.health > 0.0 {
        return;
    }
    let mut player_anim = player_anim;
    // A float local: the squares and the root are not rounded before it is stored.
    let mut speed = length_2d_f64(snap.velocity) as f32;
    if snap.flags & FL_FROZEN != 0 {
        speed = 0.0;
        player_anim = PlayerAnim::Idle;
    }
    let model = eng.studio_model(snap.modelindex);
    let m = model.as_deref();
    let ext = anim.anim_ext;
    let hop_seq = lookup_activity(eng, m, ACT_HOP);
    let leap_seq = lookup_activity(eng, m, ACT_LEAP);

    // The first switch: the ideal activity for the animation asked for.
    let act = anim.activity;
    let keep = act == ACT_SWIM || act == ACT_DIESIMPLE || act == ACT_HOVER;
    let on_ground = snap.flags & FL_ONGROUND != 0;
    anim.ideal_activity = match player_anim {
        PlayerAnim::Jump => {
            if keep {
                act
            } else {
                tell(
                    eng,
                    Deed::Silent {
                        event: crate::bots::events::event::PLAYER_JUMPED,
                        other: None,
                    },
                );
                ACT_HOP
            }
        }
        PlayerAnim::Superjump => {
            if keep {
                act
            } else {
                ACT_LEAP
            }
        }
        // The DeathSound of PLAYER_DIE is cut by the game fixes: Killed plays the only one.
        PlayerAnim::Die => ACT_DIESIMPLE,
        PlayerAnim::Attack1 => {
            if keep {
                act
            } else {
                tell(eng, Deed::Fired);
                ACT_RANGE_ATTACK1
            }
        }
        PlayerAnim::Attack2 => {
            if keep {
                act
            } else {
                tell(eng, Deed::Fired);
                ACT_RANGE_ATTACK2
            }
        }
        PlayerAnim::Reload => {
            if keep {
                act
            } else {
                tell(eng, Deed::Reloaded);
                ACT_RELOAD
            }
        }
        PlayerAnim::Idle | PlayerAnim::Walk => {
            if on_ground || (act != ACT_HOP && act != ACT_LEAP) {
                if snap.waterlevel <= 1 {
                    ACT_WALK
                } else if speed == 0.0 {
                    ACT_HOVER
                } else {
                    ACT_SWIM
                }
            } else {
                act
            }
        }
        PlayerAnim::HoldBomb => ACT_HOLDBOMB,
        PlayerAnim::Flinch => ACT_FLINCH,
        PlayerAnim::LargeFlinch => ACT_LARGE_FLINCH,
    };

    // The second switch: the sequence for the ideal activity. An arm that falls through goes to
    // the gait block below; an arm that returns has set its own sequence.
    let ideal = anim.ideal_activity;
    let mut anim_desired = match ideal {
        ACT_HOP | ACT_LEAP => {
            if act == ideal {
                return;
            }
            let ref_anim = match act {
                ACT_RANGE_ATTACK1 => "shoot",
                ACT_RANGE_ATTACK2 => "shoot2",
                ACT_RELOAD => "reload",
                _ => "aim",
            };
            let desired = or_zero(get_anim_desired(m, snap.flags, ext, ref_anim, false));
            let sequence = cur_sequence(eng, ent);
            let loops = anim.sequence_loops;
            with_ent(eng, ent, |v| {
                if sequence != desired || !loops {
                    v.frame = 0.0;
                }
                if !loops {
                    v.effects |= EF_NOINTERP;
                }
            });
            let gait = if ideal == ACT_LEAP {
                lookup_activity(eng, m, ACT_LEAP)
            } else {
                lookup_activity(eng, m, ACT_HOP)
            };
            with_ent(eng, ent, |v| v.gaitsequence = gait);
            anim.activity = ideal;
            desired
        }
        ACT_RANGE_ATTACK1 | ACT_RANGE_ATTACK2 => {
            anim.last_fired = time;
            let name = if ideal == ACT_RANGE_ATTACK1 {
                "shoot"
            } else {
                "shoot2"
            };
            let desired = or_zero(get_anim_desired(m, snap.flags, ext, name, true));
            with_ent(eng, ent, |v| {
                v.sequence = desired;
                v.frame = 0.0;
            });
            reset_sequence_info(hooks, eng, anim, ent);
            anim.activity = ideal;
            desired
        }
        ACT_RELOAD => {
            let desired = or_zero(get_anim_desired(m, snap.flags, ext, "reload", true));
            let sequence = cur_sequence(eng, ent);
            let loops = anim.sequence_loops;
            with_ent(eng, ent, |v| {
                if sequence != desired || !loops {
                    v.frame = 0.0;
                }
                if !loops {
                    v.effects |= EF_NOINTERP;
                }
            });
            anim.activity = ideal;
            desired
        }
        ACT_HOLDBOMB => {
            let desired = or_zero(get_anim_desired(m, snap.flags, ext, "aim", true));
            anim.activity = ideal;
            desired
        }
        ACT_WALK => {
            // A fire, a flinch or a reload holds its pose until it finishes.
            let interrupted = matches!(
                act,
                ACT_RANGE_ATTACK1 | ACT_RANGE_ATTACK2 | ACT_FLINCH | ACT_LARGE_FLINCH | ACT_RELOAD
            ) && !anim.sequence_finished;
            let desired = if interrupted {
                cur_sequence(eng, ent)
            } else if speed <= 135.0 || f64::from(anim.last_fired) + 4.0 >= f64::from(time) {
                anim.activity = ACT_WALK;
                or_zero(get_anim_desired(m, snap.flags, ext, "aim", true))
            } else {
                let run = get_anim_desired(m, snap.flags, ext, "run", false);
                anim.activity = ACT_RUN;
                let desired = if run == -1 {
                    let aim = or_zero(get_anim_desired(m, snap.flags, ext, "aim", true));
                    let gait = lookup_activity(eng, m, ACT_RUN);
                    with_ent(eng, ent, |v| v.gaitsequence = gait);
                    aim
                } else {
                    with_ent(eng, ent, |v| v.gaitsequence = run);
                    run
                };
                // The footstep that the bots hear.
                if length_2d_f64(snap.velocity) > 150.0 {
                    tell(eng, Deed::Stepped);
                }
                desired
            };
            let gait = lookup_activity(eng, m, if speed > 135.0 { ACT_RUN } else { ACT_WALK });
            with_ent(eng, ent, |v| v.gaitsequence = gait);
            desired
        }
        ACT_FLINCH | ACT_LARGE_FLINCH => {
            anim.activity = ideal;
            // The second shield cancel cannot fire::2670 returned.
            let desired = match hit.group {
                HITGROUP_GENERIC => {
                    if eng.random_long(0, 1) != 0 {
                        lookup_sequence(m, "head_flinch")
                    } else {
                        lookup_sequence(m, "gut_flinch")
                    }
                }
                HITGROUP_HEAD | HITGROUP_CHEST => lookup_sequence(m, "head_flinch"),
                HITGROUP_SHIELD => 0,
                _ => lookup_sequence(m, "gut_flinch"),
            };
            or_zero(desired)
        }
        ACT_DIESIMPLE => {
            if act == ideal {
                return;
            }
            anim.activity = ideal;
            anim.death_throw_time = 0.0;
            anim.throw_direction = Throw::Nothing;
            let desired = match hit.group {
                HITGROUP_GENERIC => match eng.random_long(0, 8) {
                    0 => {
                        anim.throw_direction = Throw::Backward;
                        lookup_activity(eng, m, ACT_DIE_HEADSHOT)
                    }
                    1 => lookup_activity(eng, m, ACT_DIE_GUTSHOT),
                    2 => {
                        anim.throw_direction = Throw::HitVel;
                        lookup_activity(eng, m, ACT_DIE_BACKSHOT)
                    }
                    4 => {
                        anim.throw_direction = Throw::HitVel;
                        lookup_activity(eng, m, ACT_DIEBACKWARD)
                    }
                    5 => {
                        anim.throw_direction = Throw::Forward;
                        lookup_activity(eng, m, ACT_DIEFORWARD)
                    }
                    6 => lookup_activity(eng, m, ACT_DIE_CHESTSHOT),
                    7 => lookup_activity(eng, m, ACT_DIE_GUTSHOT),
                    8 => lookup_activity(eng, m, ACT_DIE_HEADSHOT),
                    _ => lookup_activity(eng, m, ACT_DIESIMPLE),
                },
                HITGROUP_HEAD => {
                    let mut random = eng.random_long(0, 8);
                    anim.headshot_killed = true;
                    if anim.high_damage {
                        random += 1;
                    }
                    anim.throw_direction = match random {
                        1 | 2 => Throw::Backward,
                        3 | 4 => Throw::Forward,
                        5 | 6 => Throw::HitVel,
                        _ => Throw::Nothing,
                    };
                    lookup_activity(eng, m, ACT_DIE_HEADSHOT)
                }
                HITGROUP_CHEST => lookup_activity(eng, m, ACT_DIE_CHESTSHOT),
                HITGROUP_STOMACH => lookup_activity(eng, m, ACT_DIE_GUTSHOT),
                HITGROUP_LEFTARM => lookup_sequence(m, "left"),
                HITGROUP_RIGHTARM => {
                    anim.throw_direction = if eng.random_long(0, 1) != 0 {
                        Throw::HitVel
                    } else {
                        Throw::HitVelMinusAirVel
                    };
                    lookup_sequence(m, "right")
                }
                _ => lookup_activity(eng, m, ACT_DIESIMPLE),
            };
            let mut desired = desired;
            if snap.flags & FL_DUCKING != 0 {
                desired = lookup_sequence(m, "crouch_die");
                anim.throw_direction = Throw::Backward;
            } else if hit.killed_by_bomb || hit.killed_by_grenade {
                let forward = forward_of(snap.angles);
                let along = crate::pathtrack::dot(forward, hit.blast_vector);
                desired = if along > 0.0 {
                    lookup_sequence(m, "left")
                } else if eng.random_long(0, 1) != 0 {
                    lookup_sequence(m, "crouch_die")
                } else {
                    lookup_activity(eng, m, ACT_DIE_HEADSHOT)
                };
                if hit.killed_by_bomb {
                    anim.throw_direction = Throw::Bomb;
                } else if hit.killed_by_grenade {
                    anim.throw_direction = Throw::Grenade;
                }
            }
            let desired = or_zero(desired);
            if cur_sequence(eng, ent) != desired {
                with_ent(eng, ent, |v| {
                    v.gaitsequence = 0;
                    v.sequence = desired;
                    v.frame = 0.0;
                });
                reset_sequence_info(hooks, eng, anim, ent);
            }
            return;
        }
        _ => {
            if act == ideal {
                return;
            }
            anim.activity = ideal;
            let desired = lookup_activity(eng, m, ideal);
            if cur_sequence(eng, ent) != desired {
                with_ent(eng, ent, |v| {
                    v.gaitsequence = 0;
                    v.sequence = desired;
                    v.frame = 0.0;
                });
                reset_sequence_info(hooks, eng, anim, ent);
            }
            return;
        }
    };

    // The gait block: a sequence for the gait from the ideal activity's speed and crouch.
    let gait = eng.ent(ent).map_or(0, |v| v.gaitsequence);
    if gait != hop_seq && gait != leap_seq {
        if snap.flags & FL_DUCKING != 0 {
            let g = if speed != 0.0 {
                lookup_activity(eng, m, ACT_CROUCH)
            } else {
                lookup_activity(eng, m, ACT_CROUCHIDLE)
            };
            with_ent(eng, ent, |v| v.gaitsequence = g);
        } else if speed > 135.0 {
            if f64::from(anim.last_fired) + 4.0 < f64::from(time)
                && anim.activity != ACT_FLINCH
                && anim.activity != ACT_LARGE_FLINCH
            {
                anim_desired = get_anim_desired(m, snap.flags, ext, "run", false);
                if anim_desired == -1 {
                    anim_desired = get_anim_desired(m, snap.flags, ext, "aim", true);
                } else {
                    with_ent(eng, ent, |v| v.gaitsequence = anim_desired);
                }
                anim.activity = ACT_RUN;
            }
            let g = lookup_activity(eng, m, ACT_RUN);
            with_ent(eng, ent, |v| v.gaitsequence = g);
        } else {
            let g = if speed > 0.0 {
                lookup_activity(eng, m, ACT_WALK)
            } else {
                lookup_activity(eng, m, ACT_IDLE)
            };
            with_ent(eng, ent, |v| v.gaitsequence = g);
        }
    }
    if cur_sequence(eng, ent) != anim_desired {
        with_ent(eng, ent, |v| {
            v.sequence = anim_desired;
            v.frame = 0.0;
        });
        reset_sequence_info(hooks, eng, anim, ent);
    }
}

/// The gait's movement is the origin's change over the frame, and a slow or still player has
/// none. A still player's gait turns toward the facing, slowly for a small turn and fast for a
/// large one. The sums stay in x87 registers, which round when the game stores them.
pub(crate) fn studio_estimate_gait(eng: &dyn EngineApi, anim: &mut Anim, ent: u16) {
    let dt = eng.frametime().clamp(0.0, 1.0);
    if dt == 0.0 {
        anim.gait_movement = 0.0;
        return;
    }
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let est: [f64; 3] =
        std::array::from_fn(|i| f64::from(v.origin[i]) - f64::from(anim.prev_gait_origin[i]));
    anim.prev_gait_origin = v.origin;
    let length = length_f64(est);
    anim.gait_movement = length as f32;
    if length / f64::from(dt) < 5.0 || (est[0] == 0.0 && est[1] == 0.0) {
        let turn = F80::from(v.angles[1]) - anim.gait_yaw;
        let mut yaw = f64::from((turn.to_f64() % 360.0) as f32);
        let mut diff = whole_turns_off(F80::from(turn.to_f32()));
        if diff > 180.0 {
            diff = diff - 360.0;
        }
        if diff < -180.0 {
            diff = diff + 360.0;
        }
        if yaw < -180.0 {
            yaw += 360.0;
        } else if yaw > 180.0 {
            yaw -= 360.0;
        }
        if yaw > -5.0 && yaw < 5.0 {
            anim.yaw_modifier = 0.05;
        }
        if !(-90.0..=90.0).contains(&yaw) {
            anim.yaw_modifier = 3.5;
        }
        if dt < 0.25 {
            diff = diff * (F80::from(dt) * anim.yaw_modifier);
        } else {
            diff = diff * dt;
        }
        if diff > -0.1f32 && diff < 0.1f32 {
            diff = F80::from(0.0);
        }
        anim.gait_yaw = whole_turns_off(diff + anim.gait_yaw).to_f32();
        anim.gait_movement = 0.0;
    } else {
        // Q_atan2 is atan2f, which rounds correctly.
        let heading = f64::from(est[1] as f32).atan2(f64::from(est[0] as f32)) as f32;
        let degrees = F80::from(heading) * 180.0 / PI;
        anim.gait_yaw = degrees.to_f32().clamp(-180.0, 180.0);
    }
}

/// `degrees - int64(degrees / 360) * 360`
fn whole_turns_off(degrees: F80) -> F80 {
    degrees - ((degrees / 360.0).to_i64().wrapping_mul(360)) as f64
}

/// The pitch's blend value: a pitch looking straight up gives 255, straight down gives 0, and level
/// looks give the middle. The original pitch out-parameter is always 0 and is not kept.
pub(crate) fn studio_player_blend(pitch: f32) -> i32 {
    let range = (F80::from(pitch) * 3.0).to_i64() as f64;
    if range <= -45.0 {
        255
    } else if range >= 45.0 {
        0
    } else {
        ((45.0 - range) * f64::from(255.0f32 / 90.0)) as i32
    }
}

/// The pitch blend goes to the entity's `blending[1]` and to `m_flPitch`.
fn calculate_pitch_blend(eng: &mut dyn EngineApi, anim: &mut Anim, ent: u16) {
    let angle_x = eng.ent(ent).map_or(0.0, |v| v.angles[0]);
    let blend = studio_player_blend(angle_x);
    with_ent(eng, ent, |v| v.blending[1] = blend as u8);
    anim.pitch = blend as f32;
}

/// The yaw blend goes to the entity's `blending[0]` and to `m_flYaw`. The gait estimate runs
/// first, and a turn past 120 degrees flips the gait around.
fn calculate_yaw_blend(eng: &mut dyn EngineApi, anim: &mut Anim, ent: u16) {
    studio_estimate_gait(&*eng, anim, ent);
    let angle_y = eng.ent(ent).map_or(0.0, |v| v.angles[1]);
    let turn = f64::from(angle_y) - f64::from(anim.gait_yaw);
    let mut yaw = F80::from((turn % 360.0) as f32);
    if yaw < -180.0 {
        yaw = yaw + 360.0;
    } else if yaw > 180.0 {
        yaw = yaw - 360.0;
    }
    if anim.gait_movement != 0.0 {
        if yaw > 120.0 {
            anim.gait_yaw -= 180.0;
            anim.gait_movement = -anim.gait_movement;
            yaw = yaw - 180.0;
        } else if yaw < -120.0 {
            anim.gait_yaw += 180.0;
            anim.gait_movement = -anim.gait_movement;
            yaw = yaw + 180.0;
        }
    }
    yaw = yaw / 90.0 * 128.0 + 127.0;
    if yaw > 255.0 {
        yaw = F80::from(255.0);
    } else if yaw < 0.0 {
        yaw = F80::from(0.0);
    }
    let blend_yaw = F80::from(255.0) - yaw;
    with_ent(eng, ent, |v| v.blending[0] = blend_yaw.to_i64() as u8);
    anim.yaw = blend_yaw.to_f32();
}

/// The blends are calculated, then the gait frame advances: by the estimated movement over the
/// sequence's linear movement when the sequence moves, or by its frame rate otherwise. The frame
/// wraps at the sequence's frame count. A gait sequence the model does not have leaves the frame
/// alone, where the original would read past the table.
pub(crate) fn studio_process_gait(eng: &mut dyn EngineApi, anim: &mut Anim, ent: u16) {
    let dt = eng.frametime().clamp(0.0, 1.0);
    calculate_yaw_blend(eng, anim, ent);
    calculate_pitch_blend(eng, anim, ent);
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (modelindex, gait, framerate) = (v.modelindex, v.gaitsequence, v.framerate);
    let model = eng.studio_model(modelindex);
    let Some(model) = model.as_deref() else {
        return;
    };
    let Some(seq) = sequence_at(model, gait) else {
        return;
    };
    let step = if seq.linearmovement[0] > 0.0 {
        F80::from(anim.gait_movement) / seq.linearmovement[0] * seq.numframes
    } else {
        F80::from(framerate) * seq.fps * dt
    };
    let mut frame = step + anim.gait_frame;
    let wraps = i32::try_from((frame / seq.numframes).to_i64()).unwrap_or(i32::MIN);
    frame = frame - wraps.wrapping_mul(seq.numframes);
    if frame < 0.0 {
        frame = frame + seq.numframes;
    }
    anim.gait_frame = frame.to_f32();
}

/// The blend record the engine reads for this player's trace pose: the yaw and pitch blends, the
/// gait sequence and the gait yaw (SetPlayerBlend in tinyhlds's surface; not an original function).
pub(crate) fn push_blend(eng: &mut dyn EngineApi, anim: &Anim, ent: u16) {
    eng.set_player_blend(
        ent,
        PlayerBlend {
            yaw: anim.yaw,
            pitch: anim.pitch,
            gaitsequence: anim.gaitsequence,
            gaityaw: anim.gait_yaw,
        },
    );
}

#[cfg(test)]
mod replay;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use gs_hooks::surface::{EngineApi, PlayerBlend};
    use gs_studio::Model;

    use super::*;
    use crate::double::Double;

    /// The `player.mdl` under `TINYHLDS_PLAYER_MODELS`, parsed. None when the variable is
    /// unset, the folder is missing, or it holds no player.mdl.
    fn player_model() -> Option<Arc<Model>> {
        let dir = PathBuf::from(std::env::var_os("TINYHLDS_PLAYER_MODELS")?);
        let bytes = std::fs::read(find_player(&dir)?).ok()?;
        Model::parse(&bytes).ok().map(Arc::new)
    }

    fn find_player(dir: &Path) -> Option<PathBuf> {
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&d) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.file_name().is_some_and(|n| n == "player.mdl") {
                    return Some(p);
                }
            }
        }
        None
    }

    /// Edict 1 wears the player model on the ground, with its studio model in the engine.
    fn player_engine(model: Arc<Model>) -> Double {
        let mut eng = Double::new(4);
        eng.precache_model("models/player.mdl");
        eng.studio.insert("models/player.mdl".to_string(), model);
        eng.set_model(1, "models/player.mdl");
        if let Some(v) = eng.ent_mut(1) {
            v.flags = FL_ONGROUND;
        }
        eng
    }

    /// One 257-frame looping model with the server animation events listed as (frame, event).
    fn animation_model(events: &[(i32, i32)]) -> Arc<Model> {
        const HEADER: usize = 244;
        const SEQUENCE: usize = 176;
        const EVENT: usize = 76;
        let event_at = HEADER + SEQUENCE;
        let mut bytes = vec![0; event_at + EVENT * events.len()];
        let put = |bytes: &mut [u8], at: usize, value: i32| {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        put(&mut bytes, 0, 0x5453_4449_i32);
        put(&mut bytes, 4, 10);
        put(&mut bytes, 164, 1);
        put(&mut bytes, 168, HEADER as i32);
        put(&mut bytes, 172, 1);
        bytes[HEADER + 32..HEADER + 36].copy_from_slice(&30.0_f32.to_le_bytes());
        put(&mut bytes, HEADER + 36, STUDIO_LOOPING);
        put(&mut bytes, HEADER + 48, events.len() as i32);
        put(&mut bytes, HEADER + 52, event_at as i32);
        put(&mut bytes, HEADER + 56, 257);
        for (index, &(frame, event)) in events.iter().enumerate() {
            let at = event_at + EVENT * index;
            put(&mut bytes, at, frame);
            put(&mut bytes, at + 4, event);
        }
        Arc::new(Model::parse(&bytes).expect("looping animation model"))
    }

    /// CBaseAnimating::DispatchAnimEvents clears the finished flag after a looping sequence wraps,
    /// unless the *next* 100 ms crosses an end. HostageAnimateState reads this before it decides
    /// whether a held performance may leave its queue.
    #[test]
    fn a_looping_animation_is_not_finished_between_wraps() {
        let mut eng = player_engine(animation_model(&[]));
        eng.set_time(1.0);
        let v = eng.ent_mut(1).expect("edict 1");
        v.animtime = 0.5;
        v.frame = 250.0;
        v.framerate = 1.0;
        let mut anim = Anim {
            frame_rate: 30.0,
            sequence_loops: true,
            last_event_check: 0.5,
            ..Anim::default()
        };

        studio_frame_advance(&mut eng, &mut anim, 1);
        assert!(
            anim.sequence_finished,
            "the frame advance crossed the loop end"
        );
        dispatch_anim_events(&mut eng, &mut anim, 1, |_| {});

        assert!(
            !anim.sequence_finished,
            "the following 100 ms stays within this loop, so the held animation remains busy"
        );
        assert_eq!(anim.last_event_check, 1.1);
    }

    /// GetAnimationEvent reports only server events in its scaled frame interval, in file order.
    /// Events at EVENT_CLIENT and above belong to the client DLL.
    #[test]
    fn animation_dispatch_filters_client_events_and_keeps_file_order() {
        let mut eng = player_engine(animation_model(&[(6, 101), (7, 5000), (7, 102)]));
        eng.set_time(1.0);
        let v = eng.ent_mut(1).expect("edict 1");
        v.animtime = 1.0;
        v.frame = 5.0;
        v.framerate = 1.0;
        let mut anim = Anim {
            frame_rate: 30.0,
            sequence_loops: true,
            last_event_check: 1.0,
            ..Anim::default()
        };
        let mut seen = Vec::new();

        dispatch_anim_events(&mut eng, &mut anim, 1, |event| seen.push(event.event));

        assert_eq!(seen, [101, 102]);
    }

    /// A looping sequence also finds an event at its beginning when the 100-ms dispatch window
    /// wraps (GetAnimationEvent).
    #[test]
    fn animation_dispatch_finds_events_after_a_loop_wrap() {
        let mut eng = player_engine(animation_model(&[(0, 103)]));
        eng.set_time(1.0);
        let v = eng.ent_mut(1).expect("edict 1");
        v.animtime = 1.0;
        v.frame = 254.0;
        v.framerate = 1.0;
        let mut anim = Anim {
            frame_rate: 30.0,
            sequence_loops: true,
            last_event_check: 1.0,
            ..Anim::default()
        };
        let mut seen = Vec::new();

        dispatch_anim_events(&mut eng, &mut anim, 1, |event| seen.push(event.event));

        assert_eq!(seen, [103]);
        assert!(
            anim.sequence_finished,
            "the future window crosses the sequence end"
        );
    }

    fn activity_of(model: &Model, sequence: i32) -> Option<i32> {
        sequence_at(model, sequence).map(|s| s.activity)
    }

    /// Checks CBasePlayer::SetAnimation: a standing player with the onehanded (usp) extension plays
    /// ref_aim_onehanded, and the gait is an idle activity.
    #[test]
    fn standing_player_aims_the_onehanded_reference_pose() {
        let Some(model) = player_model() else {
            eprintln!("skipping: TINYHLDS_PLAYER_MODELS has no player.mdl");
            return;
        };
        let mut eng = player_engine(model.clone());
        let mut anim = Anim {
            anim_ext: "onehanded",
            ..Anim::default()
        };
        set_animation(
            &mut BotManager::default(),
            &mut eng,
            &mut anim,
            1,
            PlayerAnim::Idle,
            &Hit::default(),
            &Default::default(),
        );
        let v = eng.ent(1).expect("edict 1");
        assert_eq!(
            v.sequence,
            lookup_sequence(Some(&*model), "ref_aim_onehanded")
        );
        assert_eq!(activity_of(&model, v.gaitsequence), Some(ACT_IDLE));
    }

    /// Checks CBasePlayer::SetAnimation: a player running at 250 units gets a run gait.
    #[test]
    fn running_player_gets_the_run_gait() {
        let Some(model) = player_model() else {
            eprintln!("skipping: TINYHLDS_PLAYER_MODELS has no player.mdl");
            return;
        };
        let mut eng = player_engine(model.clone());
        if let Some(v) = eng.ent_mut(1) {
            v.velocity = [250.0, 0.0, 0.0];
        }
        let mut anim = Anim {
            anim_ext: "onehanded",
            ..Anim::default()
        };
        set_animation(
            &mut BotManager::default(),
            &mut eng,
            &mut anim,
            1,
            PlayerAnim::Walk,
            &Hit::default(),
            &Default::default(),
        );
        let v = eng.ent(1).expect("edict 1");
        assert_eq!(activity_of(&model, v.gaitsequence), Some(ACT_RUN));
    }

    /// Checks CBasePlayer::SetAnimation: ATTACK1 plays ref_shoot_onehanded from its first frame.
    #[test]
    fn attack_plays_the_onehanded_shoot_pose_from_frame_zero() {
        let Some(model) = player_model() else {
            eprintln!("skipping: TINYHLDS_PLAYER_MODELS has no player.mdl");
            return;
        };
        let mut eng = player_engine(model.clone());
        let mut anim = Anim {
            anim_ext: "onehanded",
            ..Anim::default()
        };
        set_animation(
            &mut BotManager::default(),
            &mut eng,
            &mut anim,
            1,
            PlayerAnim::Attack1,
            &Hit::default(),
            &Default::default(),
        );
        let v = eng.ent(1).expect("edict 1");
        assert_eq!(
            v.sequence,
            lookup_sequence(Some(&*model), "ref_shoot_onehanded")
        );
        assert_eq!(v.frame, 0.0);
    }

    /// Checks CBasePlayer::SetAnimation: the squares of a tiny speed do not vanish before the root,
    /// so a swimmer who has all but stopped swims on (the as_oilrig match at difficulty 2, frame
    /// 9990).
    #[test]
    fn a_swimmer_swims_at_the_smallest_speed() {
        for (speed, ideal) in [(4.9e-24, ACT_SWIM), (0.0, ACT_HOVER)] {
            let mut eng = Double::new(4);
            eng.precache_model("models/player.mdl");
            eng.set_model(1, "models/player.mdl");
            let v = eng.ent_mut(1).expect("edict 1");
            v.waterlevel = 3;
            v.velocity = [speed, 0.0, 0.0];
            let mut anim = Anim::default();
            set_animation(
                &mut BotManager::default(),
                &mut eng,
                &mut anim,
                1,
                PlayerAnim::Walk,
                &Hit::default(),
                &Default::default(),
            );
            assert_eq!(anim.ideal_activity, ideal, "at {speed}");
        }
    }

    /// Checks CBasePlayer::SetAnimation: a flinch of a shield owner is cancelled before anything is
    /// set; without the shield the same flinch takes ACT_FLINCH.
    #[test]
    fn a_shield_owner_does_not_flinch() {
        let mut eng = Double::new(4);
        eng.precache_model("models/player.mdl");
        eng.set_model(1, "models/player.mdl");
        let shielded = Hit {
            group: HITGROUP_CHEST,
            has_shield: true,
            ..Hit::default()
        };
        let mut anim = Anim::default();
        set_animation(
            &mut BotManager::default(),
            &mut eng,
            &mut anim,
            1,
            PlayerAnim::Flinch,
            &shielded,
            &Default::default(),
        );
        assert_eq!(anim, Anim::default());
        let bare = Hit {
            has_shield: false,
            ..shielded
        };
        set_animation(
            &mut BotManager::default(),
            &mut eng,
            &mut anim,
            1,
            PlayerAnim::Flinch,
            &bare,
            &Default::default(),
        );
        assert_eq!(anim.ideal_activity, ACT_FLINCH);
    }

    /// Checks LookupSequence: no model is sequence 0, and a label the model lacks is ACT_INVALID.
    #[test]
    fn a_missing_model_or_label_is_sequence_zero_or_invalid() {
        assert_eq!(lookup_sequence(None, "ref_aim_onehanded"), 0);
        let Some(model) = player_model() else {
            eprintln!("skipping: TINYHLDS_PLAYER_MODELS has no player.mdl");
            return;
        };
        assert_eq!(
            lookup_sequence(Some(&*model), "no_such_sequence"),
            ACT_INVALID
        );
    }

    /// Checks LookupActivity: two engines with the same seed draw the same sequence for an idle
    /// activity.
    #[test]
    fn lookup_activity_draws_the_same_sequence_for_the_same_seed() {
        let Some(model) = player_model() else {
            eprintln!("skipping: TINYHLDS_PLAYER_MODELS has no player.mdl");
            return;
        };
        let mut a = Double::new(4);
        let mut b = Double::new(4);
        let x = lookup_activity(&mut a, Some(&*model), ACT_IDLE);
        let y = lookup_activity(&mut b, Some(&*model), ACT_IDLE);
        assert_ne!(x, -1);
        assert_eq!(x, y);
    }

    /// Checks CBasePlayer::StudioPlayerBlend: a pitch of 0 gives 127, a pitch of -50 (looking up)
    /// gives 255 and a pitch of 20 (looking down) gives 0.
    #[test]
    fn pitch_blend_runs_from_255_looking_up_to_0_looking_down() {
        assert_eq!(studio_player_blend(0.0), 127);
        assert_eq!(studio_player_blend(10.0), 42);
        assert_eq!(studio_player_blend(-50.0), 255);
        assert_eq!(studio_player_blend(20.0), 0);
    }

    /// Checks CBasePlayer::StudioProcessGait with StudioEstimateGait: the yaw turns from 0 to 90 in
    /// ten frames of 0.01 seconds. A turn under a tenth of a degree a frame is dropped, so the gait
    /// yaw holds at 0 and the yaw blend is 128 - 12.8 * k after frame k (k = 1..10).
    #[test]
    fn a_slow_turn_holds_the_gait_yaw_and_moves_the_blend() {
        let mut eng = Double::new(4);
        eng.frametime = 0.01;
        let mut anim = Anim {
            yaw_modifier: 0.05,
            ..Anim::default()
        };
        for k in 1..=10 {
            let angle = 9.0 * k as f32;
            if let Some(v) = eng.ent_mut(1) {
                v.angles[1] = angle;
            }
            studio_process_gait(&mut eng, &mut anim, 1);
            let expected = 128.0 - 12.8 * k as f32;
            assert_eq!(anim.gait_yaw, 0.0, "frame {k}");
            assert!(
                (anim.yaw - expected).abs() < 1e-3,
                "frame {k}: {}",
                anim.yaw
            );
            assert_eq!(eng.ent(1).expect("edict 1").blending[0], anim.yaw as u8);
        }
    }

    /// The blend record PostThink pushes carries the yaw, pitch and gait of the player's anim.
    #[test]
    fn the_blend_record_carries_yaw_pitch_and_gait() {
        let mut eng = Double::new(4);
        let mut anim = Anim {
            yaw: 64.0,
            pitch: 127.0,
            gaitsequence: 4,
            gait_yaw: 30.0,
            ..Anim::default()
        };
        push_blend(&mut eng, &anim, 1);
        anim.gaitsequence = 3;
        push_blend(&mut eng, &anim, 1);
        assert_eq!(
            eng.blends,
            [
                (
                    1,
                    PlayerBlend {
                        yaw: 64.0,
                        pitch: 127.0,
                        gaitsequence: 4,
                        gaityaw: 30.0,
                    }
                ),
                (
                    1,
                    PlayerBlend {
                        yaw: 64.0,
                        pitch: 127.0,
                        gaitsequence: 3,
                        gaityaw: 30.0,
                    }
                ),
            ]
        );
    }
}
