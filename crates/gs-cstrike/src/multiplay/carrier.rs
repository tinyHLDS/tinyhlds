//! Who carries the C4: the round's Terrorist is picked in rotation at each restart, and the carrier
//! check of the round end.

use std::collections::BTreeMap;

use gs_hooks::surface::{EngineApi, EntField};

use super::{is_dormant, Rules};
use crate::buy::commands::give_defuser;
use crate::entity::GameState;
use crate::player::hint::{self, DHF_BOMB_RETRIEVED};
use crate::player::signals;
use crate::player::{is_dead, Ids, Player, Team};
use crate::weapons::base::{drop_item, retire_weapon};
use crate::weapons::c4::set_progress_bar_time;
use crate::weapons::inventory;
use crate::weapons::select::get_item_by_name;
use crate::weapons::WeaponId;

/// make_bomber: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn make_bomber(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks
        .make_bomber
        .dispatch(&mut (), eng, ent, |_, eng, a_player| {
            make_bomber_port(game, eng, ids, rules, players, a_player, hooks)
        })
}

/// The C4 is given (GiveNamedItemEx), the player is the bomber (m_bHasC4, the body 1 and the
/// icon), and the round's first hint about it is queued. The bomb is no longer on the ground
/// (m_bBombDropped = FALSE). False when the item could not be given.
fn make_bomber_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    if inventory::give_named_item_ex(game, eng, ids, rules, players, ent, "weapon_c4", hooks)
        .is_none()
    {
        return false;
    }
    if let Some(player) = players.get_mut(&ent) {
        player.has_c4 = true;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.body = 1;
    }
    signals::set_bomb_icon_in(eng, ids, players, ent, false, hooks);
    if let Some(player) = players.get_mut(&ent) {
        player.display_history |= DHF_BOMB_RETRIEVED;
        hint::hint_message_ex(
            hooks,
            eng,
            ent,
            player,
            "#Hint_you_have_the_bomb",
            hint::HINT_DURATION,
            false,
            true,
        );
    }
    // The Spawned_With_The_Bomb log line, with the team always TERRORIST.
    let name = players.get(&ent).map_or("", |p| p.netname.as_str());
    let who = crate::log_name_id(eng, ent, name);
    crate::util_log_printf(
        eng,
        format!("\"{who}<TERRORIST>\" triggered \"Spawned_With_The_Bomb\"\n"),
    );
    rules.bomb_dropped = false;
    true
}

/// The C4 of the player `ent` goes without leaving a box: the bomber's body, icon and progress
/// bar are cleared, the next weapon is drawn if the C4 was out, and the item removes itself in
/// a tenth of a second. A player with no weapon left loses the weapon HUD.
pub(crate) fn remove_bomb(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &Rules,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    let Some(bomb) = get_item_by_name(game, eng, player, "weapon_c4") else {
        return;
    };
    player.has_c4 = false;
    if let Some(v) = eng.ent_mut(ent) {
        v.body = 0;
    }
    signals::set_bomb_icon_in(eng, ids, players, ent, false, hooks);
    set_progress_bar_time(eng, players, ids, ent, 0);
    let Some(player) = players.get_mut(&ent) else {
        return;
    };
    if player.active == Some(bomb) {
        retire_weapon(game, eng, rules, ent, player, bomb, hooks);
    }
    if inventory::remove_player_item(game, eng, rules, ent, player, bomb, hooks) {
        if let Some(v) = eng.ent_mut(ent) {
            v.weapons &= !(1 << WeaponId::C4 as u8);
        }
        inventory::hide_empty_hud(eng, ent, player);
        drop_item(game, eng, hooks, bomb);
    }
}

/// The round's C4 goes to the Terrorist at place `c4_guy` in the rotation (the edict order of
/// the living Terrorists), and the rotation wraps to the first one past the last. When nobody
/// has the bomb after that, the first living Terrorist who can take it does. With
/// `bot_defer_to_human` the rotation skips the bots while a human Terrorist lives.
/// The carrier is the entity given, or None.
pub(crate) fn give_c4(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    hooks.give_c4.dispatch(&mut (), eng, |_, eng| {
        give_c4_port(game, eng, ids, rules, players, hooks)
    })
}

