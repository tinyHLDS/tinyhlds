//! The join commands (`jointeam`, `joinclass`) and the spawn placement they use.

use crate::questions;
use std::collections::BTreeMap;

use gs_hooks::surface::{AlertType, CvarRef, EngineApi, EntField, MsgDest};

use super::spawn::{reset_max_speed, spawn};
use super::{death, observer};
use super::{
    hud, is_dead, Ids, Joining, Menu, ModelName, Msg, Player, Spot, Team, DEAD_DEAD,
    DEAD_RESPAWNABLE, DEFAULT_FOV, FL_CLIENT, FL_FAKECLIENT, FL_PROXY, FL_SPECTATOR, SPAWN_LIFT,
};
use crate::actors::Actors;
use crate::bots;
use crate::bots::events::Deed;
use crate::bots::random_spawns;
use crate::combat::killed;
use crate::consts::{DMG_GENERIC, EF_NODRAW, EF_NOINTERP, MOVETYPE_NOCLIP, SOLID_NOT};
use crate::entity::GameState;
use crate::multiplay::Rules;
use crate::pathtrack::{unit, unrounded};
use crate::rules;
use crate::rules::FADETOBLACK_STAY;
use crate::spawnpoints::SpawnPoint;
use crate::toggle;
use crate::weapons::inventory;

/// joining_think: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn joining_think(
    player: &mut Player,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks
        .joining_think
        .dispatch(&mut (), eng, ent, |_, eng, a_player| {
            joining_think_port(player, eng, ids, a_player)
        })
}

/// A new player first has its menu closed and its item bits sent, then goes on to the team menu,
/// while the view goes round the cameras of the map. The GETINTOGAME case is run by PreThink
/// through `get_into_game`, which needs the whole player table; it always returns true, so that
/// case skips the camera. READINGLTEXT is never seen: ClientPutInServer overwrites it with
/// SHOWLTEXT.
fn joining_think_port(player: &mut Player, eng: &mut dyn EngineApi, ids: &Ids, ent: u16) {
    match player.joining {
        Joining::Joined => {}
        Joining::ShowLText => {
            hud::reset_menu(eng, ids, ent, player);
            player.joining = Joining::ShowTeamSelect;
            // m_fLastMovement = gpGlobals->time.
            player.last_movement = eng.time();
            player.mission_briefing = false;
            hud::item_status(eng, ids, ent, 0);
        }
        // `if (GetIntoGame) return;`: GetIntoGame always succeeds.
        Joining::GetIntoGame => return,
        Joining::ShowTeamSelect | Joining::PickingTeam => {}
    }
    // With one camera the time is 0 and the view stays.
    let due = eng.time() >= player.intro_cam_time && player.intro_cam_time > 0.0;
    if let Some(camera) = player.intro_camera.filter(|_| due) {
        const CLASS: &str = "trigger_camera";
        let next = eng
            .find_entity_by_string(Some(camera), EntField::ClassName, CLASS)
            .or_else(|| eng.find_entity_by_string(None, EntField::ClassName, CLASS));
        // A camera without a target ends the round of the cameras.
        player.intro_camera = next.filter(|&c| look_through(eng, ent, c));
        if player.intro_camera.is_some() {
            if let Some(v) = eng.ent_mut(ent) {
                v.velocity = [0.0; 3];
                v.punchangle = [0.0; 3];
                v.fixangle = 1;
            }
            player.intro_cam_time = eng.time() + 6.0;
        }
    }
}

/// Puts the player `ent` at the trigger_camera `camera` with the view to the target of the camera.
/// False, with no change, when there is no such target.
pub(crate) fn look_through(eng: &mut dyn EngineApi, ent: u16, camera: u16) -> bool {
    let Some(v) = eng.ent(camera) else {
        return false;
    };
    let origin = v.origin;
    let name = v.target.clone();
    let target = eng.find_entity_by_string(None, EntField::TargetName, &name);
    let Some(target) = target.and_then(|t| eng.ent(t)).map(|v| v.origin) else {
        return false;
    };
    let angles = camera_angles(origin, target);
    eng.set_origin(ent, origin);
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = angles;
        v.v_angle = angles;
        v.view_ofs = [0.0; 3];
    }
    true
}

/// `MENU_SLOT_TEAM_*`.
pub(crate) const SLOT_TERRORIST: i32 = 1;
pub(crate) const SLOT_CT: i32 = 2;
const SLOT_VIP: i32 = 3;
pub(crate) const SLOT_RANDOM: i32 = 5;
pub(crate) const SLOT_SPECT: i32 = 6;

/// `numSkins` of HandleMenu_ChooseAppearance, CS_NUM_SKIN.
const NUM_SKINS: i32 = 4;

/// What a join reads from the server beside the players and the rules.
pub struct JoinCtx<'a> {
    /// The spawn spots, which TeamFull counts and the placement uses.
    pub spawns: &'a [SpawnPoint],
    /// The player's name for the join notice; empty when it has none.
    pub name: &'a str,
    /// The damage chains the Kill of a living player runs through.
    pub hooks: &'a gs_hooks::CombatHooks,
    /// `m_bSkipShowMenu`: with mp_auto_join_team no menu is shown.
    pub skip_menu: bool,
}

/// Runs `jointeam` or `joinclass` for edict `ent`. Any other command gives `false` and
/// leaves the players alone. The row of `ent` exists from its first command on.
/// The jointeam and joinclass branches of ClientCommand.
#[allow(clippy::too_many_arguments)]
pub fn command(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    rules: &mut Rules,
    ctx: &JoinCtx,
    cmd: &str,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    players.entry(ent).or_default();
    let name = crate::cmd_argv(cmd, 0);
    // Q_atoi: a missing or bad argument is 0, and a valid prefix is enough.
    let slot = crate::entvars::atoi(crate::cmd_argv(cmd, 1));
    match name.as_str() {
        "jointeam" => {
            jointeam(state, players, eng, ids, ent, rules, ctx, slot, hooks);
            true
        }
        "joinclass" => {
            joinclass(state, players, eng, ids, ent, rules, slot, hooks);
            true
        }
        // ClientCommand's `chooseteam`.
        "chooseteam" => {
            choose_team_command(hooks, players, eng, ids, ent, rules);
            true
        }
        // ClientCommand's showbriefing.
        "showbriefing" => {
            // m_iTeam != UNASSIGNED: a spectator passes this test, and PFLAG_OBSERVER stops it.
            if !state.world.briefing.is_empty()
                && players.get(&ent).is_some_and(|p| {
                    matches!(p.menu, Menu::Off | Menu::Plugin)
                        && (p.team.is_some() || p.spectator)
                        && !p.observer_locked
                })
            {
                hud::menu_print(eng, ids, ent, &state.world.briefing);
                if let Some(player) = players.get_mut(&ent) {
                    player.mission_briefing = true;
                }
            }
            true
        }
        "become_vip" => {
            if rules.map_has_vip_zone()
                && players.get(&ent).is_some_and(|p| {
                    p.joining == Joining::Joined && p.team == Some(Team::CounterTerrorist)
                })
            {
                rules.add_to_vip_queue(eng, ids, players, ent);
            } else {
                hud::client_print(
                    eng,
                    ids,
                    ent,
                    hud::HUD_PRINTCENTER,
                    "#Command_Not_Available",
                );
            }
            true
        }
        _ => false,
    }
}

/// The jointeam branch. A taken slot opens the appearance menu, except the spectate and VIP slots,
/// which close every menu. A refused slot shows the team menu again, with the Team Select text of a
/// player who has not joined yet.
#[allow(clippy::too_many_arguments)]
fn jointeam(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    rules: &mut Rules,
    ctx: &JoinCtx,
    slot: i32,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(menu) = players.get(&ent).map(|p| p.menu) else {
        return;
    };
    if matches!(menu, Menu::ChooseAppearance) {
        hud::client_print(
            eng,
            ids,
            ent,
            hud::HUD_PRINTCENTER,
            "#Command_Not_Available",
        );
        return;
    }
    if choose_team(state, players, eng, ids, ent, rules, ctx, slot, hooks) {
        if let Some(p) = players.get_mut(&ent) {
            if slot == SLOT_VIP || slot == SLOT_SPECT || p.is_vip {
                hud::reset_menu(eng, ids, ent, p);
            } else {
                p.menu = Menu::ChooseAppearance;
            }
        }
        return;
    }
    show_team_menu(hooks, players, eng, ids, ent);
}

/// The `chooseteam` command (no career): the team menu, with the VIP slot for a joined CT on a VIP
/// map and the spectate slot during the freeze or when dead. A dead player who has changed team
/// once is refused.
fn choose_team_command(
    hooks: &gs_hooks::CombatHooks,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    rules: &Rules,
) {
    let dead = is_dead(eng, ent);
    let Some(p) = players.get_mut(&ent) else {
        return;
    };
    if matches!(p.menu, Menu::ChooseAppearance) {
        return;
    }
    if p.team_changed && dead {
        hud::client_print(eng, ids, ent, hud::HUD_PRINTCENTER, "#Only_1_Team_Change");
        return;
    }
    p.menu = Menu::ChooseTeam;
    let vgui = p.vgui_menus;
    let spect = rules.freeze_period || dead;
    let base = hud::MENU_KEY_1 | hud::MENU_KEY_2 | hud::MENU_KEY_5 | hud::MENU_KEY_0;
    let vip_menu = rules.map_has_vip_zone()
        && p.joining == Joining::Joined
        && p.team == Some(Team::CounterTerrorist);
    let (keys, text) = match (vip_menu, spect) {
        (true, true) => (
            base | hud::MENU_KEY_3 | hud::MENU_KEY_6,
            "#IG_VIP_Team_Select_Spect",
        ),
        (true, false) => (base | hud::MENU_KEY_3, "#IG_VIP_Team_Select"),
        (false, true) => (base | hud::MENU_KEY_6, "#IG_Team_Select_Spect"),
        (false, false) => (base, "#IG_Team_Select"),
    };
    hud::show_vgui_menu(hooks, eng, ids, ent, vgui, hud::VGUI_MENU_TEAM, keys, text);
}

