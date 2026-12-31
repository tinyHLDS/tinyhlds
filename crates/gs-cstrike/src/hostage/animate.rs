//! The queue of animations of an improved hostage, and the two timers that the improved hostages
//! count with.

use gs_hooks::surface::EngineApi;

use crate::player::anim::{lookup_activity, lookup_sequence, reset_sequence_info, Anim};

pub(super) const ACT_RESET: i32 = 0;
pub(super) const ACT_HOP: i32 = 7;
pub(super) const ACT_FALL: i32 = 9;
pub(super) const ACT_WALK_SCARED: i32 = 63;
pub(super) const ACT_RUN_SCARED: i32 = 64;
pub(super) const ACT_DIE_CHESTSHOT: i32 = 67;
pub(super) const ACT_DIE_GUTSHOT: i32 = 68;
pub(super) const ACT_FOLLOW_IDLE: i32 = 83;
pub(super) const ACT_FOLLOW_IDLE_FIDGET: i32 = 84;
pub(super) const ACT_FOLLOW_IDLE_SCARED: i32 = 85;
pub(super) const ACT_CROUCH_IDLE: i32 = 87;
pub(super) const ACT_CROUCH_IDLE_SCARED: i32 = 89;
pub(super) const ACT_CROUCH_WALK: i32 = 91;
pub(super) const ACT_CROUCH_WALK_SCARED: i32 = 92;
pub(super) const ACT_CROUCH_DIE: i32 = 93;
pub(super) const ACT_WALK_BACK: i32 = 94;
pub(super) const ACT_IDLE_FIDGET: i32 = 80;
pub(super) const ACT_IDLE_SCARED: i32 = 81;
pub(super) const ACT_IDLE_SNEAKY: i32 = 95;
pub(super) const ACT_IDLE_SNEAKY_FIDGET: i32 = 96;
pub(super) const ACT_WALK_SNEAKY: i32 = 97;
pub(super) const ACT_WAVE: i32 = 98;
pub(super) const ACT_YES: i32 = 99;
pub(super) const ACT_NO: i32 = 100;

/// CountdownTimer
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Countdown(f32);

impl Default for Countdown {
    fn default() -> Self {
        Countdown(-1.0)
    }
}

impl Countdown {
    pub(super) fn start(&mut self, now: f32, duration: f32) {
        self.0 = now + duration;
    }

    pub(super) fn invalidate(&mut self) {
        *self = Self::default();
    }

    pub(super) fn has_started(self) -> bool {
        self.0 > 0.0
    }

    pub(super) fn is_elapsed(self, now: f32) -> bool {
        now > self.0
    }
}

/// HostageAnimateState::PerformanceType, without those that only the idle life of a hostage plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Performance {
    #[default]
    None,
    Walk,
    Run,
    Jump,
    Fall,
    Crouch,
    CrouchWalk,
    Afraid,
    Waving,
    Disagreeing,
    Flinching,
}

/// HostageAnimateState::SeqInfo. A negative sequence stands for one the model does not have.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Seq {
    id: i32,
    hold: f32,
    rate: f32,
}

/// HostageAnimateState
#[derive(Debug, Default, PartialEq)]
pub(super) struct Animate {
    queue: [Seq; Self::MAX_SEQUENCES],
    count: usize,
    current: usize,
    pub(super) performance: Performance,
    is_holding: bool,
    hold_timer: Countdown,
}

impl Animate {
    const MAX_SEQUENCES: usize = 8;

    pub(super) fn reset(&mut self) {
        self.count = 0;
        self.performance = Performance::None;
    }

    /// HostageAnimateState::IsBusy
    pub(super) fn is_busy(&self) -> bool {
        self.count > 0
    }

    fn start_sequence(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        anim: &mut Anim,
        ent: u16,
    ) {
        let Seq { id, hold, rate } = self.queue[self.current];
        if id >= 0 {
            if let Some(v) = eng.ent_mut(ent) {
                v.sequence = id;
            }
            reset_sequence_info(hooks, eng, anim, ent);
            anim.sequence_loops = hold > 0.0;
            if let Some(v) = eng.ent_mut(ent) {
                v.frame = if rate < 0.0 { 255.0 } else { 0.0 };
                v.framerate *= rate;
            }
        }
        self.is_holding = false;
    }

