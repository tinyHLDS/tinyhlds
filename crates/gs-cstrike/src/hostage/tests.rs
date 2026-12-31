//! Tests of the hostage through the game loop: its spawn, the Use of a CT and of a Terrorist, the
//! damage a CT deals, the rescue in a func_hostage_rescue with the round end it brings, and the
//! rescue zone's StatusIcon. Each cites the original line it checks.

use std::sync::Arc;

use gs_hooks::surface::{CvarRef, EngineApi, GameDll, MsgDest, TraceResult};

use crate::combat::multidamage;
use crate::combat::trace_attack::{trace_attack, Hit, HITGROUP_CHEST, HITGROUP_HEAD};
use crate::consts::{
    CHAN_VOICE, DAMAGE_NO, DAMAGE_YES, DMG_BULLET, EF_NODRAW, FL_MONSTER, FL_ONGROUND,
    MOVETYPE_STEP, MOVETYPE_TOSS, SOLID_NOT, SOLID_SLIDEBOX,
};
use crate::double::{Double, TraceBlock};
use crate::fire;
use crate::kind::Kind;
use crate::kind::UseType;
use crate::multiplay::death::{DRC_CMD_EVENT, SVC_DIRECTOR};
use crate::multiplay::Rules;
use crate::player::hint::DHF_HOSTAGE_CTMOVE;
use crate::player::hud::{self, HUD_PRINTCENTER};
use crate::player::usermsg::Msg;
use crate::{actors::Actors, hostage, Game};

/// The func_hostage_rescue of the map.
const ZONE: u16 = 20;
/// The two hostages, spawned in this order, so the first has index 1.
pub(crate) const HOSTAGE: u16 = 30;
pub(crate) const HOSTAGE_2: u16 = 31;
/// Client 1 is a CT and client 4 a Terrorist.
pub(crate) const CT: u16 = 1;
pub(crate) const T: u16 = 4;

/// Spawns the entity `ent` with `keys`. The engine names the edict before the game spawns it,
/// and the Double does not, so the classname is set here.
fn entity(game: &mut Game, eng: &mut Double, ent: u16, keys: &[(&str, &str)]) {
    if let Some((_, class)) = keys.iter().find(|(k, _)| *k == "classname") {
        if let Some(v) = eng.ent_mut(ent) {
            v.classname = class.to_string();
        }
    }
    for (k, v) in keys {
        game.key_value(eng, ent, k, v);
    }
    game.spawn(eng, ent);
}

/// A map with a func_hostage_rescue (a brush, `*29`), two hostages and a spawn spot for each
/// team, so neither team is full. The zone and the hostages are in the
/// map before the server activates.
pub(crate) fn map(game: &mut Game, eng: &mut Double) {
    eng.precache_model("*29");
    game.game_init(eng);
    entity(game, eng, 0, &[("classname", "worldspawn")]);
    entity(
        game,
        eng,
        ZONE,
        &[("classname", "func_hostage_rescue"), ("model", "*29")],
    );
    for ent in [HOSTAGE, HOSTAGE_2] {
        entity(
            game,
            eng,
            ent,
            &[
                ("classname", "hostage_entity"),
                ("origin", "1088 -1000 224"),
                ("angles", "0 90 0"),
            ],
        );
    }
    for n in 0..4 {
        let spot = [("origin", "1088 -1000 224"), ("angles", "0 90 0")];
        entity(
            game,
            eng,
            8 + n,
            &[("classname", "info_player_deathmatch"), spot[0], spot[1]],
        );
        entity(
            game,
            eng,
            12 + n,
            &[("classname", "info_player_start"), spot[0], spot[1]],
        );
    }
    game.server_activate(eng, 8);
}

/// Client `ent` joins `team` ("2" is CT, "1" is Terrorist) and is in the game.
pub(crate) fn join(game: &mut Game, eng: &mut Double, ent: u16, team: &str) {
    game.client_put_in_server(eng, ent);
    game.player_pre_think(eng, ent);
    game.player_pre_think(eng, ent);
    assert!(game.client_command(eng, ent, &format!("jointeam {team}")));
    assert!(game.client_command(eng, ent, "joinclass 1"));
    game.player_pre_think(eng, ent);
}

/// A map with a CT and a Terrorist in the game, and the round started: the restart that follows
/// the game commencing runs at 4.0. Sent messages are cleared.
pub(crate) fn started(game: &mut Game, eng: &mut Double) {
    map(game, eng);
    eng.set_time(1.0);
    game.start_frame(eng);
    join(game, eng, CT, "2");
    join(game, eng, T, "1");
    eng.set_time(4.0);
    game.start_frame(eng);
    eng.sent.clear();
    eng.sounds.clear();
}

fn set_account(game: &mut Game, ent: u16, account: i32) {
    game.players.get_mut(&ent).expect("a player").account = account;
}

/// CHalfLifeTraining::HostageDied is reached from AnnounceDeath, and AnnounceDeath only runs for a
/// player attacker. A trigger_hurt has no attacker and must not arrange the training reload.
#[test]
fn a_training_hostage_killed_by_the_world_does_not_arm_reload() {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    started(&mut game, &mut eng);
    game.rules = Rules::training(&mut eng, game.cvars);
    eng.ent_mut(HOSTAGE).expect("the hostage").health = 1.0;

    let (state, mut actors) = game.split();
    assert!(!hostage::take_damage(
        state,
        &mut actors,
        &mut eng,
        HOSTAGE,
        0,
        1.0
    ));

    assert_eq!(eng.ent(CT).expect("the player").radsuit_finished, 0.0);
}

/// A CT or Terrorist `activator` uses the hostage `ent`, as the Use of the entity
/// (fire.rs use_entity, the hostage arm) runs it.
fn use_hostage(game: &mut Game, eng: &mut Double, ent: u16, activator: u16) {
    let mut actors = Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: crate::combat_of(&mut game.combat_hooks),
    };
    fire::use_entity(
        &mut game.state,
        &mut actors,
        eng,
        ent,
        Some(activator),
        Some(activator),
        UseType::Toggle,
    );
}

