//! The hint messages a player is shown: HintMessageEx, the queue that spaces them out, and the
//! HudTextArgs message they go out as (UTIL_ShowMessageArgs).
//!
//! The random defuser call in `GiveDefuserToRandomPlayer` is deliberately absent: its sole caller
//! is guarded by the game additions switch, which is not part of the original configuration.

use gs_hooks::CombatHooks;
use gs_proto::text::Text as _;
use std::collections::VecDeque;

use gs_hooks::surface::{EngineApi, MsgDest};

use super::{Ids, Msg, Player};

/// The display history bits this port sets or reads: `BIT(n)` is `1 << n`.
pub(crate) const DHF_ROUND_STARTED: i32 = 1 << 1;
pub(crate) const DHF_HOSTAGE_SEEN_FAR: i32 = 1 << 2;
pub(crate) const DHF_HOSTAGE_SEEN_NEAR: i32 = 1 << 3;
/// DHF_BOMB_RETRIEVED: the "you have the bomb" hint was shown.
pub(crate) const DHF_BOMB_RETRIEVED: i32 = 1 << 12;
pub(crate) const DHF_AMMO_EXHAUSTED: i32 = 1 << 15;
pub(crate) const DHF_ENEMY_SEEN: i32 = 1 << 8;
pub(crate) const DHF_FRIEND_SEEN: i32 = 1 << 7;
pub(crate) const DHF_FRIEND_INJURED: i32 = 1 << 9;
/// DHF_FRIEND_KILLED and DHF_ENEMY_KILLED.
pub(crate) const DHF_FRIEND_KILLED: i32 = 1 << 10;
pub(crate) const DHF_ENEMY_KILLED: i32 = 1 << 11;
/// DHF_HOSTAGE_USED, DHF_HOSTAGE_INJURED, DHF_HOSTAGE_KILLED, DHF_IN_RESCUE_ZONE and
/// DHF_HOSTAGE_CTMOVE.
pub(crate) const DHF_HOSTAGE_USED: i32 = 1 << 4;
pub(crate) const DHF_HOSTAGE_INJURED: i32 = 1 << 5;
pub(crate) const DHF_HOSTAGE_KILLED: i32 = 1 << 6;
pub(crate) const DHF_IN_RESCUE_ZONE: i32 = 1 << 17;
pub(crate) const DHF_HOSTAGE_CTMOVE: i32 = 1 << 21;
pub(crate) const DHF_SPEC_DUCK: i32 = 1 << 22;
/// `DHM_ROUND_CLEAR`: the round-start, hostage-killed, friend-killed and bomb-retrieved bits, which
/// Spawn clears.
pub(crate) const DHM_ROUND_CLEAR: i32 = DHF_ROUND_STARTED | (1 << 6) | (1 << 10) | (1 << 12);

/// The duration of a hint HintMessage gives: `6.0f`.
pub(crate) const HINT_DURATION: f32 = 6.0;

/// One queued hint (CHintMessage). Its args are always empty here: HintMessageEx passes a null args
/// list, and the message keeps an empty CUtlVector.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct QueuedHint {
    text: String,
    duration: f32,
}

/// `m_hintMessageQueue`, CHintMessageQueue: the hints waiting to be shown, and the time the one on
/// screen ends.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HintQueue {
    tm_message_end: f32,
    messages: VecDeque<QueuedHint>,
}

impl HintQueue {
    /// How many hints wait.
    pub(crate) fn len(&self) -> usize {
        self.messages.len()
    }

    /// `m_tmMessageEnd`.
    pub(crate) fn message_end(&self) -> f32 {
        self.tm_message_end
    }

    /// The end time and every queued hint.
    pub(crate) fn reset(&mut self) {
        self.tm_message_end = 0.0;
        self.messages.clear();
    }

    /// The hints still waiting to be sent.
    #[cfg(test)]
    pub(crate) fn queued(&self) -> usize {
        self.messages.len()
    }

    /// The text of each hint still waiting, in order.
    #[cfg(test)]
    pub(crate) fn texts(&self) -> Vec<&str> {
        self.messages.iter().map(|m| m.text.as_str()).collect()
    }
}

/// hint_message_ex: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn hint_message_ex(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    text: &str,
    duration: f32,
    display_if_dead: bool,
    is_override: bool,
) -> bool {
    hooks.hint_message_ex.dispatch(
        &mut (),
        eng,
        ent,
        text,
        duration,
        display_if_dead,
        is_override,
        |_, eng, ent, text, duration, display_if_dead, is_override| {
            hint_message_ex_port(
                hooks,
                eng,
                ent,
                player,
                text,
                duration,
                display_if_dead,
                is_override,
            )
        },
    )
}

/// A dead player gets no hint unless `display_if_dead` is set. A hint is queued when
/// `is_override` is set or the client takes hints (m_bShowHints, from `_ah`). The return is
/// false only for the dead player that was refused.
#[allow(clippy::too_many_arguments)]
fn hint_message_ex_port(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    text: &str,
    duration: f32,
    display_if_dead: bool,
    is_override: bool,
) -> bool {
    if !display_if_dead && !crate::questions::asked_alive(hooks, eng, ent) {
        return false;
    }
    if is_override || player.show_hints {
        player.hint_queue.messages.push_back(QueuedHint {
            text: text.to_string(),
            duration,
        });
    }
    true
}

