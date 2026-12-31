//! What the game does when a player dies: PlayerKilled and DeathNotice, with the frags, the
//! team-kill payback and the death messages they send.

use crate::questions;
use gs_hooks::surface::{CvarRef, EngineApi, MsgDest};
use gs_proto::text::Text as _;

use crate::actors::Actors;
use crate::combat::damage::{is_player, is_teammate};
use crate::combat::killed::killer_weapon_name;
use crate::consts::DMG_FALL;
use crate::decal::coord;
use crate::entity::GameState;
use crate::fire::fire_targets;
use crate::kind::UseType;
use crate::multiplay::team::read_flags;
use crate::player::hint::{self, DHF_ENEMY_KILLED, DHF_FRIEND_KILLED};
use crate::player::hud::{self, text_msg_body, HUD_PRINTCENTER, HUD_PRINTCONSOLE};
use crate::player::money::add_account;
use crate::player::usermsg::{Ids, Msg};
use crate::player::{DEFAULT_FOV, FL_CLIENT, FL_FROZEN, FL_ONGROUND, TRAIN_NEW};
use crate::rules::is_free_for_all;
use crate::weapons::alias::{alias_to_weapon_class, WeaponClass};
use crate::{log_name_id, log_player, log_triggered, util_log_printf};

/// PAYBACK_FOR_KILLED_TEAMMATES, REWARD_KILLED_ENEMY and REWARD_KILLED_VIP.
const PAYBACK_FOR_KILLED_TEAMMATES: i32 = -3300;
const REWARD_KILLED_ENEMY: i32 = 300;
const REWARD_KILLED_VIP: i32 = 2500;

/// PLAYERDEATH_POSITION, PLAYERDEATH_ASSISTANT and PLAYERDEATH_KILLRARITY: the extra data a
/// DeathMsg has.
const PLAYERDEATH_POSITION: i32 = 0x001;
const PLAYERDEATH_ASSISTANT: i32 = 0x002;
const PLAYERDEATH_KILLRARITY: i32 = 0x004;

/// KillRarity: what was rare about a kill.
const KILLRARITY_HEADSHOT: i32 = 0x001;
const KILLRARITY_KILLER_BLIND: i32 = 0x002;
const KILLRARITY_NOSCOPE: i32 = 0x004;
const KILLRARITY_PENETRATED: i32 = 0x008;
const KILLRARITY_THRUSMOKE: i32 = 0x010;
const KILLRARITY_ASSISTEDFLASH: i32 = 0x020;
const KILLRARITY_DOMINATION_BEGAN: i32 = 0x040;
const KILLRARITY_DOMINATION: i32 = 0x080;
const KILLRARITY_REVENGE: i32 = 0x100;
const KILLRARITY_INAIR: i32 = 0x200;

/// CS_KILLS_FOR_DOMINATION.
const KILLS_FOR_DOMINATION: i32 = 4;

/// SVC_DIRECTOR, the server message the HLTV director reads (protocol).
pub(crate) const SVC_DIRECTOR: u8 = 51;
/// DRC_CMD_EVENT, DRC_FLAG_PRIO_MASK, DRC_FLAG_DRAMATIC, DRC_FLAG_SLOWMOTION and DRC_FLAG_FINAL.
pub(crate) const DRC_CMD_EVENT: u8 = 2;
const DRC_FLAG_PRIO_MASK: u32 = 0x0f;
const DRC_FLAG_DRAMATIC: u32 = 1 << 5;
const DRC_FLAG_SLOWMOTION: u32 = 1 << 6;
const DRC_FLAG_FINAL: u32 = 1 << 9;

/// A kill is worth one frag.
const POINTS_FOR_KILL: f32 = 1.0;

/// The PlayerKilled of the rules under its chain.
pub(crate) fn player_killed(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    attacker: u16,
    inflictor: Option<u16>,
) {
    let hooks = actors.hooks;
    hooks.player_killed.dispatch(
        &mut (),
        eng,
        victim,
        attacker,
        inflictor,
        |_, eng, victim, attacker, inflictor| {
            player_killed_port(state, actors, eng, victim, attacker, inflictor)
        },
    );
}

