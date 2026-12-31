//! CBaseToggle movement: the move of a brush to a point or an angle at a speed, the move-done
//! callback, and the master check that a door or button makes before it moves. Doors and buttons
//! share these.
//!
//! The row is `Toggle`, kept per edict in `GameState::toggles`. A move sets the
//! row's think (`ToggleThink`), and the row's `move_done` says what the
//! callback does, as `m_pfnCallWhenMoveDone` does.
//!
//! Float rounding: the original builds `real_t` as `float`, so the travel times here are `f32`.

use std::collections::BTreeMap;

use crate::actors::Actors;
use gs_hooks::surface::{AlertType, EngineApi, EntField, EntVars};

use crate::buttons;
use crate::doors::{self, SF_DOOR_ROTATE_X, SF_DOOR_ROTATE_Z};
use crate::entity::{EntRef, GameState};
use crate::factory::Keys;
use crate::kind::Kind;
use crate::pathtrack::{along, unrounded};
use crate::player::Player;
use crate::trigger::{self, last_value};
use crate::{functrain, plats};

/// TOGGLE_STATE. The engine's enum order: TS_AT_TOP 0, TS_AT_BOTTOM 1, TS_GOING_UP 2, TS_GOING_DOWN
/// 3.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ToggleState {
    #[default]
    AtTop,
    AtBottom,
    GoingUp,
    GoingDown,
}

/// The think a toggle has set (SetThink on a CBaseToggle). Doors and buttons
/// add their own thinks in later steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToggleThink {
    LinearMoveDone,
    AngularMoveDone,
    /// CBaseDoor::DoorGoDown, the wait of a door that is open.
    DoorGoDown,
    /// CBaseButton::ButtonSpark, the sparks of a button that sparks when off.
    ButtonSpark,
    /// CBaseButton::ButtonReturn, after the wait of a button that is pressed.
    ButtonReturn,
    /// CFuncPlat::CallGoDown, the wait of a func_plat at the top.
    PlatCallGoDown,
    /// CFuncTrackChange::Find, the search for the tracks and the train.
    TrackChangeFind,
    /// CFuncTrain::Next, the move of a func_train to its next path_corner.
    FuncTrainNext,
    /// CGunTarget::Start, the start of a func_guntarget that starts on.
    GunTargetStart,
    /// CGunTarget::Next, the move of a func_guntarget to its next path_corner.
    GunTargetNext,
}

/// m_pfnCallWhenMoveDone as a value. The variants are the callbacks the
/// classes set; each is a method of its class and runs at the end of a move.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MoveDone {
    #[default]
    None,
    /// CBaseDoor::DoorHitTop, the end of an opening move.
    DoorHitTop,
    /// CBaseDoor::DoorHitBottom, the end of a closing move.
    DoorHitBottom,
    /// CBaseButton::TriggerAndWait, the end of a button's move in.
    ButtonTriggerAndWait,
    /// CBaseButton::ButtonBackHome, the end of a button's move out.
    ButtonBackHome,
    /// CFuncPlat::CallHitTop, the end of a plat's move up, by the plat's class.
    PlatHitTop,
    /// CFuncPlat::CallHitBottom, the end of a plat's move down, by the plat's class.
    PlatHitBottom,
    /// CFuncTrain::Wait, the arrival of a func_train at a path_corner.
    FuncTrainWait,
    /// CGunTarget::Wait, the arrival of a func_guntarget at a path_corner.
    GunTargetWait,
}

/// A CBaseToggle's state: the fields of `CBaseToggle` that the movement reads.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Toggle {
    pub(crate) state: ToggleState,
    /// The think set by the last move. `None` when no move is pending.
    pub(crate) think: Option<ToggleThink>,
    /// m_pfnCallWhenMoveDone.
    pub(crate) move_done: MoveDone,
    /// m_vecFinalDest: where a linear move ends.
    pub(crate) final_dest: [f32; 3],
    /// m_vecFinalAngle: where an angular move ends.
    pub(crate) final_angle: [f32; 3],
    /// m_sMaster: the targetname of the multisource that locks the brush, if the map set one.
    pub(crate) master: Option<String>,
    /// m_hActivator: the entity that started the move, as a reference.
    pub(crate) activator: Option<EntRef>,
}

