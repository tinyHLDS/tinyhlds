//! The planted C4: the satchel charge that the C4 weapon plants. While its fuse runs it beeps and
//! blinks, and at the end it explodes (Explode2) and hurts what is near it. The defuse of the bomb
//! is also here, with the bomb round end it makes.

use gs_hooks::surface::{CvarRef, EngineApi, MsgDest, TraceResult};

use crate::actors::Actors;
use crate::bots::{self, News};
use crate::buy::print_center;
use crate::consts::{
    ATTN_NONE, ATTN_NORM, CHAN_ITEM, CHAN_VOICE, CHAN_WEAPON, CONTENTS_WATER, DAMAGE_NO, DMG_BLAST,
    EF_NODRAW, FL_KILLME, IGNORE_MONSTERS, MOVETYPE_TOSS, PITCH_NORM, SND_STOP, SOLID_BBOX,
    SOLID_NOT, SVC_TEMPENTITY, VOL_NORM,
};
use crate::decal::{coord, decal_trace, Decal};
use crate::entity::GameState;
use crate::explode;
use crate::fire::{use_entity, util_remove};
use crate::grenade::{self, GrenadeThink};
use crate::kind::UseType;
use crate::player::{self, Msg, Team, FL_ONGROUND};
use crate::weapons::c4::set_progress_bar_time;

/// TE_SPRITE and TE_GLOWSPRITE, SVC_DIRECTOR.
const TE_SPRITE: u8 = 17;
const TE_GLOWSPRITE: u8 = 23;
const SVC_DIRECTOR: u8 = 51;
/// DRC_CMD_EVENT and DRC_FLAG_FINAL.
const DRC_CMD_EVENT: u8 = 2;
const DRC_FLAG_FINAL: i32 = 1 << 9;
/// The director event of the explosion.
const DRC_EVENT_BOMB_EXPLODE: i32 = 15;
/// The bomb radius a map may not give: m_flBombRadius.
const DEFAULT_BOMB_RADIUS: f32 = 500.0;

/// The map's `bombradius`, or the default.
pub(crate) fn radius(state: &GameState) -> f32 {
    state
        .map_info
        .as_ref()
        .map_or(DEFAULT_BOMB_RADIUS, |m| m.bomb_radius)
}

/// SF_DETONATE: the spawnflag of a satchel charge.
const SF_DETONATE: i32 = 1;

/// NEXT_DEFUSE_TIME: the defuser must use the bomb again within half a second.
const NEXT_DEFUSE_TIME: f32 = 0.5;
/// The defuse time with a defuse kit, and without one.
const DEFUSE_TIME_WITH_KIT: i32 = 5;
const DEFUSE_TIME_WITHOUT_KIT: i32 = 10;
/// DRC_FLAG_FACEPLAYER and DRC_FLAG_DRAMATIC, and the length byte of the defuse director message.
const DRC_FLAG_FACEPLAYER: i32 = 1 << 7;
const DRC_FLAG_DRAMATIC: i32 = 1 << 5;
const DIRECTOR_EVENT_LENGTH: u8 = 9;

/// The C4 fields of a grenade (CGrenade). A grenade that has them is a planted bomb.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct C4 {
    /// m_flC4Blow: when the fuse runs out.
    pub(crate) blow: f32,
    /// m_flNextFreq: when the next beep wave is due.
    pub(crate) next_freq: f32,
    /// m_flNextFreqInterval: the gap to the wave after, which shrinks by 0.9 each wave.
    pub(crate) next_freq_interval: f32,
    /// m_iCurWave: the wave that the next beep wave is.
    pub(crate) wave: i32,
    /// m_fAttenu: the attenuation of the beep.
    pub(crate) attenu: f32,
    /// m_sBeepName: the beep of the wave last sounded.
    pub(crate) beep: Option<&'static str>,
    /// m_flNextBeep: when the next beep sounds.
    pub(crate) next_beep: f32,
    /// m_flNextBlink: when the next glow sprite is sent.
    pub(crate) next_blink: f32,
    /// m_bJustBlew: set once the bomb has blown (Explode2).
    pub(crate) just_blew: bool,
    /// m_pentCurBombTarget: the bomb target the planter stood in.
    pub(crate) target: Option<u16>,
    /// m_pBombDefuser: the CT who is defusing the bomb.
    pub(crate) defuser: Option<u16>,
    /// m_bStartDefuse: a defuse is under way.
    pub(crate) start_defuse: bool,
    /// m_fNextDefuse: by when the defuser must use the bomb again.
    pub(crate) next_defuse: f32,
    /// m_flDefuseCountDown: when the defuse is done.
    pub(crate) defuse_count_down: f32,
}

