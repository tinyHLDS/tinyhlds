//! The harness the SMG tests share (mp5navy, tmp, p90, mac10 and ump45): a CT standing on the
//! spawn point with one of the SMGs in hand, and the press of the fire button.

use gs_hooks::surface::{EngineApi, GameDll};

use crate::double::Double;
use crate::Game;

pub(crate) const IN_ATTACK: i32 = 1 << 0;
pub(crate) const IN_RELOAD: i32 = 1 << 13;

fn entity(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) {
    for (k, v) in keys {
        game.key_value(eng, ent, k, v);
    }
    game.spawn(eng, ent);
}

/// Client 1 is a CT standing at the spawn point, with no weapon in hand.
fn spawn_ct(game: &mut Game, eng: &mut Double) {
    game.game_init(eng);
    game.server_activate(eng, 8);
    entity(game, eng, 0, &[("classname", "worldspawn")]);
    entity(
        game,
        eng,
        4,
        &[
            ("classname", "info_player_deathmatch"),
            ("origin", "1088 -1000 224"),
            ("angles", "0 90 0"),
        ],
    );
    game.client_put_in_server(eng, 1);
    game.player_pre_think(eng, 1);
    game.player_pre_think(eng, 1);
    assert!(game.client_command(eng, 1, "jointeam 5"));
    assert!(game.client_command(eng, 1, "joinclass 1"));
    game.player_pre_think(eng, 1);
    eng.sent.clear();
    eng.removed.clear();
}

/// The named weapon (`weapon_mp5navy` and so on) in hand, with the next attack cleared and the
/// player standing on the ground at the origin, looking down +x.
pub(crate) fn smg_in_hand(
    game: &mut Game,
    eng: &mut Double,
    classname: &str,
    hooks: &gs_hooks::CombatHooks,
) -> u16 {
    spawn_ct(game, eng);
    let item = crate::weapons::inventory::give_named_item(
        &mut game.state,
        eng,
        &game.ids,
        &game.rules,
        &mut game.players,
        1,
        classname,
        hooks,
    )
    .expect("the weapon is given");
    assert!(game.client_command(eng, 1, classname));
    assert_eq!(game.players[&1].active, Some(item));
    game.players.get_mut(&1).expect("client 1").next_attack = 0.0;
    game.players.get_mut(&1).expect("client 1").can_shoot = true;
    game.rules.freeze_period = false;
    {
        let v = eng.ent_mut(1).expect("client 1");
        v.origin = [0.0; 3];
        v.view_ofs = [0.0, 0.0, 17.0];
        v.v_angle = [0.0; 3];
        v.punchangle = [0.0; 3];
        v.velocity = [0.0; 3];
        v.flags |= crate::player::FL_ONGROUND;
    }
    item
}

/// One press and one release of IN_ATTACK, so the shots counter is cleared between shots.
pub(crate) fn press_attack(game: &mut Game, eng: &mut Double) {
    eng.ent_mut(1).expect("client 1").button = IN_ATTACK;
    game.player_post_think(eng, 1);
    eng.ent_mut(1).expect("client 1").button = 0;
    game.player_post_think(eng, 1);
}

/// Sets the 5.56 reserve of client 1 in the ammo registry and re-tabulates it, as the game does,
/// so the tabulated `ammo_556nato` that the rifles read matches the registry.
pub(crate) fn set_556_reserve(game: &mut Game, count: i32) {
    let index = game.state.registry.ammo_index(Some("556Nato")) as usize;
    let player = game.players.get_mut(&1).expect("client 1");
    player.ammo[index] = count;
    crate::weapons::ammo::tabulate_ammo(&game.state.registry, player);
}