/// The team menu again after a refused pick: m_iMenu goes back to Menu_ChooseTeam and the menu
/// shows the Team Select text of a player who has not joined yet (as after a refused
/// jointeam).
fn show_team_menu(
    hooks: &gs_hooks::CombatHooks,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
) {
    let Some(p) = players.get_mut(&ent) else {
        return;
    };
    p.menu = Menu::ChooseTeam;
    let vgui = p.vgui_menus;
    if matches!(p.joining, Joining::Joined) {
        let keys = hud::MENU_KEY_1 | hud::MENU_KEY_2 | hud::MENU_KEY_5 | hud::MENU_KEY_0;
        hud::show_vgui_menu(
            hooks,
            eng,
            ids,
            ent,
            vgui,
            hud::VGUI_MENU_TEAM,
            keys,
            "#IG_Team_Select",
        );
    } else {
        let keys = hud::MENU_KEY_1 | hud::MENU_KEY_2 | hud::MENU_KEY_5;
        hud::show_vgui_menu(
            hooks,
            eng,
            ids,
            ent,
            vgui,
            hud::VGUI_MENU_TEAM,
            keys,
            "#Team_Select",
        );
    }
}

/// The old-menu arms of menuselect, which run only when the client has VGUI menus off
/// (canOpenOldMenu). Menu_ChooseTeam shows the team menu again when the pick is refused;
/// Menu_IGChooseTeam makes the pick and does nothing more; Menu_ChooseAppearance makes the model
/// pick. Any other menu gives nothing.
#[allow(clippy::too_many_arguments)]
pub(crate) fn old_menu_select(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    rules: &mut Rules,
    ctx: &JoinCtx,
    menu: Menu,
    slot: i32,
    hooks: &gs_hooks::CombatHooks,
) {
    match menu {
        Menu::ChooseTeam => {
            if !choose_team(state, players, eng, ids, ent, rules, ctx, slot, hooks) {
                show_team_menu(hooks, players, eng, ids, ent);
            }
        }
        Menu::IgChooseTeam => {
            choose_team(state, players, eng, ids, ent, rules, ctx, slot, hooks);
        }
        Menu::ChooseAppearance => {
            choose_appearance(state, players, eng, ids, ent, rules, slot, hooks)
        }
        _ => {}
    }
}

/// The team a new player gets from humans_join_team. With mp_auto_join_team a random look follows
/// with no menu. A refused pick shows the team menu.
pub(crate) fn auto_join(
    state: &mut GameState,
    actors: &mut Actors,
    eng: &mut dyn EngineApi,
    ent: u16,
    name: &str,
    slot: i32,
) {
    let Actors {
        players,
        rules,
        ids,
        hooks,
    } = actors;
    // Only a new player's first think gets here, so the copy of the spawn spots is rare.
    let spawns = state.spawn_points.clone();
    let ctx = JoinCtx {
        spawns: &spawns,
        name,
        hooks,
        skip_menu: crate::rules::auto_join_team(eng),
    };
    if choose_team(
        state,
        players,
        eng,
        ids,
        ent,
        rules,
        &ctx,
        slot,
        actors.hooks,
    ) {
        if slot != SLOT_SPECT && ctx.skip_menu {
            choose_appearance(state, players, eng, ids, ent, rules, 6, actors.hooks);
        }
    } else {
        let vgui = players.get(&ent).is_some_and(|p| p.vgui_menus);
        crate::rules::team_menu(actors.hooks, eng, ids, ent, vgui);
    }
}

/// choose_team: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn choose_team(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    rules: &mut Rules,
    ctx: &JoinCtx,
    slot: i32,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    hooks
        .choose_team
        .dispatch(&mut (), eng, ent, slot, |_, eng, a_player, a_slot| {
            choose_team_port(
                state, players, eng, ids, a_player, rules, ctx, a_slot, hooks,
            )
        })
}

/// HandleMenu_ChooseTeam. With `bot_auto_vacate` a human who finds the teams full takes the slot of
/// a bot. A team the player can join is switched to, with its class menu, a Kill for a living
/// player and the join notice. Returns whether the slot was taken. has_disconnected has no
/// counterpart: a player that left has no row.
#[allow(clippy::too_many_arguments)]
fn choose_team_port(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    rules: &mut Rules,
    ctx: &JoinCtx,
    slot: i32,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    // The VIP may leave only when dead and with another CT queued.
    if players.get(&ent).is_some_and(|p| p.is_vip)
        && (!is_dead(eng, ent) || rules.is_vip_queue_empty(players))
    {
        hud::client_print(
            eng,
            ids,
            ent,
            hud::HUD_PRINTCENTER,
            "#Cannot_Switch_From_VIP",
        );
        eng.stuff_cmd(ent, "slot10\n");
        return true;
    }
    let team: Option<Team> = match slot {
        SLOT_TERRORIST => Some(Team::Terrorist),
        SLOT_CT => Some(Team::CounterTerrorist),
        SLOT_VIP => {
            if rules.map_has_vip_zone()
                && players
                    .get(&ent)
                    .is_some_and(|p| p.team == Some(Team::CounterTerrorist))
            {
                rules.add_to_vip_queue(eng, ids, players, ent);
                eng.stuff_cmd(ent, "slot10\n");
                return true;
            }
            return false;
        }
        SLOT_RANDOM => {
            let team = rules.select_default_team(eng, ctx.spawns, hooks);
            let team = team.or_else(|| {
                let vacates = may_vacate(hooks, state, players, eng, ent);
                vacates.then(|| vacate_any_team(players, eng)).flatten()
            });
            if team.is_none() {
                return false;
            }
            team
        }
        SLOT_SPECT => return spectate(state, players, eng, ids, ent, rules, ctx, hooks),
        _ => return false,
    };
    if rules.team_full(eng, team, ctx.spawns, hooks) {
        let made_room =
            may_vacate(hooks, state, players, eng, ent) && vacate_team(players, eng, team);
        if !made_room {
            let text = if team == Some(Team::Terrorist) {
                "#Terrorists_Full"
            } else {
                "#CTs_Full"
            };
            hud::client_print(eng, ids, ent, hud::HUD_PRINTCENTER, text);
            return false;
        }
    }
    let Some((cur_id, was_spectator)) = players.get(&ent).map(|p| (p.team_index(), p.spectator))
    else {
        return false;
    };
    // A player may stay on its own team, so it can only change its model.
    if rules.team_stacked(eng, team, cur_id, hooks) {
        let text = if team == Some(Team::Terrorist) {
            "#Too_Many_Terrorists"
        } else {
            "#Too_Many_CTs"
        };
        hud::client_print(eng, ids, ent, hud::HUD_PRINTCENTER, text);
        return false;
    }
    // humans_join_team: "CT" or "T" refuses the other team, but not to a bot and not with
    // mp_auto_join_team 1.
    let is_bot = players
        .get(&ent)
        .is_some_and(|p| crate::questions::asked_bot(hooks, eng, ent, p));
    let is_fake = eng.ent(ent).is_some_and(|v| v.flags & FL_FAKECLIENT != 0);
    let free = is_bot || is_fake || eng.cvar_get_float(CvarRef::Name("mp_auto_join_team")) == 1.0;
    let human = match eng.cvar_get_string(CvarRef::Name("humans_join_team")) {
        _ if free => None,
        s if s.eq_ignore_ascii_case("CT") => Some(Team::CounterTerrorist),
        s if s.eq_ignore_ascii_case("T") => Some(Team::Terrorist),
        _ => None,
    };
    if let Some(human) = human {
        if team != Some(human) {
            let text = if team == Some(Team::Terrorist) {
                "Humans can only be CT!"
            } else {
                "Humans can only be terrorists!"
            };
            hud::client_print(eng, ids, ent, hud::HUD_PRINTCENTER, text);
            return false;
        }
    }
    // Dead and already changed once: deny.
    let Some(p) = players.get(&ent) else {
        return false;
    };
    if p.team_changed && is_dead(eng, ent) {
        hud::client_print(eng, ids, ent, hud::HUD_PRINTCENTER, "#Only_1_Team_Change");
        return false;
    }
    if was_spectator {
        super::money::check_start_money(eng);
        let start = super::money::start_money(eng);
        if let Some(p) = players.get_mut(&ent) {
            p.not_killed = true;
            p.ignores_chat = Default::default();
            super::money::add_account(
                p,
                eng,
                ids,
                ent,
                start,
                super::money::RewardType::PlayerSpecJoin,
                false,
                hooks,
            );
            p.joining = Joining::PickingTeam;
            p.team_kills = 0;
            p.has_nightvision = false;
            p.hostages_killed = 0;
            p.dead_time = 0.0;
        }
        if let Some(v) = eng.ent_mut(ent) {
            v.solid = SOLID_NOT;
            v.movetype = MOVETYPE_NOCLIP;
            v.effects = EF_NODRAW | EF_NOINTERP;
            // DAMAGE_NO.
            v.takedamage = 0;
            v.deadflag = DEAD_DEAD as u8;
            v.punchangle = [0.0; 3];
        }
        hud::item_status(eng, ids, ent, 0);
        eng.set_model(ent, "models/player.mdl");
    }
    // The class menu of the team, keys 1 to 5.
    let shown_team = team.filter(|_| !ctx.skip_menu);
    if let Some(team) = shown_team {
        let (menu, text) = match team {
            Team::CounterTerrorist => (hud::VGUI_MENU_CLASS_CT, "#CT_Select"),
            Team::Terrorist => (hud::VGUI_MENU_CLASS_T, "#Terrorist_Select"),
        };
        let keys =
            hud::MENU_KEY_1 | hud::MENU_KEY_2 | hud::MENU_KEY_3 | hud::MENU_KEY_4 | hud::MENU_KEY_5;
        let vgui = players.get(&ent).is_some_and(|p| p.vgui_menus);
        hud::show_vgui_menu(ctx.hooks, eng, ids, ent, vgui, menu, keys, text);
    }
    if let Some(p) = players.get_mut(&ent).filter(|_| !ctx.skip_menu) {
        p.menu = Menu::ChooseAppearance;
    }
    // A living player is killed before the switch.
    if !ctx.skip_menu && !is_dead(eng, ent) {
        let mut actors = Actors {
            players: &mut *players,
            rules: &mut *rules,
            ids,
            hooks: ctx.hooks,
        };
        killed::kill(state, &mut actors, eng, ent);
    }
    let Some(p) = players.get_mut(&ent) else {
        return false;
    };
    // The team switch, then TeamChangeUpdate.
    let old_team = crate::get_team(p.team_index());
    p.team_changed = true;
    p.team = team;
    p.spectator = false;
    state.bots.on_player_event(
        ctx.hooks,
        eng,
        ent,
        Deed::Silent {
            event: crate::bots::events::event::PLAYER_CHANGED_TEAM,
            other: None,
        },
    );
    team_change_update(players, eng, ids, ent, hooks);
    // The join notice to everyone, then the log line.
    let text = if team == Some(Team::Terrorist) {
        "#Game_join_terrorist"
    } else {
        "#Game_join_ct"
    };
    let name = if ctx.name.is_empty() {
        "<unconnected>"
    } else {
        ctx.name
    };
    hud::text_msg_all(eng, ids, hud::HUD_PRINTNOTIFY, text, &[name]);
    if let Some(p) = players.get(&ent) {
        let who = crate::log_name_id(eng, ent, &p.netname);
        let new_team = crate::get_team(p.team_index());
        crate::util_log_printf(
            eng,
            format!("\"{who}<{old_team}>\" joined team \"{new_team}\"\n"),
        );
    }
    true
}