/// The beep of each wave, with its attenuation and the interval and offset of the flashing scenario
/// icon.
fn wave_beep(wave: i32) -> Option<(&'static str, f32, i16, i16)> {
    match wave {
        0 => Some(("weapons/c4_beep1.wav", 1.5, 139, 0)),
        1 => Some(("weapons/c4_beep2.wav", 1.0, 69, 10)),
        2 => Some(("weapons/c4_beep3.wav", 0.8, 40, 0)),
        3 => Some(("weapons/c4_beep4.wav", 0.5, 30, 0)),
        4 => Some(("weapons/c4_beep5.wav", 0.2, 20, 0)),
        _ => None,
    }
}

/// With mp_show_scenarioicon the bomb icon of every client flashes at the wave's interval.
fn announce_flash_interval(
    eng: &mut dyn EngineApi,
    actors: &Actors<'_>,
    interval: i16,
    offset: i16,
) {
    if eng.cvar_get_float(CvarRef::Handle(actors.rules.cvars.show_scenarioicon)) == 0.0 {
        return;
    }
    let mut body = vec![1];
    body.extend(b"bombticking\0");
    body.push(255);
    body.extend(interval.to_le_bytes());
    body.extend(offset.to_le_bytes());
    eng.message(MsgDest::All, actors.ids.get(Msg::Scenario), &body);
}

/// With mp_show_bomb_timer, sends every player the timer that now counts.
pub(crate) fn sync_bomb_timer(state: &GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi) {
    if eng.cvar_get_float(CvarRef::Handle(actors.rules.cvars.show_bomb_timer)) != 0.0 {
        let ids = actors.ids;
        actors
            .rules
            .sync_round_timer_for_all(eng, ids, actors.players, state);
    }
}

