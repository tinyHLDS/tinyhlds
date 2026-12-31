//! What an improved hostage wants: to follow a player, wait at home, retreat, or make a break for a
//! rescue zone.

use gs_nav::{
    find_nearby_hiding_spot, find_nearby_retreat_spot, ground_height, is_spot_occupied, AreaId,
    STEP_HEIGHT,
};

use super::animate::{
    Countdown, ACT_FOLLOW_IDLE, ACT_FOLLOW_IDLE_FIDGET, ACT_FOLLOW_IDLE_SCARED, ACT_IDLE_FIDGET,
    ACT_IDLE_SCARED, ACT_IDLE_SNEAKY, ACT_IDLE_SNEAKY_FIDGET, ACT_NO, ACT_RESET, ACT_WAVE, ACT_YES,
};
use super::improv::{direction, Runner, Scare};
use crate::bots::Level;
use crate::consts::{DEAD_NO, IGNORE_MONSTERS};
use crate::pathtrack::unrounded;
use crate::player::{Joining, Team};
use crate::toggle::{length_2d_f64, length_f64};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    Follow,
    Retreat,
    Escape,
}

/// The child state machine inside HostageEscapeState.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EscapeChild {
    ToCover,
    LookAround,
}

/// The result the idle state last received from its move-to state machine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum IdleMove {
    #[default]
    NotMoving,
    Moving,
    MoveDone,
    MoveFailed,
}

/// HostageStateMachine with the members of HostageFollowState
#[derive(Debug, Default, PartialEq)]
pub(super) struct Behavior {
    state: Option<State>,
    leader: Option<u16>,
    last_leader_pos: [f32; 3],
    is_waiting: bool,
    stop_range: f32,
    make_way_timer: Countdown,
    impatient_timer: Countdown,
    repath_timer: Countdown,
    is_waiting_for_friend: bool,
    wait_for_friend_timer: Countdown,
    wave_timer: Countdown,
    flee_timer: Countdown,
    disagree_timer: Countdown,
    escape_timer: Countdown,
    ask_timer: Countdown,
    intimidated_since: Option<f32>,
    plead_timer: Countdown,
    idle_move: IdleMove,
    must_flee: bool,
    escape_child: Option<EscapeChild>,
    can_escape: bool,
    cover_can_escape: bool,
    rescue_goal: [f32; 3],
    escape_spot: [f32; 3],
    look_around_timer: Countdown,
    run_timer: Countdown,
}

impl Behavior {
    /// CHostageImprov::IsFollowing: it follows `leader`, or anybody.
    pub(super) fn is_following(&self, leader: Option<u16>) -> bool {
        self.state == Some(State::Follow) && (leader.is_none() || self.leader == leader)
    }

    /// CHostageImprov::GetFollowLeader, of a hostage that follows.
    pub(super) fn leader(&self) -> Option<u16> {
        self.leader.filter(|_| self.state == Some(State::Follow))
    }

    pub(super) fn is_escaping(&self) -> bool {
        self.state == Some(State::Escape)
    }

    /// HostageIdleState::OnInjury.
    pub(super) fn on_injury(&mut self) {
        if self.state == Some(State::Idle) {
            self.flee_timer.invalidate();
            self.must_flee = true;
        }
    }
}

impl Runner<'_, '_> {
    /// The EyePosition of `ent`, as its listeners answer it.
    fn eyes_of(&mut self, ent: u16) -> Option<[f32; 3]> {
        let v = self.eng.ent(ent)?;
        let own = [0, 1, 2].map(|i| v.origin[i] + v.view_ofs[i]);
        Some(crate::questions::eye_position(
            self.actors.hooks,
            self.eng,
            ent,
            own,
        ))
    }

    /// SimpleStateMachine::SetState, simple_state_machine.h
    /// The new state is the state only when it has started.
    fn set_state(&mut self, new: State) {
        match self.it.behavior.state {
            Some(State::Follow) => self.stop_following(),
            // HostageIdleState::OnExit
            Some(State::Idle) => {
                self.stand_up();
                self.clear_face_to();
            }
            // HostageEscapeState::OnExit.
            Some(State::Escape) => self.run(),
            Some(State::Retreat) => {}
            None => {}
        }
        match new {
            State::Follow => self.start_following(),
            // HostageIdleState::OnEnter
            State::Idle => {
                let idle = &mut self.it.behavior;
                idle.idle_move = IdleMove::MoveDone;
                idle.flee_timer.invalidate();
                idle.must_flee = false;
            }
            // HostageRetreatState::OnEnter.
            State::Retreat => {
                let goal = self.h().map_or([0.0; 3], |hostage| hostage.start_origin);
                self.walk();
                self.move_to(goal);
            }
            State::Escape => self.start_escape(),
        }
        self.it.behavior.state = Some(new);
    }

    /// The end of OnReset: no state, and then the idle one.
    pub(super) fn behavior_reset(&mut self) {
        self.it.behavior.state = None;
        self.idle();
    }

    /// CHostageImprov::Idle
    pub(super) fn idle(&mut self) {
        self.set_state(State::Idle);
    }

    /// CHostageImprov::Follow
    pub(super) fn follow(&mut self, leader: u16) {
        self.it.behavior.leader = Some(leader);
        self.set_state(State::Follow);
    }

    /// CHostageImprov::Retreat.
    pub(super) fn retreat(&mut self) {
        self.set_state(State::Retreat);
    }

    /// CHostageImprov::Escape.
    pub(super) fn escape(&mut self) {
        self.set_state(State::Escape);
    }

    /// The improved part of CHostage::Use. True when the hostage follows `ct`.
    pub(super) fn on_use(&mut self, ct: u16) -> bool {
        let stops = self.it.behavior.leader() == Some(ct);
        if stops {
            self.agree();
            self.idle();
            self.chatter(super::improv::Chatter::StopFollow, true);
        } else {
            self.follow(ct);
        }
        !stops
    }