/// At a negative debug level `OnTouch` reports a seam, whereas its axes only draw at level one.
#[test]
fn negative_hostage_debug_reports_a_seam() {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    eng.cvar_register("hostage_ai_enable", "1", 0);
    eng.cvar_register("hostage_debug", "-1", 0);
    started(&mut game, &mut eng);
    assert!(
        game.state
            .cvars
            .as_ref()
            .is_some_and(|cvars| cvars.hostage_debug.is_some()),
        "the enabled AI keeps its debug handle"
    );
    game.state
        .hostages
        .get_mut(&HOSTAGE)
        .expect("the first hostage")
        .improv = Some(Box::default());
    eng.trace_once = vec![TraceBlock {
        fraction: 0.5,
        normal: [0.0, 0.0, 1.0],
        ..TraceBlock::default()
    }];
    // Six step probes must reach their ends before the first seam probe sees a different floor.
    eng.trace_once.extend((0..6).map(|_| TraceBlock {
        fraction: 1.0,
        ..TraceBlock::default()
    }));
    eng.trace_once.push(TraceBlock {
        fraction: 0.5,
        normal: [1.0, 0.0, 0.0],
        ..TraceBlock::default()
    });
    eng.trace_lines.clear();

    let mut actors = Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: crate::combat_of(&mut game.combat_hooks),
    };
    hostage::touch(&mut game.state, &mut actors, &mut eng, HOSTAGE, 0);

    let bits: Vec<([u32; 3], [u32; 3])> = eng
        .trace_lines
        .iter()
        .map(|(from, to)| (from.map(f32::to_bits), to.map(f32::to_bits)))
        .collect();
    assert_eq!(
        bits,
        vec![
            (
                [0x4488_0000, 0xc47a_0000, 0x4390_8000],
                [0x4488_0000, 0xc47a_0000, 0xc617_bb9a]
            ),
            (
                [0x4488_0000, 0xc47a_0000, 0x4361_0000],
                [0x4488_0000, 0xc472_8000, 0x4361_0000]
            ),
            (
                [0x4488_0000, 0xc47a_0000, 0x4364_0000],
                [0x4488_0000, 0xc472_8000, 0x4364_0000]
            ),
            (
                [0x4488_0000, 0xc47a_0000, 0x4367_0000],
                [0x4488_0000, 0xc472_8000, 0x4367_0000]
            ),
            (
                [0x4488_0000, 0xc47a_0000, 0x436a_0000],
                [0x4488_0000, 0xc472_8000, 0x436a_0000]
            ),
            (
                [0x4488_0000, 0xc47a_0000, 0x436d_0000],
                [0x4488_0000, 0xc472_8000, 0x436d_0000]
            ),
            (
                [0x4488_0000, 0xc47a_0000, 0x4370_0000],
                [0x4488_0000, 0xc472_8000, 0x4370_0000]
            ),
            (
                [0x4488_0000, 0xc483_4000, 0x4390_8000],
                [0x4488_0000, 0xc483_4000, 0xc617_b800]
            ),
        ],
        "the ground, step and seam probes are bit-exact"
    );

    assert!(
        eng.prints
            .iter()
            .any(|line| line == "Hostage stuck on seam.\n"),
        "a negative debug level still reports the seam: {:?}",
        eng.prints
    );
    // CHostage::Precache requests this model too, but only BotPrecache writes s_iBeamSprite.
    // With bots disabled the debug beam therefore has the engine's zero model index.
    let sprite = 0u16;
    let mut beam = vec![0]; // TE_BEAMPOINTS
    for point in [[1088.0, -1000.0, 274.0], [1088.0, -1000.0, 224.0]] {
        for axis in point {
            beam.extend(crate::decal::coord(axis));
        }
    }
    beam.extend(sprite.to_le_bytes());
    beam.extend([0, 0, 2, 10, 0, 255, 255, 0, 255, 0]);
    assert!(
        eng.sent.contains(&(
            MsgDest::Pvs([1088.0, -1000.0, 274.0]),
            crate::consts::SVC_TEMPENTITY,
            beam,
        )),
        "negative debug draws the floor-normal beam: {:?}",
        eng.sent
    );
}

/// A minimal studio model whose sequences have the given activities.  Only SetActivity reads it.
pub(super) fn activity_model(activities: &[i32]) -> Arc<gs_studio::Model> {
    const HEADER: usize = 244;
    const SEQ: usize = 176;
    let mut bytes = vec![0; HEADER + SEQ * activities.len()];
    let put = |bytes: &mut [u8], at: usize, value: i32| {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    };
    put(&mut bytes, 0, 0x5453_4449_i32);
    put(&mut bytes, 4, 10_i32);
    put(&mut bytes, 164, activities.len() as i32);
    put(&mut bytes, 168, HEADER as i32);
    put(&mut bytes, 172, 1_i32);
    for (n, &activity) in activities.iter().enumerate() {
        let at = HEADER + n * SEQ;
        put(&mut bytes, at + 40, activity);
        put(&mut bytes, at + 44, 1_i32);
        put(&mut bytes, at + 56, 1_i32);
    }
    Arc::new(gs_studio::Model::parse(&bytes).expect("a minimal activity model"))
}

/// Improved hostage precache rotates the four model slots before it uses the first one again.
#[test]
fn improved_hostage_precache_wraps_after_four_models() {
    let (mut state, mut eng) = (crate::entity::GameState::default(), Double::new(64));
    eng.cvar_register("hostage_ai_enable", "1", 0);
    for model in super::IMPROVED_MODELS {
        eng.files.insert(model.to_string(), vec![1]);
    }

    for (ent, expected) in (40..45).zip([
        "models/hostageA.mdl",
        "models/hostageB.mdl",
        "models/hostageC.mdl",
        "models/hostageD.mdl",
        "models/hostageA.mdl",
    ]) {
        super::precache(&mut state, &mut eng, ent);
        assert_eq!(eng.ent(ent).expect("the hostage").model, expected);
    }
}

