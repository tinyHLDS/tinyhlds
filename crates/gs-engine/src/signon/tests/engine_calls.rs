//! The plugin engine calls, through a running server.

use gs_hooks::actions::{Action, Reply};
use gs_hooks::msg::{MsgReader, MsgWriter, USERCMD_EXTENT};
use gs_hooks::surface::{EngineApi, ServerBlock};

use super::*;
use crate::cvars::Cvar;

/// Runs `f` on the engine as a plugin sees it, between two frames of `server`.
fn with_engine<T>(server: &mut SignonServer<Mover>, f: impl FnOnce(&mut SignonApi<'_>) -> T) -> T {
    let vars = FrameVars::new(server.sv_time, 0.0, 0.01, &server.cvars);
    let mut active = active_clients(&server.clients);
    let mut eng = signon_api!(server, vars, &mut active, gtime: server.gtime, paused: false);
    f(&mut eng)
}

#[test]
fn a_plugin_reads_and_writes_usercmds_by_the_server_table() {
    let (_lobby, mut server, _client, _from) = mover_client(Instant::now());
    let mut w = MsgWriter::new(256, false).expect("size");
    let from = [0; USERCMD_EXTENT];
    let mut to = from;
    to[2] = 30;
    to[30] = 1;
    with_engine(&mut server, |eng| {
        let table = eng.usercmd_delta().expect("usercmd_t");
        w.usercmd(table, &to, &from).expect("written");
        let mut r = MsgReader::new(w.bytes().to_vec()).expect("length");
        let got = r.usercmd(table, &from).expect("read");
        assert_eq!((got[2], got[30], r.bad_read()), (30, 1, false));
    });
}

#[test]
fn a_plugin_gets_the_bytes_of_the_connect_sequence() {
    let (_lobby, mut server, _client, _from) = mover_client(Instant::now());
    with_engine(&mut server, |eng| {
        let tables = eng
            .server_block(ServerBlock::DeltaDescriptions)
            .expect("tables");
        // svc_deltadescription and the name of the table that was read last.
        assert_eq!(tables[0], 14);
        assert!(tables.len() > 500);
        let movevars = eng.server_block(ServerBlock::Movevars).expect("movevars");
        // svc_newmovevars, then sv_gravity as a float.
        assert_eq!(movevars[0], 44);
        assert_eq!(movevars[1..5], 800.0f32.to_le_bytes());
        let id = eng.reg_user_msg("PlugMsg", 4);
        let reg = eng
            .server_block(ServerBlock::UserReg)
            .expect("user messages");
        assert_eq!(reg.len(), 19);
        assert_eq!(reg[..3], [39, id, 4]);
        assert_eq!(&reg[3..11], b"PlugMsg\0");
    });
}

/// One call by the values that C and Lua pass.
fn call(server: &mut SignonServer<Mover>, name: &str, args: &[&dyn Arg]) -> Result<Reply, String> {
    let values = args.iter().map(|a| a.value()).collect();
    let action = Action::from_values(name, values).expect(name);
    with_engine(server, |eng| eng.engine_call(&action))
}

trait Arg {
    fn value(&self) -> gs_hooks::actions::Value;
}
impl Arg for i32 {
    fn value(&self) -> gs_hooks::actions::Value {
        gs_hooks::actions::Value::Int(*self)
    }
}
impl Arg for f32 {
    fn value(&self) -> gs_hooks::actions::Value {
        gs_hooks::actions::Value::Num(*self)
    }
}
impl Arg for &str {
    fn value(&self) -> gs_hooks::actions::Value {
        gs_hooks::actions::Value::Text((*self).to_owned())
    }
}
impl Arg for [f32; 3] {
    fn value(&self) -> gs_hooks::actions::Value {
        gs_hooks::actions::Value::Vec3(*self)
    }
}

fn int(n: i32) -> Result<Reply, String> {
    Ok(Reply::Int(n))
}

fn text(t: &str) -> Result<Reply, String> {
    Ok(Reply::Text(t.to_owned()))
}

#[test]
fn a_plugin_asks_the_server_about_itself() {
    let (_lobby, mut server, _client, _from) = mover_client(Instant::now());
    server.challenges = crate::connectionless::Challenges::new();
    let challenge = server.challenges.get(Ipv4Addr::new(10, 0, 0, 7));
    server.share_with_plugins(5.5, 0.25);
    let s = &mut server;
    with_engine(s, |eng| {
        assert_eq!((eng.real_time(), eng.host_frame_time()), (5.5, 0.25));
    });
    assert_eq!(call(s, "secure", &[]), int(0));
    let build = crate::buildnum::build_number() as i32;
    assert_eq!(call(s, "build_number", &[]), int(build));
    assert_eq!(call(s, "client_fallback", &[]), text(""));
    for (address, sent, ok) in [
        ("10.0.0.7:27005", challenge, 1),
        ("10.0.0.7", challenge ^ 1, 0),
        ("10.0.0.8", challenge, 0),
    ] {
        assert_eq!(call(s, "check_challenge", &[&address, &sent]), int(ok));
    }
    // With no ban, sv_filterban decides.
    assert_eq!(call(s, "filter_user", &[&"STEAM_0:1:2"]), int(0));
    s.cvars.set_string(CvarRef::Name("sv_filterban"), "0");
    assert_eq!(call(s, "filter_user", &[&"STEAM_0:1:2"]), int(1));
    let strip = call(s, "strip_unprintable", &[&"  a b  "]);
    assert_eq!(strip, text("a b"));
    for (buffer, size) in [("serverinfo", 256), ("localinfo", 4096), ("userinfo", 256)] {
        assert_eq!(call(s, "info_buffer_size", &[&buffer]), int(size));
    }
    s.msgs.plugin.set_commands(&["changelevel", "Kick", "say"]);
    for (after, next) in [
        ("", "changelevel"),
        ("kick", "say"),
        ("say", ""),
        ("no", ""),
    ] {
        assert_eq!(call(s, "next_command", &[&after]), text(next));
    }
    let first = s.cvars.sorted().next().map(Cvar::name).map(str::to_owned);
    let first = first.expect("a cvar");
    assert_eq!(call(s, "next_cvar", &[&""]), text(&first));
    assert_eq!(call(s, "command_matches", &[&"KI"]), text("Kick"));
    assert_eq!(call(s, "command_matches", &[&""]), text(""));
}

#[test]
fn the_info_buffer_of_the_world_is_the_serverinfo() {
    let (_lobby, mut server, _client, _from) = mover_client(Instant::now());
    with_engine(&mut server, |eng| {
        eng.set_serverinfo("k", "v");
        assert_eq!(eng.info_key_value(0, "k"), "v");
        assert_eq!(eng.info_key_value(100, "k"), "");
    });
}

/// SV_ClearClient, on every slot when the server ends.
#[test]
fn a_slot_keeps_nothing_after_the_server_ends() {
    let (_lobby, mut server, _client, _from) = mover_client(Instant::now());
    with_engine(&mut server, |eng| {
        assert_ne!(eng.info_key_value(1, "name"), "")
    });
    assert!(server.shutdown_server(&mut Vec::new()).is_none());
    with_engine(&mut server, |eng| {
        assert_eq!(eng.info_key_value(1, "name"), "")
    });
}

#[test]
fn userinfo_and_new_messages_of_a_frame_go_out_slot_by_slot() {
    let now = Instant::now();
    let (_lobby, mut server, _client, _from) = mover_client(now);
    let second = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 40022);
    server.connect(second, &connect_with(b"\\name\\other"), now);
    server.send_pending_userinfo(100.0);
    server.msgs.clear_one(0);
    server.msgs.clear_one(1);
    let kind = with_engine(&mut server, |eng| eng.reg_user_msg("Later", 1));
    server.infos[1].sendinfo = true;
    server.infos[1].sendinfo_time = 0.0;
    server.send_pending_userinfo(200.0);
    server.msgs.link_new_users(&mut server.info.data.user_msgs);
    let starts_with_reg = |bytes: &[u8]| bytes.starts_with(&[39, kind]);
    assert!(starts_with_reg(server.msgs.one(0)));
    assert!(!starts_with_reg(server.msgs.one(1)));
    assert!(server.msgs.one(1).windows(2).any(|w| w == [39, kind]));
}

