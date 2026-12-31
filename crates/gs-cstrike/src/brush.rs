//! Brush entities that need no pusher physics and no player: func_wall,
//! func_illusionary, func_ladder, and the zones.

use gs_hooks::surface::{AlertType, CvarRef, EngineApi};
use gs_proto::text::Text as _;

use crate::actors::Actors;
use crate::consts::{
    CONTENTS_LADDER, EF_NODRAW, FL_WORLDBRUSH, MOVETYPE_NONE, MOVETYPE_PUSH, RENDER_TRANS_TEXTURE,
    SOLID_BSP, SOLID_NOT,
};
use crate::entity::GameState;
use crate::entvars::atoi;
use crate::factory::Keys;
use crate::kind::{should_toggle, Kind, UseType};
use crate::player::Team;
use crate::trigger::{init_trigger, read_delay};

/// Team numbers, as the original's `pev->team` checks them: UNASSIGNED 0, TERRORIST 1, CT 2.
const UNASSIGNED: i32 = 0;
const CT: i32 = 2;
const FL_MONSTERCLIP: u32 = 1 << 23;
/// The spawnflags of a func_wall_toggle.
const SF_WALL_TOGGLE_START_OFF: i32 = 1 << 0;
const SF_WALL_TOGGLE_NOTSOLID: i32 = 1 << 3;

/// The keys of a zone that its Touch reads.
#[derive(Default)]
pub(crate) struct Zone {
    /// m_iTeam of a func_buyzone, the `team` key.
    pub(crate) team: i32,
    /// m_bStrictTouch of a func_bomb_target, the `strict_touch` key.
    strict_touch: bool,
}

/// The model name of edict `ent`, as its entvars hold it.
fn model_name(eng: &dyn EngineApi, ent: u16) -> String {
    eng.ent(ent).map(|v| v.model.clone()).unwrap_or_default()
}

pub(crate) fn func_wall_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::FuncWall);
    wall_start(eng, ent);
    true
}

/// The body of CFuncWall::Spawn, which the Restart of a func_wall_toggle runs again.
fn wall_start(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = [0.0; 3];
        v.movetype = MOVETYPE_PUSH;
        v.solid = SOLID_BSP;
        v.flags |= FL_WORLDBRUSH;
    }
    let model = model_name(eng, ent);
    eng.set_model(ent, &model);
}

/// The frame flips between 0 and 1,
/// the state of the wall.
pub(crate) fn func_wall_use(eng: &mut dyn EngineApi, ent: u16, use_type: UseType) {
    let Some(v) = eng.ent_mut(ent) else {
        return;
    };
    if should_toggle(use_type, v.frame as i32 != 0) {
        v.frame = 1.0 - v.frame;
    }
}

/// With SF_WALL_TOOGLE_NOTSOLID it is drawn and lets everything through, so the first use
/// makes it solid.
pub(crate) fn func_wall_toggle_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    func_wall_spawn(game, eng, ent, keys);
    game.set_kind(ent, Kind::FuncWallToggle);
    if eng
        .ent(ent)
        .is_some_and(|v| v.spawnflags & SF_WALL_TOGGLE_START_OFF != 0)
    {
        func_wall_toggle_off(eng, ent);
    }
    if let Some(v) = eng.ent_mut(ent) {
        if v.spawnflags & SF_WALL_TOGGLE_NOTSOLID != 0 {
            v.solid = SOLID_NOT;
        }
    }
    true
}

/// The wall is on or off as the map has it. One with SF_WALL_TOOGLE_NOTSOLID comes back solid: the
/// original does not look at that flag here.
pub(crate) fn func_wall_toggle_restart(eng: &mut dyn EngineApi, ent: u16) {
    wall_start(eng, ent);
    if eng
        .ent(ent)
        .is_some_and(|v| v.spawnflags & SF_WALL_TOGGLE_START_OFF != 0)
    {
        func_wall_toggle_off(eng, ent);
    } else {
        func_wall_toggle_on(eng, ent);
    }
}

/// The wall is on while it is solid.
pub(crate) fn func_wall_toggle_use(eng: &mut dyn EngineApi, ent: u16, use_type: UseType) {
    let on = eng.ent(ent).is_some_and(|v| v.solid != SOLID_NOT);
    if should_toggle(use_type, on) {
        if on {
            func_wall_toggle_off(eng, ent)
        } else {
            func_wall_toggle_on(eng, ent)
        }
    }
}