/// A newly stuck hostage keeps following for the five-second grace period. The leader is alive, so
/// only the elapsed-time half of IdleThink's condition may drop it.
#[test]
fn a_recently_stuck_hostage_keeps_its_living_leader() {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    started(&mut game, &mut eng);
    eng.set_time(10.0);
    let hostage = game.state.hostages.get_mut(&HOSTAGE).expect("the hostage");
    hostage.follow = true;
    hostage.target = Some(CT);
    hostage.stuck = true;
    hostage.stuck_time = 9.0;
    let mut actors = Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: crate::combat_of(&mut game.combat_hooks),
    };

    super::idle_think(&mut game.state, &mut actors, &mut eng, HOSTAGE);

    let hostage = &game.state.hostages[&HOSTAGE];
    assert!(hostage.follow);
    assert_eq!(hostage.target, Some(CT));
}

/// IdleThink enables the improved body only when both the cvar and a navigation mesh exist.
#[test]
fn improved_hostage_needs_a_nav_mesh_as_well_as_the_cvar() {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    eng.cvar_register("hostage_ai_enable", "1", 0);
    started(&mut game, &mut eng);
    eng.cvar_set_float(CvarRef::Name("hostage_ai_enable"), 1.0);
    let mut actors = Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: crate::combat_of(&mut game.combat_hooks),
    };

    super::idle_think(&mut game.state, &mut actors, &mut eng, HOSTAGE);

    assert!(
        game.state.hostages[&HOSTAGE].improv.is_none(),
        "the legacy hostage remains active without a nav mesh"
    );
}

/// An improved hostage does not run the legacy flinch-time activity selector.
#[test]
fn improved_hostage_does_not_take_the_legacy_run_animation() {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    eng.cvar_register("hostage_ai_enable", "1", 0);
    started(&mut game, &mut eng);
    eng.cvar_set_float(CvarRef::Name("hostage_ai_enable"), 1.0);
    eng.studio.insert(
        "models/scientist.mdl".to_string(),
        activity_model(&[super::ACT_IDLE, super::ACT_RUN]),
    );
    let model = eng.precache_model("models/scientist.mdl") as u16;
    let hostage = eng.ent_mut(HOSTAGE).unwrap();
    hostage.modelindex = model;
    hostage.sequence = 0;
    hostage.velocity = [200.0, 0.0, 0.0];
    let nav = &mut game.state.bots.map.nav;
    let area = nav.new_flat_area([1000.0, -1100.0, 0.0], [1200.0, -900.0, 0.0]);
    nav.add_area(area);
    eng.set_time(10.0);
    game.state.hostages.get_mut(&HOSTAGE).unwrap().improv = Some(Box::default());
    {
        let mut actors = Actors {
            players: &mut game.players,
            rules: &mut game.rules,
            ids: &game.ids,
            hooks: crate::combat_of(&mut game.combat_hooks),
        };
        super::improv::with(&mut game.state, &mut actors, &mut eng, HOSTAGE, |it| {
            it.on_reset();
            it.run();
            it.move_towards([1188.0, -1000.0, 224.0], 0.3);
        });
    }
    let hostage = game.state.hostages.get_mut(&HOSTAGE).unwrap();
    hostage.flinch_time = 0.0;
    hostage.next_full_think = 0.0;
    hostage.activity = super::ACT_IDLE;
    let mut actors = Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: crate::combat_of(&mut game.combat_hooks),
    };

    super::idle_think(&mut game.state, &mut actors, &mut eng, HOSTAGE);

    assert!(game.state.hostages[&HOSTAGE].improv.is_some());
    assert_eq!(game.state.hostages[&HOSTAGE].activity, super::ACT_IDLE);
    assert_eq!(
        eng.ent(HOSTAGE).unwrap().sequence,
        0,
        "only a legacy hostage chooses ACT_RUN"
    );
}

/// The breakable's explosion re-enters the hostage through TakeDamage. Its active improv must
/// receive CrouchDie, rather than the no-improv fallback.
#[test]
fn an_improved_crouching_hostage_plays_crouch_death_after_breaking_an_explosive() {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    eng.cvar_register("hostage_ai_enable", "1", 0);
    started(&mut game, &mut eng);
    eng.cvar_set_float(CvarRef::Name("hostage_ai_enable"), 1.0);
    eng.studio.insert(
        "models/scientist.mdl".to_string(),
        activity_model(&[1, super::animate::ACT_CROUCH_DIE]),
    );
    let h = game
        .state
        .hostages
        .get_mut(&HOSTAGE)
        .expect("the first hostage");
    h.improv = Some(Box::default());
    h.improv.as_mut().expect("an improv").is_crouching = true;
    entity(
        &mut game,
        &mut eng,
        35,
        &[
            ("classname", "func_breakable"),
            ("origin", "1088 -1000 224"),
            ("health", "1"),
            ("explodemagnitude", "110"),
        ],
    );
    for ent in [HOSTAGE, 35] {
        let v = eng.ent_mut(ent).expect("the entity");
        v.absmin = v.origin;
        v.absmax = v.origin;
    }

    let mut actors = Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: crate::combat_of(&mut game.combat_hooks),
    };
    hostage::touch(&mut game.state, &mut actors, &mut eng, HOSTAGE, 35);

    let hostage = eng.ent(HOSTAGE).expect("the hostage entity");
    assert_eq!(hostage.deadflag, crate::consts::DEAD_DEAD);
    assert_eq!(hostage.sequence, 1, "the CrouchDie sequence");
}