/// The QuakeEd up and down angles, (0 -1 0) and (0 -2 0), are the two straight directions. Any
/// other angle is the forward vector of the angles. The angles are then zeroed, as the original
/// does.
pub(crate) fn set_movedir(eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.movedir = match v.angles {
        [0.0, -1.0, 0.0] => [0.0, 0.0, 1.0],
        [0.0, -2.0, 0.0] => [0.0, 0.0, -1.0],
        angles => crate::make_vectors(angles)[0],
    };
    v.angles = [0.0; 3];
}

/// A master (FCAP_MASTER) is a multisource or a game_team_master, found by targetname. A
/// multisource is triggered when all its inputs are on; a game_team_master answers its
/// TeamMatch for `activator`. A name with no entity, or an entity that is not a master,
/// counts as triggered, and the console says so.
pub(crate) fn master_triggered(
    state: &GameState,
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    master: &str,
    activator: Option<u16>,
) -> bool {
    let found = eng
        .find_entity_by_string(None, EntField::TargetName, master)
        .filter(|&ent| ent != 0);
    if let Some(ent) = found {
        match (state.kind(ent), state.multisources.get(&ent)) {
            (Some(Kind::MultiSource), Some(row)) => {
                return trigger::multisource_is_triggered(row, &state.global_state, eng, ent);
            }
            (Some(Kind::GameTeamMaster), _) => {
                return crate::maprules::team_master_triggered(state, players, eng, ent, activator);
            }
            _ => {}
        }
    }
    eng.alert_message(AlertType::Console, b"Master was null or not a master!\n");
    true
}

/// A brush with no master is never locked. The master is asked for m_hActivator.
pub(crate) fn is_locked_by_master(
    state: &GameState,
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> bool {
    let Some(toggle) = state.toggles.get(&ent) else {
        return false;
    };
    let Some(master) = toggle.master.as_deref() else {
        return false;
    };
    let activator = toggle.activator.and_then(|r| r.get(eng));
    !master_triggered(state, players, eng, master, activator)
}

/// SetThink of a toggle, which also takes the place of a SUB_Remove that waits.
pub(crate) fn set_think(state: &mut GameState, ent: u16, think: Option<ToggleThink>) {
    state.toggles.entry(ent).or_default().think = think;
    state.removing.remove(&ent);
}

/// Sets the velocity so the brush reaches `dest` in the time its distance
/// takes at `speed`, and sets the think that ends the move. A brush already at
/// `dest` ends at once.
pub(crate) fn linear_move(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    dest: [f32; 3],
    speed: f32,
) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (origin, ltime) = (v.origin, v.ltime);
    let row = state.toggles.entry(ent).or_default();
    row.final_dest = dest;
    if dest == origin {
        linear_move_done(state, actors, eng, ent);
        return;
    }
    // The release build rounds only what it stores, so not even the scale that the original makes a
    // float.
    let delta = unrounded(dest, origin);
    let travel = length_f64(delta) / f64::from(speed);
    set_think(state, ent, Some(ToggleThink::LinearMoveDone));
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = (f64::from(ltime) + travel) as f32;
        v.velocity = delta.map(|d| (d * (1.0 / travel)) as f32);
    }
}

/// Puts the brush at its final point, stops it, and runs the move-done callback.
pub(crate) fn linear_move_done(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let dest = state.toggles.entry(ent).or_default().final_dest;
    eng.set_origin(ent, dest);
    if let Some(v) = eng.ent_mut(ent) {
        v.velocity = [0.0; 3];
        v.nextthink = -1.0;
    }
    run_move_done(state, actors, eng, ent);
}

/// The angular twin of `linear_move`: the avelocity turns the brush to
/// `dest_angle` in the time the angle distance takes at `speed`.
pub(crate) fn angular_move(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    dest_angle: [f32; 3],
    speed: f32,
) {
    let Some(v) = eng.ent(ent) else {
        return;
    };
    let (angles, ltime) = (v.angles, v.ltime);
    state.toggles.entry(ent).or_default().final_angle = dest_angle;
    if angles == dest_angle {
        angular_move_done(state, actors, eng, ent);
        return;
    }
    let delta = unrounded(dest_angle, angles);
    let travel = length_f64(delta) / f64::from(speed);
    set_think(state, ent, Some(ToggleThink::AngularMoveDone));
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = (f64::from(ltime) + travel) as f32;
        v.avelocity = delta.map(|d| (d / travel) as f32);
    }
}

/// Sets the final angle,
/// stops the turn, and runs the move-done callback.
pub(crate) fn angular_move_done(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let angle = state.toggles.entry(ent).or_default().final_angle;
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = angle;
        v.avelocity = [0.0; 3];
        v.nextthink = -1.0;
    }
    run_move_done(state, actors, eng, ent);
}

