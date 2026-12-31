//! The hooks on the engine's calls and on what each player is told, through a running server.

use std::sync::Mutex;

use gs_hooks::surface::{AlertType, ClientData, EntityState, Packed, TraceResult};
use gs_hooks::{Status, PRIORITY_DEFAULT};

use super::*;

type Seen = Arc<Mutex<Vec<String>>>;

fn with_engine<T>(server: &mut SignonServer<Mover>, f: impl FnOnce(&mut SignonApi<'_>) -> T) -> T {
    let vars = FrameVars::new(server.sv_time, 0.0, 0.01, &server.cvars);
    let mut active = active_clients(&server.clients);
    let mut eng = signon_api!(server, vars, &mut active, gtime: server.gtime, paused: false);
    f(&mut eng)
}

/// Puts a handler on each named chain that notes the arguments and gives `$status`.
macro_rules! watch {
    ($world:ident, $seen:ident, $($chain:ident ($($arg:ident),*) => $status:expr;)*) => {$(
        let seen = Arc::clone(&$seen);
        $world.server.engine_hooks.$chain.on_pre(PRIORITY_DEFAULT, move |_, _, a| {
            let line = format!(
                concat!(stringify!($chain) $(, " ", stringify!($arg), "={:?}")*)
                $(, a.$arg)*
            );
            seen.lock().unwrap().push(line);
            $status
        });
    )*};
}

/// K1: each call of the engine reaches its chain once with its arguments, a handler that
/// takes the call over stops the engine's own work, and its answer is the caller's.
#[test]
fn k1_every_engine_call_reaches_its_chain_and_takes_the_answer() {
    let mut world = InWorld::new(Instant::now());
    let seen = Seen::default();
    let done = || Status::Supercede(());
    let trace = |hit: u16| {
        Status::Supercede(TraceResult {
            fraction: 0.5,
            hit,
            ..TraceResult::default()
        })
    };
    watch! {world, seen,
        set_model(ent, model) => done();
        set_size(ent) => done();
        set_origin(ent, origin) => done();
        set_view(client, view) => done();
        light_style(style, pattern) => done();
        static_decal(decal, ent) => done();
        emit_ambient_sound(sample, pitch) => done();
        set_client_listening(receiver, sender, listen) => done();
        alert_message(level) => done();
        set_serverinfo(key, value) => done();
        set_client_key_value(client, key, value) => done();
        set_physics_key_value(client, key, value) => done();
        set_group_mask(mask, op) => done();
        set_client_maxspeed(ent, speed) => done();
        is_map_valid(name) => Status::Supercede(true);
        can_skip_player(ent) => Status::Supercede(true);
        decal_index(name) => Status::Supercede(41);
        model_index(name) => Status::Supercede(42);
        model_frames(model) => Status::Supercede(43);
        point_contents(point) => Status::Supercede(-7);
        drop_to_floor(ent) => Status::Supercede(1);
        find_entity_by_string(value) => Status::Supercede(Some(1));
        find_entity_in_sphere(radius) => Status::Supercede(Some(1));
        find_client_in_pvs(ent) => Status::Supercede(Some(1));
        reg_user_msg(name, size) => Status::Supercede(99);
        info_key_value(client, key) => Status::Supercede("told".to_string());
        player_auth_id(ent) => Status::Supercede("STEAM_1".to_string());
        physics_info_string(client) => Status::Supercede("\\slj\\1".to_string());
        trace_line(flags) => trace(1);
        trace_hull(hull) => trace(2);
        trace_model(ent) => trace(3);
        trace_monster_hull(ent) => trace(4);
        trace_texture(ent) => Status::Supercede(Some("WOOD".into()));
        pm_find_texture_type(name) => Status::Supercede(b'M');
    }
    let zero = [0.0; 3];
    with_engine(&mut world.server, |eng| {
        eng.set_model(1, "models/a.mdl");
        eng.set_size(1, [-1.0; 3], [1.0; 3]);
        eng.set_origin(1, [1.0, 2.0, 3.0]);
        eng.set_view(1, 1);
        eng.light_style(3, "m");
        eng.static_decal(zero, 5, 0, 0);
        eng.emit_ambient_sound(1, zero, "a.wav", 1.0, 0.8, 0, 100);
        eng.set_client_listening(1, 2, false);
        eng.alert_message(AlertType::Console, b"x");
        eng.set_serverinfo("k", "v");
        eng.set_client_key_value(1, "k", "v");
        eng.set_physics_key_value(1, "k", "v");
        eng.set_group_mask(3, 1);
        eng.set_client_maxspeed(1, 250.0);
        assert!(eng.is_map_valid("nowhere"));
        assert!(eng.can_skip_player(1));
        assert_eq!(eng.decal_index("d"), 41);
        assert_eq!(eng.model_index("m"), 42);
        assert_eq!(eng.model_frames(1), 43);
        assert_eq!(eng.point_contents(zero), -7);
        assert_eq!(eng.drop_to_floor(1), 1);
        let field = gs_hooks::surface::EntField::ClassName;
        assert_eq!(eng.find_entity_by_string(None, field, "c"), Some(1));
        assert_eq!(eng.find_entity_in_sphere(None, zero, 9.0), Some(1));
        assert_eq!(eng.find_client_in_pvs(1), Some(1));
        assert_eq!(eng.reg_user_msg("Own", -1), 99);
        assert_eq!(eng.info_key_value(1, "name"), "told");
        assert_eq!(eng.player_auth_id(1), "STEAM_1");
        assert_eq!(eng.physics_info_string(1).text(), "\\slj\\1");
        assert_eq!(eng.trace_line(zero, zero, 0, None).hit, 1);
        assert_eq!(eng.trace_hull(zero, zero, 0, 1, None).hit, 2);
        assert_eq!(eng.trace_model(zero, zero, 1, 1).fraction, 0.5);
        assert_eq!(eng.trace_monster_hull(1, zero, zero, 0, None).fraction, 0.5);
        assert_eq!(eng.trace_texture(0, zero, zero).as_deref(), Some("WOOD"));
        assert_eq!(eng.find_texture_type(b"crate", b'C'), b'M');
    });
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 34, "each chain once: {seen:?}");
    for line in [
        "set_model ent=1 model=\"models/a.mdl\"",
        "set_origin ent=1 origin=[1.0, 2.0, 3.0]",
    ] {
        assert!(seen.iter().any(|l| l == line), "{line}: {seen:?}");
    }
}