/// `attacker` is
/// pevKiller and `inflictor` pevInflictor. A None inflictor is a null pevInflictor (a kill
/// with no inflictor, as ClientKill passes): the weapon is "world" and the director's
/// secondary entity is the killer.
fn player_killed_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    attacker: u16,
    inflictor: Option<u16>,
) {
    let ids = actors.ids;
    death_notice(state, actors, eng, victim, attacker, inflictor);
    // A vehicle's kill is its driver's.
    let attacker = crate::vehicle::driver(state, attacker)
        .filter(|driver| actors.players.contains_key(driver))
        .unwrap_or(attacker);

    if let Some(v) = eng.ent_mut(victim) {
        v.flags &= !FL_FROZEN;
    }

    if let Some(player) = actors.players.get_mut(&victim) {
        player.deaths += 1;
        player.not_killed = false;
        // m_bEscaped = false.
        player.escaped = false;
        // m_afPhysicsFlags &= ~PFLAG_ONTRAIN.
        player.on_train = false;
        // m_iTrain = TRAIN_NEW | TRAIN_OFF; TRAIN_OFF is zero.
        player.hud.train = TRAIN_NEW;
    }
    eng.set_view(victim, victim);

    fire_targets(
        state,
        actors,
        eng,
        "game_playerdie",
        Some(victim),
        Some(victim),
        UseType::Toggle,
    );

    let fell = actors
        .players
        .get(&victim)
        .is_some_and(|p| p.hud.damage_type & DMG_FALL != 0);
    if fell {
        // A death by a fall is on nobody's account.
    } else if attacker == victim {
        add_frags(eng, victim, -POINTS_FOR_KILL);
    } else if is_player(eng, actors, attacker) {
        if is_teammate(eng, actors, victim, attacker) {
            add_frags(eng, attacker, -POINTS_FOR_KILL);
            if let Some(killer) = actors.players.get_mut(&attacker) {
                add_account(
                    killer,
                    eng,
                    ids,
                    attacker,
                    PAYBACK_FOR_KILLED_TEAMMATES,
                    crate::player::money::RewardType::TeammatesKilled,
                    true,
                    actors.hooks,
                );
                killer.team_kills += 1;
                // m_bJustKilledTeammate.
                killer.just_killed_teammate = true;
            }
            let team_kills = actors.players.get(&attacker).map_or(0, |k| k.team_kills);
            hud::client_print(eng, ids, attacker, HUD_PRINTCENTER, "#Killed_Teammate");
            let count = team_kills.to_string();
            let body = text_msg_body(HUD_PRINTCONSOLE, "#Game_teammate_kills", &[&count]);
            eng.message(MsgDest::One(attacker), ids.get(Msg::TextMsg), &body);
            let autokick = eng.cvar_get_float(CvarRef::Name("mp_autokick"));
            let most = eng.cvar_get_float(CvarRef::Name("mp_max_teamkills"));
            if autokick != 0.0 && most != 0.0 && team_kills >= most as i32 {
                let text = "#Banned_For_Killing_Teammates";
                hud::client_print(eng, ids, attacker, HUD_PRINTCONSOLE, text);
                let userid = eng.player_userid(attacker);
                if userid != -1 {
                    let reason = "For killing too many teammates";
                    eng.server_command(&format!("kick #{userid} \"{reason}\"\n"));
                }
            }
            if let Some(killer) = actors.players.get_mut(&attacker) {
                if killer.display_history & DHF_FRIEND_KILLED == 0 {
                    killer.display_history |= DHF_FRIEND_KILLED;
                    hint::hint_message(
                        actors.hooks,
                        eng,
                        attacker,
                        killer,
                        "#Hint_careful_around_teammates",
                    );
                }
            }
        } else {
            add_frags(eng, attacker, POINTS_FOR_KILL);
            let victim_is_vip = actors.players.get(&victim).is_some_and(|p| p.is_vip);
            if let Some(killer) = actors.players.get_mut(&attacker) {
                if victim_is_vip {
                    hint::hint_message_ex(
                        actors.hooks,
                        eng,
                        attacker,
                        killer,
                        "#Hint_reward_for_killing_vip",
                        hint::HINT_DURATION,
                        true,
                        false,
                    );
                    add_account(
                        killer,
                        eng,
                        ids,
                        attacker,
                        REWARD_KILLED_VIP,
                        crate::player::money::RewardType::VipKilled,
                        true,
                        actors.hooks,
                    );
                } else {
                    add_account(
                        killer,
                        eng,
                        ids,
                        attacker,
                        REWARD_KILLED_ENEMY,
                        crate::player::money::RewardType::EnemyKilled,
                        true,
                        actors.hooks,
                    );
                }
            }
            if victim_is_vip {
                let mut director = vec![9, DRC_CMD_EVENT];
                director.extend_from_slice(&victim.to_le_bytes());
                director.extend_from_slice(&inflictor.unwrap_or_default().to_le_bytes());
                director.extend_from_slice(
                    &(DRC_FLAG_PRIO_MASK | DRC_FLAG_DRAMATIC | DRC_FLAG_FINAL).to_le_bytes(),
                );
                eng.message(MsgDest::Spec, SVC_DIRECTOR, &director);
                // The format string names the team TERRORIST.
                let netname = actors.players[&attacker].netname.clone();
                log_triggered(eng, attacker, &netname, "TERRORIST", "Assassinated_The_VIP");
            }
            if let Some(killer) = actors.players.get_mut(&attacker) {
                if killer.display_history & DHF_ENEMY_KILLED == 0 {
                    killer.display_history |= DHF_ENEMY_KILLED;
                    hint::hint_message(
                        actors.hooks,
                        eng,
                        attacker,
                        killer,
                        "#Hint_win_round_by_killing_enemy",
                    );
                }
            }
        }
        // Both a team kill and an enemy kill fire it.
        fire_targets(
            state,
            actors,
            eng,
            "game_playerkill",
            Some(attacker),
            Some(attacker),
            UseType::Toggle,
        );
    } else {
        // A killer that is not a player loses the frag itself: the world (edict 0) for a fall, a
        // trigger_hurt for its hurt.
        add_frags(eng, attacker, -POINTS_FOR_KILL);
    }

    if let Some(player) = actors.players.get(&victim) {
        let frags = eng.ent(victim).map_or(0, |v| v.frags as i32);
        let team = player.team_index() as u16;
        // The victim's score goes reliably.
        hud::score_info(eng, ids, MsgDest::All, victim, frags, player.deaths, team);
    }
    if let Some(killer) = actors.players.get(&attacker) {
        let frags = eng.ent(attacker).map_or(0, |v| v.frags as i32);
        let team = killer.team_index() as u16;
        hud::score_info(eng, ids, MsgDest::All, attacker, frags, killer.deaths, team);
    }
    // The killer may paint another decal at once.
    let now = eng.time();
    if let Some(killer) = actors.players.get_mut(&attacker) {
        killer.next_decal_time = now;
    }
}