/// The bomb is a toss-movetype grenade with the C4 model and a box of (-3,-6,0) to (3,6,8), at
/// `start` with `angles`, and its owner is the planter. Its fuse is the mp_c4timer `timer`, and
/// it keeps the planter's bomb target. `oldorigin` is the floor below, where a bomb that left
/// the world comes back.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shoot_satchel_charge(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    owner: u16,
    start: [f32; 3],
    angles: [f32; 3],
    timer: i32,
    target: Option<u16>,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    hooks.plant_bomb.dispatch(
        &mut (),
        eng,
        owner,
        start,
        angles,
        |_, eng, owner, start, angles| {
            shoot_satchel_charge_port(state, eng, owner, start, angles, timer, target)
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn shoot_satchel_charge_port(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    owner: u16,
    start: [f32; 3],
    angles: [f32; 3],
    timer: i32,
    target: Option<u16>,
) -> Option<u16> {
    let bomb = eng.create_entity()?;
    let now = eng.time();
    if let Some(v) = eng.ent_mut(bomb) {
        v.movetype = MOVETYPE_TOSS;
        v.classname = "grenade".to_string();
        v.solid = SOLID_BBOX;
    }
    eng.set_model(bomb, "models/w_c4.mdl");
    eng.set_size(bomb, [-3.0, -6.0, 0.0], [3.0, 6.0, 8.0]);
    eng.set_origin(bomb, start);
    let below = [start[0], start[1], start[2] - 8192.0];
    let floor = eng.trace_line(start, below, IGNORE_MONSTERS, Some(owner));
    if let Some(v) = eng.ent_mut(bomb) {
        v.dmg = 100.0;
        v.velocity = [0.0; 3];
        v.angles = angles;
        v.owner = Some(owner);
        v.friction = 0.9;
        v.spawnflags = SF_DETONATE;
        v.oldorigin = if floor.fraction == 1.0 {
            start
        } else {
            floor.end_pos
        };
        v.nextthink = now + 0.01;
    }
    let c4 = C4 {
        blow: now + timer as f32,
        next_freq: now,
        next_freq_interval: (timer / 4) as f32,
        wave: 0,
        attenu: 0.0,
        beep: None,
        next_beep: now + 0.5,
        next_blink: now + 2.0,
        just_blew: false,
        target,
        defuser: None,
        start_defuse: false,
        next_defuse: 0.0,
        defuse_count_down: 0.0,
    };
    grenade::add_row(state, bomb, 0, GrenadeThink::C4Think, Some(c4));
    Some(bomb)
}

/// The C4 state of a grenade, if it is a planted bomb.
fn c4_of(state: &GameState, ent: u16) -> Option<C4> {
    state.grenades.get(&ent).and_then(|g| g.c4)
}

/// Changes the C4 state of a grenade that is a planted bomb.
fn update_c4(state: &mut GameState, ent: u16, change: impl FnOnce(&mut C4)) {
    if let Some(c4) = state.grenades.get_mut(&ent).and_then(|g| g.c4.as_mut()) {
        change(c4);
    }
}

/// A bomb outside the world goes back to the floor below its plant, and it thinks again in 0.01
/// seconds. The next wave is due at the interval, which shrinks by 0.9 each wave, and each wave
/// sounds its beep. The beep sounds every 1.4 seconds, and a glow sprite every 2 seconds. When the
/// fuse is out the bomb blows, and then the defuse block runs (defuse_think).
pub(crate) fn c4_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let max_speed = crate::gib::sv_maxvelocity(eng);
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    crate::grenade::cap_speed(v, max_speed);
    let inside = crate::gib::in_world(actors.hooks, eng, ent, max_speed);
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    if !inside {
        v.origin = v.oldorigin;
        if crate::items::drop_to_floor(eng, ent) > 0 {
            if let Some(v) = eng.ent_mut(ent) {
                v.velocity = [0.0; 3];
            }
        }
    }
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = now + 0.01;
    }
    let Some(c4) = c4_of(state, ent) else {
        return;
    };

    if now >= c4.next_freq {
        let shrunk = c4.next_freq_interval * 0.9;
        update_c4(state, ent, |c| {
            c.next_freq = now + c.next_freq_interval;
            c.next_freq_interval = shrunk;
            if let Some((beep, attenu, ..)) = wave_beep(c.wave) {
                c.beep = Some(beep);
                c.attenu = attenu;
            }
            c.wave += 1;
        });
        if let Some((_, _, interval, offset)) = wave_beep(c4.wave) {
            announce_flash_interval(eng, actors, interval, offset);
        }
    }

    let c4 = c4_of(state, ent).unwrap_or(c4);
    if now >= c4.next_beep {
        update_c4(state, ent, |c| c.next_beep = now + 1.4);
        if let Some(beep) = c4.beep {
            eng.emit_sound(ent, CHAN_VOICE, beep, VOL_NORM, c4.attenu, 0, PITCH_NORM);
        }
        bots::tell(state, actors, eng, News::BombBeep { bomb: ent });
    }

    if now >= c4.next_blink {
        update_c4(state, ent, |c| c.next_blink = now + 2.0);
        glow_sprite(state, eng, ent);
    }

    // A defuse that is done at this moment wins over the blow.
    let is_defused = c4.start_defuse && c4.defuser.is_some() && now >= c4.defuse_count_down;
    if now >= c4.blow && !is_defused {
        blow(state, actors, eng, ent);
    }
    defuse_think(state, actors, eng, ent);
}

/// The defuse block of C4Think. Once the count-down is over the defuse is done. Before that, a
/// defuser who is off the ground or who has not used the bomb in time cancels it, and so does the
/// blow, which comes first.
fn defuse_think(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    let Some(c4) = c4_of(state, ent) else {
        return;
    };
    let (true, Some(defuser)) = (c4.start_defuse, c4.defuser) else {
        return;
    };
    let now = eng.time();
    if now < c4.defuse_count_down {
        let on_ground = eng.ent(defuser).is_some_and(|v| v.flags & FL_ONGROUND != 0);
        if now > c4.next_defuse || !on_ground || now >= c4.blow {
            defuse_end(state, actors, eng, ent, defuser, false);
        }
    } else {
        defuse_end(state, actors, eng, ent, defuser, true);
    }
}