    pub(super) fn agree(&mut self) {
        self.it.animate.reset();
        self.add_sequence(ACT_YES, -1.0, 1.0);
    }

    pub(super) fn update_behavior(&mut self) {
        match self.it.behavior.state {
            Some(State::Idle) => self.update_idle(),
            Some(State::Follow) => self.update_following(),
            Some(State::Retreat) => self.update_retreat(),
            Some(State::Escape) => self.update_escape(),
            None => {}
        }
    }

    /// HostageStateMachine::OnMoveToSuccess.
    pub(super) fn on_move_to_success(&mut self) {
        if self.it.behavior.state == Some(State::Idle) {
            self.it.behavior.idle_move = IdleMove::MoveDone;
        }
    }

    /// HostageStateMachine::OnMoveToFailure.
    pub(super) fn on_move_to_failure(&mut self) {
        match self.it.behavior.state {
            Some(State::Idle) => self.it.behavior.idle_move = IdleMove::MoveFailed,
            Some(State::Escape) if self.it.behavior.escape_child == Some(EscapeChild::ToCover) => {
                self.look_around()
            }
            Some(State::Escape | State::Follow | State::Retreat) | None => {}
        }
    }

    pub(super) fn update_stationary_animation(&mut self) {
        let state = self.it.behavior.state;
        match state {
            Some(State::Follow) => {
                if self.is_scared() {
                    self.update_idle_activity(ACT_FOLLOW_IDLE_SCARED, ACT_RESET);
                } else {
                    self.update_idle_activity(ACT_FOLLOW_IDLE, ACT_FOLLOW_IDLE_FIDGET);
                }
            }
            // HostageIdleState::UpdateStationaryAnimation
            Some(State::Idle) if self.is_scared() => match self.scare_intensity() {
                Scare::Terrified => self.afraid(),
                Scare::Nervous | Scare::Scared => {
                    self.update_idle_activity(ACT_IDLE_SCARED, ACT_RESET)
                }
            },
            Some(State::Idle) => {
                if self.is_at_home() {
                    self.update_idle_activity(crate::player::anim::ACT_IDLE, ACT_IDLE_FIDGET);
                } else {
                    self.update_idle_activity(ACT_IDLE_SNEAKY, ACT_IDLE_SNEAKY_FIDGET);
                }
            }
            Some(State::Retreat | State::Escape) | None => {}
        }
    }