#[test]
fn a_plugin_changes_the_info_strings() {
    let (_lobby, mut server, _client, _from) = mover_client(Instant::now());
    let s = &mut server;
    for buffer in ["serverinfo", "localinfo", "userinfo"] {
        let set = call(s, "set_info_value", &[&buffer, &1, &"*k", &"v"]);
        assert_eq!(set, int(1), "{buffer}");
        let bad = call(s, "set_info_value", &[&buffer, &1, &"k", &"a\"b"]);
        assert_eq!(bad, int(0), "{buffer}");
    }
    for info in [
        &s.cvars.serverinfo,
        &s.cvars.localinfo,
        &s.infos[0].ident.userinfo,
    ] {
        assert_eq!(info_value_for_key(info, b"*k"), b"v");
    }
    assert!(call(s, "set_info_value", &[&"userinfo", &2, &"k", &"v"]).is_err());
}

#[test]
fn a_plugin_drops_pauses_and_adds_resources_at_the_queue_point() {
    let (_lobby, mut server, _client, _from) = mover_client(Instant::now());
    let s = &mut server;
    s.infos[0].sendinfo = false;
    s.infos[0].sendinfo_time = 9.0;
    assert_eq!(call(s, "update_user_info", &[&1]), Ok(Reply::None));
    assert_eq!((s.infos[0].sendinfo, s.infos[0].sendinfo_time), (true, 0.0));
    assert!(call(s, "update_user_info", &[&2]).is_err());
    assert!(call(s, "drop_client", &[&2, &"no"]).is_err());

    s.cvars.set_string(CvarRef::Name("sv_gravity"), "123");
    let resources = s.info.data.resources.len();
    call(s, "set_movevars", &[]).expect("movevars");
    call(s, "set_pause", &[&1]).expect("pause");
    call(s, "add_resource", &[&2, &"models/x.mdl", &10, &1, &7]).expect("resource");
    assert!(!s.paused);
    let mut out = Vec::new();
    assert!(s.run_plugin_requests(&mut out).is_none());
    assert_eq!(s.info.data.movevars, Movevars::from_cvars(&s.cvars));
    assert!(s.paused);
    assert!(s.msgs.one(0).ends_with(&[24, 1]));
    let added = s.info.data.resources.last().expect("added");
    assert_eq!(s.info.data.resources.len(), resources + 1);
    assert_eq!(
        (added.name.as_str(), added.size, added.flags, added.index),
        ("models/x.mdl", 10, 1, 7)
    );

    call(s, "drop_client", &[&1, &"Go away"]).expect("drop");
    assert!(s.clients[0].is_some());
    assert!(s.run_plugin_requests(&mut out).is_none());
    assert!(s.clients[0].is_none());
    assert!(!out.is_empty(), "the goodbye is sent");
}