/// Only a CT on the ground can start to defuse, before the fuse is out. While a defuse runs, a
/// use by its defuser pushes the next defuse time half a second on.
pub(crate) fn use_bomb(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let Some(c4) = c4_of(state, ent) else {
        return;
    };
    let Some(activator) = activator else {
        return;
    };
    if !crate::questions::asked_player(actors.hooks, eng, activator) {
        return;
    }
    let now = eng.time();
    if c4.blow > 0.0 && now >= c4.blow {
        return;
    }
    let is_ct = actors
        .players
        .get(&activator)
        .is_some_and(|p| p.team == Some(Team::CounterTerrorist));
    if !is_ct {
        return;
    }
    if c4.start_defuse {
        if c4.defuser == Some(activator) {
            update_c4(state, ent, |c| c.next_defuse = now + NEXT_DEFUSE_TIME);
        }
        return;
    }
    if eng
        .ent(activator)
        .is_none_or(|v| v.flags & FL_ONGROUND == 0)
    {
        let ids = actors.ids;
        print_center(eng, ids, activator, "#C4_Defuse_Must_Be_On_Ground", &[]);
        return;
    }
    defuse_start(state, actors, eng, ent, activator);
}

/// The defuser is frozen to a speed of 1. With a defuse kit the defuse takes 5 seconds, and without
/// one 10, and the progress bar shows that time. The defuse is under way with its next use due in
/// half a second, and the bomb sounds the click.
pub(crate) fn defuse_start(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    defuser: u16,
) {
    let hooks = actors.hooks;
    hooks
        .defuse_bomb_start
        .dispatch(&mut (), eng, ent, defuser, |_, eng, ent, defuser| {
            defuse_start_port(state, actors, eng, ent, defuser)
        });
}