/// ClearPath breaks an obstruction before MoveTowards makes its first ground probe. The probe
/// therefore sees a non-solid breakable.
#[test]
fn clear_path_breaks_before_move_towards_probes_the_ground() {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    eng.cvar_register("hostage_ai_enable", "1", 0);
    started(&mut game, &mut eng);
    eng.cvar_set_float(CvarRef::Name("hostage_ai_enable"), 1.0);
    game.state
        .hostages
        .get_mut(&HOSTAGE)
        .expect("the first hostage")
        .improv = Some(Box::default());
    eng.ent_mut(HOSTAGE).expect("the first hostage").flags |= FL_ONGROUND;
    entity(
        &mut game,
        &mut eng,
        35,
        &[
            ("classname", "func_breakable"),
            ("origin", "40 0 0"),
            ("health", "1"),
        ],
    );
    eng.trace_once.push(TraceBlock {
        hit: 35,
        fraction: 0.5,
        ..TraceBlock::default()
    });
    eng.trace_solid = Some(35);

    let mut actors = Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: crate::combat_of(&mut game.combat_hooks),
    };
    super::improv::with(&mut game.state, &mut actors, &mut eng, HOSTAGE, |it| {
        it.move_towards([100.0, 0.0, 0.0], 0.1)
    });

    assert!(
        eng.trace_solids.len() > 1,
        "ClearPath then a ground probe traced"
    );
    assert_eq!(
        eng.trace_solids[1], SOLID_NOT,
        "the first ground probe sees the broken brush"
    );
}

/// A ClearPath door fires its target with the hostage as activator. If that target kills the
/// crouching hostage, CrouchDie must still find the running improv.
#[test]
fn clear_path_door_target_kills_with_the_active_improv() {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    eng.cvar_register("hostage_ai_enable", "1", 0);
    started(&mut game, &mut eng);
    eng.cvar_set_float(CvarRef::Name("hostage_ai_enable"), 1.0);
    eng.studio.insert(
        "models/scientist.mdl".to_string(),
        activity_model(&[1, super::animate::ACT_CROUCH_DIE]),
    );
    let hostage = game.state.hostages.get_mut(&HOSTAGE).expect("the hostage");
    hostage.improv = Some(Box::default());
    hostage.improv.as_mut().expect("an improv").is_crouching = true;
    eng.precache_model("*35");
    entity(
        &mut game,
        &mut eng,
        35,
        &[
            ("classname", "func_door"),
            ("model", "*35"),
            ("target", "kill_hostage"),
        ],
    );
    entity(
        &mut game,
        &mut eng,
        36,
        &[
            ("classname", "env_explosion"),
            ("targetname", "kill_hostage"),
            ("origin", "1088 -1000 224"),
            ("iMagnitude", "110"),
        ],
    );
    eng.trace_once.push(TraceBlock {
        hit: 35,
        fraction: 0.5,
        ..TraceBlock::default()
    });

    let mut actors = Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: crate::combat_of(&mut game.combat_hooks),
    };
    super::improv::with(&mut game.state, &mut actors, &mut eng, HOSTAGE, |it| {
        it.move_towards([100.0, 0.0, 0.0], 0.1)
    });
    // CBaseDoor fires its targets only when it reaches the top, after ClearPath has returned.
    crate::doors::door_hit_top(&mut game.state, &mut actors, &mut eng, 35);

    let hostage = eng.ent(HOSTAGE).expect("the hostage");
    assert_eq!(hostage.deadflag, crate::consts::DEAD_DEAD);
    assert_eq!(hostage.sequence, 1, "CrouchDie from the running improv");
}

/// `attacker` hits `victim` in hit group `group` for `damage`: the hit group is what TraceAttack
/// keeps, and the take goes through the TakeDamage dispatch.
fn shoot(game: &mut Game, eng: &mut Double, victim: u16, attacker: u16, group: i32, damage: f32) {
    hostage::set_last_hit_group(&mut game.state, victim, group);
    let mut actors = Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: crate::combat_of(&mut game.combat_hooks),
    };
    multidamage::take_damage(
        &mut game.state,
        &mut actors,
        eng,
        victim,
        attacker,
        attacker,
        damage,
        DMG_BULLET,
    );
}

/// The bodies of the messages of kind `msg` sent since the last clear.
fn bodies(game: &Game, eng: &Double, msg: Msg) -> Vec<Vec<u8>> {
    let kind = game.ids.get(msg);
    eng.sent
        .iter()
        .filter(|(_, k, _)| *k == kind)
        .map(|(_, _, body)| body.clone())
        .collect()
}

/// The Money message body: the account as a little-endian i32, then the track byte.
fn money_body(account: i32) -> Vec<u8> {
    let mut body = account.to_le_bytes().to_vec();
    body.push(1);
    body
}

/// The body of a centre print (TextMsg, HUD_PRINTCENTER) of `msg` with no parameters.
fn print_body(msg: &str) -> Vec<u8> {
    hud::text_msg_body(HUD_PRINTCENTER, msg, &[])
}

/// The StatusIcon bodies that name the rescue zone.
fn rescue_icons(game: &Game, eng: &Double) -> Vec<Vec<u8>> {
    bodies(game, eng, Msg::StatusIcon)
        .into_iter()
        .filter(|b| b.windows(7).any(|w| w == b"rescue\0"))
        .collect()
}

/// The SVC_DIRECTOR event body of a hostage: the actor and the hostage, and the frame 15.
fn director_body(actor: u16, hostage: u16) -> Vec<u8> {
    let mut body = vec![9, DRC_CMD_EVENT];
    body.extend_from_slice(&(actor as i16).to_le_bytes());
    body.extend_from_slice(&(hostage as i16).to_le_bytes());
    body.extend_from_slice(&15i32.to_le_bytes());
    body
}

/// The sent messages of the director kind to the spectators, as their bodies.
fn director_bodies(eng: &Double) -> Vec<Vec<u8>> {
    eng.sent
        .iter()
        .filter(|(d, k, _)| *d == MsgDest::Spec && *k == SVC_DIRECTOR)
        .map(|(_, _, body)| body.clone())
        .collect()
}