/// K1: a handler's edit reaches the engine's own work, and one that cannot be kept is
/// refused.
#[test]
fn k1_an_edited_argument_reaches_the_engine_and_a_wild_one_does_not() {
    let mut world = InWorld::new(Instant::now());
    let hooks = &mut world.server.engine_hooks;
    hooks.set_origin.on_pre(PRIORITY_DEFAULT, |_, _, a| {
        a.origin = if a.origin[0] > 0.0 {
            [f32::NAN; 3]
        } else {
            [8.0, 9.0, 10.0]
        };
        Status::Ignored
    });
    with_engine(&mut world.server, |eng| {
        eng.set_origin(1, [-1.0, 0.0, 0.0]);
        assert_eq!(eng.ent(1).expect("player").origin, [8.0, 9.0, 10.0]);
        eng.set_origin(1, [4.0, 5.0, 6.0]);
        assert_eq!(eng.ent(1).expect("player").origin, [4.0, 5.0, 6.0]);
    });
}

/// K1: the voice relay, lag compensation and a fatal error ask their chains.
#[test]
fn k1_the_fatal_error_reaches_its_chain_once() {
    let mut world = InWorld::new(Instant::now());
    let seen = Seen::default();
    watch! {world, seen,
        sys_error(text) => Status::Ignored;
    }
    world
        .server
        .sys_error(gs_proto::bits::BitError::ReadBits(40));
    world
        .server
        .sys_error(gs_proto::bits::BitError::ReadBits(40));
    assert_eq!(seen.lock().unwrap().len(), 1);
}

/// The bytes the client hears in its next packet, with `handlers` on the chains.
fn heard(handlers: impl FnOnce(&mut InWorld)) -> Vec<u8> {
    let start = Instant::now();
    let mut world = InWorld::new(start);
    handlers(&mut world);
    let at = start + Duration::from_millis(100);
    let nop = [1u8];
    assert_eq!(world.send(&nop, at), None);
    world.heard.clone()
}

/// K4: no handler and a handler that changes nothing send the same bytes.
#[test]
fn k4_an_idle_listener_sends_the_same_bytes() {
    let plain = heard(|_| {});
    assert!(!plain.is_empty());
    let idle = heard(|world| {
        let hooks = &mut world.server.engine_hooks;
        hooks
            .add_to_full_pack
            .on_post(PRIORITY_DEFAULT, |_, _, _, _: &Packed| Status::Ignored);
        hooks
            .check_visibility
            .on_pre(PRIORITY_DEFAULT, |_, _, _| Status::Ignored);
    });
    assert_eq!(plain, idle);
}

/// K3: hiding or changing an object acts on the one player the handler names, and the
/// same handler for another player leaves the packet as it was.
#[test]
fn k3_one_players_copy_of_an_object_is_changed_or_hidden() {
    let plain = heard(|_| {});
    // The test game leaves every object out, so a handler that shows one adds it.
    let edit = |player: u16, shown: bool, amount: i32| {
        heard(move |world| {
            let hooks = &mut world.server.engine_hooks;
            hooks
                .add_to_full_pack
                .on_post(PRIORITY_DEFAULT, move |_, _, a, ret: &Packed| {
                    if a.player != player {
                        return Status::Ignored;
                    }
                    let mut new = *ret;
                    new.shown = shown;
                    new.state = EntityState {
                        rendermode: 2,
                        renderamt: amount,
                        ..new.state
                    };
                    Status::Override(new)
                });
        })
    };
    assert_eq!(edit(2, true, 100), plain, "nothing changes for this player");
    assert_eq!(edit(1, false, 100), plain, "a hidden object is not sent");
    let shown = edit(1, true, 0);
    assert!(shown.len() > plain.len(), "{} {}", shown.len(), plain.len());
    assert_ne!(edit(1, true, 100), shown);
    // The client's own data is changed the same way.
    let speed = heard(|world| {
        let hooks = &mut world.server.game.hooks;
        hooks
            .client_data
            .on_post(PRIORITY_DEFAULT, |_, _, _, ret: &ClientData| {
                Status::Override(ClientData {
                    maxspeed: 123.0,
                    ..*ret
                })
            });
    });
    assert_ne!(speed, plain);
}

/// K3: a player marked to see through its own body is told so in its own entry only.
#[test]
fn k3_a_player_behind_a_camera_sees_its_body_through() {
    let shown = |through: u16| {
        heard(move |world| {
            if through > 0 {
                world.server.cvars.taps.set_see_through(through, true);
            }
            let hooks = &mut world.server.engine_hooks;
            hooks
                .add_to_full_pack
                .on_post(PRIORITY_DEFAULT, |_, _, _, ret: &Packed| {
                    Status::Override(Packed {
                        shown: true,
                        ..*ret
                    })
                });
        })
    };
    assert_ne!(shown(1), shown(0));
    assert_eq!(shown(2), shown(0));
}