/// The body of give_c4, the original of its chain.
#[allow(clippy::too_many_arguments)]
fn give_c4_port(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    rules: &mut Rules,
    players: &mut BTreeMap<u16, Player>,
    hooks: &gs_hooks::CombatHooks,
) -> Option<u16> {
    let asked_bot = |eng: &mut dyn EngineApi, players: &BTreeMap<u16, Player>, ent| {
        players
            .get(&ent)
            .is_some_and(|p| crate::questions::asked_bot(hooks, eng, ent, p))
    };
    let mut humans = 0;
    if game.bots.cvar(eng, |c| c.defer_to_human) > 0.0 {
        let takes = |&&ent: &&u16| {
            crate::questions::asked_player(hooks, eng, ent)
                && !is_dormant(eng, ent)
                && !is_dead(eng, ent)
                && team_of(players, ent) == Some(Team::Terrorist)
                && !asked_bot(eng, players, ent)
        };
        humans = players.keys().filter(takes).count() as i32;
    }
    let team_count = if humans > 0 { humans } else { rules.num_t };
    rules.c4_guy += 1;
    if rules.c4_guy > team_count {
        rules.c4_guy = 1;
    }
    let ents: Vec<u16> = players.keys().copied().collect();
    let mut temp = 0;
    for &ent in &ents {
        if !crate::questions::asked_player(hooks, eng, ent)
            || is_dormant(eng, ent)
            || is_dead(eng, ent)
            || team_of(players, ent) != Some(Team::Terrorist)
            || humans > 0 && asked_bot(eng, players, ent)
        {
            continue;
        }
        temp += 1;
        if temp == rules.c4_guy && make_bomber(game, eng, ids, rules, players, ent, hooks) {
            return Some(ent);
        }
    }
    if is_there_a_bomber(eng, players) {
        return None;
    }
    rules.c4_guy = 0;
    for &ent in &ents {
        if is_dormant(eng, ent)
            || is_dead(eng, ent)
            || team_of(players, ent) != Some(Team::Terrorist)
        {
            continue;
        }
        if make_bomber(game, eng, ids, rules, players, ent, hooks) {
            return Some(ent);
        }
    }
    None
}

/// Two living Counter-Terrorists get a defuse kit. The list is shuffled with one draw for each
/// of them; `humans_first` (bot_defer_to_human) then puts the bots at its end.
pub(super) fn give_defuser_to_random_player(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    humans_first: bool,
    hooks: &gs_hooks::CombatHooks,
) {
    let mut candidates = Vec::new();
    for (&ent, player) in players.iter() {
        if is_dormant(eng, ent) {
            continue;
        }
        let alive = !is_dead(eng, ent);
        if crate::questions::is_alive(hooks, eng, ent, alive)
            && player.team == Some(Team::CounterTerrorist)
        {
            candidates.push(ent);
        }
    }
    for i in 0..candidates.len() {
        let other = eng.random_long(0, candidates.len() as i32 - 1);
        candidates.swap(i, other as usize);
    }
    if humans_first {
        // Once for each candidate: a sort that asks at each comparison would let the answers
        // of a listener break its order.
        candidates.sort_by_cached_key(|&ent| {
            crate::questions::asked_bot(hooks, eng, ent, &players[&ent])
        });
    }
    for &ent in candidates.iter().take(2) {
        if let Some(player) = players.get_mut(&ent) {
            give_defuser(player, eng, ids, ent);
        }
        crate::rules::broadcast_score(eng, ids, ent, players, hooks);
        if let Some(player) = players.get_mut(&ent) {
            let text = "#Got_defuser";
            hint::hint_message_ex(
                hooks,
                eng,
                ent,
                player,
                text,
                hint::HINT_DURATION,
                false,
                true,
            );
        }
    }
}

/// Whether a player who is not a Counter-Terrorist carries the C4.
pub(crate) fn is_there_a_bomber(eng: &dyn EngineApi, players: &BTreeMap<u16, Player>) -> bool {
    players.iter().any(|(&ent, p)| {
        !is_dormant(eng, ent) && p.team != Some(Team::CounterTerrorist) && p.has_c4
    })
}

/// Whether a C4 grenade is planted, or any weapon_c4 entity exists (carried, in a weapon box
/// or placed in the map).
pub(crate) fn is_there_a_bomb(game: &GameState, eng: &mut dyn EngineApi) -> bool {
    crate::bomb::is_bomb_planted(game)
        || eng
            .find_entity_by_string(None, EntField::ClassName, "weapon_c4")
            .is_some()
}

fn team_of(players: &BTreeMap<u16, Player>, ent: u16) -> Option<Team> {
    players.get(&ent).and_then(|p| p.team)
}