#[test]
fn a_plugin_makes_sounds_and_events() {
    let (_lobby, mut server, _client, _from) = mover_client(Instant::now());
    crate::precache::precache_sound(&mut server.precache.sounds, true, "a.wav").expect("sound");
    server.info.data.consistency_files = vec!["sound/a.wav".to_owned()].into();
    server.clients[0].as_mut().expect("client").spawned = true;
    server.share_with_plugins(0.0, 0.0);
    let s = &mut server;
    let index = i32::from(precached(&s.precache.sounds)("a.wav"));
    assert_eq!(call(s, "sound_index", &[&"a.wav"]), int(index));
    assert_eq!(call(s, "sound_index", &[&"b.wav"]), int(0));
    assert_eq!(call(s, "consistency_file", &[&"SOUND/A.WAV"]), int(1));
    assert_eq!(call(s, "consistency_file", &[&"sound/b.wav"]), int(0));

    let want = |volume, origin| {
        let sound = crate::sound::Sound {
            ent: 0,
            channel: 1,
            sample: "a.wav",
            volume,
            attenuation: 1.0,
            flags: 0,
            pitch: 100,
            origin,
        };
        crate::sound::build_sound_msg(&sound, |_| index as u16).expect("bytes")
    };
    let at = [1.0, 2.0, 3.0];
    // To all who can hear it: unreliable with the PAS test, reliable without.
    let args: [&dyn Arg; 10] = [&0, &0, &1, &"a.wav", &1.0, &1.0, &0, &100, &0, &at];
    assert_eq!(call(s, "emit_sound2", &args), int(1));
    assert_eq!(s.msgs.unreliable(0), Some(&want(255, at)[..]));
    s.msgs.clear_unreliable(0);
    let args: [&dyn Arg; 10] = [&0, &1, &1, &"a.wav", &0.5, &1.0, &0, &100, &1, &at];
    assert_eq!(call(s, "emit_sound2", &args), int(1));
    assert!(s.msgs.one(0).ends_with(&want(127, at)));
    let args: [&dyn Arg; 10] = [&0, &0, &1, &"b.wav", &1.0, &1.0, &0, &100, &0, &at];
    assert_eq!(call(s, "emit_sound2", &args), int(0));

    let args: [&dyn Arg; 8] = [&0, &0, &1, &"a.wav", &255, &1.0, &0, &100];
    call(s, "start_sound", &args).expect("sound");
    assert_eq!(s.msgs.unreliable(0), Some(&want(255, [0.0; 3])[..]));

    let before = s.msgs.one(0).len();
    let v = [0.0f32; 3];
    let args: [&dyn Arg; 12] = [&1, &0, &1, &0.0, &v, &v, &0.0, &0.0, &5, &0, &0, &0];
    call(s, "play_reliable_event", &args).expect("event");
    // svc_event_reliable
    assert_eq!(s.msgs.one(0).get(before), Some(&21));
}