/// The spectate slot of HandleMenu_ChooseTeam. Spectating is allowed with allow_spectators or for a
/// proxy, and only in the freeze time or when dead. A living player on a team is killed first. The
/// spectator then starts observing at the spawn spot, and the fade to black stays faded in when
/// mp_fadetoblack is STAY.
#[allow(clippy::too_many_arguments)]
fn spectate(
    state: &mut GameState,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    rules: &mut Rules,
    ctx: &JoinCtx,
    hooks: &gs_hooks::CombatHooks,
) -> bool {
    let proxy = eng.ent_mut(ent).is_some_and(|v| v.flags & FL_PROXY != 0);
    if !rules.allow_spectators(eng) && !proxy {
        hud::client_print(eng, ids, ent, hud::HUD_PRINTCENTER, "#Cannot_Be_Spectator");
        // CLIENT_COMMAND "slot10" to close the menu.
        eng.stuff_cmd(ent, "slot10\n");
        return false;
    }
    let Some(p) = players.get(&ent) else {
        return false;
    };
    if p.spectator {
        return true;
    }
    if !(rules.freeze_period || is_dead(eng, ent)) {
        hud::client_print(eng, ids, ent, hud::HUD_PRINTCENTER, "#Cannot_Be_Spectator");
        // CLIENT_COMMAND "slot10" to close the menu.
        eng.stuff_cmd(ent, "slot10\n");
        return false;
    }
    // A living player on a team is killed and scores the death, then loses its items.
    let on_team = players.get(&ent).is_some_and(|p| p.team.is_some());
    if on_team && !is_dead(eng, ent) {
        let mut actors = Actors {
            players: &mut *players,
            rules: &mut *rules,
            ids,
            hooks: ctx.hooks,
        };
        if killed::kill(state, &mut actors, eng, ent) {
            if let Some(v) = eng.ent_mut(ent) {
                v.frags += 1.0;
            }
        }
    }
    {
        let actors = &mut Actors {
            players: &mut *players,
            rules: &mut *rules,
            ids,
            hooks: ctx.hooks,
        };
        inventory::remove_all_items(state, actors, eng, ent, true);
    }
    // The log line, with the team before the switch. A spectator is gone above.
    if let Some(p) = players.get(&ent) {
        let who = crate::log_player(eng, ent, p);
        crate::util_log_printf(eng, format!("\"{who}\" joined team \"SPECTATOR\"\n"));
    }
    if let Some(p) = players.get_mut(&ent) {
        p.spectator = true;
        p.team = None;
        p.joining = Joining::Joined;
        super::money::add_account(
            p,
            eng,
            ids,
            ent,
            0,
            super::money::RewardType::PlayerSpecJoin,
            false,
            hooks,
        );
    }
    let (frags, deaths) = hud::frags_and_deaths(eng, players, ent);
    hud::score_info(eng, ids, MsgDest::All, ent, frags, deaths, 0);
    if let Some(p) = players.get_mut(&ent) {
        // m_pIntroCamera = nullptr.
        p.intro_camera = None;
        p.team_changed = true;
    }
    state.bots.on_player_event(
        ctx.hooks,
        eng,
        ent,
        Deed::Silent {
            event: crate::bots::events::event::PLAYER_CHANGED_TEAM,
            other: None,
        },
    );
    team_change_update(players, eng, ids, ent, hooks);
    // GetPlayerSpawnSpot, then StartObserver at the spot entity's origin and angles.
    let vip = players.get(&ent).is_some_and(|p| p.is_vip);
    let (spot, spot_origin) = spawn_spot(
        state,
        &mut Actors {
            players: &mut *players,
            rules: &mut *rules,
            ids,
            hooks: ctx.hooks,
        },
        eng,
        ent,
        None,
        vip,
        |state, actors, eng, spot| {
            place_at_spawn_spot(eng, ent, spot);
            fire_spawn_target(state, actors, eng, ent, spot);
        },
    );
    death::start_observer(
        state,
        players,
        rules,
        eng,
        ids,
        ent,
        death::ObserverStart {
            origin: spot_origin,
            angles: spot.angles,
        },
        true,
        hooks,
    );
    // StartObserver has sent the Spectator message. The fade back in when the fade to black stays.
    if eng.cvar_get_float(CvarRef::Name("mp_fadetoblack")) == FADETOBLACK_STAY {
        // UTIL_ScreenFade(pPlayer, black, 0.001, 0, 0, FFADE_IN), the flags 0 of FFADE_IN.
        let body = crate::combat::flash::screen_fade_body([0, 0, 0], 0.001, 0.0, 0, 0);
        observer::send_screen_fade(eng, ids, ent, body);
    }
    true
}

/// TeamChangeUpdate: the team to everyone, then the score state of the player to every player when
/// it has a team or is a spectator.
pub(crate) fn team_change_update(
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(p) = players.get(&ent) else {
        return;
    };
    hud::team_info(eng, ids, MsgDest::All, ent, p.team_index());
    if p.team_index() != 0 {
        for (&dest, receiver) in players {
            let score = rules::score_state(eng, (ent, p), (dest, receiver.team_index()), hooks);
            hud::score_attrib(eng, ids, MsgDest::One(dest), ent, score);
        }
    }
}

/// `MAX_PLAYER_USE_RADIUS`: the radius a spawn spot must be clear of players in.
const MAX_PLAYER_USE_RADIUS: f32 = 64.0;

/// The placement of a player at a spawn spot, GetPlayerSpawnSpot. The spot comes from
/// `entselect_spawn_point`. The origin is one unit above the spot, the view angle is zero
/// and the angles are the spot's. With no spot the origin is the world's, one unit up.
#[cfg(test)]
pub(crate) fn get_player_spawn_spot(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    team: Option<Team>,
    vip: bool,
) -> Spot {
    get_player_spawn_spot_entity(state, actors, eng, ent, team, vip).0
}

/// GetPlayerSpawnSpot, with the spot entity's own origin as well: the observer paths give
/// StartObserver that origin.
pub(crate) fn get_player_spawn_spot_entity(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    team: Option<Team>,
    vip: bool,
) -> (Spot, [f32; 3]) {
    let point = if actors.rules.is_multiplayer() {
        entselect_spawn_point(state, actors, eng, ent, team, vip)
    } else {
        // CHalfLifeTraining::GetPlayerSpawnSpot does not check the master or fire the spot's
        // target: it takes the first info_player_start exactly as UTIL_FindEntityByClassname.
        state
            .spawn_points
            .iter()
            .find(|spot| !spot.deathmatch && !spot.removed)
            .map(|spot| (spot.ent, spot.origin, spot.angles))
    };
    if !actors.rules.is_multiplayer() && point.is_none() {
        eng.alert_message(
            AlertType::Error,
            b"PutClientInServer: no info_player_start on level",
        );
    }
    let (_, origin, angles) = point.unwrap_or_default();
    let spot = Spot {
        origin: [origin[0], origin[1], origin[2] + SPAWN_LIFT],
        angles,
        v_angle: [0.0; 3],
        fixangle: true,
        place: point.is_some() || actors.rules.is_multiplayer(),
        ent: point.map(|(point, ..)| point),
    };
    (spot, origin)
}

/// GetPlayerSpawnSpot under its chain. `place` puts the player at the picked spot and calls
/// `fire_spawn_target`. The result is that spot and the spawn point's own origin.
///
/// With a handler that stops the call or gives another spawn point, the spot to use has the
/// player's origin as it is, the angles and the origin of that point (zero for none), and
/// `place` false.
pub(crate) fn spawn_spot(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    team: Option<Team>,
    vip: bool,
    place: impl FnOnce(&mut GameState, &mut Actors<'_>, &mut dyn EngineApi, &Spot),
) -> (Spot, [f32; 3]) {
    // CHalfLifeTraining::GetPlayerSpawnSpot has no chain.
    if !actors.rules.is_multiplayer() {
        let (spot, origin) = get_player_spawn_spot_entity(state, actors, eng, ent, team, vip);
        place(state, actors, eng, &spot);
        return (spot, origin);
    }
    let hooks = actors.hooks;
    let mut picked = None;
    let point = hooks
        .get_player_spawn_spot
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            let (spot, origin) = get_player_spawn_spot_entity(state, actors, eng, ent, team, vip);
            place(state, actors, eng, &spot);
            picked = Some((spot, origin));
            spot.ent
        });
    if let Some(picked) = picked.filter(|(spot, _)| spot.ent == point) {
        return picked;
    }
    let (origin, angles) = point
        .and_then(|point| eng.ent(point))
        .map_or(([0.0; 3], [0.0; 3]), |v| (v.origin, v.angles));
    let spot = Spot {
        origin: eng.ent(ent).map_or([0.0; 3], |v| v.origin),
        angles,
        v_angle: [0.0; 3],
        fixangle: true,
        place: false,
        ent: point,
    };
    (spot, origin)
}