/// Runs the think a toggle set. Called before the class match in `Game::think`,
/// because a toggle's think is on its row, not on its class.
pub(crate) fn think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(think) = state.toggles.get(&ent).and_then(|t| t.think) else {
        return;
    };
    match think {
        ToggleThink::LinearMoveDone => linear_move_done(state, actors, eng, ent),
        ToggleThink::AngularMoveDone => angular_move_done(state, actors, eng, ent),
        ToggleThink::DoorGoDown => doors::door_go_down(state, actors, eng, ent),
        ToggleThink::ButtonSpark => buttons::button_spark(eng, ent),
        ToggleThink::ButtonReturn => buttons::button_return(state, actors, eng, ent),
        ToggleThink::PlatCallGoDown => plats::go_down(state, actors, eng, ent),
        ToggleThink::TrackChangeFind => plats::track_change_find(state, actors, eng, ent),
        ToggleThink::FuncTrainNext => functrain::train_next(state, actors, eng, ent),
        ToggleThink::GunTargetStart => functrain::gun_target_start(state, actors, eng, ent),
        ToggleThink::GunTargetNext => functrain::gun_target_next(state, actors, eng, ent),
    }
}

/// The keys that each CBaseToggle class shares (CBaseToggle::KeyValue): `master`, the targetname of
/// the multisource that locks the brush, and CBaseDelay's `delay` and `killtarget`. An empty
/// `master` is no master.
pub(crate) fn read_keys(state: &mut GameState, ent: u16, keys: &Keys) {
    if let Some(master) = last_value(keys, "master").filter(|v| !v.is_empty()) {
        state.toggles.entry(ent).or_default().master = Some(master.to_string());
    }
    trigger::read_delay(state, ent, keys);
}

/// The axis a rotating door turns about: Z
/// with `ROTATE_Z`, X with `ROTATE_X`, and Y otherwise.
pub(crate) fn axis_dir(eng: &mut dyn EngineApi, ent: u16) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    v.movedir = if v.spawnflags & SF_DOOR_ROTATE_Z != 0 {
        [0.0, 0.0, 1.0]
    } else if v.spawnflags & SF_DOOR_ROTATE_X != 0 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
}

/// The angle between two points
/// about the axis that `flags` picks (Z with `SF_DOOR_ROTATE_Z`, X with
/// `SF_DOOR_ROTATE_X`, Y otherwise).
pub(crate) fn axis_delta(flags: i32, from: [f32; 3], to: [f32; 3]) -> f32 {
    if flags & doors::SF_DOOR_ROTATE_Z != 0 {
        from[2] - to[2]
    } else if flags & doors::SF_DOOR_ROTATE_X != 0 {
        from[0] - to[0]
    } else {
        from[1] - to[1]
    }
}

/// Calls the move-done callback of the row, if it has one.
fn run_move_done(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let done = state
        .toggles
        .get(&ent)
        .map(|t| t.move_done)
        .unwrap_or_default();
    match done {
        MoveDone::None => {}
        MoveDone::DoorHitTop => doors::door_hit_top(state, actors, eng, ent),
        MoveDone::DoorHitBottom => doors::door_hit_bottom(state, actors, eng, ent),
        MoveDone::ButtonTriggerAndWait => buttons::trigger_and_wait(state, actors, eng, ent),
        MoveDone::ButtonBackHome => buttons::back_home(state, actors, eng, ent),
        MoveDone::PlatHitTop => plats::hit_top(state, actors, eng, ent),
        MoveDone::PlatHitBottom => plats::hit_bottom(state, actors, eng, ent),
        MoveDone::FuncTrainWait => functrain::train_wait(state, actors, eng, ent),
        MoveDone::GunTargetWait => functrain::gun_target_wait(state, actors, eng, ent),
    }
}

/// Vector::Length stored to a float: the double length, rounded once.
pub(crate) fn length(v: [f32; 3]) -> f32 {
    length_f64(v) as f32
}

/// Vector::Length as the x87 build has it. It is inlined, so the squares, the sum and the root stay
/// in registers, and only the expression that reads the length rounds it. With `unrounded` it is
/// `(a - b).Length`, whose difference is not rounded either.
pub(crate) fn length_f64(v: [impl Into<f64>; 3]) -> f64 {
    let [x, y, z] = v.map(Into::into);
    (x * x + y * y + z * z).sqrt()
}