/// DeathNotice under its chain.
fn death_notice(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    attacker: u16,
    inflictor: Option<u16>,
) {
    let hooks = actors.hooks;
    hooks.death_notice.dispatch(
        &mut (),
        eng,
        victim,
        attacker,
        inflictor,
        |_, eng, victim, attacker, inflictor| {
            death_notice_port(state, actors, eng, victim, attacker, inflictor)
        },
    );
}

/// The DeathMsg to every client, the log line, the win check, and the HLTV director's event. The
/// victim is still alive here, as PlayerKilled runs this first.
fn death_notice_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    victim: u16,
    attacker: u16,
    inflictor: Option<u16>,
) {
    let ids = actors.ids;
    let headshot = actors
        .players
        .get(&victim)
        .is_some_and(|p| p.anim.headshot_killed);
    let killer_is_player = actors.players.contains_key(&attacker)
        && questions::classify(actors.hooks, eng, attacker, questions::CLASS_PLAYER)
            == questions::CLASS_PLAYER;
    let weapon = killer_weapon_name(state, actors, eng, victim, inflictor, attacker);

    let assist = check_assists_to_kill(actors, eng, victim, attacker);
    let rarity = rarity_of_kill(state, actors, eng, (victim, attacker), assist, &weapon);
    let mut flags = PLAYERDEATH_POSITION;
    if assist.is_some() {
        flags |= PLAYERDEATH_ASSISTANT;
    }
    if rarity != 0 {
        flags |= PLAYERDEATH_KILLRARITY;
    }
    // The server chooses the data that is sent. The place of a death is only for the kill of an
    // enemy, and not in a free for all.
    flags &= read_flags(eng.cvar_get_string(CvarRef::Name("mp_deathmsg_flags")));
    let teammate = is_teammate(eng, actors, victim, attacker);
    if is_free_for_all(eng) || !killer_is_player || teammate {
        flags &= !PLAYERDEATH_POSITION;
    }
    let killer = is_player(eng, actors, attacker).then_some(attacker);
    let notice = DeathMessage {
        killer,
        victim,
        assister: assist
            .map(|a| a.player)
            .filter(|&a| flags & PLAYERDEATH_ASSISTANT == 0 || is_player(eng, actors, a)),
        weapon: &weapon,
        flags,
        rarity,
    };
    send_death_message(eng, ids, actors.hooks, inflictor, &notice);

    let answered = Some(attacker).filter(|&a| is_player(eng, actors, a));
    if let Some(killer) = answered.filter(|_| !teammate) {
        if let Some(player) = actors.players.get_mut(&killer) {
            player.kill_stats.answer(victim);
        }
        if let Some(player) = actors.players.get_mut(&victim) {
            player.kill_stats.add_unanswered(killer);
        }
    }

    if eng.cvar_get_float(CvarRef::Name("mp_logkills")) as i32 != 0 {
        // The kill log line: a suicide, a kill by a client (by its FL_CLIENT flag), or a death by
        // the world.
        let victim_id = player_log_id(eng, actors, victim);
        let line = if victim == attacker {
            format!("\"{victim_id}\" committed suicide with \"{weapon}\"\n")
        } else if eng.ent(attacker).is_some_and(|v| v.flags & FL_CLIENT != 0) {
            let killer_id = player_log_id(eng, actors, attacker);
            format!("\"{killer_id}\" killed \"{victim_id}\" with \"{weapon}\"\n")
        } else {
            format!("\"{victim_id}\" committed suicide with \"{weapon}\" (world)\n")
        };
        util_log_printf(eng, line);
    }

    actors
        .rules
        .check_win_conditions(eng, ids, actors.players, actors.hooks);

    // The director event: a dramatic slow-motion replay for a headshot, a dramatic one otherwise.
    let flags = if headshot {
        9 | DRC_FLAG_DRAMATIC | DRC_FLAG_SLOWMOTION
    } else {
        7 | DRC_FLAG_DRAMATIC
    };
    let mut director = vec![9, DRC_CMD_EVENT];
    director.extend_from_slice(&victim.to_le_bytes());
    // The secondary entity is the inflictor, or the killer when there is none.
    director.extend_from_slice(&inflictor.unwrap_or(attacker).to_le_bytes());
    director.extend_from_slice(&flags.to_le_bytes());
    eng.message(MsgDest::Spec, SVC_DIRECTOR, &director);
}