#[allow(clippy::too_many_arguments)]
fn defuse_start_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    defuser: u16,
) {
    crate::player::spawn::set_client_maxspeed(eng, defuser, 1.0);
    bots::tell(state, actors, eng, News::BombDefusing { player: defuser });
    let has_kit = actors.players.get(&defuser).is_some_and(|p| p.has_defuser);
    let (msg, seconds) = if has_kit {
        ("#Defusing_Bomb_With_Defuse_Kit", DEFUSE_TIME_WITH_KIT)
    } else {
        ("#Defusing_Bomb_Without_Defuse_Kit", DEFUSE_TIME_WITHOUT_KIT)
    };
    // The Begin_Bomb_Defuse log line, with the team always CT.
    let event = if has_kit {
        "Begin_Bomb_Defuse_With_Kit"
    } else {
        "Begin_Bomb_Defuse_Without_Kit"
    };
    let name = actors
        .players
        .get(&defuser)
        .map_or(String::new(), |p| p.netname.clone());
    crate::log_triggered(eng, defuser, &name, "CT", event);
    print_center(eng, actors.ids, defuser, msg, &[]);
    let now = eng.time();
    let count_down = now + seconds as f32;
    set_progress_bar_time(eng, actors.players, actors.ids, defuser, seconds as i16);
    if let Some(p) = actors.players.get_mut(&defuser) {
        p.is_defusing = true;
    }
    update_c4(state, ent, |c| {
        c.defuser = Some(defuser);
        c.start_defuse = true;
        c.next_defuse = now + NEXT_DEFUSE_TIME;
        c.defuse_count_down = count_down;
    });
    eng.emit_sound(
        ent,
        CHAN_ITEM,
        "weapons/c4_disarm.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
}

/// Releases a defuser from the freeze of a defuse (ResetMaxSpeed, m_bIsDefusing).
fn release_defuser(eng: &mut dyn EngineApi, actors: &mut Actors<'_>, defuser: u16) {
    if let Some(p) = actors.players.get(&defuser) {
        player::spawn::reset_max_speed(eng, defuser, p, actors.rules, actors.hooks);
    }
    if let Some(p) = actors.players.get_mut(&defuser) {
        p.is_defusing = false;
    }
}

/// A defused bomb whose defuser is alive is announced (BOMBDEF) and the director shows the defuser.
/// The bomb sound stops and the defuser's click plays, and the bomb is removed. The defuser is
/// released, the scenario icon is cleared, the round is checked for the defuse, and the defuser
/// gets 3 frags. The pickup message goes out, and the bomb is no longer dropped. A defuser who died
/// is only released. A defuse that did not finish is cancelled, with `#C4_Defuse_Must_Be_On_Ground`
/// when the defuser left the ground.
pub(crate) fn defuse_end(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    defuser: u16,
    defused: bool,
) {
    let hooks = actors.hooks;
    hooks.defuse_bomb_end.dispatch(
        &mut (),
        eng,
        ent,
        defuser,
        defused,
        |_, eng, ent, defuser, defused| defuse_end_port(state, actors, eng, ent, defuser, defused),
    );
}

#[allow(clippy::too_many_arguments)]
fn defuse_end_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    defuser: u16,
    defused: bool,
) {
    if !defused {
        let on_ground = eng.ent(defuser).is_some_and(|v| v.flags & FL_ONGROUND != 0);
        if !on_ground {
            print_center(
                eng,
                actors.ids,
                defuser,
                "#C4_Defuse_Must_Be_On_Ground",
                &[],
            );
        }
        release_defuser(eng, actors, defuser);
        set_progress_bar_time(eng, actors.players, actors.ids, defuser, 0);
        update_c4(state, ent, |c| {
            c.defuser = None;
            c.start_defuse = false;
            c.defuse_count_down = 0.0;
        });
        bots::tell(state, actors, eng, News::BombDefuseAborted);
        return;
    }
    if player::is_dead(eng, defuser) {
        release_defuser(eng, actors, defuser);
        update_c4(state, ent, |c| {
            c.defuser = None;
            c.start_defuse = false;
        });
        set_progress_bar_time(eng, actors.players, actors.ids, defuser, 0);
        bots::tell(state, actors, eng, News::BombDefuseAborted);
        return;
    }
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    if eng.cvar_get_float(CvarRef::Name("mp_old_bomb_defused_sound")) == 0.0 {
        crate::multiplay::end::broadcast(eng, actors.ids, "BOMBDEF");
    }
    bots::tell(state, actors, eng, News::BombDefused { player: defuser });
    let flags = 15 | DRC_FLAG_FINAL | DRC_FLAG_FACEPLAYER | DRC_FLAG_DRAMATIC;
    let mut body = vec![DIRECTOR_EVENT_LENGTH, DRC_CMD_EVENT];
    body.extend((defuser as i16).to_le_bytes());
    body.extend(0i16.to_le_bytes());
    body.extend(flags.to_le_bytes());
    eng.message(MsgDest::Spec, SVC_DIRECTOR, &body);
    // The Defused_The_Bomb log line, with the team always CT.
    let name = actors
        .players
        .get(&defuser)
        .map_or(String::new(), |p| p.netname.clone());
    crate::log_triggered(eng, defuser, &name, "CT", "Defused_The_Bomb");
    eng.emit_ambient_sound(
        ent,
        origin,
        "weapons/c4_beep5.wav",
        0.0,
        ATTN_NONE,
        SND_STOP,
        0,
    );
    eng.emit_sound(
        defuser,
        CHAN_WEAPON,
        "weapons/c4_disarmed.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
    util_remove(state, eng, ent);
    update_c4(state, ent, |c| c.just_blew = true);
    actors.rules.look_for_bomb(state);
    release_defuser(eng, actors, defuser);
    eng.message(MsgDest::All, actors.ids.get(Msg::Scenario), &[0]);
    actors.rules.bomb_defused = true;
    if actors.rules.is_multiplayer() {
        let ids = actors.ids;
        actors
            .rules
            .check_win_conditions(eng, ids, actors.players, actors.hooks);
    } else {
        crate::multiplay::check_training_win_conditions(state, actors, eng);
    }
    give_c4_frags(eng, actors, defuser);
    eng.message(MsgDest::All, actors.ids.get(Msg::BombPickup), &[]);
    actors.rules.bomb_dropped = false;
    sync_bomb_timer(state, actors, eng);
}

/// Whether a bomb is planted: a grenade is a C4. The map check is the caller's.
pub(crate) fn is_bomb_planted(state: &GameState) -> bool {
    planted_and_live(state).0
}

/// Whether a grenade is a C4, and whether one is that has not blown.
pub(crate) fn planted_and_live(state: &GameState) -> (bool, bool) {
    let bombs = state.grenades.values().filter_map(|g| g.c4.as_ref());
    bombs.fold((false, false), |(_, live), c4| {
        (true, live || !c4.just_blew)
    })
}

/// The edict of the planted bomb that InitHUD looks for, one marked for removal included.
pub(crate) fn planted_bomb(state: &GameState) -> Option<u16> {
    let (&ent, _) = state.grenades.iter().find(|(_, g)| g.c4.is_some())?;
    Some(ent)
}

/// When the planted bomb blows (m_flC4Blow), for the timer of the HUD.
/// A bomb that is marked for removal, as a defused one is, does not count.
pub(crate) fn planted_blow(state: &GameState, eng: &dyn EngineApi) -> Option<f32> {
    state.grenades.iter().find_map(|(&ent, g)| {
        let c4 = g.c4.as_ref()?;
        let v = eng.ent(ent)?;
        (v.flags & FL_KILLME == 0).then_some(c4.blow)
    })
}

/// The glow sprite of the fuse: TE_GLOWSPRITE 5 above the bomb, with the sprite, framerate 1,
/// brightness 3 and alpha 255. It is sent to the PVS.
fn glow_sprite(state: &GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
        return;
    };
    let mut body = vec![TE_GLOWSPRITE];
    body.extend(coord(origin[0]));
    body.extend(coord(origin[1]));
    body.extend(coord(origin[2] + 5.0));
    body.extend(state.c4_glow_model.to_le_bytes());
    body.extend([1, 3, 255]);
    eng.message(MsgDest::Pvs(origin), SVC_TEMPENTITY, &body);
}