/// A hostage_entity spawns as CHostage::Spawn leaves it: the step move and the slide box, the
/// monster flag, 100 health, and the hull. With no model key the scientist is the model, and no
/// FL_MONSTERCLIP without the hit-monster-clip spawn flag.
#[test]
fn a_hostage_spawns_with_original_size_model_health_and_flags() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    map(&mut game, &mut eng);

    let v = eng.ent(HOSTAGE).expect("the hostage");
    assert_eq!(v.model, "models/scientist.mdl");
    assert_eq!(v.mins, [-10.0, -10.0, 0.0]);
    assert_eq!(v.maxs, [10.0, 10.0, 62.0]);
    assert_eq!(v.health, 100.0);
    assert_eq!(v.max_health, 100.0);
    assert_eq!(v.takedamage, DAMAGE_YES);
    assert_eq!(v.movetype, MOVETYPE_STEP);
    assert_eq!(v.solid, SOLID_SLIDEBOX);
    assert_ne!(v.flags & FL_MONSTER, 0);
    assert_eq!(v.flags & super::FL_MONSTERCLIP, 0);
}

/// `monster_scientist` is linked to CHostage, which changes its classname to `hostage_entity` after
/// precaching.
#[test]
fn a_monster_scientist_spawns_as_a_hostage_entity() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    eng.precache_model("*29");
    game.game_init(&mut eng);
    entity(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
    entity(
        &mut game,
        &mut eng,
        HOSTAGE,
        &[("classname", "monster_scientist"), ("origin", "0 0 64")],
    );

    let v = eng.ent(HOSTAGE).expect("the hostage");
    assert_eq!(v.classname, "hostage_entity");
    assert_eq!(game.state.kind(HOSTAGE), Some(Kind::Hostage));
}

/// Spawn aims bone controller 0 at the yaw of `v_angle`, not at 0: with a `v_angle` key of yaw 90
/// and a yaw controller of -90 to 90, the byte is 255.
#[test]
fn a_hostage_aims_controller_zero_at_its_v_angle_yaw() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    eng.studio.insert(
        "models/scientist.mdl".to_string(),
        std::sync::Arc::new(crate::player_ents::tests::one_controller_model(
            0, 0x10, -90.0, 90.0,
        )),
    );
    eng.precache_model("*29");
    game.game_init(&mut eng);
    entity(&mut game, &mut eng, 0, &[("classname", "worldspawn")]);
    entity(
        &mut game,
        &mut eng,
        HOSTAGE,
        &[
            ("classname", "hostage_entity"),
            ("origin", "0 0 64"),
            ("v_angle", "0 90 0"),
        ],
    );

    assert_eq!(eng.ent(HOSTAGE).expect("the hostage").controller[0], 255);
}

/// A CT uses a hostage: it follows that CT, the CT gets RR_TOOK_HOSTAGE (150) once and the team's
/// 100, the follow sound plays, and a second use after the one-second gap stops the follow without
/// a second payment. CHostage::Use, with GiveCTTouchBonus and PlayFollowRescueSound.
#[test]
fn a_ct_use_makes_the_hostage_follow_and_pays_once() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    set_account(&mut game, CT, 0);
    let team_before = game.rules.account_ct;

    eng.set_time(10.0);
    use_hostage(&mut game, &mut eng, HOSTAGE, CT);

    let h = &game.state.hostages[&HOSTAGE];
    assert!(h.follow, "the hostage follows");
    assert_eq!(h.target, Some(CT));
    assert_eq!(game.players[&CT].account, 150);
    assert_eq!(bodies(&game, &eng, Msg::Money), vec![money_body(150)]);
    assert_eq!(game.rules.account_ct, team_before + 100);
    let sample = eng
        .sounds
        .iter()
        .find(|s| s.0 == HOSTAGE && s.1 == CHAN_VOICE)
        .map(|s| s.2.clone())
        .expect("a follow sound");
    assert!(sample.starts_with("hostage/hos"), "{sample}");

    // Inside the one-second gap the use changes nothing (m_flNextChange).
    eng.set_time(10.5);
    use_hostage(&mut game, &mut eng, HOSTAGE, CT);
    assert!(game.state.hostages[&HOSTAGE].follow);

    // After the gap, the same CT's second use stops the follow. The payment was made already, so
    // the account and the Money messages do not change.
    eng.set_time(11.5);
    use_hostage(&mut game, &mut eng, HOSTAGE, CT);
    let h = &game.state.hostages[&HOSTAGE];
    assert!(!h.follow);
    assert_eq!(h.target, None);
    assert_eq!(game.players[&CT].account, 150);
    assert_eq!(bodies(&game, &eng, Msg::Money).len(), 1);
    assert_eq!(game.rules.account_ct, team_before + 100);
}

/// A Terrorist's use does nothing but show the CT-only hint once: the hostage does not follow,
/// nobody is paid and no follow sound plays.
#[test]
fn a_terrorist_use_does_nothing_but_the_hint() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    set_account(&mut game, T, 0);

    eng.set_time(10.0);
    use_hostage(&mut game, &mut eng, HOSTAGE, T);

    let h = &game.state.hostages[&HOSTAGE];
    assert!(!h.follow);
    assert_eq!(h.target, None);
    assert_eq!(game.players[&T].account, 0);
    assert!(bodies(&game, &eng, Msg::Money).is_empty());
    assert!(eng.sounds.is_empty());
    assert_ne!(game.players[&T].display_history & DHF_HOSTAGE_CTMOVE, 0);
}