/// The player who helped with a kill.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Assist {
    player: u16,
    /// It blinded the victim, who still was blind.
    by_flash: bool,
}

/// The player, other than the killer and the victim, that did the most damage to the victim in
/// this life, if it is more than mp_assist_damage_threshold percent of the victim's health.
fn check_assists_to_kill(
    actors: &Actors<'_>,
    eng: &dyn EngineApi,
    victim: u16,
    killer: u16,
) -> Option<Assist> {
    let player = actors.players.get(&victim)?;
    let now = eng.time();
    let (mut most, mut assist) = (0.0_f32, None);
    for (ent, record) in player.kill_stats.damage_taken() {
        let here = actors.players.get(&ent);
        if here.is_none_or(|p| p.kill_stats.user_id != record.user_id) {
            continue;
        }
        if ent == killer || ent == victim || record.damage <= most {
            continue;
        }
        let by_flash = record.flash_ends > 0.0;
        // A flash helps only while the victim is blind from it.
        if by_flash && (player.blind_until_time <= now || record.flash_ends <= now) {
            continue;
        }
        most = record.damage;
        assist = Some(Assist {
            player: ent,
            by_flash,
        });
    }
    let threshold = eng.cvar_get_float(CvarRef::Name("mp_assist_damage_threshold"));
    let health = eng.ent(victim).map_or(0.0, |v| v.max_health);
    let least = f64::from(threshold) / 100.0 * f64::from(health);
    assist.filter(|_| f64::from(most) > least)
}

/// The KILLRARITY bits of a kill. It also starts and ends the domination, so it runs once for a
/// kill, before the kill is counted.
fn rarity_of_kill(
    state: &GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    (victim, killer): (u16, u16),
    assist: Option<Assist>,
    weapon: &str,
) -> i32 {
    let mut rarity = 0;
    if assist.is_some_and(|a| a.by_flash) {
        rarity |= KILLRARITY_ASSISTEDFLASH;
    }
    let Some(dead) = actors.players.get(&victim) else {
        return rarity;
    };
    if dead.anim.headshot_killed {
        rarity |= KILLRARITY_HEADSHOT;
    }
    if !is_player(eng, actors, killer) || killer == victim {
        return rarity;
    }
    let by = &actors.players[&killer];

    let class = alias_to_weapon_class(weapon);
    let no_gun = [WeaponClass::None, WeaponClass::Knife, WeaponClass::Grenade];
    if !no_gun.contains(&class) {
        let now = eng.time();
        if dead.penetration_level > 0 {
            rarity |= KILLRARITY_PENETRATED;
        }
        if by.is_fully_blind(now) {
            rarity |= KILLRARITY_KILLER_BLIND;
        }
        if class == WeaponClass::SniperRifle && by.hud.client_fov == DEFAULT_FOV {
            rarity |= KILLRARITY_NOSCOPE;
        }
        let from = eng.ent(killer).map(|v| {
            (
                [0, 1, 2].map(|i| v.origin[i] + v.view_ofs[i]),
                v.flags & FL_ONGROUND == 0,
            )
        });
        let from = from.map(|(eyes, air)| {
            let eyes = questions::eye_position(actors.hooks, eng, killer, eyes);
            (eyes, air)
        });
        if let (Some((eyes, in_air)), Some(to)) = (from, eng.ent(victim)) {
            if state.bots.smokes.block(now, eyes, to.origin) {
                rarity |= KILLRARITY_THRUSMOKE;
            }
            if in_air {
                rarity |= KILLRARITY_INAIR;
            }
        }
    }

    let kills = dead.kill_stats.unanswered(killer) + 1;
    let (dominates, dominated) = (
        by.kill_stats.dominates(victim),
        dead.kill_stats.dominates(killer),
    );
    if kills == KILLS_FOR_DOMINATION || dominates {
        if kills == KILLS_FOR_DOMINATION {
            rarity |= KILLRARITY_DOMINATION_BEGAN;
        }
        rarity |= KILLRARITY_DOMINATION;
        if let Some(by) = actors.players.get_mut(&killer) {
            by.kill_stats.set_dominates(victim, true);
        }
    } else if dominated {
        rarity |= KILLRARITY_REVENGE;
        if let Some(dead) = actors.players.get_mut(&victim) {
            dead.kill_stats.set_dominates(killer, false);
        }
    }
    rarity
}