fn func_wall_toggle_off(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.effects |= EF_NODRAW;
    }
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    eng.set_origin(ent, origin);
}

fn func_wall_toggle_on(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_BSP;
        v.effects &= !EF_NODRAW;
    }
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    eng.set_origin(ent, origin);
}

/// Its Use is empty, so a use does nothing.
pub(crate) fn func_monsterclip_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    func_wall_spawn(game, eng, ent, keys);
    game.set_kind(ent, Kind::FuncMonsterClip);
    let hide = eng.cvar_get_float(CvarRef::Name("showtriggers")) == 0.0;
    if let Some(v) = eng.ent_mut(ent) {
        if hide {
            v.effects = EF_NODRAW;
        }
        v.flags |= FL_MONSTERCLIP;
    }
    true
}

/// Its `skin` key is an
/// entvars key (entvars.rs), which is the content type the class reads.
pub(crate) fn func_illusionary_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::FuncIllusionary);
    if let Some(v) = eng.ent_mut(ent) {
        v.angles = [0.0; 3];
        v.movetype = MOVETYPE_NONE;
        v.solid = SOLID_NOT;
    }
    let model = model_name(eng, ent);
    eng.set_model(ent, &model);
    true
}

/// The showtriggers cvar is not
/// registered in this tree, so it reads 0, its default.
fn ladder_precache(eng: &mut dyn EngineApi, ent: u16) {
    let showtriggers = eng.cvar_get_float(CvarRef::Name("showtriggers"));
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.skin = CONTENTS_LADDER;
        if showtriggers == 0.0 {
            v.rendermode = RENDER_TRANS_TEXTURE;
            v.renderamt = 0.0;
        }
        v.effects &= !EF_NODRAW;
    }
}

pub(crate) fn func_ladder_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::FuncLadder);
    ladder_precache(eng, ent);
    let model = model_name(eng, ent);
    eng.set_model(ent, &model);
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_PUSH;
    }
    true
}

/// A team number that is none of the teams becomes UNASSIGNED. Its Touch is BuyTouch, in buy.rs.
pub(crate) fn func_buyzone_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::FuncBuyzone);
    init_trigger(eng, ent);
    let Some(v) = eng.ent_mut(ent) else {
        return false;
    };
    let mut team = v.team;
    if !(UNASSIGNED..=CT).contains(&team) {
        v.team = UNASSIGNED;
        let text = format!("Bad team number ({team}) in func_buyzone\n");
        eng.alert_message(AlertType::Console, &text.raw());
        team = UNASSIGNED;
    }
    let zone = Zone {
        team,
        ..Zone::default()
    };
    game.zones.insert(ent, zone);
    true
}

/// The touch and the use are bomb_target_touch and bomb_target_use.
pub(crate) fn func_bomb_target_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::FuncBombTarget);
    let zone = Zone {
        strict_touch: keys.iter().any(|(k, v)| k == "strict_touch" && atoi(v) > 0),
        ..Zone::default()
    };
    game.zones.insert(ent, zone);
    read_delay(game, ent, keys);
    init_trigger(eng, ent);
    true
}

/// The box of `player` is inside the box of the zone `ent`, seen from above.
fn is_player_in_bomb_site(eng: &dyn EngineApi, ent: u16, player: u16) -> bool {
    let (Some(site), Some(p)) = (eng.ent(ent), eng.ent(player)) else {
        return false;
    };
    !(site.absmin[0] > p.absmin[0]
        || site.absmin[1] > p.absmin[1]
        || site.absmax[0] < p.absmax[0]
        || site.absmax[1] < p.absmax[1])
}

/// A player who has the C4 gets the bomb signal for this frame and the zone is remembered as
/// the current bomb target. With `mp_legacy_bombtarget_touch 0` or the `strict_touch` key the
/// whole player has to be in the zone.
pub(crate) fn bomb_target_touch(
    state: &GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    let own = actors.players.contains_key(&other)
        && eng
            .ent(other)
            .is_some_and(|v| v.flags & crate::consts::FL_SPECTATOR == 0);
    if !crate::questions::is_player(actors.hooks, eng, other, own) {
        return;
    }
    let Some(player) = actors.players.get_mut(&other) else {
        return;
    };
    if player.has_c4 {
        let legacy = CvarRef::Handle(actors.rules.cvars.legacy_bombtarget_touch);
        if (eng.cvar_get_float(legacy) == 0.0
            || state.zones.get(&ent).is_some_and(|z| z.strict_touch))
            && !is_player_in_bomb_site(eng, ent, other)
        {
            return;
        }
        player.signals.signal(crate::player::signals::SIGNAL_BOMB);
        player.cur_bomb_target = Some(ent);
    }
}