    /// `hold` is how long the animation stays: below zero until its end.
    pub(super) fn add(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        anim: &mut Anim,
        ent: u16,
        activity: i32,
        (hold, rate): (f32, f32),
    ) {
        if self.count >= Self::MAX_SEQUENCES {
            return;
        }
        let model = eng.ent(ent).and_then(|v| eng.studio_model(v.modelindex));
        let Some(model) = model else { return };
        let id = lookup_activity(eng, Some(&*model), activity);
        self.queue[self.count] = Seq { id, hold, rate };
        self.count += 1;
        self.current = 0;
        self.start_sequence(hooks, eng, anim, ent);
    }

    /// HostageAnimateState::AddSequence with a named model sequence.
    pub(super) fn add_named(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        anim: &mut Anim,
        ent: u16,
        name: &str,
        hold: f32,
    ) {
        if self.count >= Self::MAX_SEQUENCES {
            return;
        }
        let model = eng.ent(ent).and_then(|v| eng.studio_model(v.modelindex));
        let id = lookup_sequence(model.as_deref(), name);
        self.queue[self.count] = Seq {
            id,
            hold,
            rate: 1.0,
        };
        self.count += 1;
        self.current = 0;
        self.start_sequence(hooks, eng, anim, ent);
    }

    fn is_done_holding(&mut self, now: f32) -> bool {
        let hold = self.queue[self.current].hold;
        if hold < 0.0 {
            return true;
        }
        if self.is_holding {
            return self.hold_timer.is_elapsed(now);
        }
        self.is_holding = true;
        self.hold_timer.start(now, hold);
        false
    }

    pub(super) fn update(
        &mut self,
        hooks: &gs_hooks::CombatHooks,
        eng: &mut dyn EngineApi,
        anim: &mut Anim,
        ent: u16,
    ) {
        if self.count == 0 {
            return;
        }
        let seq = self.queue[self.current];
        if !anim.sequence_finished && seq.id >= 0 {
            return;
        }
        if seq.hold >= 0.0 && !self.is_done_holding(eng.time()) {
            return;
        }
        self.current += 1;
        if self.current == self.count {
            self.reset();
        } else {
            self.start_sequence(hooks, eng, anim, ent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::double::Double;

    #[test]
    fn countdown_starts_after_its_duration_and_is_not_elapsed_on_its_edge() {
        let mut timer = Countdown::default();
        timer.start(10.0, 2.0);

        assert!(!timer.is_elapsed(12.0), "the end instant still holds");
        assert!(timer.is_elapsed(12.001), "the next instant has elapsed");
    }

    #[test]
    fn a_negative_animation_rate_starts_at_the_last_frame() {
        let mut animate = Animate::default();
        animate.queue[0] = Seq {
            id: 7,
            hold: -1.0,
            rate: -1.0,
        };
        animate.count = 1;
        let (mut eng, mut anim) = (Double::new(2), Anim::default());

        animate.start_sequence(&Default::default(), &mut eng, &mut anim, 1);

        assert_eq!(eng.ent(1).expect("the hostage").frame, 255.0);
    }

    #[test]
    fn a_negative_hold_is_done_without_starting_a_timer() {
        let mut animate = Animate::default();
        animate.queue[0] = Seq {
            id: -1,
            hold: -1.0,
            rate: 1.0,
        };
        animate.count = 1;

        assert!(animate.is_done_holding(0.0));
        assert!(
            !animate.is_holding,
            "an endless hold never starts its timer"
        );
    }

    #[test]
    fn the_last_finished_sequence_resets_the_queue() {
        let mut animate = Animate::default();
        animate.queue[0] = Seq {
            id: -1,
            hold: -1.0,
            rate: 1.0,
        };
        animate.count = 1;
        let (mut eng, mut anim) = (Double::new(2), Anim::default());
        anim.sequence_finished = true;

        animate.update(&Default::default(), &mut eng, &mut anim, 1);

        assert!(
            !animate.is_busy(),
            "the sole finished sequence leaves no next entry"
        );
    }
}