/// What a DeathMsg tells.
struct DeathMessage<'a> {
    killer: Option<u16>,
    victim: u16,
    assister: Option<u16>,
    weapon: &'a str,
    /// The PLAYERDEATH bits of the extra data.
    flags: i32,
    rarity: i32,
}

/// SendDeathMessage under its chain.
fn send_death_message(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    hooks: &gs_hooks::CombatHooks,
    inflictor: Option<u16>,
    notice: &DeathMessage<'_>,
) {
    hooks.send_death_message.dispatch(
        &mut (),
        eng,
        notice.killer,
        notice.victim,
        notice.assister,
        inflictor,
        notice.weapon,
        notice.flags,
        notice.rarity,
        |_, eng, killer, victim, assister, _, weapon, flags, rarity| {
            let notice = DeathMessage {
                killer,
                victim,
                assister,
                weapon,
                flags,
                rarity,
            };
            send_death_message_port(eng, ids, &notice)
        },
    );
}

fn send_death_message_port(eng: &mut dyn EngineApi, ids: &Ids, notice: &DeathMessage<'_>) {
    let origin = eng.ent(notice.victim).map_or([0.0; 3], |v| v.origin);
    let mut body = Vec::with_capacity(notice.weapon.len() + 19);
    body.extend([
        notice.killer.unwrap_or(0) as u8,
        notice.victim as u8,
        (notice.rarity & KILLRARITY_HEADSHOT) as u8,
    ]);
    body.extend_from_slice(&notice.weapon.raw());
    body.push(0);
    if notice.flags > 0 {
        body.extend_from_slice(&notice.flags.to_le_bytes());
        if notice.flags & PLAYERDEATH_POSITION != 0 {
            body.extend(origin.into_iter().flat_map(coord));
        }
        if notice.flags & PLAYERDEATH_ASSISTANT != 0 {
            body.push(notice.assister.unwrap_or(0) as u8);
        }
        if notice.flags & PLAYERDEATH_KILLRARITY != 0 {
            body.extend_from_slice(&notice.rarity.to_le_bytes());
        }
    }
    eng.message(MsgDest::All, ids.get(Msg::DeathMsg), &body);
}

/// The `%s<%i><%s><%s>` log identity of player `ent`.
///
/// The victim always has a player (killed_port returns without one). A killer with FL_CLIENT and no
/// player is a client that left during the intermission: ClientDisconnect leaves its edict as it
/// was, and tinyhlds drops its row. Its netname is cl->name, which SV_DropClient empties as it
/// empties the userinfo, so the name is the userinfo's. Its team went with the row, so it is logged
/// as "".
fn player_log_id(eng: &mut dyn EngineApi, actors: &Actors<'_>, ent: u16) -> String {
    match actors.players.get(&ent) {
        Some(p) => log_player(eng, ent, p),
        None => {
            let name = eng.info_key_value(ent, "name");
            format!("{}<>", log_name_id(eng, ent, &name))
        }
    }
}