/// The targets fire as a toggle.
pub(crate) fn bomb_target_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    crate::fire::use_targets(state, actors, eng, ent, None, UseType::Toggle);
}

/// Its SetTouch is the `Kind::FuncHostageRescue` arm of lib.rs touch_entity (HostageRescueTouch).
pub(crate) fn func_hostage_rescue_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::FuncHostageRescue);
    init_trigger(eng, ent);
    true
}

pub(crate) fn func_vip_safetyzone_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::FuncVipSafetyzone);
    init_trigger(eng, ent);
    true
}

/// Every player in the zone gets the VIP safety signal. The VIP is logged, escapes and
/// disappears (whose win check ends the round), then gets its own reward.
pub(crate) fn vip_safety_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    other: u16,
) {
    let own = actors.players.contains_key(&other)
        && eng
            .ent(other)
            .is_some_and(|v| v.flags & crate::consts::FL_SPECTATOR == 0);
    if !crate::questions::is_player(actors.hooks, eng, other, own) {
        return;
    }
    let Some(player) = actors.players.get_mut(&other) else {
        return;
    };
    player
        .signals
        .signal(crate::player::signals::SIGNAL_VIPSAFETY);
    if !player.is_vip {
        return;
    }
    crate::log_triggered(eng, other, &player.netname, "CT", "Escaped_As_VIP");
    player.escaped = true;
    crate::combat::killed::disappear(state, actors, eng, other);
    if let Some(player) = actors.players.get_mut(&other) {
        crate::player::money::add_account(
            player,
            eng,
            actors.ids,
            other,
            REWARD_VIP_HAVE_SELF_RESCUED,
            crate::player::money::RewardType::VipRescuedMyself,
            true,
            actors.hooks,
        );
    }
}

/// REWARD_VIP_HAVE_SELF_RESCUED.
const REWARD_VIP_HAVE_SELF_RESCUED: i32 = 2500;

pub(crate) fn escape_touch(actors: &mut Actors<'_>, eng: &mut dyn EngineApi, other: u16) {
    let own = actors.players.contains_key(&other)
        && eng
            .ent(other)
            .is_some_and(|v| v.flags & crate::consts::FL_SPECTATOR == 0);
    if !crate::questions::is_player(actors.hooks, eng, other, own) {
        return;
    }
    let Some(player) = actors.players.get_mut(&other) else {
        return;
    };
    match player.team {
        Some(Team::Terrorist) if !player.escaped => {
            player.escaped = true;
            let name = player.netname.clone();
            actors
                .rules
                .check_win_conditions(eng, actors.ids, actors.players, actors.hooks);
            crate::log_triggered(eng, other, &name, "TERRORIST", "Terrorist_Escaped");
            for (&ent, teammate) in actors.players.iter() {
                if teammate.team == Some(Team::Terrorist) {
                    crate::player::hud::client_print(
                        eng,
                        actors.ids,
                        ent,
                        crate::player::hud::HUD_PRINTCENTER,
                        "#Terrorist_Escaped",
                    );
                }
            }
        }
        Some(Team::CounterTerrorist) => {
            player.signals.signal(crate::player::signals::SIGNAL_ESCAPE)
        }
        _ => {}
    }
}