/// A CT shoots a hostage in the chest: the damage is 1.5 times the hit (GetModifiedDamage), so 10
/// takes 15 of the 100 health, and the CT pays 20 per point and is told with the injured centre
/// message. A head shot takes 2.5 times the damage and plays one of the two headshot sounds
/// (PlayPainSound).
#[test]
fn a_ct_shot_hurts_the_hostage_and_costs_the_ct_money() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    set_account(&mut game, CT, 1000);

    eng.set_time(10.0);
    shoot(&mut game, &mut eng, HOSTAGE, CT, HITGROUP_CHEST, 10.0);

    assert_eq!(eng.ent(HOSTAGE).expect("the hostage").health, 85.0);
    assert_eq!(game.players[&CT].account, 700);
    assert_eq!(bodies(&game, &eng, Msg::Money), vec![money_body(700)]);
    assert_eq!(
        bodies(&game, &eng, Msg::TextMsg),
        vec![print_body("#Injured_Hostage")]
    );
    assert!(game.state.hostages[&HOSTAGE].flinch_time > 10.0);

    eng.sounds.clear();
    shoot(&mut game, &mut eng, HOSTAGE, CT, HITGROUP_HEAD, 10.0);
    assert_eq!(eng.ent(HOSTAGE).expect("the hostage").health, 60.0);
    assert_eq!(game.players[&CT].account, 200);
    assert!(
        eng.sounds
            .iter()
            .any(|s| s.2 == "player/headshot1.wav" || s.2 == "player/headshot2.wav"),
        "{:?}",
        eng.sounds
    );
}

/// A CT's kill of a hostage: the killing shot is the whole health (the modified damage is capped at
/// the health), the CT pays 20 * (-25 - 100) = 2500, the killer gets the centre message, the
/// director sees the kill, and the living CTs hear the hostage's index (SendHostageEventMsg). The
/// hostage is removed three seconds later.
#[test]
fn a_ct_kill_costs_2500_and_sends_the_death_messages() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    set_account(&mut game, CT, 4000);

    eng.set_time(10.0);
    shoot(&mut game, &mut eng, HOSTAGE, CT, HITGROUP_CHEST, 100.0);

    let v = eng.ent(HOSTAGE).expect("the hostage");
    assert_eq!(v.health, 0.0);
    assert_eq!(v.deadflag, crate::consts::DEAD_DEAD);
    assert_eq!(v.takedamage, DAMAGE_NO);
    assert_eq!(v.solid, SOLID_NOT);
    assert_eq!(v.movetype, MOVETYPE_TOSS);
    assert_eq!(v.nextthink, 13.0);
    assert_eq!(game.players[&CT].account, 1500);
    assert_eq!(bodies(&game, &eng, Msg::Money), vec![money_body(1500)]);
    assert_eq!(
        bodies(&game, &eng, Msg::TextMsg),
        vec![print_body("#Killed_Hostage")]
    );
    assert_eq!(director_bodies(&eng), vec![director_body(CT, HOSTAGE)]);
    assert_eq!(bodies(&game, &eng, Msg::HostageK), vec![vec![1]]);
    assert_eq!(game.state.hostages[&HOSTAGE].think, hostage::Think::Remove);
}

/// With mp_show_scenarioicon every living player sees how many hostages live (SendHostageIcons),
/// first with the HUD and then after each kill.
#[test]
fn the_scenario_icon_counts_the_living_hostages() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    eng.cvar_set_string(CvarRef::Name("mp_show_scenarioicon"), "1");
    game.client_command(&mut eng, CT, "fullupdate");
    eng.set_time(10.0);
    for hostage in [HOSTAGE, HOSTAGE_2] {
        shoot(&mut game, &mut eng, hostage, CT, HITGROUP_CHEST, 100.0);
    }
    let kind = game.ids.get(Msg::Scenario);
    let icons = eng.sent.iter().filter(|(_, k, _)| *k == kind);
    let icons: Vec<_> = icons.map(|m| (m.0, m.2.clone())).collect();
    let one = b"\x01hostage1\0\0".to_vec();
    assert_eq!(
        icons,
        vec![
            (MsgDest::One(CT), b"\x01hostage2\0\0".to_vec()),
            (MsgDest::One(CT), one.clone()),
            (MsgDest::One(T), one),
            (MsgDest::One(CT), vec![0]),
            (MsgDest::One(T), vec![0]),
        ]
    );
}

/// A Terrorist's kill counts in the player's hostages killed (ApplyHostagePenalty, only for a
/// Terrorist). The Terrorist pays the same 2500.
#[test]
fn a_terrorist_kill_counts_in_hostages_killed() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    set_account(&mut game, T, 4000);

    eng.set_time(10.0);
    shoot(&mut game, &mut eng, HOSTAGE, T, HITGROUP_CHEST, 100.0);

    assert_eq!(game.players[&T].hostages_killed, 1);
    assert_eq!(game.players[&T].account, 1500);
    assert_eq!(
        bodies(&game, &eng, Msg::TextMsg),
        vec![print_body("#Killed_Hostage")]
    );
}

/// The kills that pass mp_hostagepenalty kick the Terrorist with the text of the original. A CT is
/// never kicked.
#[test]
fn a_terrorist_who_kills_too_many_hostages_is_kicked_with_the_reason() {
    for (killer, kicks) in [(T, 1), (CT, 0)] {
        let mut game = Game::default();
        let mut eng = Double::new(40);
        eng.cvar_register("mp_hostagepenalty", "2", 0);
        eng.user_ids.insert(killer, 17);
        started(&mut game, &mut eng);
        eng.server_cmds.clear();

        shoot(&mut game, &mut eng, HOSTAGE, killer, HITGROUP_CHEST, 100.0);
        assert!(eng.server_cmds.is_empty(), "the first kill is free");
        shoot(
            &mut game,
            &mut eng,
            HOSTAGE_2,
            killer,
            HITGROUP_CHEST,
            100.0,
        );

        let kick = "kick #17 \"For killing too many hostages\"\n";
        assert_eq!(eng.server_cmds, vec![kick; kicks]);
        assert!(eng.stuffs.iter().all(|(_, cmd)| cmd != "disconnect\n"));
    }
}