    /// It only matters whether there is one.
    fn update_idle(&mut self) {
        let active_players = self.actors.players.iter().any(|(&ent, player)| {
            !player.netname.is_empty()
                && player.team.is_some()
                && player.joining == Joining::Joined
                && !crate::multiplay::is_dormant(&*self.eng, ent)
        });
        if !active_players {
            return;
        }

        let must_flee = self.it.behavior.must_flee;
        if must_flee
            || (self.is_scared()
                && !self.is_terrorist_nearby()
                && self.it.behavior.idle_move != IdleMove::Moving)
        {
            if !must_flee && self.scare_intensity() == Scare::Terrified {
                self.it.behavior.must_flee = true;
            }
            let scary_enough = self.scare_intensity() != Scare::Nervous;
            let may_choose_spot = self.scare_intensity() == Scare::Terrified
                || self.it.behavior.must_flee
                || (self.it.behavior.flee_timer.is_elapsed(self.now) && scary_enough);
            if may_choose_spot {
                let flee_time = self.eng.random_float(10.0, 20.0) as f32;
                self.it.behavior.flee_timer.start(self.now, flee_time);
                if !self.it.behavior.must_flee
                    && self.time_since_last_saw(Team::Terrorist) > 5.0
                    && self.eng.random_float(0.0, 100.0) < 33.3
                {
                    self.it.behavior.must_flee = true;
                }
                if self.it.behavior.must_flee {
                    self.it.behavior.must_flee = false;
                    if let Some(spot) = self.nearby_retreat_spot() {
                        self.move_to(spot);
                        self.run();
                        self.it.behavior.idle_move = IdleMove::Moving;
                        if self.scare_intensity() == Scare::Terrified {
                            self.frighten(Scare::Scared);
                        }
                        return;
                    }
                }
            }
        }

        if self.it.behavior.idle_move != IdleMove::NotMoving && self.is_at_move_goal(20.0) {
            self.it.behavior.idle_move = IdleMove::NotMoving;
            self.stop();
            self.face_outwards();
            if self.is_scared() && !self.is_at_home() && self.eng.random_float(0.0, 100.0) <= 33.3 {
                self.crouch();
            }
            return;
        }
        if self.it.behavior.idle_move == IdleMove::Moving {
            self.run();
            return;
        }
        if !self.is_at_move_goal(75.0) {
            self.walk();
            self.it.behavior.idle_move = IdleMove::Moving;
            return;
        }

        let rescuer = self.closest_visible_player(Team::CounterTerrorist);
        let captor = self.closest_visible_player(Team::Terrorist);
        if let Some(rescuer) = rescuer {
            if let Some(eyes) = self.eyes_of(rescuer) {
                self.look_at(eyes);
            }
            self.stop();
            if let Some(captor) = captor {
                let captor_origin = self.eng.ent(captor).map_or([0.0; 3], |v| v.origin);
                if length_f64(unrounded(self.centroid(), captor_origin)) < 700.0 {
                    if self.is_any_player_looking_at_me(Team::Terrorist, 0.95) {
                        if let Some(eyes) = self.eyes_of(captor) {
                            self.look_at(eyes);
                        }
                    } else {
                        let rescuer_origin = self.eng.ent(rescuer).map_or([0.0; 3], |v| v.origin);
                        if self
                            .eng
                            .trace_line(
                                rescuer_origin,
                                captor_origin,
                                IGNORE_MONSTERS | gs_nav::IGNORE_GLASS,
                                Some(captor),
                            )
                            .fraction
                            != 1.0
                            && self.it.behavior.disagree_timer.is_elapsed(self.now)
                        {
                            self.disagree();
                            let wait = self.eng.random_float(2.0, 4.0) as f32;
                            self.it.behavior.disagree_timer.start(self.now, wait);
                        }
                    }
                    return;
                }
            } else if !self.actors.rules.is_round_over()
                && self.it.behavior.ask_timer.is_elapsed(self.now)
            {
                let rescuer_origin = self.eng.ent(rescuer).map_or([0.0; 3], |v| v.origin);
                if length_f64(unrounded(rescuer_origin, self.centroid())) < 200.0
                    && self.is_player_looking_at_me(rescuer, 0.99)
                {
                    let say = if self.is_terrorist_nearby() {
                        super::improv::Chatter::WarnNearby
                    } else {
                        super::improv::Chatter::PleaseRescueMe
                    };
                    self.chatter(say, false);
                    let wait = self.eng.random_float(3.0, 10.0) as f32;
                    self.it.behavior.ask_timer.start(self.now, wait);
                }
            }
            let rescuer_origin = self.eng.ent(rescuer).map_or([0.0; 3], |v| v.origin);
            if self.it.behavior.wave_timer.is_elapsed(self.now)
                && length_f64(unrounded(rescuer_origin, self.feet())) > 250.0
            {
                self.stop();
                self.wave();
                if let Some(eyes) = self.eyes_of(rescuer) {
                    self.look_at(eyes);
                }
                self.it.behavior.idle_move = IdleMove::NotMoving;
                self.chatter(super::improv::Chatter::CallToRescuer, false);
                let wait = self.eng.random_float(10.0, 20.0) as f32;
                self.it.behavior.wave_timer.start(self.now, wait);
            }
        } else if let Some(captor) = captor {
            let captor_origin = self.eng.ent(captor).map_or([0.0; 3], |v| v.origin);
            if let Some(eyes) = self.eyes_of(captor) {
                self.look_at(eyes);
            }
            self.stop();
            if length_f64(unrounded(captor_origin, self.centroid())) < 200.0
                && self.is_player_looking_at_me(captor, 0.99)
            {
                let idle = &mut self.it.behavior;
                idle.intimidated_since.get_or_insert(self.now);
                if !self.is_scared() {
                    self.frighten(Scare::Nervous);
                }
                if self
                    .it
                    .behavior
                    .intimidated_since
                    .is_some_and(|since| self.now - since > 1.0)
                    && self.it.behavior.plead_timer.is_elapsed(self.now)
                {
                    self.chatter(super::improv::Chatter::Intimidated, true);
                    let wait = self.eng.random_float(10.0, 20.0) as f32;
                    self.it.behavior.plead_timer.start(self.now, wait);
                }
                if !self.is_at_home() {
                    self.chatter(super::improv::Chatter::Retreat, true);
                    self.retreat();
                }
            } else {
                self.it.behavior.intimidated_since = None;
            }
        } else {
            self.clear_look_at();
            let pushback = 60.0 - self.aggression() * 5.0;
            if self.state.bots.elapsed_round_time(self.now) > f64::from(pushback)
                && self.it.behavior.escape_timer.is_elapsed(self.now)
            {
                self.it.behavior.escape_timer.start(self.now, 5.0);
                let wait = 15.0 - self.aggression() * 3.0;
                if self.time_since_last_saw(Team::Terrorist) > wait
                    && self.time_since_last_saw(Team::CounterTerrorist) > wait
                {
                    if self.is_terrorist_nearby() {
                        self.it.behavior.escape_timer.start(self.now, wait);
                    } else {
                        self.escape();
                    }
                }
            }
        }
    }

    fn wave(&mut self) {
        self.perform(super::animate::Performance::Waving, ACT_WAVE, (-1.0, 1.0));
    }

    fn disagree(&mut self) {
        if self.it.animate.performance != super::animate::Performance::Disagreeing {
            self.it.animate.reset();
            let rate = self.eng.random_float(1.5, 3.0) as f32;
            self.add_sequence(ACT_NO, -1.0, rate);
        }
    }

    /// FindNearbyRetreatSpot, used by HostageIdleState when it commits to flee.
    fn nearby_retreat_spot(&mut self) -> Option<[f32; 3]> {
        let area = self.last_known_area()?;
        let feet = self.feet();
        let bots = &mut self.state.bots;
        let map = &mut bots.map;
        let mut level = Level::of(self.eng, &bots.phrases);
        let spot = find_nearby_retreat_spot(
            &mut map.search,
            &map.nav,
            None,
            feet,
            area,
            500.0,
            1,
            false,
            &mut level,
        )?;
        Some(map.nav[spot].pos)
    }

    fn update_retreat(&mut self) {
        if self.is_at_home() {
            self.stop();
            self.idle();
            return;
        }
        if let Some(player) = self.closest_visible_any_player() {
            let origin = self.eng.ent(player).map_or([0.0; 3], |v| v.origin);
            let is_ct = self
                .actors
                .players
                .get(&player)
                .is_some_and(|p| p.team == Some(Team::CounterTerrorist));
            if length_f64(unrounded(origin, self.centroid())) > 400.0 && is_ct && !self.is_scared()
            {
                self.stop();
                self.idle();
                return;
            }
        }
        if self.is_scared() && self.scare_intensity() == Scare::Terrified {
            self.run();
        } else {
            self.walk();
        }
    }