/// The frags for the planter of a bomb that blows and for a defuser (mp_give_c4_frags).
fn give_c4_frags(eng: &mut dyn EngineApi, actors: &Actors<'_>, ent: u16) {
    let frags = eng.cvar_get_float(CvarRef::Name("mp_give_c4_frags")) as i32;
    crate::maprules::add_points(
        eng,
        actors.ids,
        actors.players,
        ent,
        frags,
        true,
        actors.hooks,
    );
}

/// The blow of the fuse: the scenario icon is cleared, the planter gets his frags, the pickup
/// message goes out, the bomb is no longer dropped, and it explodes in Detonate2.
fn blow(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    let owner = eng.ent(ent).and_then(|v| v.owner);
    bots::tell(state, actors, eng, News::BombExploded);
    eng.message(MsgDest::All, actors.ids.get(Msg::Scenario), &[0]);
    if let Some(owner) = owner.filter(|owner| actors.players.contains_key(owner)) {
        give_c4_frags(eng, actors, owner);
    }
    eng.message(MsgDest::All, actors.ids.get(Msg::BombPickup), &[]);
    actors.rules.bomb_dropped = false;
    grenade::set_think(state, ent, GrenadeThink::Detonate2);
}

/// The bomb explodes at the trace from 8 above it to 40 below, which ignores monsters and the bomb
/// itself. Explode2 takes the result.
pub(crate) fn detonate2(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if let Some(tr) = grenade::fuse_trace(eng, ent) {
        explode2(state, actors, eng, ent, &tr, DMG_BLAST);
    }
}

/// The bomb is hidden and intangible. The screen shakes, the round is told the target was bombed
/// (m_bTargetBombed), the bomb is marked as blown, and the win conditions are checked. Pulled out
/// of the surface, the bomb throws the four TE_SPRITEs and the sound. The radius damage is the bomb
/// radius, with the owner as the attacker, and the director gets its event. A scorch and debris are
/// left, and the bomb smokes in 0.85 seconds. Sparks fly unless the bomb is in water, and the bomb
/// target is used last.
fn explode2(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    tr: &TraceResult,
    bits: i32,
) {
    let hooks = actors.hooks;
    hooks.explode_bomb.dispatch(
        &mut (),
        eng,
        ent,
        tr.fraction,
        tr.end_pos,
        tr.plane_normal,
        bits,
        |_, eng, ent, fraction, end_pos, plane_normal, bits| {
            let tr = TraceResult {
                fraction,
                end_pos,
                plane_normal,
                ..*tr
            };
            explode2_port(state, actors, eng, ent, &tr, bits)
        },
    );
}