/// A 6 second hint that a dead player does not get and that the client's `_ah` setting can
/// turn off.
pub(crate) fn hint_message(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ent: u16,
    player: &mut Player,
    text: &str,
) -> bool {
    hint_message_ex(hooks, eng, ent, player, text, HINT_DURATION, false, false)
}

/// Run from PreThink before PlayerThink. When the hint on screen has ended, the next one is sent,
/// and the queue waits that hint's duration before the one after it.
pub(crate) fn update_queue(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    player: &mut Player,
) {
    let now = eng.time();
    if now <= player.hint_queue.tm_message_end {
        return;
    }
    let Some(hint) = player.hint_queue.messages.pop_front() else {
        return;
    };
    player.hint_queue.tm_message_end = now + hint.duration;
    show_message_args(hooks, eng, ids, ent, &hint.text, true);
}

/// With the args list every hint has: the HudTextArgs message is the string with its NUL,
/// isHint, and an arg count of 0.
pub(crate) fn show_message_args(
    hooks: &CombatHooks,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    text: &str,
    is_hint: bool,
) {
    if !crate::questions::is_net_client(hooks, eng, ent) {
        return;
    }
    let mut body = text.raw().to_vec();
    body.push(0);
    body.push(u8::from(is_hint));
    body.push(0);
    eng.message(MsgDest::One(ent), ids.get(Msg::HudTextArgs), &body);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::player::FL_CLIENT;

    /// Client 1, alive, with `show_hints` as given.
    fn alive_player(eng: &mut Double, show_hints: bool) -> Player {
        if let Some(v) = eng.ent_mut(1) {
            v.health = 100.0;
            v.deadflag = 0;
            v.flags |= FL_CLIENT;
        }
        Player {
            show_hints,
            ..Player::default()
        }
    }

    /// The second hint waits until the first one's 6 second duration has ended. The HudTextArgs
    /// bytes are the string with its NUL, isHint 1, and an arg count of 0.
    #[test]
    fn a_queued_hint_waits_for_the_first_hints_duration() {
        let mut eng = Double::new(4);
        let ids = super::super::usermsg::link(&mut eng);
        let mut player = alive_player(&mut eng, true);
        assert!(hint_message(
            &Default::default(),
            &mut eng,
            1,
            &mut player,
            "#Hint_one"
        ));
        assert!(hint_message(
            &Default::default(),
            &mut eng,
            1,
            &mut player,
            "#Hint_two"
        ));

        eng.set_time(1.0);
        update_queue(&CombatHooks::default(), &mut eng, &ids, 1, &mut player);
        let hud = ids.get(Msg::HudTextArgs);
        let sent: Vec<_> = eng.sent.iter().filter(|(_, k, _)| *k == hud).collect();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].2, b"#Hint_one\0\x01\x00".to_vec());

        // The first hint runs from 1.0 to 7.0. At 4.0 and at exactly 7.0 the second one still
        // waits.
        eng.set_time(4.0);
        update_queue(&CombatHooks::default(), &mut eng, &ids, 1, &mut player);
        eng.set_time(7.0);
        update_queue(&CombatHooks::default(), &mut eng, &ids, 1, &mut player);
        assert_eq!(eng.sent.iter().filter(|(_, k, _)| *k == hud).count(), 1);

        eng.set_time(7.5);
        update_queue(&CombatHooks::default(), &mut eng, &ids, 1, &mut player);
        let sent: Vec<_> = eng.sent.iter().filter(|(_, k, _)| *k == hud).collect();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[1].2, b"#Hint_two\0\x01\x00".to_vec());
    }

    /// Without `_ah` (m_bShowHints) a plain hint is not queued, and an override is. A dead player's
    /// hint is refused unless it may show.
    #[test]
    fn the_hint_gate_is_show_hints_or_override_and_alive_unless_it_may_show_dead() {
        let mut eng = Double::new(4);
        let ids = super::super::usermsg::link(&mut eng);
        let mut player = alive_player(&mut eng, false);
        hint_message(
            &Default::default(),
            &mut eng,
            1,
            &mut player,
            "#Hint_hidden",
        );
        assert!(player.hint_queue.messages.is_empty());

        hint_message_ex(
            &Default::default(),
            &mut eng,
            1,
            &mut player,
            "#Hint_forced",
            6.0,
            false,
            true,
        );
        assert_eq!(player.hint_queue.messages.len(), 1);

        if let Some(v) = eng.ent_mut(1) {
            v.health = 0.0;
        }
        assert!(!hint_message_ex(
            &Default::default(),
            &mut eng,
            1,
            &mut player,
            "#Hint_dead",
            6.0,
            false,
            true
        ));
        assert!(hint_message_ex(
            &Default::default(),
            &mut eng,
            1,
            &mut player,
            "#Hint_dead",
            6.0,
            true,
            true
        ));
        eng.set_time(1.0);
        update_queue(&CombatHooks::default(), &mut eng, &ids, 1, &mut player);
        assert_eq!(
            eng.sent.len(),
            1,
            "the forced hint went out, the dead one did not"
        );
    }
}