    fn start_escape(&mut self) {
        self.it.behavior.can_escape = true;
        let goal = {
            let map = &self.state.bots.map;
            map.random_zone(self.eng).map(|zone| zone.center)
        };
        // With no rescue zone, the source leaves its child state machine untouched.
        let Some(goal) = goal else { return };
        self.it.behavior.rescue_goal = goal;
        // m_behavior.Reset: the old child is dropped without its OnExit.
        self.it.behavior.escape_child = None;
        self.start_escape_to_cover();
    }

    /// FindNearbyHidingSpot for the escape-to-cover and emergency-cover paths.
    fn nearby_hiding_spot(&mut self, pos: [f32; 3], range: f32) -> Option<[f32; 3]> {
        let bots = &mut self.state.bots;
        let map = &mut bots.map;
        let mut level = Level::of(self.eng, &bots.phrases);
        let area = map.nav.nearest_area(pos, false, &mut level)?;
        let spot = find_nearby_hiding_spot(
            &mut map.search,
            &map.nav,
            Some(self.ent),
            pos,
            area,
            range,
            false,
            false,
            &mut level,
        )?;
        Some(map.nav[spot].pos)
    }

    /// The emergency-cover search uses the current last-known nav area, not another nearest-area
    /// lookup (HostageEscapeToCoverState::OnUpdate).
    fn nearby_hiding_spot_in_area(
        &mut self,
        pos: [f32; 3],
        area: AreaId,
        range: f32,
    ) -> Option<[f32; 3]> {
        let bots = &mut self.state.bots;
        let map = &mut bots.map;
        let mut level = Level::of(self.eng, &bots.phrases);
        let spot = find_nearby_hiding_spot(
            &mut map.search,
            &map.nav,
            Some(self.ent),
            pos,
            area,
            range,
            false,
            false,
            &mut level,
        )?;
        Some(map.nav[spot].pos)
    }

    fn look_around(&mut self) {
        self.it.behavior.escape_child = Some(EscapeChild::LookAround);
        let wait = self.eng.random_float(5.0, 10.0) as f32;
        self.it.behavior.look_around_timer.start(self.now, wait);
        self.stop();
        self.face_outwards();
    }

    /// HostageEscapeState and its two child states.
    fn update_escape(&mut self) {
        if !self.it.behavior.can_escape
            || (self.is_scared() && self.scare_intensity() == Scare::Terrified)
        {
            self.stop();
            self.idle();
            return;
        }
        if self.it.behavior.run_timer.is_elapsed(self.now) {
            self.walk();
        } else {
            self.run();
        }
        if let Some(player) = self.closest_visible_any_player() {
            let origin = self.eng.ent(player).map_or([0.0; 3], |v| v.origin);
            let is_terrorist = self
                .actors
                .players
                .get(&player)
                .is_some_and(|p| p.team == Some(Team::Terrorist));
            if !is_terrorist {
                self.stop();
                self.idle();
                return;
            }
            if length_f64(unrounded(origin, self.centroid())) > 750.0 {
                self.frighten(Scare::Nervous);
                let wait = self.eng.random_float(3.0, 6.0) as f32;
                self.it.behavior.run_timer.start(self.now, wait);
                self.start_escape_to_cover();
            } else {
                self.frighten(Scare::Scared);
                self.stop();
                self.idle();
            }
            return;
        }
        match self.it.behavior.escape_child {
            Some(EscapeChild::ToCover) => {
                if !self.it.behavior.cover_can_escape {
                    self.idle();
                    return;
                }
                let occupied = {
                    let bots = &self.state.bots;
                    let mut level = Level::of(self.eng, &bots.phrases);
                    is_spot_occupied(Some(self.ent), self.it.behavior.escape_spot, &mut level)
                };
                if occupied {
                    let Some(area) = self.last_known_area() else {
                        self.look_around();
                        return;
                    };
                    let feet = self.feet();
                    let Some(spot) = self.nearby_hiding_spot_in_area(feet, area, 300.0) else {
                        self.look_around();
                        return;
                    };
                    self.it.behavior.escape_spot = spot;
                    self.move_to(spot);
                }
                if self.is_at_move_goal(20.0) {
                    self.look_around();
                }
            }
            Some(EscapeChild::LookAround) => {
                self.update_idle_activity(ACT_IDLE_SNEAKY, ACT_IDLE_SNEAKY_FIDGET);
                if self.it.behavior.look_around_timer.is_elapsed(self.now) {
                    self.start_escape_to_cover();
                }
            }
            None => {}
        }
    }

    /// Re-enters the to-cover child without choosing another rescue zone.
    fn start_escape_to_cover(&mut self) {
        let goal = self.it.behavior.rescue_goal;
        if self.it.behavior.escape_child == Some(EscapeChild::LookAround) {
            self.clear_face_to();
        }
        self.it.behavior.escape_child = Some(EscapeChild::ToCover);
        self.it.behavior.cover_can_escape = false;
        self.it.path.invalidate();
        let Some(path_pos) = self.path_point_ahead(goal, 500.0) else {
            return;
        };
        let spot = self.nearby_hiding_spot(path_pos, 450.0).unwrap_or(path_pos);
        self.it.behavior.escape_spot = spot;
        self.it.behavior.cover_can_escape = true;
        self.run();
        self.move_to(spot);
    }

    fn start_following(&mut self) {
        self.chatter(super::improv::Chatter::StartFollow, true);
        self.agree();
        let feet = self.feet();
        self.move_to(feet);
        let stop_range = self.eng.random_float(125.0, 175.0) as f32;
        let it = &mut self.it.behavior;
        it.is_waiting = false;
        it.is_waiting_for_friend = false;
        it.last_leader_pos = [999_999.0; 3];
        it.make_way_timer.invalidate();
        it.stop_range = stop_range;
        if self.is_terrorist_nearby() {
            self.delayed_chatter(3.0, super::improv::Chatter::WarnNearby, false);
        }
    }