#[allow(clippy::too_many_arguments)]
fn explode2_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    tr: &TraceResult,
    bits: i32,
) {
    if let Some(v) = eng.ent_mut(ent) {
        v.model = String::new();
        v.solid = SOLID_NOT;
        v.takedamage = DAMAGE_NO;
    }
    let owner = eng.ent(ent).and_then(|v| v.owner);
    let damage = eng.ent(ent).map_or(0.0, |v| v.dmg);
    let bomb_radius = radius(state);
    {
        let a = &mut *actors;
        crate::effects::screen_shake(state, eng, tr.end_pos, 25.0, 150.0, 1.0, 3000.0);
        a.rules.target_bombed = true;
        update_c4(state, ent, |c| c.just_blew = true);
        a.rules.look_for_bomb(state);
        if a.rules.is_multiplayer() {
            let ids = a.ids;
            a.rules.check_win_conditions(eng, ids, a.players, a.hooks);
        } else {
            crate::multiplay::check_training_win_conditions(state, a, eng);
        }
    }
    // The round may not have ended, so its own timer is back.
    sync_bomb_timer(state, actors, eng);

    // The surface pulls the bomb out a little, and the fireballs go there.
    let Some(origin) = grenade::pull_out(eng, ent, tr) else {
        return;
    };
    let contents = eng.point_contents(origin);

    // The first sprite is 10 below the blast; the other three are scattered, with the draws x, then
    // y, then z for each.
    let scale = (((damage - 275.0) * 0.6) as i32) as u8;
    let (fireball3, fireball2, fireball) = (
        state.fireball3_model,
        state.fireball2_model,
        state.fireball_model,
    );
    sprite(
        eng,
        origin,
        [origin[0], origin[1], origin[2] - 10.0],
        fireball3,
        scale,
        150,
    );
    for (model, brightness) in [(fireball2, 150), (fireball3, 150), (fireball, 17)] {
        let at = [
            crate::plus(origin[0], eng.random_float(-512.0, 512.0)),
            crate::plus(origin[1], eng.random_float(-512.0, 512.0)),
            crate::plus(origin[2], eng.random_float(-10.0, 10.0)),
        ];
        sprite(eng, origin, at, model, scale, brightness);
    }
    eng.emit_sound(
        ent,
        CHAN_WEAPON,
        "weapons/c4_explode1.wav",
        VOL_NORM,
        0.25,
        0,
        PITCH_NORM,
    );

    // The owner is the attacker and the bomb has none.
    if let Some(v) = eng.ent_mut(ent) {
        v.owner = None;
    }
    explode::radius_damage(
        state,
        actors,
        eng,
        origin,
        ent,
        owner.unwrap_or(0),
        bomb_radius,
        bits,
    );

    // The director's event, sent to the spectators.
    let mut body = vec![9, DRC_CMD_EVENT];
    body.extend((ent as i16).to_le_bytes());
    body.extend(0i16.to_le_bytes());
    body.extend((DRC_EVENT_BOMB_EXPLODE | DRC_FLAG_FINAL).to_le_bytes());
    eng.message(MsgDest::Spec, SVC_DIRECTOR, &body);

    // A scorch, then the debris sound.
    let scorch = if eng.random_float(0.0, 1.0) < 0.5 {
        Decal::Scorch1
    } else {
        Decal::Scorch2
    };
    decal_trace(actors.hooks, state, eng, tr, scorch);
    let debris = match eng.random_long(0, 2) {
        0 => "weapons/debris1.wav",
        1 => "weapons/debris2.wav",
        _ => "weapons/debris3.wav",
    };
    eng.emit_sound(ent, CHAN_VOICE, debris, 0.55, ATTN_NORM, 0, PITCH_NORM);

    if let Some(v) = eng.ent_mut(ent) {
        v.effects |= EF_NODRAW;
    }
    grenade::set_think(state, ent, GrenadeThink::Smoke2);
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.velocity = [0.0; 3];
        v.nextthink = now + 0.85;
    }
    if contents != CONTENTS_WATER {
        let sparks = eng.random_long(0, 3);
        let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
        for _ in 0..sparks {
            crate::effects::spark_shower_create(state, eng, origin, tr.plane_normal);
        }
    }
    if let Some(target) = c4_of(state, ent).and_then(|c4| c4.target) {
        use_entity(
            state,
            actors,
            eng,
            target,
            owner,
            Some(ent),
            UseType::Toggle,
        );
    }
}