/// What a listener heard: depth, name, old and new value.
type Heard = Arc<std::sync::Mutex<Vec<(u8, String, String, String)>>>;

/// A host that listens to `sv_gravity` and, with `again`, changes it in its own listener.
struct Listener {
    watch: Arc<gs_hooks::actions::CvarWatch>,
    heard: Heard,
    again: bool,
}

impl FrameHost<Mover> for Listener {
    fn pump(&mut self, _eng: &mut dyn EngineApi) {}
    fn end_frame(&mut self) {}
    fn meta(&mut self, _args: &[String], _hooks: &mut GameHooks<Mover>) -> String {
        String::new()
    }
    fn settle_combat(&mut self, _combat: &mut gs_hooks::CombatHooks) {}
    fn map_start(&mut self, _eng: &mut dyn EngineApi) {}
    fn map_end(&mut self, _eng: &mut dyn EngineApi) {}
    fn cvar_watch(&self) -> Option<Arc<gs_hooks::actions::CvarWatch>> {
        Some(Arc::clone(&self.watch))
    }
    fn cvars_changed(
        &mut self,
        eng: &mut dyn EngineApi,
        changes: &[gs_hooks::actions::CvarChange],
        depth: u8,
    ) -> bool {
        if depth >= 4 {
            return false;
        }
        for c in changes {
            let change = (depth, c.name.clone(), c.old.clone(), c.new.clone());
            self.heard.lock().expect("lock").push(change);
            if self.again {
                let next = format!("{}0", c.new);
                eng.cvar_set_string(CvarRef::Name("sv_gravity"), &next);
            }
        }
        true
    }
}

#[test]
fn a_listener_gets_the_changes_of_its_cvar_at_the_queue_point() {
    for again in [false, true] {
        let now = Instant::now();
        let (_lobby, server, _client, _from) = mover_client(now);
        let watch = Arc::<gs_hooks::actions::CvarWatch>::default();
        watch.set(vec!["sv_gravity".to_string()]);
        let heard = Heard::default();
        let mut server = server.with_plugins(Box::new(Listener {
            watch,
            heard: Arc::clone(&heard),
            again,
        }));
        let name = CvarRef::Name("sv_gravity");
        server.cvars.set_string(name, "1");
        // The same value again is no change, and no other cvar is listened to.
        server.cvars.set_string(name, "1");
        server.cvars.set_string(CvarRef::Name("sv_maxspeed"), "200");
        assert!(heard.lock().expect("lock").is_empty());
        server.tick(now + Duration::from_millis(20), &mut Vec::new());
        server.tick(now + Duration::from_millis(40), &mut Vec::new());
        let got = heard.lock().expect("lock").clone();
        let change = |depth, old: &str, new: &str| {
            (
                depth,
                "sv_gravity".to_string(),
                old.to_string(),
                new.to_string(),
            )
        };
        if again {
            // Four deep, and the change of the last one is dropped.
            assert_eq!(got.len(), 4, "{got:?}");
            assert_eq!(got[3], change(3, "100", "1000"));
        } else {
            assert_eq!(got, [change(0, "800", "1")]);
        }
    }
}

#[test]
fn a_native_plugin_sends_packets_to_an_address() {
    let (_lobby, mut server, _client, _from) = mover_client(Instant::now());
    server.challenges = crate::connectionless::Challenges::new();
    server.share_with_plugins(1.0, 0.01);
    let challenge = server.challenges.get(Ipv4Addr::new(10, 0, 0, 7));
    let to = SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 7), 27005);
    with_engine(&mut server, |eng| {
        assert_eq!(eng.get_challenge(*to.ip()), Some(challenge));
        eng.send_packet(to, b"ping").expect("sent");
        eng.reject_connection(to, "Go away\n\0hidden")
            .expect("sent");
        eng.send_packet(to, &[0; 4037]).expect("the largest");
        assert!(eng.send_packet(to, &[0; 4038]).is_err());
        assert!(eng.send_packet(to, b"").is_err());
    });
    let mut out = Vec::new();
    assert!(server.run_plugin_requests(&mut out).is_none());
    let sent: Vec<_> = out.iter().map(|o| (o.to, o.data.len())).collect();
    assert_eq!(sent, [(to, 4), (to, 14), (to, 4037)]);
    assert_eq!(out[0].data, b"ping");
    assert_eq!(out[1].data, b"\xff\xff\xff\xff9Go away\n\0");
}

