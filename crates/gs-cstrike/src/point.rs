//! Point entities: the targets and parameters that need no player and no
//! pusher. An info_target keeps only its edict. info_map_parameters keeps the
//! buy and bomb settings the round reads.

use gs_hooks::surface::EngineApi;

use crate::consts::{EF_NODRAW, MOVETYPE_NONE, SOLID_NOT};
use crate::entity::GameState;
use crate::entvars::atoi;
use crate::factory::Keys;
use crate::kind::Kind;
use crate::trigger::last_value;

/// BUYING_EVERYONE.
const BUYING_EVERYONE: i32 = 0;
/// The bomb radius a map has when its info_map_parameters sets none, from CMapInfo::OnCreate.
const DEFAULT_BOMB_RADIUS: f32 = 500.0;
/// MAX_BOMB_RADIUS.
const MAX_BOMB_RADIUS: f32 = 2048.0;

/// The buy and bomb settings of the map, from its info_map_parameters.
#[derive(Debug, PartialEq)]
pub(crate) struct MapInfo {
    /// The InfoMapBuyParam: 0 everyone, 1 CTs only, 2 Ts only, 3 no one.
    pub(crate) buying: i32,
    pub(crate) bomb_radius: f32,
}

/// CBaseDMStart and the other point
/// entities here inherit it, and it makes the entity not solid.
pub(crate) fn point_spawn(eng: &mut dyn EngineApi, ent: u16) {
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
    }
}

/// CPointEntity::Spawn for info_bomb_target. The map flags and the bomb zone test of a player find
/// it by its classname.
pub(crate) fn info_bomb_target_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::InfoBombTarget);
    point_spawn(eng, ent);
    true
}

/// info_target, LINK, inherits CPointEntity::Spawn.
pub(crate) fn info_target_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::InfoTarget);
    point_spawn(eng, ent);
    true
}

/// info_hostage_rescue, LINK, inherits CPointEntity::Spawn.
pub(crate) fn info_hostage_rescue_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::InfoHostageRescue);
    point_spawn(eng, ent);
    true
}

/// info_vip_start, LINK, is a CBaseDMStart, which inherits CPointEntity::Spawn. Its `master` key
/// sets netname, which nothing reads here, so the key is not kept.
pub(crate) fn info_vip_start_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    _keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::InfoVipStart);
    point_spawn(eng, ent);
    true
}

/// with the keys of CMapInfo::KeyValue read at spawn. The original's last-wins global is the value
/// kept here: a later info_map_parameters replaces the earlier one.
pub(crate) fn info_map_parameters_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::InfoMapParameters);
    if let Some(v) = eng.ent_mut(ent) {
        v.movetype = MOVETYPE_NONE;
        v.solid = SOLID_NOT;
        v.effects |= EF_NODRAW;
    }
    let buying = last_value(keys, "buying").map_or(BUYING_EVERYONE, atoi);
    let bomb_radius = last_value(keys, "bombradius").map_or(DEFAULT_BOMB_RADIUS, |r| {
        (atoi(r) as f32).min(MAX_BOMB_RADIUS)
    });
    game.map_info = Some(MapInfo {
        buying,
        bomb_radius,
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::SOLID_BSP;
    use crate::double::Double;
    use crate::Game;
    use gs_hooks::surface::GameDll;

    fn spawn(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) -> bool {
        for (k, v) in keys {
            game.key_value(eng, ent, k, v);
        }
        game.spawn(eng, ent)
    }

    /// An info_target from de_dust2 (origin, targetname) is kept as a point entity:
    /// CPointEntity::Spawn, makes it SOLID_NOT.
    #[test]
    fn info_target_is_kept_as_a_point_that_is_not_solid() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.ent_mut(1).expect("an edict").solid = SOLID_BSP;
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "info_target"),
                ("origin", "-320 1984 256"),
                ("targetname", "cam1_targ"),
            ],
        ));
        let v = eng.ent(1).expect("an edict");
        assert_eq!(v.solid, SOLID_NOT);
        assert_eq!(v.origin, [-320.0, 1984.0, 256.0]);
        assert_eq!(game.state.kind(1), Some(Kind::InfoTarget));
    }

    /// info_hostage_rescue (cs_italy) and info_vip_start (as_oilrig) both
    /// inherit CPointEntity::Spawn: SOLID_NOT. The vip start's `master` key is
    /// dropped, so it does not block the spawn.
    #[test]
    fn hostage_rescue_and_vip_start_are_points_that_are_not_solid() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        eng.ent_mut(1).expect("an edict").solid = SOLID_BSP;
        eng.ent_mut(2).expect("an edict").solid = SOLID_BSP;
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "info_hostage_rescue"),
                ("origin", "-688 -2000 -200"),
            ],
        ));
        assert!(spawn(
            &mut game,
            &mut eng,
            2,
            &[
                ("classname", "info_vip_start"),
                ("origin", "144 104 -344"),
                ("master", "vip_master"),
            ],
        ));
        assert_eq!(eng.ent(1).map(|v| v.solid), Some(SOLID_NOT));
        assert_eq!(eng.ent(2).map(|v| v.solid), Some(SOLID_NOT));
        assert_eq!(game.state.kind(1), Some(Kind::InfoHostageRescue));
        assert_eq!(game.state.kind(2), Some(Kind::InfoVipStart));
    }

    /// info_map_parameters from de_survivor: bombradius 500 and no buying key. Spawn makes it
    /// MOVETYPE_NONE, SOLID_NOT and EF_NODRAW.
    #[test]
    fn info_map_parameters_keeps_the_bomb_radius_and_is_invisible() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "info_map_parameters"),
                ("origin", "64 -128 192"),
                ("bombradius", "500"),
            ],
        ));
        let v = eng.ent(1).expect("an edict");
        assert_eq!((v.movetype, v.solid), (MOVETYPE_NONE, SOLID_NOT));
        assert_ne!(v.effects & EF_NODRAW, 0);
        assert_eq!(
            game.state.map_info,
            Some(MapInfo {
                buying: BUYING_EVERYONE,
                bomb_radius: 500.0,
            })
        );
    }

    /// A bombradius above MAX_BOMB_RADIUS (2048) is clamped, and a buying key is read. A map with
    /// no info_map_parameters keeps none.
    #[test]
    fn info_map_parameters_clamps_the_bomb_radius_and_reads_buying() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        assert_eq!(game.state.map_info, None);
        assert!(spawn(
            &mut game,
            &mut eng,
            1,
            &[
                ("classname", "info_map_parameters"),
                ("bombradius", "5000"),
                ("buying", "2"),
            ],
        ));
        assert_eq!(
            game.state.map_info,
            Some(MapInfo {
                buying: 2,
                bomb_radius: MAX_BOMB_RADIUS,
            })
        );
    }
}