    fn stop_following(&mut self) {
        self.stop();
    }

    fn update_following(&mut self) {
        // if we lost our leader, give up
        let leader = self.it.behavior.leader;
        let Some((leader, v)) = leader.and_then(|ent| Some((ent, self.eng.ent(ent)?))) else {
            return self.idle();
        };
        if v.deadflag != DEAD_NO {
            self.frighten(Scare::Terrified);
            return self.idle();
        }
        let goal = v.origin;
        let leader_speed = length_2d_f64(v.velocity) as f32;

        // if leader is too far, or the way to him is, give up
        const GIVE_UP_RANGE: f64 = 1000.0;
        const MAX_PATH_LENGTH: f32 = 3000.0;
        let range = length_f64(unrounded(goal, self.centroid()));
        let is_path_long = self.it.path.is_valid() && self.it.path.length() > MAX_PATH_LENGTH;
        if range > GIVE_UP_RANGE || is_path_long {
            return self.idle();
        }

        let it = &mut self.it.behavior;
        let walk_range = it.stop_range + 50.0;
        let continue_range = it.stop_range + 20.0;
        // if the leader runs, the hostage runs too
        let is_leader_running = leader_speed > 140.0;
        if is_leader_running {
            it.is_waiting = false;
        } else if !it.is_waiting {
            if range < f64::from(it.stop_range) {
                it.is_waiting = true;
                it.impatient_timer
                    .start(self.now, self.eng.random_float(5.0, 20.0) as f32);
            }
        } else if range > f64::from(continue_range) {
            it.is_waiting = false;
        }
        if it.is_waiting {
            return self.wait_for(leader, goal);
        }

        // keep going, but not through a friend
        if self.is_friend_in_the_way() {
            let it = &mut self.it.behavior;
            if !it.is_waiting_for_friend {
                it.is_waiting_for_friend = true;
                it.wait_for_friend_timer.start(self.now, 15.0);
            }
            if !it.wait_for_friend_timer.is_elapsed(self.now) {
                return self.stop();
            }
        }
        if !self.it.path.is_valid() && self.it.behavior.repath_timer.is_elapsed(self.now) {
            self.move_to(goal);
            self.it.behavior.last_leader_pos = goal;
            self.it.behavior.repath_timer.start(self.now, 1.0);
        }
        if is_leader_running || range > f64::from(walk_range) {
            self.run();
        } else {
            self.walk();
        }
        // if leader has moved, repath
        const REPATH_RANGE: f64 = 35.0;
        if length_f64(unrounded(self.it.behavior.last_leader_pos, goal)) > REPATH_RANGE {
            self.move_to(goal);
            self.it.behavior.last_leader_pos = goal;
        }
    }

    /// The end of OnUpdate: near the leader, the hostage stands, looks at him or at a Terrorist,
    /// and makes way when he walks at it.
    fn wait_for(&mut self, leader: u16, goal: [f32; 3]) {
        if self.it.behavior.impatient_timer.is_elapsed(self.now)
            && !self.actors.rules.is_round_over()
        {
            let wait = self.eng.random_float(20.0, 30.0) as f32;
            self.it.behavior.impatient_timer.start(self.now, wait);
            let feet = self.centroid();
            let rescue_center = self
                .state
                .bots
                .map
                .closest_zone(feet)
                .map(|zone| zone.center);
            let can_see_rescue_zone = rescue_center.is_some_and(|center| self.is_visible(center));
            self.chatter(
                if can_see_rescue_zone {
                    super::improv::Chatter::SeeRescueZone
                } else {
                    super::improv::Chatter::ImpatientForRescue
                },
                false,
            );
        }
        const CLOSE_RANGE: f64 = 200.0;
        if length_f64(unrounded(goal, self.centroid())) < CLOSE_RANGE {
            if !self.is_player_looking_at_me(leader, 0.99) {
                self.it.behavior.make_way_timer.invalidate();
            } else if !self.it.behavior.make_way_timer.has_started() {
                let wait = self.eng.random_float(0.4, 0.75) as f32;
                self.it.behavior.make_way_timer.start(self.now, wait);
            } else if self.it.behavior.make_way_timer.is_elapsed(self.now) && self.make_way(goal) {
                return;
            }
        }
        self.stop();
        let enemy = self.closest_visible_player(Team::Terrorist);
        // The leader's eyes are asked for only when there is no Terrorist to look at.
        let at = match enemy.and_then(|ent| self.eyes_of(ent)) {
            Some(eyes) => eyes,
            None => self.eyes_of(leader).unwrap_or(goal),
        };
        self.look_at(at);
    }