#[test]
fn a_plugin_cannot_overfill_the_resource_list() {
    // Long names fill the message first, short names the 12-bit count.
    for name in [format!("models/{}.mdl", "x".repeat(40)), "a".to_string()] {
        let (_lobby, mut server, _client, _from) = mover_client(Instant::now());
        let s = &mut server;
        let mut refused = None;
        for round in 0..100 {
            let refusal = (0..100).find_map(|i| {
                call(
                    s,
                    "add_resource",
                    &[&2, &name.as_str(), &10, &1, &(i % 500)],
                )
                .err()
            });
            assert!(s.run_plugin_requests(&mut Vec::new()).is_none());
            assert!(sendres_burst(&s.info, true).is_ok(), "round {round}");
            refused = refusal;
            if refused.is_some() {
                break;
            }
        }
        let why = refused.expect("a refusal");
        assert!(why.starts_with("add_resource:"), "{why}");
        let full = s.info.data.resources.len();
        assert!(full > 1000 && full < 4096, "{full}");
    }
}

#[test]
fn a_plugin_cannot_queue_engine_calls_without_end() {
    let (_lobby, mut server, _client, _from) = mover_client(Instant::now());
    let s = &mut server;
    for _ in 0..4096 {
        call(s, "set_pause", &[&0]).expect("queued");
    }
    assert!(call(s, "set_pause", &[&0]).is_err());
    with_engine(s, |eng| {
        let to = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 1);
        assert!(eng.send_packet(to, b"x").is_err());
    });
    assert!(s.run_plugin_requests(&mut Vec::new()).is_none());
    call(s, "set_pause", &[&0]).expect("room again");
}

#[test]
fn a_new_userinfo_value_is_told_to_the_clients() {
    let (_lobby, mut server, _client, _from) = mover_client(Instant::now());
    let s = &mut server;
    let set = |s: &mut SignonServer<Mover>| {
        s.infos[0].sendinfo = false;
        call(s, "set_info_value", &[&"userinfo", &1, &"model", &"gign"]).expect("set");
        s.infos[0].sendinfo
    };
    assert!(set(s));
    assert!(!set(s), "nothing changed");
}

#[test]
fn a_command_that_replaces_another_is_listed() {
    let (_lobby, mut server, _client, _from) = mover_client(Instant::now());
    let (_tx, rx) = std::sync::mpsc::channel();
    server.console = Some(console_run(rx));
    let commands = |server: &mut SignonServer<Mover>| {
        server.share_with_plugins(1.0, 0.01);
        call(server, "command_matches", &[&"plug_"]).expect("matches")
    };
    let add = |server: &mut SignonServer<Mover>, name: &str| {
        let run = server.console.as_mut().expect("console");
        run.console.add_game_command(&server.cvars, name);
        run.console.remove_command("plug_a");
    };
    server
        .console
        .as_mut()
        .expect("console")
        .console
        .add_game_command(&server.cvars, "plug_a");
    assert_eq!(commands(&mut server), Reply::Text("plug_a".into()));
    add(&mut server, "plug_b");
    assert_eq!(commands(&mut server), Reply::Text("plug_b".into()));
}

#[test]
fn the_event_playback_chain_sees_edits_and_blocks() {
    // A world with a client in it and the event table of a map.
    let mut world = InWorld::new(Instant::now());
    let s = &mut world.server;
    crate::precache::precache_event(&mut s.precache.events, true, "events/a.sc").expect("event");
    s.share_with_plugins(0.0, 0.0);
    s.refresh_event_clients();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    s.engine_hooks
        .event_playback
        .on_pre(gs_hooks::PRIORITY_DEFAULT, move |_, _, a| {
            let mut log = log.lock().expect("the log");
            log.push((a.flags, a.invoker, a.index, a.iparam1));
            match log.len() {
                2 => gs_hooks::Status::Supercede(()),
                _ => gs_hooks::Status::Ignored,
            }
        });
    let v = [0.0f32; 3];
    // FEV_RELIABLE and FEV_GLOBAL: a playback that runs reaches the client's reliable stream.
    let args: [&dyn Arg; 12] = [&6, &0, &1, &0.0, &v, &v, &0.0, &0.0, &5, &0, &0, &0];
    let before = s.msgs.one(0).len();
    call(s, "playback_event", &args).expect("event");
    let after = s.msgs.one(0).len();
    call(s, "playback_event", &args).expect("event");
    assert_eq!(*seen.lock().expect("the log"), [(6, None, 1, 5); 2]);
    assert!(after > before, "the event was not sent");
    assert_eq!(
        s.msgs.one(0).len(),
        after,
        "a blocked playback sends nothing"
    );
}