/// One TE_SPRITE of the blast: the sprite at `at`, with its scale and brightness, sent to the PAS
/// of the blast at `origin`.
fn sprite(
    eng: &mut dyn EngineApi,
    origin: [f32; 3],
    at: [f32; 3],
    model: u16,
    scale: u8,
    brightness: u8,
) {
    let mut body = vec![TE_SPRITE];
    body.extend(coord(at[0]));
    body.extend(coord(at[1]));
    body.extend(coord(at[2]));
    body.extend(model.to_le_bytes());
    body.push(scale);
    body.push(brightness);
    eng.message(MsgDest::Pas(origin), SVC_TEMPENTITY, &body);
}

/// A bomb in water bubbles (UTIL_Bubbles). Otherwise it sends the TE_SMOKE puff of scale 150 at
/// framerate 8, and it is removed.
pub(crate) fn smoke2(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(origin) = eng.ent(ent).map(|v| v.origin) else {
        return;
    };
    if eng.point_contents(origin) != CONTENTS_WATER {
        grenade::smoke_puff(state, eng, origin, origin, 150, 8);
    } else {
        grenade::bubbles(
            state,
            eng,
            origin.map(|x| x - 64.0),
            origin.map(|x| x + 64.0),
            100,
        );
    }
    util_remove(state, eng, ent);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::Tables;
    use crate::double::Double;

    /// The beep sample names the bomb has sounded, in order.
    fn beeps(eng: &Double) -> Vec<String> {
        eng.sounds.iter().map(|s| s.2.clone()).collect()
    }

    /// A planted bomb with mp_c4timer 35 beeps on its schedule and explodes at the timer. The
    /// original: the first beep is due 0.5 seconds after the plant, a beep every 1.4 seconds, the
    /// fuse blows at m_flC4Blow = plant + timer, and the blast sets m_bTargetBombed. The blast's
    /// damage reaches a player near it (RadiusDamage).
    #[test]
    fn a_planted_bomb_beeps_on_schedule_and_explodes_at_the_timer() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let mut tables = Tables::with_players(&[1, 3]);
        eng.cvar_register("mp_give_c4_frags", "3", 0);
        let origin = [100.0, 0.0, 0.0];
        let bomb = shoot_satchel_charge(
            &mut state,
            &mut eng,
            1,
            origin,
            [0.0; 3],
            35,
            None,
            &Default::default(),
        )
        .expect("a bomb entity");
        let think = |state: &mut GameState, eng: &mut Double, tables: &mut Tables, t: f32| {
            eng.set_time(t);
            let mut actors = tables.actors();
            c4_think(state, &mut actors, eng, bomb);
        };

        think(&mut state, &mut eng, &mut tables, 0.0);
        assert!(
            eng.sounds.is_empty(),
            "the first wave waits for its 0.5 s beep"
        );

        think(&mut state, &mut eng, &mut tables, 0.5);
        assert_eq!(beeps(&eng), ["weapons/c4_beep1.wav"]);

        think(&mut state, &mut eng, &mut tables, 1.9);
        assert_eq!(beeps(&eng).len(), 2, "the next beep is 1.4 s on");

        think(&mut state, &mut eng, &mut tables, 34.9);
        assert_eq!(state.grenades[&bomb].think, GrenadeThink::C4Think);

        think(&mut state, &mut eng, &mut tables, 35.0);
        assert_eq!(state.grenades[&bomb].think, GrenadeThink::Detonate2);
        assert_eq!(eng.ent(1).expect("the planter").frags, 3.0);

        crate::actors::living(&mut eng, 3);
        if let Some(v) = eng.ent_mut(3) {
            v.classname = "player".into();
            v.origin = [origin[0] + 10.0, origin[1], origin[2]];
            v.absmin = [origin[0] + 5.0, -10.0, -10.0];
            v.absmax = [origin[0] + 15.0, 10.0, 10.0];
        }
        {
            let mut actors = tables.actors();
            detonate2(&mut state, &mut actors, &mut eng, bomb);
        }
        assert!(eng
            .sent
            .iter()
            .any(|(_, kind, body)| *kind == SVC_TEMPENTITY && body.first() == Some(&TE_SPRITE)));
        assert!(tables.rules.target_bombed);
        assert!(state.grenades[&bomb].c4.is_some_and(|c| c.just_blew));
        assert!(eng.ent(3).expect("a player near the blast").health < 100.0);
    }
}