    /// Steps out of the view of the leader at `goal`, where there is ground beside the hostage.
    fn make_way(&mut self, goal: [f32; 3]) -> bool {
        self.it.behavior.impatient_timer.invalidate();
        let (to, _) = direction(unrounded(goal, self.centroid()));
        // The view of the leader, which IsPlayerLookingAtMe left there.
        let [forward, _, _] = crate::global_vectors();
        let mut cross = [-to[1], -to[0]];
        let side = f64::from(cross[0]) * f64::from(forward[0])
            - f64::from(cross[1]) * f64::from(forward[1]);
        if side < 0.0 {
            cross[1] = to[0];
        } else {
            cross[0] = to[1];
        }
        let feet = self.feet();
        let step = [0, 1].map(|i| (f64::from(cross[i]) * 15.0 + f64::from(feet[i])) as f32);
        let step = [step[0], step[1], feet[2]];
        let mut level = Level::of(self.eng, &self.state.bots.phrases);
        let Some((ground, _)) = ground_height(&mut level, step) else {
            return false;
        };
        if (f64::from(ground) - f64::from(feet[2])).abs() >= f64::from(STEP_HEIGHT) {
            return false;
        }
        const PUSH_FORCE: f32 = 20.0;
        self.apply_force(cross.map(|c| f64::from(c * PUSH_FORCE)));
        self.move_to(step);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use gs_hooks::surface::{CvarRef, EngineApi, GameDll};

    use crate::actors::Actors;
    use crate::bots::Level;
    use crate::double::Double;
    use crate::hostage::improv::{self, MoveType};
    use crate::hostage::tests::{started, CT, HOSTAGE};
    use crate::Game;

    fn improved_hostage() -> (Game, Double) {
        let (mut game, mut eng) = (Game::default(), Double::new(64));
        eng.cvar_register("hostage_ai_enable", "1", 0);
        started(&mut game, &mut eng);
        eng.cvar_set_float(CvarRef::Name("hostage_ai_enable"), 1.0);
        game.state
            .hostages
            .get_mut(&HOSTAGE)
            .expect("the hostage")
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
        improv::with(&mut game.state, &mut actors, eng, HOSTAGE, f).expect("the improv");
    }

    /// Put the live hostage into Follow with a deterministic stop range. `distance` is from the
    /// hostage's centroid, as HostageFollowState measures it.
    fn following(game: &mut Game, eng: &mut Double, distance: f32) {
        eng.set_origin(HOSTAGE, [0.0, 0.0, 0.0]);
        eng.set_origin(CT, [distance, 0.0, 36.0]);
        let it = game
            .state
            .hostages
            .get_mut(&HOSTAGE)
            .unwrap()
            .improv
            .as_mut()
            .unwrap();
        it.behavior.state = Some(State::Follow);
        it.behavior.leader = Some(CT);
        it.behavior.stop_range = 100.0;
        it.move_limit = MoveType::Running;
    }

    /// A stuck escaping hostage first tells its state, which looks around from where it got stuck,
    /// and only then goes back to its known good position.
    #[test]
    fn a_stuck_escape_looks_around_before_it_goes_back() {
        let (mut game, mut eng) = improved_hostage();
        eng.set_origin(HOSTAGE, [0.0, 0.0, 0.0]);
        let h = game.state.hostages.get_mut(&HOSTAGE).unwrap();
        h.start_origin = [500.0, 0.0, 0.0];
        let it = h.improv.as_mut().unwrap();
        it.behavior.state = Some(State::Escape);
        it.behavior.escape_child = Some(EscapeChild::ToCover);
        eng.trace_lines.clear();

        act(&mut game, &mut eng, |it| it.on_move_failed(true));

        let starts: Vec<f32> = eng.trace_lines.iter().map(|(start, _)| start[0]).collect();
        assert_eq!(
            starts, [0.0; 4],
            "FaceOutwards traces from where the hostage got stuck"
        );
    }

    /// The hostage manager keeps the first MAX_HOSTAGES hostages only, and the events reach just
    /// those: each of them draws its chatter delay.
    #[test]
    fn a_round_win_reaches_only_the_hostages_the_manager_keeps() {
        let (mut game, mut eng) = improved_hostage();
        // Hostages 30 and 31 are in the map; 40 to 51 make fourteen.
        for ent in 40..52 {
            eng.set_origin(ent, [0.0, 0.0, 0.0]);
            game.state.hostages.insert(
                ent,
                crate::hostage::Hostage {
                    improv: Some(Box::default()),
                    ..Default::default()
                },
            );
        }
        let mut actors = Actors {
            players: &mut game.players,
            rules: &mut game.rules,
            ids: &game.ids,
            hooks: crate::combat_of(&mut game.combat_hooks),
        };
        let before = eng.draws;

        crate::hostage::round_won(&mut game.state, &mut actors, &mut eng, false);

        // Hostage 31 has no improv; 30 and 40 to 49 are the eleven others the manager keeps.
        assert_eq!(
            eng.draws - before,
            11,
            "one delay draw for each kept improv"
        );
    }

    #[test]
    fn following_enters_the_follow_state_before_it_remembers_its_leader() {
        let (mut game, mut eng) = improved_hostage();

        act(&mut game, &mut eng, |it| it.follow(CT));

        let it = game.state.hostages[&HOSTAGE].improv.as_ref().unwrap();
        assert_eq!(it.behavior.state, Some(State::Follow));
        assert_eq!(it.behavior.leader(), Some(CT));
    }

    #[test]
    fn the_follow_update_leaves_follow_when_its_leader_is_gone() {
        let (mut game, mut eng) = improved_hostage();
        let it = game
            .state
            .hostages
            .get_mut(&HOSTAGE)
            .unwrap()
            .improv
            .as_mut()
            .unwrap();
        it.behavior.state = Some(State::Follow);
        it.behavior.leader = None;

        act(&mut game, &mut eng, |it| it.update_behavior());

        assert_eq!(
            game.state.hostages[&HOSTAGE]
                .improv
                .as_ref()
                .unwrap()
                .behavior
                .state,
            Some(State::Idle)
        );
    }

    /// The EHANDLE of a disconnected leader stays valid: only ED_Free ends it, and a client's edict
    /// is never freed. His deadflag terrifies the hostage. The engine has no userid for him any
    /// more.
    #[test]
    fn following_a_departed_leader_panics() {
        let (mut game, mut eng) = improved_hostage();
        eng.user_ids.insert(CT, 100);
        act(&mut game, &mut eng, |it| it.follow(CT));
        game.client_disconnect(&mut eng, CT);
        eng.user_ids.insert(CT, -1);
        act(&mut game, &mut eng, |it| it.update_following());
        let it = game.state.hostages[&HOSTAGE].improv.as_ref().unwrap();
        assert_eq!(it.behavior.state, Some(State::Idle));
        assert!(
            it.scared_timer.has_started(),
            "the departed leader's retained edict is dead"
        );
    }

    /// `m_mustFlee ||...` avoids starting the nearby-terrorist check when injury already made the
    /// hostage flee.
    #[test]
    fn mandatory_flee_does_not_probe_for_nearby_terrorists() {
        let (mut game, mut eng) = improved_hostage();
        act(&mut game, &mut eng, |it| {
            it.it.behavior.state = Some(State::Idle);
            it.it.behavior.must_flee = true;
            it.it.scared_timer.start(it.now, 1.0);
            it.update_idle();
            assert!(
                !it.nearby_terrorist_search_has_started(),
                "the original short circuit leaves the search timer alone"
            );
        });
    }

    /// FindNearbyRetreatSpot returns immediately when the hostage has no last-known nav area,
    /// before it can make a random choice.
    #[test]
    fn retreat_search_without_a_known_area_has_no_result_or_draw() {
        let (mut game, mut eng) = improved_hostage();
        let before = eng.draws;
        act(&mut game, &mut eng, |it| {
            assert_eq!(it.nearby_retreat_spot(), None)
        });
        assert_eq!(eng.draws, before);
    }

    /// The escape-to-cover caller gives FindNearbyHidingSpot its nearest nav area. With no such
    /// area, it keeps the path point and makes no random choice.
    #[test]
    fn hiding_spot_search_without_a_nav_area_has_no_result_or_draw() {
        let (mut game, mut eng) = improved_hostage();
        let before = eng.draws;
        act(&mut game, &mut eng, |it| {
            let feet = it.feet();
            assert_eq!(it.nearby_hiding_spot(feet, 450.0), None);
        });
        assert_eq!(eng.draws, before);
    }

    /// Follow's OnExit calls Stop, which changes its move goal to the hostage's feet. Idle
    /// therefore cannot resume an older distant goal after the leader uses the hostage again.
    #[test]
    fn use_stop_does_not_walk_on_to_a_distant_last_goal() {
        let (mut game, mut eng) = improved_hostage();
        eng.set_origin(HOSTAGE, [0.0; 3]);
        game.players.get_mut(&CT).unwrap().netname = "CT".to_string();

        act(&mut game, &mut eng, |it| {
            it.it.move_limit = MoveType::Running;
            it.follow(CT);
            it.move_to([76.0, 0.0, 0.0]);
            assert!(!it.on_use(CT), "the second use stops following");
            assert_eq!(
                it.it.move_goal,
                [0.0, 0.0, 0.0],
                "Follow::OnExit stops at the hostage's current feet"
            );
            it.update_behavior();
        });

        assert_eq!(
            game.state.hostages[&HOSTAGE]
                .improv
                .as_ref()
                .unwrap()
                .move_type,
            MoveType::Stopped
        );
    }

    /// The give-up, run, wait, continue, walk, and repath thresholds are all strict in
    /// HostageFollowState::OnUpdate.
    #[test]
    fn following_keeps_the_cxx_strict_distance_and_speed_boundaries() {
        let (mut game, mut eng) = improved_hostage();
        following(&mut game, &mut eng, 1000.0);
        act(&mut game, &mut eng, |it| it.update_following());
        assert_eq!(
            game.state.hostages[&HOSTAGE]
                .improv
                .as_ref()
                .unwrap()
                .behavior
                .state,
            Some(State::Follow)
        );

        let (mut game, mut eng) = improved_hostage();
        following(&mut game, &mut eng, 1001.0);
        act(&mut game, &mut eng, |it| it.update_following());
        assert_eq!(
            game.state.hostages[&HOSTAGE]
                .improv
                .as_ref()
                .unwrap()
                .behavior
                .state,
            Some(State::Idle)
        );

        let (mut game, mut eng) = improved_hostage();
        following(&mut game, &mut eng, 150.0);
        eng.ent_mut(CT).unwrap().velocity = [140.0, 0.0, 0.0];
        act(&mut game, &mut eng, |it| it.update_following());
        assert_eq!(
            game.state.hostages[&HOSTAGE]
                .improv
                .as_ref()
                .unwrap()
                .move_type,
            MoveType::Walking
        );

        let (mut game, mut eng) = improved_hostage();
        following(&mut game, &mut eng, 99.0);
        act(&mut game, &mut eng, |it| it.update_following());
        let it = game.state.hostages[&HOSTAGE].improv.as_ref().unwrap();
        assert!(it.behavior.is_waiting);
        assert_eq!(it.move_type, MoveType::Stopped);

        let (mut game, mut eng) = improved_hostage();
        following(&mut game, &mut eng, 120.0);
        game.state
            .hostages
            .get_mut(&HOSTAGE)
            .unwrap()
            .improv
            .as_mut()
            .unwrap()
            .behavior
            .is_waiting = true;
        act(&mut game, &mut eng, |it| it.update_following());
        let it = game.state.hostages[&HOSTAGE].improv.as_ref().unwrap();
        assert!(
            it.behavior.is_waiting,
            "the exact continue range still waits"
        );
        assert_eq!(it.move_type, MoveType::Stopped);

        let (mut game, mut eng) = improved_hostage();
        following(&mut game, &mut eng, 150.0);
        act(&mut game, &mut eng, |it| it.update_following());
        assert_eq!(
            game.state.hostages[&HOSTAGE]
                .improv
                .as_ref()
                .unwrap()
                .move_type,
            MoveType::Walking
        );

        let (mut game, mut eng) = improved_hostage();
        following(&mut game, &mut eng, 151.0);
        act(&mut game, &mut eng, |it| it.update_following());
        assert_eq!(
            game.state.hostages[&HOSTAGE]
                .improv
                .as_ref()
                .unwrap()
                .move_type,
            MoveType::Running
        );

        let (mut game, mut eng) = improved_hostage();
        following(&mut game, &mut eng, 300.0);
        let it = game
            .state
            .hostages
            .get_mut(&HOSTAGE)
            .unwrap()
            .improv
            .as_mut()
            .unwrap();
        it.behavior.last_leader_pos = [265.0, 0.0, 36.0];
        it.behavior.repath_timer.start(eng.time(), 1.0);
        act(&mut game, &mut eng, |it| it.update_following());
        assert_eq!(
            game.state.hostages[&HOSTAGE]
                .improv
                .as_ref()
                .unwrap()
                .behavior
                .last_leader_pos,
            [265.0, 0.0, 36.0],
            "a leader exactly 35 units from the last goal does not repath"
        );
    }

    /// A path of exactly 3000 units is still acceptable; only a longer path gives up.
    #[test]
    fn following_keeps_a_path_at_the_exact_maximum_length() {
        let (mut game, mut eng) = improved_hostage();
        following(&mut game, &mut eng, 300.0);
        {
            let (bots, hostages) = (&mut game.state.bots, &mut game.state.hostages);
            let map = &mut bots.map;
            let area = map
                .nav
                .new_flat_area([-100.0, -100.0, 0.0], [3100.0, 100.0, 0.0]);
            map.nav.add_area(area);
            let mut level = Level::of(&mut eng, &bots.phrases);
            let path = &mut hostages
                .get_mut(&HOSTAGE)
                .unwrap()
                .improv
                .as_mut()
                .unwrap()
                .path;
            assert!(path.compute(
                &mut map.search,
                &map.nav,
                [0.0, 0.0, 0.0],
                [3000.0, 0.0, 0.0],
                &mut |_, _| 0.0,
                &mut level,
            ));
            assert_eq!(path.length(), 3000.0);
        }

        act(&mut game, &mut eng, |it| it.update_following());

        assert_eq!(
            game.state.hostages[&HOSTAGE]
                .improv
                .as_ref()
                .unwrap()
                .behavior
                .state,
            Some(State::Follow)
        );
    }

    /// WaitFor's close range is strict: at exactly 200 units it neither looks for a sidestep nor
    /// starts its make-way timer.
    #[test]
    fn waiting_at_the_close_range_does_not_start_making_way() {
        let (mut game, mut eng) = improved_hostage();
        following(&mut game, &mut eng, 200.0);
        let leader = eng.ent_mut(CT).unwrap();
        leader.v_angle = [0.0, 180.0, 0.0];
        let it = game
            .state
            .hostages
            .get_mut(&HOSTAGE)
            .unwrap()
            .improv
            .as_mut()
            .unwrap();
        it.behavior.is_waiting = true;
        it.behavior.stop_range = 200.0;

        act(&mut game, &mut eng, |it| it.update_following());

        assert!(!game.state.hostages[&HOSTAGE]
            .improv
            .as_ref()
            .unwrap()
            .behavior
            .make_way_timer
            .has_started());
    }

    /// MakeWay selects its side with the view cross product, steps 15 units, applies a 20-unit
    /// push, and accepts level ground.
    #[test]
    fn making_way_uses_the_cxx_side_step_and_push() {
        for (view_yaw, force) in [(211.88, [12.0, -16.0]), (221.8, [-12.0, 16.0])] {
            let (mut game, mut eng) = improved_hostage();
            eng.walls
                .push(([-2000.0, -2000.0, -64.0], [2000.0, 2000.0, 0.0]));
            eng.set_origin(HOSTAGE, [0.0, 0.0, 0.0]);
            let leader = eng.ent_mut(CT).unwrap();
            leader.origin = [80.0, 60.0, 36.0];
            leader.v_angle = [0.0, view_yaw, 0.0];

            act(&mut game, &mut eng, |it| {
                assert!(it.is_player_looking_at_me(CT, 0.8));
                assert!(it.make_way([80.0, 60.0, 36.0]));
                assert!(
                    it.is_at_move_goal(16.0),
                    "the original side step is exactly 15 units"
                );
                it.on_upkeep(0.0);
                assert_eq!(it.eng.ent(HOSTAGE).unwrap().velocity[..2], force);
            });
        }
    }

    /// The entities whose eyes the listeners are asked for.
    fn eyes_asked(game: &mut Game) -> std::sync::Arc<std::sync::Mutex<Vec<u16>>> {
        let asked = std::sync::Arc::<std::sync::Mutex<Vec<u16>>>::default();
        let log = asked.clone();
        let hook = &mut crate::combat_of(&mut game.combat_hooks).eye_position;
        hook.on_pre(gs_hooks::PRIORITY_DEFAULT, move |_, _, a| {
            log.lock().expect("the log").push(a.ent);
            gs_hooks::Status::Ignored
        });
        asked
    }

    /// The leader's eyes are asked for at the end of the update, and only when no terrorist is
    /// seen.
    #[test]
    fn the_leaders_eyes_are_asked_only_to_look_at_them() {
        for (stop_range, sees_one, asks) in [(100.0, false, 0), (500.0, false, 1), (500.0, true, 0)]
        {
            let (mut game, mut eng) = improved_hostage();
            following(&mut game, &mut eng, 300.0);
            let it = game
                .state
                .hostages
                .get_mut(&HOSTAGE)
                .unwrap()
                .improv
                .as_mut();
            let it = it.unwrap();
            it.behavior.stop_range = stop_range;
            if sees_one {
                it.visible_players = vec![crate::hostage::tests::T];
            }
            let asked = eyes_asked(&mut game);

            act(&mut game, &mut eng, |it| it.update_following());

            let asked = asked.lock().expect("the log");
            let leader = asked.iter().filter(|&&ent| ent == CT).count();
            assert_eq!(leader, asks, "{stop_range} {sees_one}");
        }
    }
}
