//! The readers of packets that need no game: the channel of a client, the queries and rcon.

use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;

use gs_engine::cmd::{Args, Console, Env};
use gs_engine::connectionless::{RateConfig, RateLimiter, Responder, ServerInfo};
use gs_engine::log::Sink;
use gs_engine::rcon::{Rcon, RconRequest};
use gs_hooks::surface::CvarRef;
use gs_proto::munge::com_munge2;
use gs_proto::netchan::{NetMessage, Netchan, FRAGMENT_MAX_SIZE};

use super::{cvars, step, take, Folder};

const FROM: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(127, 0, 0, 1), 27005);
/// No packet of UDP is longer.
const UDP_MAX: usize = 65_507;

/// The channel of one client. An even first byte starts a list of packets for the server. An odd
/// one sends the rest of the input in fragments, where the second byte says which packets get
/// lost and the third one how long a fragment is. It got there when a message arrived whole.
pub fn netchan(mut data: &[u8]) -> bool {
    let [mode] = take(&mut data);
    let folder = Folder::new();
    let arrived = if mode & 1 == 1 {
        let [lost, size] = take(&mut data);
        fragments(
            &folder,
            mode & 2 != 0,
            lost,
            // The server refuses a longer one (Netchan_Validate).
            (16 + 4 * usize::from(size)).min(FRAGMENT_MAX_SIZE),
            data,
        )
    } else {
        received(&folder, data)
    };
    folder.check();
    arrived
}

fn received(folder: &Folder, mut data: &[u8]) -> bool {
    let mut chan = Netchan::new(folder.game(), 1024);
    chan.env.dedicated = true;
    let (mut sequence, mut arrived) = (0u32, false);
    while let Some((kind, message)) = step(&mut data) {
        let datagram = if kind & 0x80 != 0 {
            message.to_vec()
        } else {
            // Bits 0 to 2: how far the sequence goes; 3: fragments; 4: reliable; 5: the ack.
            sequence += u32::from(kind & 7);
            let flags = u32::from(kind >> 3 & 1) << 30 | u32::from(kind >> 4 & 1) << 31;
            let ack = (chan.outgoing_sequence() - 1) | u32::from((kind >> 5) & 1) << 31;
            let mut body = message.to_vec();
            com_munge2(&mut body, (sequence & 0xff) as i32);
            [
                &(sequence | flags).to_le_bytes(),
                &ack.to_le_bytes(),
                &body[..],
            ]
            .concat()
        };
        let before = (chan.incoming_sequence(), chan.incoming_acknowledged());
        let (ready, len) = (chan.incoming_ready(), datagram.len());
        let mut msg = NetMessage::new(datagram);
        let good = chan.process(&mut msg);
        arrived |= good && msg.readcount < msg.data.len();
        assert!(msg.data.len() <= len && msg.readcount <= msg.data.len());
        assert!(chan.incoming_sequence() >= before.0);
        if chan.incoming_sequence() == before.0 {
            let after = (chan.incoming_sequence(), chan.incoming_acknowledged());
            assert!(!good, "a packet without a new sequence");
            assert_eq!((before, ready), (after, chan.incoming_ready()), "refused");
        }
        if chan.incoming_ready() {
            let normal = chan.copy_normal_fragments(&mut msg);
            assert!(!normal || msg.data.len() <= 65_536);
            chan.copy_file_fragments(&mut msg);
        }
        sequence = sequence.max(chan.incoming_sequence()) & 0x3fff_ffff;
        chan.env.realtime += 0.05;
        if chan.outgoing_sequence().is_multiple_of(8) {
            chan.write(b"\x08text\0");
        }
        let reply = chan.transmit(b"").expect("a channel that is not full");
        assert!(reply.len() <= 1500, "{} bytes", reply.len());
        chan.log.clear();
    }
    let files = std::fs::read_dir(folder.game()).expect("the game folder");
    assert_eq!(files.count(), 0, "a client wrote a file");
    arrived
}

fn fragments(folder: &Folder, file: bool, lost: u8, size: usize, data: &[u8]) -> bool {
    let mut from = Netchan::new(folder.game(), size);
    let mut to = Netchan::new(folder.game(), 1024);
    to.env.dedicated = true;
    let data = &data[..data.len().min(20_000)];
    if file {
        if !from.create_file_fragments_from_buffer("!MD5", data) {
            return false;
        }
    } else {
        from.create_fragments(data);
    }
    from.frag_send();
    // Bz2 data in a message is unpacked, so it does not come out as it went in.
    if data.is_empty() || (!file && data.starts_with(b"BZ2\0")) {
        return false;
    }
    for round in 0..32 * (data.len() / size + 2) {
        from.env.realtime += 1.0;
        let packet = from.transmit(b"").expect("a channel that is not full");
        // Eight packets get lost by the bits of `lost`, and the next eight arrive.
        if round & 8 != 0 || lost >> (round & 7) & 1 == 0 {
            let mut msg = NetMessage::new(packet);
            to.process(&mut msg);
            if to.incoming_ready() {
                if file {
                    assert!(to.copy_file_fragments(&mut msg));
                    assert_eq!(to.tempbuffer.as_deref(), Some(data));
                } else {
                    assert!(to.copy_normal_fragments(&mut msg));
                    assert_eq!(msg.data, data);
                }
                return true;
            }
        }
        let ack = to.transmit(b"").expect("a channel that is not full");
        from.process(&mut NetMessage::new(ack));
    }
    panic!("{} bytes did not arrive", data.len());
}