/// Vector::Length2D: `length_f64` of x and y only.
pub(crate) fn length_2d_f64([x, y, _]: [impl Into<f64>; 3]) -> f64 {
    length_f64([x.into(), y.into(), 0.0])
}

/// Where a brush that moves along its movedir ends: its size away less 2 (the engine grows boxes
/// by 1 each way) and less the `lip`. Doors and buttons have this expression in their Spawn, and
/// the release build rounds only the result.
pub(crate) fn end_position(v: &EntVars, lip: f32) -> [f32; 3] {
    let dir = v.movedir.map(f64::from);
    let side = |i: usize| (dir[i] * (f64::from(v.size[i]) - 2.0)).abs();
    along(v.origin, dir, side(0) + side(1) + side(2) - f64::from(lip))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::entity::MultiSource;

    /// A brush at `origin` that was spawned at `ltime`.
    fn brush(eng: &mut Double, origin: [f32; 3], ltime: f32) -> u16 {
        let e = eng.create_entity().expect("a slot");
        let v = eng.ent_mut(e).expect("the slot exists");
        v.origin = origin;
        v.ltime = ltime;
        e
    }

    /// LinearMove 100 units up at speed 50 takes 2 s: the velocity is 50 up, and the think is due
    /// at ltime + 2. LinearMoveDone then puts the brush at the destination and stops it.
    #[test]
    fn linear_move_takes_the_distance_over_the_speed_then_stops_at_the_dest() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let e = brush(&mut eng, [0.0; 3], 10.0);
        linear_move(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            [0.0, 0.0, 100.0],
            50.0,
        );
        let v = eng.ent(e).expect("brush");
        assert_eq!(v.velocity, [0.0, 0.0, 50.0]);
        assert_eq!(v.nextthink, 12.0);
        assert_eq!(
            state.toggles.get(&e).and_then(|t| t.think),
            Some(ToggleThink::LinearMoveDone)
        );

        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        let v = eng.ent(e).expect("brush");
        assert_eq!(v.origin, [0.0, 0.0, 100.0]);
        assert_eq!(v.velocity, [0.0; 3]);
        assert_eq!(v.nextthink, -1.0);
    }

    /// A brush already at its destination is done at once.
    #[test]
    fn linear_move_to_where_the_brush_is_ends_at_once() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let e = brush(&mut eng, [5.0, 6.0, 7.0], 1.0);
        linear_move(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            [5.0, 6.0, 7.0],
            50.0,
        );
        let v = eng.ent(e).expect("brush");
        assert_eq!(v.velocity, [0.0; 3]);
        assert_eq!(v.nextthink, -1.0);
    }

    /// AngularMove 90 degrees of yaw at 45 takes 2 s, so avelocity is 45 yaw. AngularMoveDone sets
    /// the final angle and stops the turn.
    #[test]
    fn angular_move_turns_the_brush_over_the_speed_then_sets_the_angle() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let e = brush(&mut eng, [0.0; 3], 3.0);
        angular_move(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            [0.0, 90.0, 0.0],
            45.0,
        );
        let v = eng.ent(e).expect("brush");
        assert_eq!(v.avelocity, [0.0, 45.0, 0.0]);
        assert_eq!(v.nextthink, 5.0);

        think(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
        );
        let v = eng.ent(e).expect("brush");
        assert_eq!(v.angles, [0.0, 90.0, 0.0]);
        assert_eq!(v.avelocity, [0.0; 3]);
        assert_eq!(v.nextthink, -1.0);
    }

    /// `real_t` keeps this travel time in double until `nextthink` is stored;
    /// doing the division in float lands on the adjacent f32 value.
    #[test]
    fn moves_round_the_double_travel_time_only_when_storing_entvars() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let e = brush(&mut eng, [0.0; 3], 0.0);
        let distance = f32::from_bits(0x3f96_017e);
        let speed = f32::from_bits(0x3ff3_2bc5);
        linear_move(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            e,
            [distance, 1.0, 1.0],
            speed,
        );
        let expected = (length_f64([distance, 1.0, 1.0]) / f64::from(speed)) as f32;
        let float = (distance * distance + 2.0f32).sqrt() / speed;
        assert_ne!(expected.to_bits(), float.to_bits());
        assert_eq!(
            eng.ent(e).expect("brush").nextthink.to_bits(),
            expected.to_bits()
        );

        // AngularMove keeps the same double travel time.
        let r = brush(&mut eng, [0.0; 3], 0.0);
        angular_move(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            r,
            [distance, 1.0, 1.0],
            speed,
        );
        assert_eq!(
            eng.ent(r).expect("brush").nextthink.to_bits(),
            expected.to_bits()
        );
    }

    /// A master is locked until its multisource has every input on. A name with no multisource
    /// behind it does not lock.
    #[test]
    fn a_master_locks_its_brush_until_all_its_inputs_are_on() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let e = brush(&mut eng, [0.0; 3], 0.0);
        let m = brush(&mut eng, [0.0; 3], 0.0);
        eng.ent_mut(m).expect("master").targetname = "gate".to_string();
        state.set_kind(m, Kind::MultiSource);
        state.multisources.insert(
            m,
            MultiSource {
                entities: Vec::new(),
                triggered: vec![true, false],
                globalstate: None,
            },
        );
        state.toggles.entry(e).or_default().master = Some("gate".to_string());
        assert!(is_locked_by_master(&state, &BTreeMap::new(), &mut eng, e));

        state.multisources.get_mut(&m).expect("row").triggered[1] = true;
        assert!(!is_locked_by_master(&state, &BTreeMap::new(), &mut eng, e));

        state.toggles.entry(e).or_default().master = Some("nobody".to_string());
        assert!(!is_locked_by_master(&state, &BTreeMap::new(), &mut eng, e));
    }

    /// A game_team_master as a master answers TeamMatch for m_hActivator
    /// (CGameTeamMaster::IsTriggered): only a player of its team opens the brush, so no activator
    /// and an activator that is no player leave it locked.
    #[test]
    fn a_team_master_locks_a_brush_with_no_activator() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        let e = brush(&mut eng, [0.0; 3], 0.0);
        let m = brush(&mut eng, [0.0; 3], 0.0);
        eng.ent_mut(m).expect("master").targetname = "team".to_string();
        state.set_kind(m, Kind::GameTeamMaster);
        state.map_rules.insert(
            m,
            crate::maprules::Rule {
                master: None,
                data: crate::maprules::RuleData::TeamMaster {
                    team_index: 2,
                    trigger: crate::kind::UseType::Off,
                },
            },
        );
        state.toggles.entry(e).or_default().master = Some("team".to_string());
        assert!(is_locked_by_master(&state, &BTreeMap::new(), &mut eng, e));

        let a = brush(&mut eng, [0.0; 3], 0.0);
        state.toggles.entry(e).or_default().activator = EntRef::new(&eng, a);
        assert!(is_locked_by_master(&state, &BTreeMap::new(), &mut eng, e));

        let mut tables = crate::actors::Tables::with_players(&[1]);
        crate::actors::living(&mut eng, 1);
        state.toggles.entry(e).or_default().activator = EntRef::new(&eng, 1);
        for (team, locked) in [
            (crate::player::Team::Terrorist, true),
            (crate::player::Team::CounterTerrorist, false),
        ] {
            tables.players.get_mut(&1).expect("player").team = Some(team);
            let got = is_locked_by_master(&state, &tables.players, &mut eng, e);
            assert_eq!(got, locked, "{team:?}");
        }
    }

    /// SetMovedir: the QuakeEd up and down angles give straight directions, and any other angle
    /// gives its forward vector. The angles are then zero.
    #[test]
    fn set_movedir_reads_the_quake_up_and_down_angles_then_the_forward_vector() {
        let mut eng = Double::new(16);
        let e = brush(&mut eng, [0.0; 3], 0.0);
        eng.ent_mut(e).expect("brush").angles = [0.0, -1.0, 0.0];
        set_movedir(&mut eng, e);
        let v = eng.ent(e).expect("brush");
        assert_eq!(v.movedir, [0.0, 0.0, 1.0]);
        assert_eq!(v.angles, [0.0; 3]);

        eng.ent_mut(e).expect("brush").angles = [0.0, -2.0, 0.0];
        set_movedir(&mut eng, e);
        assert_eq!(eng.ent(e).expect("brush").movedir, [0.0, 0.0, -1.0]);

        eng.ent_mut(e).expect("brush").angles = [0.0, 90.0, 0.0];
        set_movedir(&mut eng, e);
        let m = eng.ent(e).expect("brush").movedir;
        assert!(m[0].abs() < 1e-5 && (m[1] - 1.0).abs() < 1e-5 && m[2].abs() < 1e-5);
    }
}