/// mp_hostage_hurtable says whose damage a hostage takes: 0 nobody's, 2 a CT's, 3 a Terrorist's,
/// anything else everybody's, the world's too. A hit that is turned away leaves no blood, no sound,
/// no hit group and no fine.
#[test]
fn mp_hostage_hurtable_says_who_may_hurt_a_hostage() {
    const WORLD: u16 = 0;
    for (hurtable, hurters) in [
        ("0", vec![]),
        ("1", vec![CT, T, WORLD]),
        ("2", vec![CT]),
        ("3", vec![T]),
        ("4", vec![CT, T, WORLD]),
    ] {
        for attacker in [CT, T, WORLD] {
            let mut game = Game::default();
            let mut eng = Double::new(40);
            eng.cvar_register("mp_hostage_hurtable", hurtable, 0);
            eng.cvar_register("violence_hblood", "1", 0);
            started(&mut game, &mut eng);
            let hurts = hurters.contains(&attacker);
            let case = format!("mp_hostage_hurtable {hurtable}, attacker {attacker}");

            let (state, mut actors) = game.split();
            let tr = TraceResult {
                fraction: 0.5,
                hit: HOSTAGE,
                hitgroup: HITGROUP_HEAD,
                ..TraceResult::default()
            };
            let hit = Hit {
                attacker,
                damage: 10.0,
                dir: [1.0, 0.0, 0.0],
                tr: &tr,
                bits: DMG_BULLET,
            };
            trace_attack(state, &mut actors, &mut eng, HOSTAGE, &hit);
            let queued = state.multi_damage.entity == Some(HOSTAGE);
            assert_eq!(queued, hurts, "the shot: {case}");
            let group = state.hostages[&HOSTAGE].last_hit_group;
            assert_eq!(group == HITGROUP_HEAD, hurts, "the hit group: {case}");
            assert_eq!(!eng.sent.is_empty(), hurts, "the blood: {case}");

            eng.sent.clear();
            let account = game.players[&CT].account;
            shoot(&mut game, &mut eng, HOSTAGE, attacker, HITGROUP_HEAD, 10.0);
            let health = eng.ent(HOSTAGE).expect("the hostage").health;
            assert_eq!(health < 100.0, hurts, "the damage: {case}");
            assert_eq!(!eng.sounds.is_empty(), hurts, "the pain sound: {case}");
            let fined = game.players[&CT].account < account;
            assert_eq!(fined, hurts && attacker == CT, "the fine: {case}");
        }
    }
}

/// A following hostage in a func_hostage_rescue is rescued at its next full think (IdleThink;
/// REWARD_TAKEN_HOSTAGE 1000 goes to the CT that leads it, AddAccount). The hostage is flattened,
/// hidden and dead (Remove sets DEAD_DEAD under the game fixes), the director sees the rescue, and
/// then the living CTs hear the index. The round is not over while the other hostage is alive. When
/// both are rescued, the round ends for the CTs with "#All_Hostages_Rescued" and the CT reward
/// (HostageRescueRoundEndCheck:1473).
#[test]
fn rescued_hostages_pay_the_ct_and_the_last_one_ends_the_round() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    set_account(&mut game, CT, 0);
    let team_before = game.rules.account_ct;

    eng.set_time(10.0);
    use_hostage(&mut game, &mut eng, HOSTAGE, CT);
    use_hostage(&mut game, &mut eng, HOSTAGE_2, CT);
    game.touch(&mut eng, ZONE, HOSTAGE);
    game.touch(&mut eng, ZONE, HOSTAGE_2);
    eng.sent.clear();

    // The first full think of each hostage comes 0.1 to 0.2 s after its spawn.
    eng.set_time(12.0);
    game.think(&mut eng, HOSTAGE);

    let v = eng.ent(HOSTAGE).expect("the hostage");
    assert_eq!(v.deadflag, crate::consts::DEAD_DEAD);
    assert_ne!(v.effects & EF_NODRAW, 0);
    assert_eq!(v.solid, SOLID_NOT);
    assert_eq!(v.takedamage, DAMAGE_NO);
    assert_eq!(game.rules.hostages_rescued, 1);
    assert_eq!(game.players[&CT].account, 300 + 1000);
    assert_eq!(bodies(&game, &eng, Msg::HostageK), vec![vec![1]]);
    assert_eq!(director_bodies(&eng), vec![director_body(CT, HOSTAGE)]);
    let director = eng.sent.iter().position(|(_, k, _)| *k == SVC_DIRECTOR);
    let index = eng
        .sent
        .iter()
        .position(|(_, k, _)| *k == game.ids.get(Msg::HostageK));
    assert!(director < index, "the index follows the director's event");
    assert!(
        bodies(&game, &eng, Msg::TextMsg).is_empty(),
        "the round goes on while a hostage is alive"
    );
    assert_eq!(game.rules.ct_wins, 0);

    eng.sent.clear();
    eng.set_time(12.5);
    game.think(&mut eng, HOSTAGE_2);

    assert_eq!(game.rules.hostages_rescued, 2);
    assert_eq!(game.players[&CT].account, 300 + 2000);
    let end = hud::text_msg_body(HUD_PRINTCENTER, "#All_Hostages_Rescued", &[]);
    let all: Vec<Vec<u8>> = eng
        .sent
        .iter()
        .filter(|(d, k, _)| *d == MsgDest::All && *k == game.ids.get(Msg::TextMsg))
        .map(|(_, _, body)| body.clone())
        .collect();
    assert_eq!(all, vec![end]);
    assert_eq!(game.rules.ct_wins, 1, "the CTs win the round");
    assert_eq!(
        game.rules.account_ct,
        team_before + 2 * 100 + 2500,
        "the take accounts and RR_ALL_HOSTAGES_RESCUED"
    );
}