/// A packet that starts with ff ff ff ff, from somebody who is not on the server. It got
/// there when the server has an answer.
pub fn query(data: &[u8]) -> bool {
    let info = ServerInfo {
        hostname: "h".repeat(200),
        map: "de_dust2".into(),
        folder: "cstrike".into(),
        game_description: "Counter-Strike".into(),
        max_players: 32,
        visible_max_players: 32,
        password: false,
        port: 27015,
        bind: "127.0.0.1:27015".into(),
        version: "1.1.2.7/Stdio".into(),
        rules: vec![("mp_timelimit".into(), "0".into()); 100],
    };
    let packet = [b"\xff\xff\xff\xff", data].concat();
    let mut server = Responder::new(info);
    let first = server.handle(FROM, &packet);
    assert_eq!(first, server.handle(FROM, &packet), "another answer");
    if let Some(reply) = &first {
        assert!(reply.starts_with(b"\xff\xff\xff\xff"));
        assert!(reply.len() <= UDP_MAX);
    }
    // A packet without the header is for a client.
    if !data.starts_with(b"\xff\xff\xff\xff") {
        assert_eq!(server.handle(FROM, data), None);
    }
    let request = RconRequest {
        from: FROM,
        body: data.to_vec(),
        challenge_ok: true,
        connects: 0,
    };
    let sink: Sink = Arc::new(|_, _| {});
    let printed = Rcon::default().print_packet(&request, &cvars(), &sink);
    assert!(!printed || first.is_none(), "a line to print has no answer");

    let mut limit = RateLimiter::default();
    for (i, ip) in data.as_chunks::<4>().0.iter().enumerate() {
        limit.check(Ipv4Addr::from(*ip), i as i64, &RateConfig::default());
    }
    first.is_some()
}

/// An rcon line. The first byte says whether the password in front of it is the right one.
/// It got there when a command ran and said something.
pub fn rcon(mut data: &[u8]) -> bool {
    let [kind] = take(&mut data);
    let (folder, mut cvars) = (Folder::new(), cvars());
    let fs = folder.fs();
    cvars.set_string(CvarRef::Name("rcon_password"), "right");
    let known = kind & 1 != 0;
    let mut body = match kind & 3 {
        0 => b"rcon 1 wrong ".to_vec(),
        1 => b"rcon 1 right ".to_vec(),
        _ => Vec::new(),
    };
    body.extend_from_slice(data);
    let guessed = body.windows(5).any(|w| w == b"right");
    let (mut rcon, mut console) = (Rcon::default(), Console::new());
    let sink: Sink = Arc::new(|_, _| {});
    let request = RconRequest {
        from: FROM,
        body,
        challenge_ok: kind & 4 == 0,
        connects: 0,
    };
    let state = |cvars: &gs_engine::cvars::Cvars| {
        ["hostname", "sv_password", "mp_timelimit", "sv_gravity"]
            .map(|name| cvars.string(CvarRef::Name(name)).to_owned())
    };
    let before = state(&cvars);
    let mut ran = false;
    for second in 0..7 {
        let (mut text, mut out) = (String::new(), Vec::new());
        let mut env = Env {
            cvars: &mut cvars,
            files: Some(&fs),
            out: &mut text,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        let now = f64::from(second) * 0.5;
        rcon.run(&request, now, &mut env, &mut console, &sink, &mut out);
        ran |= known && request.challenge_ok && !out.is_empty();
        for reply in &out {
            assert_eq!(reply.to, FROM);
            assert!(reply.data.len() <= 1400 + 6, "{} bytes", reply.data.len());
        }
        if !known && !guessed {
            let pending = String::from_utf8_lossy(console.pending()).into_owned();
            assert!(
                pending.lines().all(|l| l.starts_with("addip ")),
                "{pending}"
            );
            assert_eq!(before, state(&cvars), "changed without the password");
        }
    }
    folder.check();

    let mut args = Args::default();
    args.tokenize(data);
    let words: usize = (0..args.argc()).map(|i| args.argv(i).len()).sum();
    assert!(words <= data.len());
    ran
}