/// The spawn point fires its target when a player was placed there. Every caller of
/// `spawn_spot` calls this after it placed the player.
pub(crate) fn fire_spawn_target(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    spot: &Spot,
) {
    if !actors.rules.is_multiplayer() {
        return;
    }
    let point = spot.ent.and_then(|point| eng.ent(point));
    let Some(target) = point.map(|v| &v.target).filter(|t| !t.is_empty()) else {
        return;
    };
    let target = target.clone();
    let toggle = crate::kind::UseType::Toggle;
    crate::fire::fire_targets(state, actors, eng, &target, Some(ent), Some(ent), toggle);
}

/// The writes GetPlayerSpawnSpot makes on the player: the origin at the spot, the view angle and
/// velocity and punchangle zero, the angles of the spot, fixangle. The origin is written, not set:
/// the original does not relink here (StartObserver does).
pub(crate) fn place_at_spawn_spot(eng: &mut dyn EngineApi, ent: u16, spot: &Spot) {
    if !spot.place {
        return;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.origin = spot.origin;
        v.v_angle = spot.v_angle;
        v.velocity = [0.0; 3];
        v.angles = spot.angles;
        v.punchangle = [0.0; 3];
        v.fixangle = i32::from(spot.fixangle);
    }
}

/// A spot whose `master` is not triggered for `ent` is unavailable. Otherwise it is taken when
/// a living player other than `ent` is within `radius` of its origin.
fn is_spawn_point_valid(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
    spot: &SpawnPoint,
    radius: f32,
) -> bool {
    let own = spot
        .master
        .as_deref()
        .is_none_or(|master| toggle::master_triggered(state, players, eng, master, Some(ent)));
    if !questions::is_triggered(hooks, eng, spot.ent, Some(ent), own) {
        return false;
    }
    let mut found = None;
    while let Some(e) = eng.find_entity_in_sphere(found, spot.origin, radius) {
        if crate::questions::asked_player(hooks, eng, e)
            && e != ent
            && crate::questions::asked_alive(hooks, eng, e)
        {
            return false;
        }
        found = Some(e);
    }
    true
}

/// The walk takes the spots `kind` of `spawns`, in map order from the one after `cursor` (the edict
/// last spawned at), wrapping, and gives the first that is clear within `radius` and has an origin.
/// It draws no random numbers. When every spot is taken, the first spot is given with `full` set:
/// the caller then telefrags the players on it (`telefrag`). Returns the spot's index in `spawns`
/// and `full`, or None when there is no spot of the kind.
#[allow(clippy::too_many_arguments)]
fn walk_spots(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
    spawns: &[SpawnPoint],
    kind: &[usize],
    cursor: Option<u16>,
    radius: f32,
) -> Option<(usize, bool)> {
    if kind.is_empty() {
        return None;
    }
    // The walk starts at the spot after the cursor, and after the last spot at the first. A cursor
    // behind the last spot, which is a spot of another class, gives the last one again
    // (UTIL_FindEntityByString_Old).
    let last = kind.len() - 1;
    let start = cursor.map_or(0, |cursor| {
        let next = kind.iter().position(|&i| spawns[i].ent > cursor);
        next.unwrap_or(if spawns[kind[last]].ent == cursor {
            0
        } else {
            last
        })
    });
    for k in 0..kind.len() {
        let i = kind[(start + k) % kind.len()];
        let s = &spawns[i];
        if is_spawn_point_valid(hooks, state, players, eng, ent, s, radius) && s.origin != [0.0; 3]
        {
            return Some((i, false));
        }
    }
    Some((kind[start], true))
}

/// SelectSpawnSpot of a team's class: the spots of `spawn_points` of kind `deathmatch`.
fn select_spawn_spot(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
    deathmatch: bool,
    cursor: Option<u16>,
) -> Option<(usize, bool)> {
    let spawns = &state.spawn_points;
    let kind: Vec<usize> = (0..spawns.len())
        .filter(|&i| spawns[i].deathmatch == deathmatch && !spawns[i].removed)
        .collect();
    let radius = MAX_PLAYER_USE_RADIUS;
    walk_spots(
        hooks, state, players, eng, ent, spawns, &kind, cursor, radius,
    )
}

/// SelectSpawnSpot of info_spawn_point, which keeps players farther off.
fn select_random_spot(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> Option<(u16, [f32; 3], [f32; 3])> {
    // A mesh loaded later than the level: its spots are still with the bots.
    state.take_random_spawns();
    let spawns = &state.random_spawns;
    let kind: Vec<usize> = (0..spawns.len()).filter(|&i| !spawns[i].removed).collect();
    let cursor = state.last_random_spawn;
    let (spot, full) = walk_spots(
        actors.hooks,
        state,
        actors.players,
        eng,
        ent,
        spawns,
        &kind,
        cursor,
        RANDOM_SPAWN_RADIUS,
    )?;
    let found = &mut state.random_spawns[spot];
    let unturned = state.unturned_spawns.iter().position(|&e| e == found.ent);
    if let Some(at) = unturned {
        state.unturned_spawns.swap_remove(at);
        found.angles = [0.0, random_spawns::open_yaw(eng, found.origin), 0.0];
        if let Some(v) = eng.ent_mut(found.ent) {
            v.angles = found.angles;
        }
    }
    let placement = (found.ent, found.origin, found.angles);
    if full {
        clear_spot(state, actors, eng, ent, placement.1);
    }
    state.last_random_spawn = Some(placement.0);
    Some(placement)
}

/// How far a living player has to be from a random spawn point.
const RANDOM_SPAWN_RADIUS: f32 = 512.0;

/// The tail of SelectSpawnSpot: no spot was free, so every player other than `ent` within
/// MAX_PLAYER_USE_RADIUS of the spot takes TakeDamage(world, world, 200, DMG_GENERIC) before `ent`
/// spawns there. The sphere walk goes on from the last entity found.
fn telefrag(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    origin: [f32; 3],
) {
    let mut found = None;
    while let Some(other) = eng.find_entity_in_sphere(found, origin, MAX_PLAYER_USE_RADIUS) {
        found = Some(other);
        if crate::questions::asked_player(actors.hooks, eng, other) && other != ent {
            crate::combat::multidamage::take_damage(
                state,
                actors,
                eng,
                other,
                0,
                0,
                TELEFRAG_DAMAGE,
                DMG_GENERIC,
            );
        }
    }
}

/// The damage of the spawn telefrag.
const TELEFRAG_DAMAGE: f32 = 200.0;

/// SelectSpawnSpot's walk, then its telefrag when every spot was taken, unless
/// `mp_kill_filled_spawn` is 0.
fn select_and_clear(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    deathmatch: bool,
    cursor: Option<u16>,
) -> Option<usize> {
    let (spot, full) = select_spawn_spot(
        actors.hooks,
        state,
        actors.players,
        eng,
        ent,
        deathmatch,
        cursor,
    )?;
    if full {
        let origin = state.spawn_points[spot].origin;
        clear_spot(state, actors, eng, ent, origin);
    }
    Some(spot)
}

/// The telefrag of a taken spot, unless `mp_kill_filled_spawn` is 0.
fn clear_spot(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    origin: [f32; 3],
) {
    if eng.cvar_get_float(CvarRef::Name("mp_kill_filled_spawn")) != 0.0 {
        telefrag(state, actors, eng, ent, origin);
    }
}

/// select_spawn_point: the function below, under its chain. An edict a handler names gives its own
/// origin and angles, and 0 gives no spot.
pub(crate) fn entselect_spawn_point(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    team: Option<Team>,
    vip: bool,
) -> Option<(u16, [f32; 3], [f32; 3])> {
    let hooks = actors.hooks;
    let mut found = None;
    let chosen = hooks
        .select_spawn_point
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            found = entselect_spawn_point_port(state, actors, eng, ent, team, vip);
            found.map_or(0, |spot| spot.0)
        });
    match found {
        Some(spot) if spot.0 == chosen => found,
        _ if chosen == 0 => None,
        _ => eng.ent(chosen).map(|v| (chosen, v.origin, v.angles)),
    }
}

/// With `mp_randomspawn` a player takes an info_spawn_point; a map with none sends the team to its
/// spots. With `coop` every player takes the first info_player_start; no class makes an
/// info_player_coop, so no map has one. Without `coop` a Terrorist walks the deathmatch spots from
/// its cursor, a CT the start spots. Any other team, or a team whose walk finds nothing, takes the
/// first deathmatch spot (the startspot path). The cursor of the team is set to the spot it got, as
/// ReturnSpot does, so the next spawn walks on from there. The VIP (`vip`, m_bIsVIP) takes the
/// first info_vip_start, unchecked, and the CT cursor is set to it; with none it walks the CT
/// spots. A map with no spot at all gives None: the original returns the world, and the cursors
/// stay. The spot's edict, origin and angles are returned.
fn entselect_spawn_point_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    team: Option<Team>,
    vip: bool,
) -> Option<(u16, [f32; 3], [f32; 3])> {
    // ReturnSpot: a Terrorist sets its own cursor, anyone else the CT one.
    let set_cursor = |state: &mut GameState, spot: u16| {
        if team == Some(Team::Terrorist) {
            state.last_t_spawn = Some(spot);
        } else {
            state.last_ct_spawn = Some(spot);
        }
    };
    let coop = state.coop != 0;
    let random = !coop && eng.cvar_get_float(CvarRef::Name("mp_randomspawn")) > 0.0;
    if random {
        // A random spot is given at once, and no team cursor moves.
        if let Some(spot) = select_random_spot(state, actors, eng, ent) {
            return Some(spot);
        }
    }
    // With none, the VIP goes to the start spots of the CTs, not to info_vip_start.
    let vip = vip && !random;
    let first = match (coop, vip) {
        (true, _) => Some("info_player_start"),
        (false, true) => Some("info_vip_start"),
        (false, false) => None,
    };
    if let Some(class) = first {
        if let Some(start) = eng.find_entity_by_string(None, EntField::ClassName, class) {
            set_cursor(state, start);
            return eng.ent(start).map(|v| (start, v.origin, v.angles));
        }
    }
    let walked = match team {
        _ if coop => None,
        Some(Team::Terrorist) if !vip => {
            let cursor = state.last_t_spawn;
            select_and_clear(state, actors, eng, ent, true, cursor)
        }
        None if !vip => None,
        _ => {
            let cursor = state.last_ct_spawn;
            select_and_clear(state, actors, eng, ent, false, cursor)
        }
    };
    let spot = walked.or_else(|| {
        let spots = &state.spawn_points;
        spots.iter().position(|s| s.deathmatch && !s.removed)
    })?;
    let spot = &state.spawn_points[spot];
    let placement = (spot.ent, spot.origin, spot.angles);
    set_cursor(state, placement.0);
    Some(placement)
}