/// A rescue logs Rescued_A_Hostage for the CT who led it, with the team always CT. The Use that
/// makes the hostage follow logs Touched_A_Hostage.
#[test]
fn a_rescue_logs_rescued_a_hostage() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    game.players.get_mut(&CT).expect("the CT").netname = "Ann".to_string();
    eng.user_ids.insert(CT, 2);
    eng.alerts.clear();

    eng.set_time(10.0);
    use_hostage(&mut game, &mut eng, HOSTAGE, CT);
    game.touch(&mut eng, ZONE, HOSTAGE);
    eng.set_time(12.0);
    game.think(&mut eng, HOSTAGE);

    let logged: Vec<&str> = eng
        .alerts
        .iter()
        .filter(|(kind, _)| *kind == gs_hooks::surface::AlertType::Logged)
        .map(|(_, line)| line.as_str())
        .collect();
    assert_eq!(
        logged,
        [
            "\"Ann<2><STEAM_ID_LAN><CT>\" triggered \"Touched_A_Hostage\"\n",
            "\"Ann<2><STEAM_ID_LAN><CT>\" triggered \"Rescued_A_Hostage\"\n",
        ]
    );
}

/// A CT in a func_hostage_rescue gets the rescue StatusIcon, green, and leaving the zone hides it
/// (RescueZoneIcon_Clear). The map has no func_buyzone, so the spawn spot also shows the buy-zone
/// icon (OLD_CheckBuyZone); only the rescue icon is checked here.
#[test]
fn a_ct_in_the_rescue_zone_gets_the_icon_and_leaving_hides_it() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);

    eng.set_time(20.0);
    game.touch(&mut eng, ZONE, CT);
    game.player_pre_think(&mut eng, CT);
    let mut show = vec![hud::STATUSICON_SHOW];
    show.extend_from_slice(b"rescue\0");
    show.extend_from_slice(&[0, 160, 0]);
    assert_eq!(rescue_icons(&game, &eng), vec![show]);

    // No touch this time: the think after the handle-signals interval takes the state down.
    eng.set_time(22.0);
    game.player_pre_think(&mut eng, CT);
    let mut hide = vec![hud::STATUSICON_HIDE];
    hide.extend_from_slice(b"rescue\0");
    let icons = rescue_icons(&game, &eng);
    assert_eq!(icons.len(), 2);
    assert_eq!(icons[1], hide);
}

/// A CT that touches a hostage pushes it 50 units a second away from it. The original
/// keeps the push in x87 registers and rounds only the new velocity: from (1.5, -2.25) with the CT
/// 7 and 5.2 units away the push gives (41.637192, 27.5662); rounding the direction to f32 first
/// would give 27.566198 in y.
#[test]
fn a_touching_ct_pushes_the_hostage_with_one_rounding() {
    let mut game = Game::default();
    let mut eng = Double::new(40);
    started(&mut game, &mut eng);
    eng.set_origin(CT, [0.0; 3]);
    eng.set_origin(HOSTAGE, [7.0, 5.2, 0.0]);
    eng.ent_mut(HOSTAGE).expect("the hostage").velocity = [1.5, -2.25, 0.0];

    game.touch(&mut eng, HOSTAGE, CT);

    let v = eng.ent(HOSTAGE).expect("the hostage").velocity;
    assert_eq!(v, [41.637_19, 27.566_2, 0.0]);

    // The difference of the origins stays unrounded too: an f32 one gives -20.074404.
    eng.set_origin(CT, [-4.499_999_5, 11.121, 0.0]);
    eng.set_origin(HOSTAGE, [-18.456, 5.796, 0.0]);
    eng.ent_mut(HOSTAGE).expect("the hostage").velocity = [1.5, -2.25, 0.0];

    game.touch(&mut eng, HOSTAGE, CT);

    let v = eng.ent(HOSTAGE).expect("the hostage").velocity;
    assert_eq!(v, [-45.214_993, -20.074_402, 0.0]);
}

/// EndRoundMessage sends the win event to hostages immediately, before the next bot frame.
#[test]
fn round_end_notifies_improved_hostages_without_waiting_for_a_bot_frame() {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    eng.cvar_register("hostage_ai_enable", "1", 0);
    started(&mut game, &mut eng);
    game.state.hostages.get_mut(&HOSTAGE).unwrap().improv = Some(Box::default());
    game.rules.news.push(crate::multiplay::RoundNews::Won(
        crate::player::Team::Terrorist,
    ));
    game.rules.fire_round_end = true;

    game.fire_round_end(&mut eng);

    let improv = game.state.hostages[&HOSTAGE].improv.as_ref().unwrap();
    assert!(
        improv.scared_timer.has_started(),
        "the T win frightened it now"
    );
    assert!(game.rules.news.is_empty(), "the event was delivered once");
}

/// A flashbang's audible event only frightens a nearby hostage. The impact is beyond the visible
/// flash range here, so it adds no LookOut chatter draw.
#[test]
fn flashbang_near_its_thrower_frightens_once_without_a_lookout_draw() {
    let (mut game, mut eng) = (Game::default(), Double::new(64));
    eng.cvar_register("hostage_ai_enable", "1", 0);
    started(&mut game, &mut eng);
    game.state.hostages.get_mut(&HOSTAGE).unwrap().improv = Some(Box::default());
    eng.set_origin(HOSTAGE, [0.0; 3]);
    eng.set_origin(CT, [399.0, 0.0, 0.0]);
    let before = eng.draws;
    let mut actors = Actors {
        players: &mut game.players,
        rules: &mut game.rules,
        ids: &game.ids,
        hooks: crate::combat_of(&mut game.combat_hooks),
    };

    super::flashbang_exploded(
        &mut game.state,
        &mut actors,
        &mut eng,
        Some(CT),
        [2000.0, 0.0, 0.0],
    );

    let improv = game.state.hostages[&HOSTAGE].improv.as_ref().unwrap();
    assert!(improv.scared_timer.has_started());
    assert_eq!(eng.draws - before, 1, "only Frighten draws");
}
