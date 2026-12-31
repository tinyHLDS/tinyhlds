//! What the bots hear of the radio, and how they use it. How they obey is in `lua/bots/radio.lua`.

use std::collections::BTreeMap;

use gs_hooks::surface::EngineApi;
use gs_hooks::CombatHooks;
use gs_nav::Vec3;

use super::events::is_spectator;
use super::host::World;
use super::phrases::RADIO_EVENTS;
use super::{body, BotManager};
use crate::actors::Actors;
use crate::buy;
use crate::multiplay::is_dormant;
use crate::player::join::JoinCtx;
use crate::player::Player;
use crate::rules::is_free_for_all;

/// EVENT_START_RADIO_2, EVENT_START_RADIO_3 and EVENT_END_RADIO, and the events the bots look at.
/// All count from EVENT_START_RADIO_1.
const START_RADIO_2: i32 = 7;
const START_RADIO_3: i32 = 14;
const END_RADIO: i32 = 24;
const AFFIRMATIVE: i32 = 15;
const ENEMY_SPOTTED: i32 = 16;
const REPORTING_IN: i32 = 20;
const NEGATIVE: i32 = 22;

/// The last radio message of a human that a bot has not answered yet: m_lastRadioCommand,
/// m_lastRadioRecievedTimestamp, m_radioSubject and m_radioPosition.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Order {
    pub(super) event: i32,
    pub(super) time: f32,
    /// Who spoke. None when the player left since.
    pub(super) subject: Option<u16>,
    pub(super) pos: Vec3,
}

impl BotManager {
    /// The player `ent` used the radio. `event` counts from EVENT_START_RADIO_1, and the number of
    /// a slot without a line reaches the bots too.
    pub(crate) fn on_radio(
        &mut self,
        hooks: &CombatHooks,
        eng: &mut dyn EngineApi,
        players: &BTreeMap<u16, Player>,
        ent: u16,
        event: i32,
    ) {
        if event == ENEMY_SPOTTED {
            self.last_seen_enemy_timestamp = eng.time();
        }
        if is_spectator(eng, ent) {
            return;
        }
        let (Some(player), Some(pos)) = (players.get(&ent), eng.ent(ent).map(|v| v.origin)) else {
            return;
        };
        let is_command = (1..END_RADIO).contains(&event)
            && !matches!(event, AFFIRMATIVE | NEGATIVE | REPORTING_IN)
            && !is_free_for_all(eng);
        // A bot forgets the order of another bot before it looks at it.
        let order = player.bot.is_none().then_some(Order {
            event,
            time: eng.time(),
            subject: Some(ent),
            pos,
        });
        let mut next = 0;
        while let Some((&bot, listener)) = self.listeners.range_mut(next..).next() {
            next = bot + 1;
            if bot == ent || is_dormant(eng, bot) || !crate::questions::asked_alive(hooks, eng, bot)
            {
                continue;
            }
            let team = players.get(&bot).map(Player::team_index);
            if is_command && team == Some(player.team_index()) {
                listener.order = order;
            }
            // The original asks at each event, which draws random numbers.
            self.is_rogue(eng, bot);
        }
    }

    /// The player `ent` left: m_radioSubject is no entity any more.
    pub(super) fn forget_speaker(&mut self, ent: u16) {
        for order in self.listeners.values_mut().filter_map(|l| l.order.as_mut()) {
            order.subject = order.subject.filter(|&subject| subject != ent);
        }
    }
}

/// The bot says the line of `event`, which counts from EVENT_START_RADIO_1, with the same client
/// commands as a human.
pub(super) fn send_radio_message(world: &mut World<'_>, ent: u16, event: i32) {
    let World { state, actors, eng } = world;
    let Actors {
        players,
        rules,
        ids,
        hooks,
    } = actors;
    // make sure this is a radio event
    if !(1..END_RADIO).contains(&event) {
        return;
    }
    let Some(player) = players.get(&ent) else {
        return;
    };
    let now = eng.time();
    if body::watches_bots(*eng) {
        let text = format!(
            "{now:3.1}: SendRadioMessage( {} )\n",
            RADIO_EVENTS[event as usize - 1]
        );
        body::print_if_watched(*eng, &player.netname, &text);
    }
    // note the time the message was sent
    if let Some(team) = player.team {
        state
            .bots
            .set_radio_message_timestamp(now, event as usize, team);
    }
    let (menu, slot) = match event {
        1..START_RADIO_2 => ("radio1", event),
        START_RADIO_2..START_RADIO_3 => ("radio2", event - START_RADIO_2),
        _ => ("radio3", event - START_RADIO_3),
    };
    let slot = format!("menuselect {slot}");
    let join = JoinCtx {
        spawns: &[],
        name: "",
        hooks,
        skip_menu: false,
    };
    for cmd in [menu, &slot, "menuselect 10"] {
        buy::commands::command(state, players, rules, ids, *eng, &join, ent, cmd, hooks);
    }
}