/// Adds frags to an edict, the entvars `frags` field (CBaseEntity's pev->frags).
fn add_frags(eng: &mut dyn EngineApi, ent: u16, amount: f32) {
    if let Some(v) = eng.ent_mut(ent) {
        v.frags += amount;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::{living, Tables};
    use crate::combat::damage::player_take_damage;
    use crate::combat::trace_attack::HITGROUP_HEAD;
    use crate::consts::{DAMAGE_NO, DEAD_DYING, DMG_BULLET};
    use crate::double::Double;
    use crate::player::hud::FADE_TO_BLACK;
    use crate::player::usermsg::link;
    use crate::player::Team;
    use crate::weapons::base::Weapon;
    use crate::weapons::WeaponId;

    /// Tables with the user-message ids the engine gives (the default ids are all 0).
    fn tables_with(eng: &mut Double, ents: &[u16]) -> Tables {
        eng.cvar_register("mp_maxmoney", "16000", 0);
        let mut tables = Tables::with_players(ents);
        tables.ids = link(eng);
        tables
    }

    fn player_on(eng: &mut Double, tables: &mut Tables, e: u16, team: Team) {
        living(eng, e);
        tables.players.get_mut(&e).expect("a player").team = Some(team);
    }

    /// One shot of 1000 damage from `attacker`. A teammate's shot is scaled to 35% (350), still a
    /// kill for a player at 100 health.
    fn shoot(
        state: &mut GameState,
        eng: &mut Double,
        tables: &mut Tables,
        victim: u16,
        attacker: u16,
    ) {
        player_take_damage(
            state,
            &mut tables.actors(),
            eng,
            victim,
            attacker,
            attacker,
            1000.0,
            DMG_BULLET,
        );
    }

    /// Whether a TextMsg carries `text` as one of its null-terminated strings.
    fn text_sent(eng: &Double, ids: &Ids, text: &str) -> bool {
        let mut needle = text.as_bytes().to_vec();
        needle.push(0);
        eng.sent.iter().any(|(_, k, b)| {
            *k == ids.get(Msg::TextMsg) && b.windows(needle.len()).any(|w| w == needle.as_slice())
        })
    }

    /// The first message of `kind` in the send order.
    fn position_of(eng: &Double, kind: u8) -> usize {
        eng.sent
            .iter()
            .position(|(_, k, _)| *k == kind)
            .expect("a message of that kind")
    }

    /// An enemy kill: the killer gets a frag and the reward, the victim a death, and the victim's
    /// messages go in the original's order (DeathNotice first, then the victim's own updates).
    #[test]
    fn an_enemy_kill_scores_and_sends_the_death_messages_in_order() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        eng.cvar_register("mp_fadetoblack", "0", 0);
        let mut tables = tables_with(&mut eng, &[8, 9]);
        player_on(&mut eng, &mut tables, 8, Team::Terrorist);
        player_on(&mut eng, &mut tables, 9, Team::CounterTerrorist);
        eng.sent.clear();

        shoot(&mut state, &mut eng, &mut tables, 8, 9);

        let ids = tables.ids;
        assert_eq!(eng.ent(9).expect("killer").frags, 1.0);
        assert_eq!(eng.ent(8).expect("victim").frags, 0.0);
        assert_eq!(tables.players[&8].deaths, 1);
        assert_eq!(tables.players[&9].account, REWARD_KILLED_ENEMY);
        assert_eq!(eng.ent(8).expect("victim").deadflag, DEAD_DYING);
        assert_eq!(eng.ent(8).expect("victim").takedamage, DAMAGE_NO);

        // The killer has no active weapon, so the name is the default "world".
        let death = eng
            .sent
            .iter()
            .find(|(_, k, _)| *k == ids.get(Msg::DeathMsg))
            .expect("DeathMsg");
        assert_eq!(death.2, b"\x09\x08\x00world\x00".to_vec());

        let order = [
            Msg::DeathMsg,
            Msg::NVGToggle,
            Msg::ADStop,
            Msg::Health,
            Msg::CurWeapon,
            Msg::SetFOV,
        ];
        for (i, pair) in order.windows(2).enumerate() {
            let before = position_of(&eng, ids.get(pair[0]));
            let after = position_of(&eng, ids.get(pair[1]));
            assert!(
                before < after,
                "message {i} ({:?}) must come before {:?}",
                pair[0],
                pair[1]
            );
        }

        // Frags and deaths in ScoreInfo: entity byte, frags i16, deaths i16, zero, team.
        let victim_info = eng
            .sent
            .iter()
            .find(|(d, k, b)| {
                matches!(d, MsgDest::All) && *k == ids.get(Msg::ScoreInfo) && b[0] == 8
            })
            .expect("the victim's ScoreInfo");
        assert_eq!(victim_info.2.len(), 9);
        assert_eq!(victim_info.2[1..5], [0, 0, 1, 0]);
        let killer_info = eng
            .sent
            .iter()
            .rfind(|(d, k, b)| {
                matches!(d, MsgDest::All) && *k == ids.get(Msg::ScoreInfo) && b[0] == 9
            })
            .expect("the killer's ScoreInfo");
        assert_eq!(killer_info.2[1..3], [1, 0]);
    }

    /// A death by a fall changes no frags, whoever is the killer, and the weapon in the hand of the
    /// one who fell is not the name of the death.
    #[test]
    fn a_fatal_fall_costs_no_frag_and_is_named_world() {
        for killer in [8, 9] {
            let mut state = GameState::default();
            let mut eng = Double::new(64);
            eng.cvar_register("mp_fadetoblack", "0", 0);
            eng.cvar_register("mp_logkills", "1", 0);
            let mut tables = tables_with(&mut eng, &[8, 9]);
            player_on(&mut eng, &mut tables, 8, Team::Terrorist);
            player_on(&mut eng, &mut tables, 9, Team::CounterTerrorist);
            state.weapons.set(40, Weapon::new(WeaponId::Xm1014));
            tables.players.get_mut(&8).expect("victim").active = Some(40);
            eng.sent.clear();
            player_take_damage(
                &mut state,
                &mut tables.actors(),
                &mut eng,
                8,
                killer,
                killer,
                1000.0,
                DMG_FALL,
            );
            for ent in [8, 9] {
                assert_eq!(eng.ent(ent).expect("player").frags, 0.0, "{killer}: {ent}");
                assert_eq!(tables.players[&ent].account, 0, "{killer}: {ent}");
            }
            assert_eq!(tables.players[&8].deaths, 1);
            let kind = tables.ids.get(Msg::DeathMsg);
            let death = eng.sent.iter().find(|(_, k, _)| *k == kind);
            let death = &death.expect("DeathMsg").2;
            assert_eq!(*death, [&[killer as u8, 8, 0], &b"world\0"[..]].concat());
            let logged = eng
                .alerts
                .iter()
                .any(|(_, line)| line.ends_with("committed suicide with \"world\"\n"));
            assert_eq!(logged, killer == 8);
        }
    }

    #[test]
    fn killing_the_vip_gives_the_vip_reward_and_director_event() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        eng.cvar_register("mp_fadetoblack", "0", 0);
        let mut tables = tables_with(&mut eng, &[8, 9]);
        player_on(&mut eng, &mut tables, 8, Team::CounterTerrorist);
        player_on(&mut eng, &mut tables, 9, Team::Terrorist);
        tables.players.get_mut(&8).expect("victim").is_vip = true;
        eng.sent.clear();

        shoot(&mut state, &mut eng, &mut tables, 8, 9);

        assert_eq!(tables.players[&9].account, REWARD_KILLED_VIP);
        assert_eq!(tables.players[&9].hint_queue.queued(), 2);
        assert!(eng.sent.iter().any(|(dest, kind, body)| {
            *dest == MsgDest::Spec
                && *kind == SVC_DIRECTOR
                && body == &vec![9, DRC_CMD_EVENT, 8, 0, 9, 0, 0x2f, 0x02, 0, 0]
        }));
    }

    /// The Assassinated_The_VIP line names the team TERRORIST in its format string, whatever the
    /// killer's team now is.
    #[test]
    fn the_vip_kill_log_line_always_says_terrorist() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        eng.cvar_register("mp_fadetoblack", "0", 0);
        let mut tables = tables_with(&mut eng, &[8, 9]);
        player_on(&mut eng, &mut tables, 8, Team::CounterTerrorist);
        player_on(&mut eng, &mut tables, 9, Team::Terrorist);
        tables.players.get_mut(&8).expect("victim").is_vip = true;
        tables.players.get_mut(&9).expect("killer").team = None;

        shoot(&mut state, &mut eng, &mut tables, 8, 9);

        assert!(eng
            .alerts
            .iter()
            .any(|(_, line)| line.ends_with("<TERRORIST>\" triggered \"Assassinated_The_VIP\"\n")));
    }

    /// A headshot is the rarity bit in DeathMsg and the dramatic slow-motion director event: flags
    /// 9 | DRAMATIC | SLOWMOTION, which is 105.
    #[test]
    fn a_headshot_sends_the_rarity_and_the_slow_motion_director_event() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        eng.cvar_register("mp_fadetoblack", "0", 0);
        let mut tables = tables_with(&mut eng, &[8, 9]);
        player_on(&mut eng, &mut tables, 8, Team::Terrorist);
        player_on(&mut eng, &mut tables, 9, Team::CounterTerrorist);
        tables.players.get_mut(&8).expect("a player").last_hit_group = HITGROUP_HEAD;
        eng.sent.clear();

        shoot(&mut state, &mut eng, &mut tables, 8, 9);

        let ids = tables.ids;
        let death = eng
            .sent
            .iter()
            .find(|(_, k, _)| *k == ids.get(Msg::DeathMsg))
            .expect("DeathMsg");
        assert_eq!(death.2[2], 1);
        let director = eng
            .sent
            .iter()
            .find(|(d, _, _)| matches!(d, MsgDest::Spec))
            .expect("the director event");
        assert_eq!(director.1, SVC_DIRECTOR);
        assert_eq!(director.2, vec![9, DRC_CMD_EVENT, 8, 0, 9, 0, 105, 0, 0, 0]);
    }

    /// A team kill costs the killer a frag and the payback is clamped at 0 money. The third team
    /// kill is announced for the kick with mp_autokick.
    #[test]
    fn a_team_kill_costs_a_frag_and_the_third_is_announced_for_the_kick() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        eng.cvar_register("mp_fadetoblack", "0", 0);
        eng.cvar_register("mp_autokick", "1", 0);
        eng.cvar_register("mp_max_teamkills", "3", 0);
        eng.cvar_register("mp_friendlyfire", "1", 0);
        crate::combat::damage::tests::ff_cvars(&mut eng);
        let mut tables = tables_with(&mut eng, &[8, 9]);
        player_on(&mut eng, &mut tables, 8, Team::CounterTerrorist);
        player_on(&mut eng, &mut tables, 9, Team::CounterTerrorist);
        let ids = tables.ids;

        shoot(&mut state, &mut eng, &mut tables, 8, 9);
        assert_eq!(eng.ent(9).expect("killer").frags, -1.0);
        assert_eq!(tables.players[&9].team_kills, 1);
        assert_eq!(tables.players[&9].account, 0);
        assert!(text_sent(&eng, &ids, "#Killed_Teammate"));
        assert!(text_sent(&eng, &ids, "#Game_teammate_kills"));
        assert!(!text_sent(&eng, &ids, "#Banned_For_Killing_Teammates"));

        for _ in 0..2 {
            living(&mut eng, 8);
            eng.ent_mut(8).expect("victim").deadflag = 0;
            shoot(&mut state, &mut eng, &mut tables, 8, 9);
        }
        assert_eq!(tables.players[&9].team_kills, 3);
        assert!(text_sent(&eng, &ids, "#Banned_For_Killing_Teammates"));
    }

    /// A kill by a brush that is not a player takes the frag from that brush, not from the world
    /// (`pKiller->frags -= 1`), and the death message names its classname, which has no prefix to
    /// cut.
    #[test]
    fn a_trigger_kill_takes_the_frag_from_the_trigger() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        eng.cvar_register("mp_fadetoblack", "0", 0);
        let mut tables = tables_with(&mut eng, &[8]);
        player_on(&mut eng, &mut tables, 8, Team::Terrorist);
        eng.ent_mut(5).expect("the trigger").classname = "trigger_hurt".to_string();
        eng.sent.clear();

        player_take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            8,
            5,
            5,
            200.0,
            DMG_BULLET,
        );

        let ids = tables.ids;
        assert_eq!(eng.ent(5).expect("the trigger").frags, -1.0);
        assert_eq!(eng.ent(0).expect("the world").frags, 0.0);
        let death = eng
            .sent
            .iter()
            .find(|(_, k, _)| *k == ids.get(Msg::DeathMsg))
            .expect("DeathMsg");
        assert_eq!(death.2, b"\x00\x08\x00trigger_hurt\x00".to_vec());
    }

    /// A kill by the world takes the frag from edict 0, and the death message names the
    /// world's classname.
    #[test]
    fn a_world_kill_takes_the_frag_from_the_world() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        eng.cvar_register("mp_fadetoblack", "0", 0);
        let mut tables = tables_with(&mut eng, &[8]);
        player_on(&mut eng, &mut tables, 8, Team::Terrorist);
        eng.ent_mut(0).expect("the world").classname = "worldspawn".to_string();
        eng.sent.clear();

        player_take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            8,
            0,
            0,
            200.0,
            DMG_BULLET,
        );

        let ids = tables.ids;
        assert_eq!(eng.ent(0).expect("the world").frags, -1.0);
        assert_eq!(eng.ent(8).expect("victim").frags, 0.0);
        let death = eng
            .sent
            .iter()
            .find(|(_, k, _)| *k == ids.get(Msg::DeathMsg))
            .expect("DeathMsg");
        assert_eq!(death.2, b"\x00\x08\x00worldspawn\x00".to_vec());
    }

    /// With mp_fadetoblack 1 (FADETOBLACK_STAY) the victim's screen fades out to black over 0.8 s
    /// and stays out, and there is no ADStop (the game additions).
    #[test]
    fn with_fadetoblack_one_the_screen_fades_and_there_is_no_chase() {
        let mut state = GameState::default();
        let mut eng = Double::new(16);
        eng.cvar_register("mp_fadetoblack", "1", 0);
        let mut tables = tables_with(&mut eng, &[8, 9]);
        player_on(&mut eng, &mut tables, 8, Team::Terrorist);
        player_on(&mut eng, &mut tables, 9, Team::CounterTerrorist);
        // UTIL_ScreenFadeWrite sends only to a real client.
        eng.ent_mut(8).expect("player 8").flags |= crate::consts::FL_CLIENT;
        eng.sent.clear();

        shoot(&mut state, &mut eng, &mut tables, 8, 9);

        let ids = tables.ids;
        // 0.8 s as 4.12 fixed is 0x0ccc; FFADE_OUT | FFADE_STAYOUT is 5; black at alpha 255.
        assert!(eng.sent.iter().any(|(d, k, b)| {
            matches!(d, MsgDest::One(8))
                && *k == ids.get(Msg::ScreenFade)
                && b[..2] == [0xcc, 0x0c]
                && b[4..] == FADE_TO_BLACK[4..]
        }));
        assert!(!eng.sent.iter().any(|(_, k, _)| *k == ids.get(Msg::ADStop)));
    }
}