/// The view angles a player looks at `target` with from `origin`: the engine's
/// VecToAngles of the direction, with the pitch flipped.
pub(crate) fn camera_angles(origin: [f32; 3], target: [f32; 3]) -> [f32; 3] {
    let a = gs_bsp::mathlib::vector_angles(unit(unrounded(target, origin)));
    [-a[0], a[1], 0.0]
}

/// The joinclass branch. Outside the appearance menu it is refused with `#Command_Not_Available`.
/// Otherwise HandleMenu_ChooseAppearance runs.
#[allow(clippy::too_many_arguments)]
fn joinclass(
    state: &GameState,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    rules: &mut Rules,
    slot: i32,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(menu) = players.get(&ent).map(|p| p.menu) else {
        return;
    };
    if !matches!(menu, Menu::ChooseAppearance) {
        hud::client_print(
            eng,
            ids,
            ent,
            hud::HUD_PRINTCENTER,
            "#Command_Not_Available",
        );
        return;
    }
    choose_appearance(state, players, eng, ids, ent, rules, slot, hooks);
}

/// Whether bots make room for `ent`: with `bot_auto_vacate`, for anyone but a bot.
fn may_vacate(
    hooks: &gs_hooks::CombatHooks,
    state: &GameState,
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ent: u16,
) -> bool {
    state.bots.cvar(eng, |c| c.auto_vacate) > 0.0
        && players
            .get(&ent)
            .is_none_or(|p| !crate::questions::asked_bot(hooks, eng, ent, p))
}

/// Kicks one bot of `team` so that a human can join it. Returns whether there was one.
fn vacate_team(
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    team: Option<Team>,
) -> bool {
    let left = bots::util::kick_bot_from_team(eng, players, team);
    if left {
        let text = "These bots has left the game to make room for human players.\n";
        bots::util::echo(eng, text);
    }
    left
}

/// Both teams are full: one that a bot leaves, a random one first.
fn vacate_any_team(players: &BTreeMap<u16, Player>, eng: &mut dyn EngineApi) -> Option<Team> {
    let order = match eng.random_long(0, 1) {
        0 => [Team::Terrorist, Team::CounterTerrorist],
        _ => [Team::CounterTerrorist, Team::Terrorist],
    };
    let mut order = order.into_iter();
    order.find(|&team| vacate_team(players, eng, Some(team)))
}

/// choose_appearance: the function below, under its chain.
#[allow(clippy::too_many_arguments)]
pub(crate) fn choose_appearance(
    state: &GameState,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    rules: &mut Rules,
    slot: i32,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks
        .choose_appearance
        .dispatch(&mut (), eng, ent, slot, |_, eng, a_player, a_slot| {
            choose_appearance_port(state, players, eng, ids, a_player, rules, a_slot, hooks)
        })
}

/// HandleMenu_ChooseAppearance. A slot outside 1 to 4 is a random one, but a bot may have a skin of
/// its profiles there. The team picks the model and its entity model file. The joining state moves
/// on: a joined player has its win conditions checked, a player who was picking its team gets into
/// the game. The model name the player's info buffer takes (SetClientUserInfoModel) is set here.
#[allow(clippy::too_many_arguments)]
fn choose_appearance_port(
    state: &GameState,
    players: &mut BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    rules: &mut Rules,
    slot: i32,
    hooks: &gs_hooks::CombatHooks,
) {
    let Some(team) = players.get(&ent).map(|p| p.team) else {
        return;
    };
    let custom = state.bots.profiles.custom_skin_model(slot);
    let mut skin = None;
    // The model and the entity model file of the chosen slot, or the plain model for UNASSIGNED.
    let appearance = match team {
        Some(team) => {
            let stock = (1..=NUM_SKINS).contains(&slot);
            let keeps = stock
                || (custom.is_some()
                    && players
                        .get(&ent)
                        .is_some_and(|p| crate::questions::asked_bot(hooks, eng, ent, p)));
            let slot = if keeps {
                slot
            } else {
                eng.random_long(1, NUM_SKINS)
            };
            if keeps && !stock {
                skin = custom.filter(|_| {
                    players
                        .get(&ent)
                        .is_some_and(|p| crate::questions::asked_bot(hooks, eng, ent, p))
                });
            }
            match team {
                Team::Terrorist => {
                    let model = match slot {
                        1 => ModelName::Terror,
                        2 => ModelName::Leet,
                        3 => ModelName::Arctic,
                        4 => ModelName::Guerilla,
                        // A custom slot whose second answer is "no bot".
                        _ if skin.is_none() => ModelName::Terror,
                        _ => ModelName::Guerilla,
                    };
                    // sPlayerModelFiles[8].
                    (model, "models/player/terror/terror.mdl")
                }
                Team::CounterTerrorist => {
                    let model = match slot {
                        1 => ModelName::Urban,
                        2 => ModelName::Gsg9,
                        3 => ModelName::Sas,
                        4 => ModelName::Gign,
                        _ if skin.is_none() => ModelName::Urban,
                        _ => ModelName::Gign,
                    };
                    // sPlayerModelFiles[9].
                    (model, "models/player/urban/urban.mdl")
                }
            }
        }
        // sPlayerModelFiles[0]: the zeroed appearance of a player with no team.
        None => (ModelName::Unassigned, "models/player.mdl"),
    };
    let Some(p) = players.get_mut(&ent) else {
        return;
    };
    hud::reset_menu(eng, ids, ent, p);
    match p.joining {
        Joining::Joined => {
            rules.check_win_conditions(eng, ids, players, hooks);
        }
        Joining::PickingTeam => {
            if let Some(p) = players.get_mut(&ent) {
                p.joining = Joining::GetIntoGame;
            }
        }
        _ => {}
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.body = 0;
    }
    if let Some(p) = players.get_mut(&ent) {
        p.model = match skin {
            Some(_) => ModelName::Unassigned,
            None => appearance.0,
        };
    }
    // SetClientUserInfoModel: the model's name, none for no team.
    let name = team.map(|t| skin.unwrap_or(death::player_model_name(Some(t), appearance.0)));
    let current = eng.info_key_value(ent, "model");
    death::set_client_user_info_model(eng, ent, &current, name, hooks);
    set_new_player_model(hooks, eng, players, ent, appearance.1);
    if rules.map_has_vip_zone() && team == Some(Team::CounterTerrorist) && !rules.has_vip() {
        rules.make_vip(eng, players, ent, hooks);
    }
}

fn set_new_player_model(
    hooks: &gs_hooks::CombatHooks,
    eng: &mut dyn EngineApi,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    model: &str,
) {
    eng.set_model(ent, model);
    if let Some(p) = players.get_mut(&ent) {
        p.anim.model_index_player = eng.ent(ent).map_or(0, |v| v.modelindex);
        super::anim::reset_sequence_info(hooks, eng, &mut p.anim, ent);
    }
}

/// get_into_game: the function below, under its chain.
pub(crate) fn get_into_game(
    players: &mut BTreeMap<u16, Player>,
    rules: &mut Rules,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    state: &mut GameState,
    hooks: &gs_hooks::CombatHooks,
) {
    hooks
        .get_into_game
        .dispatch(&mut (), eng, ent, |_, eng, ent| {
            get_into_game_port(players, rules, eng, ids, ent, state, hooks)
        })
}