pub(crate) fn func_escapezone_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::FuncEscapezone);
    init_trigger(eng, ent);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::SOLID_TRIGGER;
    use crate::double::Double;
    use crate::Game;
    use gs_hooks::surface::GameDll;

    /// The keys of one entity through the GameDll methods, then its spawn.
    fn spawn(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) -> bool {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent)
    }

    /// The fields the brush classes set, and what the original leaves on an edict.
    fn brush_fields(eng: &Double, ent: u16) -> (u8, u8, i32, u32) {
        let v = eng.ent(ent).expect("an edict");
        (v.solid, v.movetype, v.effects, v.flags)
    }

    #[test]
    fn func_wall_spawns_as_part_of_the_world_and_toggles_on_use() {
        // A func_wall from a stock map: model *4 with no other key.
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.precache_model("maps/test.bsp");
        eng.precache_model("*4");
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "func_wall"),
                ("model", "*4"),
                ("origin", "10 20 30"),
            ],
        ));
        // CFuncWall::Spawn: SOLID_BSP, MOVETYPE_PUSH, FL_WORLDBRUSH.
        assert_eq!(
            brush_fields(&eng, 1),
            (SOLID_BSP, MOVETYPE_PUSH, 0, FL_WORLDBRUSH)
        );
        let v = eng.ent(1).expect("an edict");
        assert_eq!(v.model, "*4");
        assert_eq!(v.modelindex, 2, "the index of *4 in the precache list");
        assert_eq!(v.origin, [10.0, 20.0, 30.0]);
        assert_eq!(v.angles, [0.0; 3]);
        assert_eq!(v.frame, 0.0);

        func_wall_use(&mut eng, 1, UseType::Toggle);
        assert_eq!(eng.ent(1).expect("an edict").frame, 1.0);
        func_wall_use(&mut eng, 1, UseType::On);
        assert_eq!(
            eng.ent(1).expect("an edict").frame,
            1.0,
            "On when already on is ignored"
        );
        func_wall_use(&mut eng, 1, UseType::Toggle);
        assert_eq!(eng.ent(1).expect("an edict").frame, 0.0);
    }

    #[test]
    fn func_illusionary_is_solid_not_and_keeps_its_skin_as_content_type() {
        // A func_illusionary from de_dust2: skin -1, rendercolor 0 0 0.
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.precache_model("*4");
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "func_illusionary"),
                ("model", "*4"),
                ("skin", "-1"),
                ("rendercolor", "0 0 0"),
            ],
        ));
        // CFuncIllusionary::Spawn: SOLID_NOT, MOVETYPE_NONE.
        assert_eq!(brush_fields(&eng, 1), (SOLID_NOT, MOVETYPE_NONE, 0, 0));
        let v = eng.ent(1).expect("an edict");
        assert_eq!(v.skin, -1);
        assert_eq!(v.rendercolor, [0.0; 3]);
        assert_eq!(v.rendermode, crate::consts::RENDER_NORMAL);
        assert_eq!(v.renderamt, 0.0);
        assert_eq!(v.modelindex, 1);
    }

    #[test]
    fn func_ladder_is_a_push_move_with_the_ladder_content() {
        // A func_ladder from a stock map: model *1 and no other key.
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.precache_model("*1");
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[("classname", "func_ladder"), ("model", "*1")],
        ));
        // CLadder::Precache, then CLadder::Spawn.
        let v = eng.ent(1).expect("an edict");
        assert_eq!((v.solid, v.movetype), (SOLID_NOT, MOVETYPE_PUSH));
        assert_eq!(v.skin, CONTENTS_LADDER);
        assert_eq!(v.rendermode, RENDER_TRANS_TEXTURE, "showtriggers is 0");
        assert_eq!(v.renderamt, 0.0);
        assert_eq!(v.effects & EF_NODRAW, 0);
    }

    #[test]
    fn a_zone_spawns_as_a_trigger_and_keeps_its_team() {
        // A func_buyzone from de_dust2: model *29, team 2 (CT).
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.precache_model("*29");
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "func_buyzone"),
                ("model", "*29"),
                ("team", "2"),
            ],
        ));
        // CBaseTrigger::InitTrigger: SOLID_TRIGGER, MOVETYPE_NONE, and EF_NODRAW because
        // showtriggers is 0.
        assert_eq!(
            brush_fields(&eng, 1),
            (SOLID_TRIGGER, MOVETYPE_NONE, EF_NODRAW, 0)
        );
        assert_eq!(game.state.zones.get(&1).map(|z| z.team), Some(CT));

        // A bad team falls back to UNASSIGNED.
        assert!(spawn(
            &mut game,
            &mut eng,
            2,
            &[("classname", "func_buyzone"), ("team", "9")],
        ));
        assert_eq!(game.state.zones.get(&2).map(|z| z.team), Some(UNASSIGNED));
        assert_eq!(eng.ent(2).expect("buyzone").team, UNASSIGNED);
        assert_eq!(
            eng.alerts,
            [(
                AlertType::Console,
                "Bad team number (9) in func_buyzone\n".to_string()
            )]
        );
    }
}