/// GetIntoGame, run by PreThink while the player is GETINTOGAME. The player joins. It spawns when
/// FPlayerCanRespawn allows it, else it becomes a respawnable spectator with FL_SPECTATOR and the
/// team and location are sent to everyone. Either way the win conditions are checked. A spawned
/// player with no restart pending gives the round's C4 when there is no bomber and no bomb.
fn get_into_game_port(
    players: &mut BTreeMap<u16, Player>,
    rules: &mut Rules,
    eng: &mut dyn EngineApi,
    ids: &Ids,
    ent: u16,
    state: &mut GameState,
    hooks: &gs_hooks::CombatHooks,
) {
    {
        let Some(player) = players.get_mut(&ent) else {
            return;
        };
        player.not_killed = false;
        player.ignores_chat = Default::default();
        // m_iTeamKills = 0.
        player.team_kills = 0;
        // m_iFOV = DEFAULT_FOV, the max speed, then JOINED.
        player.hud.fov = DEFAULT_FOV;
        player.buy_memory.rebuy_struct = Default::default();
        player.buy_memory.in_rebuy = false;
        // m_fLastMovement = gpGlobals->time.
        player.just_connected = false;
        player.last_movement = eng.time();
        reset_max_speed(eng, ent, player, rules, hooks);
        player.joining = Joining::Joined;
    }
    // Escape-map CTs start anew when they get into the game.
    if rules.map_has_escape_zone()
        && players
            .get(&ent)
            .is_some_and(|p| p.team == Some(Team::CounterTerrorist))
    {
        super::money::check_start_money(eng);
        let start = super::money::start_money(eng);
        if let Some(player) = players.get_mut(&ent) {
            super::money::add_account(
                player,
                eng,
                ids,
                ent,
                start,
                super::money::RewardType::IntoGame,
                false,
                hooks,
            );
        }
    }
    if rules.fplayer_can_respawn(eng, ids, players, ent, hooks) {
        spawn(eng, ids, ent, players, state, rules, hooks);
        rules.check_win_conditions(eng, ids, players, hooks);
        if rules.restart_round_time == 0.0
            && rules.map_has_bomb_target()
            && eng.cvar_get_float(CvarRef::Name("mp_give_player_c4")) != 0.0
            && !crate::multiplay::carrier::is_there_a_bomber(eng, players)
            && !crate::multiplay::carrier::is_there_a_bomb(state, eng)
        {
            crate::multiplay::carrier::give_c4(state, eng, ids, rules, players, hooks);
        }
        // A spawned Terrorist is one more escaper, after the win check.
        if players
            .get(&ent)
            .is_some_and(|p| p.team == Some(Team::Terrorist))
        {
            rules.num_escapers += 1;
        }
        return;
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.deadflag = DEAD_RESPAWNABLE as u8;
        // The flags a joining spectator keeps.
        v.flags = (v.flags & (FL_PROXY | FL_FAKECLIENT)) | FL_SPECTATOR | FL_CLIENT;
    }
    // GetPlayerSpawnSpot, then StartObserver at the player's own origin, which the spot has just
    // set, and the spot's angles.
    let (team, vip) = players
        .get(&ent)
        .map_or((None, false), |p| (p.team, p.is_vip));
    let (spot, _) = spawn_spot(
        state,
        &mut Actors {
            players: &mut *players,
            rules: &mut *rules,
            ids,
            hooks,
        },
        eng,
        ent,
        team,
        vip,
        |state, actors, eng, spot| {
            place_at_spawn_spot(eng, ent, spot);
            fire_spawn_target(state, actors, eng, ent, spot);
        },
    );
    death::start_observer(
        state,
        players,
        &*rules,
        eng,
        ids,
        ent,
        death::ObserverStart {
            origin: spot.origin,
            angles: spot.angles,
        },
        true,
        hooks,
    );
    rules.check_win_conditions(eng, ids, players, hooks);
    let team_index = players.get(&ent).map_or(0, Player::team_index);
    hud::team_info(eng, ids, MsgDest::All, ent, team_index);
    // Location to everyone, an empty name.
    eng.message(MsgDest::All, ids.get(Msg::Location), &[ent as u8, 0]);
    let (frags, deaths) = hud::frags_and_deaths(eng, players, ent);
    hud::score_info(
        eng,
        ids,
        MsgDest::All,
        ent,
        frags,
        deaths,
        u16::from(team_index),
    );
    // The spectator receives this forced hint once.
    if let Some(player) = players.get_mut(&ent) {
        if player.display_history & super::hint::DHF_SPEC_DUCK == 0 {
            super::hint::hint_message_ex(
                hooks,
                eng,
                ent,
                player,
                "#Spec_Duck",
                super::hint::HINT_DURATION,
                true,
                true,
            );
            player.display_history |= super::hint::DHF_SPEC_DUCK;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::player::usermsg::link;
    use crate::player::{DEAD_DEAD, FL_CLIENT, VEC_VIEW};

    /// A hand-built spawn list in the shape of de_dust2: CT starts and T spawns.
    fn spawns() -> Vec<SpawnPoint> {
        vec![
            SpawnPoint {
                ent: 2,
                deathmatch: false,
                master: None,
                origin: [-1200.0, 640.0, 96.0],
                angles: [0.0; 3],
                removed: false,
            },
            SpawnPoint {
                ent: 3,
                deathmatch: true,
                master: None,
                origin: [1088.0, -1000.0, 224.0],
                angles: [0.0; 3],
                removed: false,
            },
        ]
    }

    /// Puts client `ent` in the server as a new connection, the row ClientPutInServer makes.
    fn seat(players: &mut BTreeMap<u16, Player>, eng: &mut Double, ent: u16) -> Ids {
        let mut tables = crate::actors::Tables::with_players(&[]);
        tables.ids = link(eng);
        let player = Player::put_in_server(
            eng,
            ent,
            &mut state_of(spawns()),
            &mut tables.actors(),
            "tester",
            false,
        );
        let ids = tables.ids;
        players.insert(ent, player);
        ids
    }

    /// The game state of a test server with the spawn points `spawn_points`.
    fn state_of(spawn_points: Vec<SpawnPoint>) -> GameState {
        let mut state = GameState::default();
        state.spawn_points = spawn_points;
        state
    }

    /// The PreThink steps of a joining client that the join flow needs: the team select,
    /// JoiningThink, then the GETINTOGAME of PreThink, in the order lib.rs runs them.
    fn pre_think(
        players: &mut BTreeMap<u16, Player>,
        eng: &mut Double,
        ids: &Ids,
        rules: &mut Rules,
        state: &mut GameState,
        ent: u16,
    ) {
        let mut pick = None;
        if let Some(p) = players.get_mut(&ent) {
            pick = crate::rules::player_think(
                &Default::default(),
                p,
                state,
                rules.freeze_period,
                eng,
                ids,
                ent,
            );
            if p.joining != Joining::Joined {
                joining_think(p, eng, ids, ent, &Default::default());
            }
        }
        if let Some(slot) = pick {
            let mut actors = Actors {
                players,
                rules,
                ids,
                hooks: &gs_hooks::CombatHooks::default(),
            };
            auto_join(state, &mut actors, eng, ent, "", slot);
        }
        if players
            .get(&ent)
            .is_some_and(|p| p.joining == Joining::GetIntoGame)
        {
            get_into_game(
                players,
                rules,
                eng,
                ids,
                ent,
                state,
                &gs_hooks::CombatHooks::default(),
            );
        }
    }

    /// Runs the join command `cmd` for client `ent`.
    fn run(
        players: &mut BTreeMap<u16, Player>,
        eng: &mut Double,
        ids: &Ids,
        rules: &mut Rules,
        ent: u16,
        cmd: &str,
    ) {
        let mut state = GameState::default();
        let ctx = JoinCtx {
            spawns: &spawns(),
            name: "tester",
            hooks: &gs_hooks::CombatHooks::default(),
            skip_menu: false,
        };
        assert!(
            command(
                &mut state,
                players,
                eng,
                ids,
                ent,
                rules,
                &ctx,
                cmd,
                &Default::default()
            ),
            "{cmd} is not a join command"
        );
    }

    /// A seated client that has its team select up: two PreThinks take it from SHOWLTEXT to
    /// PICKINGTEAM.
    fn picking(
        players: &mut BTreeMap<u16, Player>,
        eng: &mut Double,
        rules: &mut Rules,
        ent: u16,
    ) -> Ids {
        let ids = seat(players, eng, ent);
        pre_think(players, eng, &ids, rules, &mut state_of(spawns()), ent);
        pre_think(players, eng, &ids, rules, &mut state_of(spawns()), ent);
        assert_eq!(players[&ent].joining, Joining::PickingTeam);
        ids
    }

    #[test]
    fn before_joinclass_the_player_is_a_dead_spectator() {
        let mut eng = Double::new(4);
        let mut players = BTreeMap::new();
        let mut rules = Rules::default();
        let ids = picking(&mut players, &mut eng, &mut rules, 1);
        run(&mut players, &mut eng, &ids, &mut rules, 1, "jointeam 5");
        let d = eng.ent(1).expect("client 1");
        assert_eq!(i32::from(d.deadflag), DEAD_DEAD);
        assert_eq!(players[&1].joining, Joining::PickingTeam);
    }

    #[test]
    fn joinclass_then_the_next_prethink_spawns_the_player_alive() {
        let mut eng = Double::new(4);
        let mut players = BTreeMap::new();
        let mut rules = Rules::default();
        let ids = picking(&mut players, &mut eng, &mut rules, 1);
        run(&mut players, &mut eng, &ids, &mut rules, 1, "jointeam 1");
        run(&mut players, &mut eng, &ids, &mut rules, 1, "joinclass 1");
        // joinclass only reaches GETINTOGAME: the spawn waits for the next PreThink.
        assert_eq!(players[&1].joining, Joining::GetIntoGame);
        assert_eq!(i32::from(eng.ent(1).expect("client 1").deadflag), DEAD_DEAD);
        pre_think(
            &mut players,
            &mut eng,
            &ids,
            &mut rules,
            &mut state_of(spawns()),
            1,
        );
        let d = eng.ent(1).expect("client 1");
        assert_eq!(d.health, 100.0);
        assert_eq!(i32::from(d.deadflag), 0);
        assert_eq!(players[&1].joining, Joining::Joined);
        // The round is frozen, so the max speed is ResetMaxSpeed's 1.
        assert_eq!(d.maxspeed, 1.0);
        let v = eng.ent(1).expect("client 1 exists");
        // Spawn keeps only FL_PROXY and FL_CLIENT: no FL_ONGROUND yet.
        assert_eq!(v.flags, FL_CLIENT);
        assert_eq!(v.view_ofs, VEC_VIEW);
        // Auto-assign is the terrorists, who spawn at the deathmatch spot, one unit up.
        assert_eq!(v.origin, [1088.0, -1000.0, 225.0]);
    }

    #[test]
    fn the_ct_spawns_at_an_info_player_start() {
        let mut eng = Double::new(4);
        let mut players = BTreeMap::new();
        let mut rules = Rules::default();
        let ids = picking(&mut players, &mut eng, &mut rules, 1);
        run(&mut players, &mut eng, &ids, &mut rules, 1, "jointeam 2");
        run(&mut players, &mut eng, &ids, &mut rules, 1, "joinclass 1");
        pre_think(
            &mut players,
            &mut eng,
            &ids,
            &mut rules,
            &mut state_of(spawns()),
            1,
        );
        assert_eq!(eng.ent(1).map(|v| v.origin), Some([-1200.0, 640.0, 97.0]));
    }

    #[test]
    fn first_ct_on_a_vip_map_becomes_the_vip() {
        let mut eng = Double::new(4);
        eng.ent_mut(3).expect("vip zone").classname = "func_vip_safetyzone".into();
        {
            let spot = eng.ent_mut(2).expect("vip start");
            spot.classname = "info_vip_start".into();
            spot.origin = [12.0, 34.0, 56.0];
        }
        let mut players = BTreeMap::new();
        let mut rules = Rules::default();
        rules.activate(&mut eng, &Default::default());
        let ids = picking(&mut players, &mut eng, &mut rules, 1);
        run(&mut players, &mut eng, &ids, &mut rules, 1, "jointeam 2");
        run(&mut players, &mut eng, &ids, &mut rules, 1, "joinclass 1");
        assert!(players[&1].is_vip);
        assert_eq!(players[&1].model, ModelName::Vip);
        pre_think(
            &mut players,
            &mut eng,
            &ids,
            &mut rules,
            &mut state_of(spawns()),
            1,
        );
        assert_eq!(eng.ent(1).map(|v| v.origin), Some([12.0, 34.0, 57.0]));
        // Spawn gives the VIP its 200 armor.
        assert_eq!(eng.ent(1).map(|v| v.armorvalue), Some(200.0));
        // A living VIP may not switch teams, and the menu closes.
        eng.sent.clear();
        run(&mut players, &mut eng, &ids, &mut rules, 1, "jointeam 1");
        let refusal = hud::text_msg_body(hud::HUD_PRINTCENTER, "#Cannot_Switch_From_VIP", &[]);
        assert!(eng
            .sent
            .contains(&(MsgDest::One(1), ids.get(Msg::TextMsg), refusal)));
        assert_eq!(players[&1].team, Some(Team::CounterTerrorist));
        assert_eq!(players[&1].menu, Menu::Off);
    }

    #[test]
    fn a_team_join_opens_the_appearance_menu_and_joinclass_closes_it() {
        let mut eng = Double::new(4);
        let mut players = BTreeMap::new();
        let mut rules = Rules::default();
        let ids = picking(&mut players, &mut eng, &mut rules, 1);
        run(&mut players, &mut eng, &ids, &mut rules, 1, "jointeam 2");
        assert_eq!(players[&1].menu, Menu::ChooseAppearance);
        run(&mut players, &mut eng, &ids, &mut rules, 1, "joinclass 1");
        assert_eq!(players[&1].menu, Menu::Off);
    }

    #[test]
    fn join_slots_accept_the_leading_integer_of_each_argument() {
        let mut eng = Double::new(4);
        let mut players = BTreeMap::new();
        let mut rules = Rules::default();
        let ids = picking(&mut players, &mut eng, &mut rules, 1);

        run(
            &mut players,
            &mut eng,
            &ids,
            &mut rules,
            1,
            "jointeam \"+2 suffix\"",
        );
        assert_eq!(players[&1].team, Some(Team::CounterTerrorist));
        assert_eq!(players[&1].menu, Menu::ChooseAppearance);

        run(
            &mut players,
            &mut eng,
            &ids,
            &mut rules,
            1,
            "joinclass 4suffix",
        );
        assert_eq!(players[&1].model, ModelName::Gign);
    }

    #[test]
    fn leaving_spectator_resets_round_counters_and_view_punch() {
        let mut eng = Double::new(4);
        let ids = link(&mut eng);
        let mut players = BTreeMap::new();
        let mut spectator = Player {
            spectator: true,
            team_kills: 4,
            has_nightvision: true,
            hostages_killed: 3,
            dead_time: 12.5,
            ..Player::default()
        };
        spectator.joining = Joining::Joined;
        players.insert(1, spectator);
        let v = eng.ent_mut(1).expect("client 1 exists");
        v.punchangle = [1.0, 2.0, 3.0];
        v.velocity = [4.0, 5.0, 6.0];
        v.maxspeed = 900.0;
        eng.cvar_register("mp_startmoney", "20000", 0);
        eng.cvar_register("mp_maxmoney", "16000", 0);
        let mut rules = Rules::default();

        run(&mut players, &mut eng, &ids, &mut rules, 1, "jointeam 1");

        let player = &players[&1];
        assert_eq!(player.team_kills, 0);
        assert!(!player.has_nightvision);
        assert_eq!(player.hostages_killed, 0);
        assert_eq!(player.dead_time, 0.0);
        // It moves on as a spectator does until the class is chosen, with the start money shown.
        assert_eq!(player.joining, Joining::PickingTeam);
        let v = eng.ent(1).expect("client 1 exists");
        assert_eq!(v.punchangle, [0.0; 3]);
        assert_eq!((v.velocity, v.maxspeed), ([4.0, 5.0, 6.0], 900.0));
        let money = (
            MsgDest::One(1),
            ids.get(Msg::Money),
            vec![0x80, 0x3e, 0, 0, 0],
        );
        assert!(eng.sent.contains(&money));
        assert_eq!(player.account, 16000);

        run(&mut players, &mut eng, &ids, &mut rules, 1, "joinclass 1");
        assert_eq!(players[&1].joining, Joining::GetIntoGame);
    }

    #[test]
    fn humans_join_team_tells_a_human_the_team_it_may_join() {
        for (humans, team, refusal) in [
            ("CT", 1, "Humans can only be CT!"),
            ("t", 2, "Humans can only be terrorists!"),
        ] {
            let (mut eng, mut players) = (Double::new(4), BTreeMap::new());
            let mut rules = Rules::default();
            let ids = picking(&mut players, &mut eng, &mut rules, 1);
            eng.cvar_register("humans_join_team", humans, 0);
            eng.sent.clear();
            let command = format!("jointeam {team}");
            run(&mut players, &mut eng, &ids, &mut rules, 1, &command);
            assert_eq!(players[&1].team, None);
            let text = [&[4], refusal.as_bytes(), &[0]].concat();
            assert_eq!(eng.sent[0], (MsgDest::One(1), ids.get(Msg::TextMsg), text));
        }
    }

    #[test]
    fn joinclass_without_a_team_does_nothing() {
        let mut eng = Double::new(4);
        let mut players = BTreeMap::new();
        let mut rules = Rules::default();
        let ids = picking(&mut players, &mut eng, &mut rules, 1);
        run(&mut players, &mut eng, &ids, &mut rules, 1, "joinclass 1");
        assert_eq!(players[&1].joining, Joining::PickingTeam);
        assert_eq!(i32::from(eng.ent(1).expect("client 1").deadflag), DEAD_DEAD);
    }

    #[test]
    fn the_spot_angles_go_with_the_placement() {
        let mut eng = Double::new(4);
        let mut players = BTreeMap::new();
        let mut rules = Rules::default();
        let ids = picking(&mut players, &mut eng, &mut rules, 1);
        run(&mut players, &mut eng, &ids, &mut rules, 1, "jointeam 1");
        run(&mut players, &mut eng, &ids, &mut rules, 1, "joinclass 1");
        let mut spots = spawns();
        spots[1].angles = [0.0, 90.0, 0.0];
        pre_think(
            &mut players,
            &mut eng,
            &ids,
            &mut rules,
            &mut state_of(spots),
            1,
        );
        let v = eng.ent(1).expect("client 1 exists");
        assert_eq!(v.angles, [0.0, 90.0, 0.0]);
        assert_eq!(v.v_angle, [0.0; 3]);
    }

    #[test]
    fn spectate_marks_the_player_a_spectator() {
        let mut eng = Double::new(4);
        // allow_spectators is 1 by default, and a round starts in its freeze time, where a spectate
        // is allowed.
        eng.cvar_register("allow_spectators", "1", 0);
        let mut players = BTreeMap::new();
        let mut rules = Rules::default();
        rules.freeze_period = true;
        let ids = link(&mut eng);
        players.insert(
            1,
            Player {
                intro_camera: Some(0),
                ..Player::default()
            },
        );
        run(&mut players, &mut eng, &ids, &mut rules, 1, "jointeam 6");
        assert!(players[&1].spectator);
        assert_eq!(players[&1].team, None);
        // m_pIntroCamera = nullptr: no camera cycle after a later team pick.
        assert_eq!(players[&1].intro_camera, None);
    }

    /// The GETINTOGAME case returns from JoiningThink, so a due intro camera does not move the
    /// player before GetIntoGame places it.
    #[test]
    fn get_into_game_skips_the_intro_camera() {
        let mut eng = Double::new(8);
        let ids = link(&mut eng);
        for (id, (origin, target)) in [([0.0, 0.0, 0.0], "a"), ([100.0, 0.0, 0.0], "b")]
            .into_iter()
            .enumerate()
        {
            let camera = eng.ent_mut(id as u16 + 2).expect("a free edict");
            camera.classname = "trigger_camera".to_string();
            camera.origin = origin;
            camera.target = target.to_string();
            let target_ent = eng.ent_mut(id as u16 + 4).expect("a free edict");
            target_ent.targetname = target.to_string();
            target_ent.origin = [origin[0], 10.0, 0.0];
        }
        let mut player = Player {
            joining: Joining::GetIntoGame,
            intro_camera: Some(2),
            intro_cam_time: 1.0,
            ..Player::default()
        };
        eng.set_origin(1, [5.0, 5.0, 5.0]);
        eng.set_time(6.0);
        joining_think(&mut player, &mut eng, &ids, 1, &Default::default());
        assert_eq!(eng.ent(1).map(|v| v.origin), Some([5.0, 5.0, 5.0]));
        assert_eq!(player.intro_camera, Some(2));
    }

    /// The spectate slot starts the observer (StartObserver), which sends the one Spectator
    /// message, and fades the screen back in when mp_fadetoblack is STAY.
    #[test]
    fn spectate_starts_the_observer_and_fades_the_screen_in() {
        let mut eng = Double::new(4);
        eng.cvar_register("allow_spectators", "1", 0);
        eng.cvar_register("mp_fadetoblack", "1", 0);
        let mut players = BTreeMap::new();
        let mut rules = Rules::default();
        rules.freeze_period = true;
        let ids = link(&mut eng);
        eng.ent_mut(1).unwrap().flags |= FL_CLIENT;
        run(&mut players, &mut eng, &ids, &mut rules, 1, "jointeam 6");
        assert_ne!(eng.ent(1).unwrap().effects & EF_NODRAW, 0);
        let spectator_msgs = eng
            .sent
            .iter()
            .filter(|(dest, kind, _)| *dest == MsgDest::All && *kind == ids.get(Msg::Spectator))
            .count();
        assert_eq!(spectator_msgs, 1);
        let fade = crate::combat::flash::screen_fade_body([0, 0, 0], 0.001, 0.0, 0, 0);
        assert!(eng
            .sent
            .contains(&(MsgDest::One(1), ids.get(Msg::ScreenFade), fade.to_vec())));
    }

    #[test]
    fn other_commands_are_not_join_commands() {
        let mut eng = Double::new(4);
        let ids = link(&mut eng);
        let mut players = BTreeMap::new();
        let mut rules = Rules::default();
        let mut state = GameState::default();
        let ctx = JoinCtx {
            spawns: &[],
            name: "",
            hooks: &gs_hooks::CombatHooks::default(),
            skip_menu: false,
        };
        assert!(!command(
            &mut state,
            &mut players,
            &mut eng,
            &ids,
            1,
            &mut rules,
            &ctx,
            "specmode 2",
            &Default::default()
        ));
        assert_eq!(players[&1], Player::default());
    }
}

#[cfg(test)]
mod spawn_spot_tests {
    use super::*;
    use crate::double::Double;
    use crate::player::FL_CLIENT;
    use crate::Kind;

    /// Three CT starts (info_player_start) at x = 100, 200 and 300, the edicts 10, 11 and 12.
    fn ct_starts() -> GameState {
        let mut state = GameState::default();
        state.spawn_points = [(10, 100.0), (11, 200.0), (12, 300.0)]
            .iter()
            .map(|&(ent, x)| SpawnPoint {
                ent,
                deathmatch: false,
                master: None,
                origin: [x, 0.0, 0.0],
                angles: [0.0; 3],
                removed: false,
            })
            .collect();
        state
    }

    /// A connected client standing at `origin`: put_spot's FL_CLIENT edict, in the sphere search.
    fn stand(eng: &mut Double, ent: u16, origin: [f32; 3]) {
        let v = eng.ent_mut(ent).expect("edict");
        v.classname = "player".into();
        v.flags = FL_CLIENT;
        v.origin = origin;
        v.absmin = [origin[0] - 16.0, origin[1] - 16.0, origin[2] - 36.0];
        v.absmax = [origin[0] + 16.0, origin[1] + 16.0, origin[2] + 36.0];
    }

    /// Two CTs spawning in turn get different spots: the team cursor moves on each spawn
    /// (SelectSpawnSpot, walks from the spot after the last one, and EntSelectSpawnPoint, keeps the
    /// CT cursor).
    #[test]
    fn two_players_on_one_team_get_different_spots() {
        let mut eng = Double::new(4);
        let mut state = ct_starts();

        let mut tables = crate::actors::Tables::with_players(&[]);
        let ct = Some(Team::CounterTerrorist);

        let first = get_player_spawn_spot(&mut state, &mut tables.actors(), &mut eng, 1, ct, false);
        assert_eq!(first.origin[0], 100.0);
        // The first player stands at the spot, as put_spot leaves it.
        stand(&mut eng, 1, first.origin);

        let second =
            get_player_spawn_spot(&mut state, &mut tables.actors(), &mut eng, 2, ct, false);
        assert_eq!(second.origin[0], 200.0);
    }

    /// The walk wraps from the last spot to the first (the do/while walk).
    #[test]
    fn the_walk_wraps_to_the_first_spot() {
        let mut eng = Double::new(4);
        let state = ct_starts();
        assert_eq!(
            select_spawn_spot(
                &Default::default(),
                &state,
                &BTreeMap::new(),
                &mut eng,
                1,
                false,
                Some(12)
            ),
            Some((0, false))
        );
        // UTIL_FindEntityByString from a spot behind them all that is of another class.
        assert_eq!(
            select_spawn_spot(
                &Default::default(),
                &state,
                &BTreeMap::new(),
                &mut eng,
                1,
                false,
                Some(13)
            ),
            Some((2, false))
        );
    }

    /// The VIP's start becomes the CT cursor. Behind the last CT start it gives that one again,
    /// also with Terrorist starts behind it; before a CT start it gives the next one.
    #[test]
    fn the_ct_walk_after_the_vip_starts_at_its_spot() {
        for (vip, next) in [(14, 300.0), (12, 300.0), (9, 100.0)] {
            let mut eng = Double::new(24);
            let mut state = GameState::default();
            let starts = [(10, 100.0), (11, 200.0), (13, 300.0), (15, 400.0)];
            for (ent, x) in starts {
                state.spawn_points.push(SpawnPoint {
                    ent,
                    deathmatch: ent == 15,
                    master: None,
                    origin: [x, 0.0, 0.0],
                    angles: [0.0; 3],
                    removed: false,
                });
            }
            let start = eng.ent_mut(vip).expect("edict");
            start.classname = "info_vip_start".into();
            start.origin = [900.0, 0.0, 0.0];
            let mut tables = crate::actors::Tables::with_players(&[]);
            let mut x = |ent, is_vip| {
                let ct = Some(Team::CounterTerrorist);
                let actors = &mut tables.actors();
                get_player_spawn_spot(&mut state, actors, &mut eng, ent, ct, is_vip).origin[0]
            };
            assert_eq!(x(1, true), 900.0);
            assert_eq!(x(2, false), next, "info_vip_start is edict {vip}");
        }
    }

    /// A spot with a player in its radius is skipped (IsSpawnPointValid).
    #[test]
    fn an_occupied_spot_is_skipped() {
        let mut eng = Double::new(6);
        let state = ct_starts();
        // Another player stands on the second spot, x = 200.
        stand(&mut eng, 5, [200.0, 0.0, 0.0]);
        crate::actors::living(&mut eng, 5);
        assert_eq!(
            select_spawn_spot(
                &Default::default(),
                &state,
                &BTreeMap::new(),
                &mut eng,
                1,
                false,
                Some(10)
            ),
            Some((2, false))
        );
        // A dead body does not take the spot.
        let body = eng.ent_mut(5).expect("edict");
        body.deadflag = DEAD_DEAD as u8;
        body.health = 0.0;
        assert_eq!(
            select_spawn_spot(
                &Default::default(),
                &state,
                &BTreeMap::new(),
                &mut eng,
                1,
                false,
                Some(10)
            ),
            Some((1, false))
        );
    }

    /// Spawns client 1 as a CT on a map whose three CT spots are all taken by living CTs, with
    /// `mp_kill_filled_spawn` at `kill`.
    fn spawn_on_a_full_map(kill: &str) -> (Double, crate::actors::Tables, Spot) {
        let mut eng = Double::new(5);
        eng.cvar_register("mp_kill_filled_spawn", kill, 0);
        let mut state = ct_starts();
        let mut tables = crate::actors::Tables::with_players(&[2, 3, 4]);
        tables.ids = crate::player::usermsg::link(&mut eng);
        for (ent, x) in [(2, 100.0), (3, 200.0), (4, 300.0)] {
            stand(&mut eng, ent, [x, 0.0, 0.0]);
            crate::actors::living(&mut eng, ent);
            tables.players.get_mut(&ent).expect("row").team = Some(Team::CounterTerrorist);
        }
        let spot = get_player_spawn_spot(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            1,
            Some(Team::CounterTerrorist),
            false,
        );
        (eng, tables, spot)
    }

    /// When every spot is taken, the spawn goes to the first one and the player standing there goes
    /// through TakeDamage(world, world, 200, DMG_GENERIC) and dies with a DeathMsg; the players on
    /// the other spots are untouched.
    #[test]
    fn a_full_spawn_list_telefrags_the_player_on_the_first_spot() {
        let (eng, tables, spot) = spawn_on_a_full_map("1");
        assert_eq!(spot.origin[0], 100.0);
        let victim = eng.ent(2).expect("telefragged player");
        assert!(victim.health <= 0.0);
        assert_ne!(victim.deadflag, crate::consts::DEAD_NO);
        assert_eq!(eng.ent(3).expect("other player").health, 100.0);
        let death = tables.ids.get(Msg::DeathMsg);
        let deaths: Vec<_> = eng.sent.iter().filter(|(_, k, _)| *k == death).collect();
        assert_eq!(deaths.len(), 1);
        assert_eq!(deaths[0].2[1], 2, "the victim is the player on the spot");
    }

    #[test]
    fn without_mp_kill_filled_spawn_the_player_on_the_first_spot_lives() {
        let (eng, _, spot) = spawn_on_a_full_map("0");
        assert_eq!(spot.origin[0], 100.0);
        assert_eq!(eng.ent(2).expect("a player").health, 100.0);
    }

    #[test]
    fn a_deathmatch_master_must_be_triggered_before_its_spot_is_chosen() {
        use crate::entity::MultiSource;
        use crate::kind::Kind;

        let mut eng = Double::new(8);
        let mut state = GameState::default();
        state.spawn_points = vec![
            SpawnPoint {
                ent: 10,
                deathmatch: true,
                master: Some("gate".into()),
                origin: [100.0, 0.0, 0.0],
                angles: [0.0; 3],
                removed: false,
            },
            SpawnPoint {
                ent: 11,
                deathmatch: true,
                master: None,
                origin: [200.0, 0.0, 0.0],
                angles: [0.0; 3],
                removed: false,
            },
        ];
        state.set_kind(6, Kind::MultiSource);
        state.multisources.insert(
            6,
            MultiSource {
                triggered: vec![false],
                ..MultiSource::default()
            },
        );
        eng.ent_mut(6).expect("master entity").targetname = "gate".into();

        assert_eq!(
            select_spawn_spot(
                &Default::default(),
                &state,
                &BTreeMap::new(),
                &mut eng,
                1,
                true,
                Some(11)
            ),
            Some((1, false))
        );

        state
            .multisources
            .get_mut(&6)
            .expect("master row")
            .triggered[0] = true;
        assert_eq!(
            select_spawn_spot(
                &Default::default(),
                &state,
                &BTreeMap::new(),
                &mut eng,
                1,
                true,
                Some(11)
            ),
            Some((0, false))
        );
    }

    /// UTIL_FindEntityByClassname sees no spot that a killtarget removed. The team still has
    /// the size it had at the start of the level.
    #[test]
    fn a_removed_spot_is_not_used_again() {
        let mut eng = Double::new(4);
        let mut state = ct_starts();
        state.set_kind(11, Kind::InfoPlayerStart);
        state.forget(11);
        let players = BTreeMap::new();
        let next = |state: &GameState, eng: &mut Double, cursor| {
            select_spawn_spot(&Default::default(), state, &players, eng, 1, false, cursor)
        };
        assert_eq!(next(&state, &mut eng, Some(10)), Some((2, false)));
        assert_eq!(next(&state, &mut eng, Some(12)), Some((0, false)));
        assert_eq!(state.spawn_points.len(), 3);
        for ent in [10, 12] {
            state.set_kind(ent, Kind::InfoPlayerStart);
            state.forget(ent);
        }
        assert_eq!(next(&state, &mut eng, None), None);
    }
}
