//! Rcon over a real UDP socket. The net thread takes the challenge and forwards the rcon
//! datagram; a sim-side loop runs it with `Rcon::run` and sends the replies back.

use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gs_engine::cmd::{Console, Env};
use gs_engine::connect::{ConnectPacket, Lobby, RouteEvent};
use gs_engine::connectionless::{RateConfig, Responder, ServerInfo};
use gs_engine::cvars::Cvars;
use gs_engine::ipfilter::{self, SharedFilters};
use gs_engine::log::Sink;
use gs_engine::net::{Outgoing, SplitSeq, MAX_RECV};
use gs_engine::netthread::{self, reply_queue, FrameWake, ReplySender, SimLinks};
use gs_engine::rcon::{Rcon, RconRequest, RCON_QUEUE};
use gs_engine::svcmd::SvView;
use gs_hooks::surface::CvarRef;

const HEADER: [u8; 4] = [0xff; 4];

struct Server {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    connects: Receiver<ConnectPacket>,
    replies: ReplySender,
    wake: FrameWake,
    #[cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(dead_code))]
    net_tid: Arc<AtomicU64>,
    routes: mpsc::Sender<RouteEvent>,
}

impl Server {
    fn start() -> Self {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = sock.local_addr().unwrap();
        let info = ServerInfo {
            hostname: "test".into(),
            map: "de_dust2".into(),
            folder: "cstrike".into(),
            game_description: "Counter-Strike".into(),
            max_players: 8,
            visible_max_players: 8,
            password: false,
            port: addr.port(),
            bind: "127.0.0.1".into(),
            version: "48".into(),
            rules: Default::default(),
        };
        let (connect_tx, connects) = mpsc::sync_channel(8);
        let (route_tx, route_rx) = mpsc::channel();
        let mut lobby = Lobby::new(8, connect_tx, route_rx);
        let (reply_tx, reply_rx) = reply_queue(1024);
        let direct_replies = reply_tx.clone();
        let (rcon_tx, rcon_rx) = mpsc::sync_channel::<RconRequest>(RCON_QUEUE);
        let wake = FrameWake::new().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let filters: SharedFilters = Arc::default();
        let lag = gs_engine::net::LagCvars::shared();
        let frames = Arc::new(AtomicU64::new(0));
        let completed_frames = Arc::new(AtomicU64::new(0));
        let (frame_pass, _frame_pass_rx) = mpsc::sync_channel(1);
        // High limits, so the rate limiter does not interfere with a burst of requests.
        let rate = RateConfig {
            max_queries_sec: 1000.0,
            max_queries_sec_global: 1000.0,
            max_queries_window: 60.0,
        };
        let mut responder = Responder::new(info).with_rate(rate);
        let net_log: Sink = Arc::new(|_, _| {});

        let net_stop = Arc::clone(&stop);
        let net_filters = Arc::clone(&filters);
        let net_lag = Arc::clone(&lag);
        let net_frames = Arc::clone(&frames);
        let net_completed_frames = Arc::clone(&completed_frames);
        let net_wake = wake.clone();
        let net_tid = Arc::new(AtomicU64::new(0));
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let worker_tid = Arc::clone(&net_tid);
        let net = thread::spawn(move || {
            #[cfg(any(target_os = "linux", target_os = "android"))]
            worker_tid.store(
                // SAFETY: SYS_gettid takes no pointer arguments and returns this thread's id.
                unsafe { libc::syscall(libc::SYS_gettid) } as u64,
                Ordering::Release,
            );
            let links = SimLinks {
                replies: &reply_rx,
                rcon: &rcon_tx,
                filters: &net_filters,
                lag: &net_lag,
                frames: &net_frames,
                wake: &net_wake,
                completed_frames: &net_completed_frames,
                frame_pass: &frame_pass,
                log: &net_log,
            };
            let mut seq = SplitSeq::default();
            netthread::run(
                &sock,
                &mut responder,
                &mut lobby,
                &links,
                &mut seq,
                &net_stop,
                Instant::now(),
            )
            .unwrap();
        });

        let sim_stop = Arc::clone(&stop);
        let sim_filters = Arc::clone(&filters);
        let sim_wake = wake.clone();
        let sim = thread::spawn(move || {
            let mut cvars = Cvars::engine();
            cvars.set_string(CvarRef::Name("rcon_password"), "secret");
            let mut console = Console::new();
            let mut rcon = Rcon::default();
            let log: Sink = Arc::new(|_, _| {});
            // Extra cvars, so that `cvarlist` runs past one packet.
            for i in 0..60 {
                cvars.register(
                    &format!("test_cvar_{i:02}"),
                    "0123456789012345678901234567890123456789",
                    0,
                );
            }
            for i in 0..10 {
                cvars.register(&format!("split_{i}{}", "x".repeat(110)), "0", 0);
            }
            let start = Instant::now();
            let mut sv = SvView {
                active: true,
                filters: sim_filters,
                clock: 1.0,
                ..Default::default()
            };
            loop {
                match rcon_rx.recv_timeout(Duration::from_millis(10)) {
                    Ok(req) => {
                        let mut text = String::new();
                        let mut env = Env {
                            cvars: &mut cvars,
                            files: None,
                            out: &mut text,
                            sv: Some(&mut sv),
                            meta: None,
                            game: None,
                            engine_hooks: None,
                        };
                        let mut out = Vec::new();
                        let now = start.elapsed().as_secs_f64();
                        rcon.run(&req, now, &mut env, &mut console, &log, &mut out);
                        for packet in out {
                            reply_tx.try_send_packet(packet).unwrap();
                        }
                        sim_wake.notify();
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if sim_stop.load(Ordering::Relaxed) {
                            break;
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });

        Self {
            addr,
            stop,
            threads: vec![net, sim],
            connects,
            replies: direct_replies,
            wake,
            net_tid,
            routes: route_tx,
        }
    }

    fn queue_reply(&self, to: std::net::SocketAddrV4, data: &[u8]) {
        self.replies
            .try_send_packet(Outgoing {
                to,
                data: data.to_vec(),
            })
            .unwrap();
        self.wake.notify();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

fn client() -> UdpSocket {
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    sock.set_read_timeout(Some(Duration::from_millis(150)))
        .unwrap();
    sock
}

/// Sends one datagram and collects every datagram that arrives before the socket goes quiet.
fn exchange(sock: &UdpSocket, to: SocketAddr, body: &[u8]) -> Vec<Vec<u8>> {
    let mut packet = HEADER.to_vec();
    packet.extend_from_slice(body);
    sock.send_to(&packet, to).unwrap();
    let mut got = Vec::new();
    let mut buf = [0u8; 2048];
    while let Ok((n, _)) = sock.recv_from(&mut buf) {
        got.push(buf[..n].to_vec());
    }
    got
}

/// Puts the split packets of NET_SendLong back together. Other packets stay as they are.
fn join_splits(replies: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let mut whole: Vec<Vec<u8>> = Vec::new();
    for packet in replies {
        if packet[..4] != [0xfe, 0xff, 0xff, 0xff] {
            whole.push(packet.clone());
        } else if packet[8] >> 4 == 0 {
            whole.push(packet[9..].to_vec());
        } else {
            whole.last_mut().unwrap().extend_from_slice(&packet[9..]);
        }
    }
    whole
}

/// The text of a redirected `A2A_PRINT` reply: the header, the `l` and the two NULs removed.
fn printed(packet: &[u8]) -> &[u8] {
    assert_eq!(&packet[..5], &[0xff, 0xff, 0xff, 0xff, b'l']);
    assert_eq!(&packet[packet.len() - 2..], &[0, 0]);
    &packet[5..packet.len() - 2]
}

/// Asks for a challenge and returns the number the reply carries.
fn challenge(sock: &UdpSocket, to: SocketAddr) -> u32 {
    let replies = exchange(sock, to, b"getchallenge\n");
    let text = String::from_utf8_lossy(&replies[0]).into_owned();
    let after = text.split("00000000 ").nth(1).expect("challenge reply");
    after.split_whitespace().next().unwrap().parse().unwrap()
}

/// The way remote console tools do it: `challenge rcon`, then the command.
#[test]
fn a_challenge_rcon_value_is_good_for_an_rcon_command() {
    let server = Server::start();
    let sock = client();
    let replies = exchange(&sock, server.addr, b"challenge rcon\n");
    let text = String::from_utf8_lossy(&replies[0][4..]).into_owned();
    let c = text
        .strip_prefix("challenge rcon ")
        .and_then(|t| t.strip_suffix("\n\0"))
        .expect("challenge reply");
    let body = format!("rcon {c} secret echo hi\n");
    let replies = exchange(&sock, server.addr, body.as_bytes());
    assert_eq!(printed(&replies[0]), b"hi \n");
}

#[test]
fn a_challenged_rcon_runs_the_command_and_replies_with_its_output() {
    let server = Server::start();
    let sock = client();
    let c = challenge(&sock, server.addr);
    let replies = exchange(
        &sock,
        server.addr,
        format!("rcon {c} secret echo hi\n").as_bytes(),
    );
    assert_eq!(replies.len(), 1);
    // echo puts a space after each argument, as the console does.
    assert_eq!(printed(&replies[0]), b"hi \n");
}

/// `NET_QueuePacket` reads into MAX_UDP_PACKET and treats a return exactly equal to that
/// buffer length as oversize. A prefix that happens to be a valid query must not escape that
/// check after the kernel truncates the rest of the datagram.
#[test]
fn a_datagram_that_fills_the_cxx_receive_buffer_is_dropped() {
    let server = Server::start();
    let sock = client();
    let mut packet = HEADER.to_vec();
    packet.extend_from_slice(b"ping\n");
    packet.resize(MAX_RECV, b'x');
    sock.send_to(&packet, server.addr).unwrap();
    let mut reply = [0; 64];
    assert!(
        matches!(sock.recv_from(&mut reply), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock || error.kind() == std::io::ErrorKind::TimedOut),
        "an exactly full original receive buffer must be ignored"
    );
}

/// Raising MAX_UDP_PACKET to 4010 must not let large connectionless input or the netchan route
/// stop the server. The lengths are shuffled deterministically across the whole accepted range.
#[test]
fn random_large_connectionless_and_joined_client_packets_leave_the_server_running() {
    let server = Server::start();
    let client = client();
    let from = match client.local_addr().unwrap() {
        SocketAddr::V4(address) => address,
        SocketAddr::V6(_) => unreachable!(),
    };
    let (producer, mut inbox) = rtrb::RingBuffer::new(4096);
    server
        .routes
        .send(RouteEvent::Admit {
            slot: 0,
            gen: 1,
            addr: from,
            inbox: producer,
        })
        .unwrap();

    let mut random = 0x4d59_5df4_u32;
    for group in 0..12 {
        for _ in 0..8 {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let len = 1501 + random as usize % (MAX_RECV - 1501);
            let mut connectionless = vec![0_u8; len];
            connectionless[..4].copy_from_slice(&HEADER);
            for byte in &mut connectionless[4..] {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *byte = random as u8;
            }
            client.send_to(&connectionless, server.addr).unwrap();

            let mut in_band = vec![0_u8; len];
            for byte in &mut in_band {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *byte = random as u8;
            }
            client.send_to(&in_band, server.addr).unwrap();
        }
        // The socket's receive buffer is intentionally much smaller than the complete fuzz
        // burst.  A completed ping between groups proves the worker remained live without
        // retrying away a stopped server or changing any generated packet shape.
        client
            .send_to(&[HEADER.as_slice(), b"ping\n"].concat(), server.addr)
            .unwrap();
        let mut reply = [0; 16];
        let (len, _) = client.recv_from(&mut reply).unwrap();
        assert_eq!(
            &reply[..len],
            &[0xff, 0xff, 0xff, 0xff, b'j', 0],
            "the server stopped after large-datagram group {group}"
        );
    }

    // The per-group pings prove the worker stayed up; routed packets prove the in-band branch
    // retained ownership rather than panicking.
    assert!(inbox.pop().is_ok(), "large in-band input was never routed");
}

/// The reply reaches the packet thread just after it has forwarded the command. The former fixed
/// ten-millisecond poll left it there until the next timeout, unlike the same-thread the original
/// engine path.
#[test]
fn rcon_replies_have_a_low_median_without_a_reply_poll() {
    let server = Server::start();
    let sock = client();
    let c = challenge(&sock, server.addr);
    let mut latency = Vec::new();
    for i in 0..9 {
        thread::sleep(Duration::from_micros(10_300 + i * 37));
        let started = Instant::now();
        let mut packet = HEADER.to_vec();
        packet.extend_from_slice(format!("rcon {c} secret echo quick\n").as_bytes());
        sock.send_to(&packet, server.addr).unwrap();
        let mut reply = [0; 256];
        let (len, _) = sock.recv_from(&mut reply).unwrap();
        assert_eq!(printed(&reply[..len]), b"quick \n");
        latency.push(started.elapsed());
    }
    latency.sort_unstable();
    assert!(
        latency[latency.len() / 2] < Duration::from_millis(8),
        "rcon median was {:?}: {latency:?}",
        latency[latency.len() / 2]
    );
}

/// A queued snapshot must ring the same descriptor as connection replies. An already-sent game
/// packet cannot clear that wake and return the packet worker to its old ten-millisecond poll.
#[test]
fn snapshots_after_an_unrelated_game_packet_have_a_low_median() {
    let server = Server::start();
    let sock = client();
    let from = match sock.local_addr().unwrap() {
        SocketAddr::V4(address) => address,
        SocketAddr::V6(_) => unreachable!(),
    };
    server.queue_reply(from, b"game");
    let mut reply = [0; 256];
    assert_eq!(sock.recv(&mut reply).unwrap(), 4);

    let mut latency = Vec::new();
    for _ in 0..9 {
        let started = Instant::now();
        server.queue_reply(from, b"snapshot");
        assert_eq!(sock.recv(&mut reply).unwrap(), 8);
        latency.push(started.elapsed());
    }
    latency.sort_unstable();
    assert!(
        latency[latency.len() / 2] < Duration::from_millis(8),
        "snapshot median was {:?}: {latency:?}",
        latency[latency.len() / 2]
    );
}

/// A connection reply uses the same reply queue and must not wait for the next socket timeout.
#[test]
fn connect_replies_have_a_low_median() {
    let server = Server::start();
    let sock = client();
    let from = match sock.local_addr().unwrap() {
        SocketAddr::V4(address) => address,
        SocketAddr::V6(_) => unreachable!(),
    };
    let mut latency = Vec::new();
    let mut reply = [0; 256];
    for _ in 0..9 {
        let started = Instant::now();
        server.queue_reply(from, b"connect");
        assert_eq!(sock.recv(&mut reply).unwrap(), 7);
        latency.push(started.elapsed());
    }
    latency.sort_unstable();
    assert!(
        latency[latency.len() / 2] < Duration::from_millis(8),
        "connect median was {:?}: {latency:?}",
        latency[latency.len() / 2]
    );
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn worker_wakes_per_second(server: &Server) -> u64 {
    let tid = server.net_tid.load(Ordering::Acquire);
    assert_ne!(tid, 0, "packet worker has not started");
    let reads = || {
        let status = std::fs::read_to_string(format!("/proc/self/task/{tid}/status")).unwrap();
        status
            .lines()
            .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"))
            .unwrap()
            .trim()
            .parse::<u64>()
            .unwrap()
    };
    let before = reads();
    thread::sleep(Duration::from_millis(500));
    (reads() - before) * 2
}

/// A no-reply forwarded log packet must not leave the former one-millisecond reply poll armed.
#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn a_log_packet_keeps_packet_worker_wakeups_at_the_idle_rate() {
    let server = Server::start();
    thread::sleep(Duration::from_millis(30));
    let idle = worker_wakes_per_second(&server);
    let sock = client();
    sock.send_to(&[HEADER.as_slice(), b"log hello\n"].concat(), server.addr)
        .unwrap();
    thread::sleep(Duration::from_millis(30));
    let after_log = worker_wakes_per_second(&server);
    assert!(
        after_log <= idle.saturating_mul(2).saturating_add(12),
        "idle={idle}/s after log={after_log}/s"
    );
}

#[test]
fn a_wrong_password_gets_the_bad_password_reply() {
    let server = Server::start();
    let sock = client();
    let c = challenge(&sock, server.addr);
    let replies = exchange(
        &sock,
        server.addr,
        format!("rcon {c} nope echo hi\n").as_bytes(),
    );
    assert_eq!(printed(&replies[0]), b"Bad rcon_password.\n");
}

#[test]
fn a_stale_challenge_gets_the_rejection_alone() {
    let server = Server::start();
    let sock = client();
    let c = challenge(&sock, server.addr);
    let stale = c.wrapping_add(1);
    let replies = exchange(
        &sock,
        server.addr,
        format!("rcon {stale} secret echo hi\n").as_bytes(),
    );
    let rejection = b"\xff\xff\xff\xff9No challenge for your address.\n\0";
    assert_eq!(replies, [rejection.to_vec()]);
}

#[test]
fn five_wrong_passwords_ban_the_address_even_with_the_right_one() {
    let server = Server::start();
    let sock = client();
    let c = challenge(&sock, server.addr);
    for _ in 0..5 {
        let replies = exchange(
            &sock,
            server.addr,
            format!("rcon {c} nope echo hi\n").as_bytes(),
        );
        assert_eq!(printed(&replies[0]), b"Bad rcon_password.\n");
    }
    let replies = exchange(
        &sock,
        server.addr,
        format!("rcon {c} secret echo hi\n").as_bytes(),
    );
    assert_eq!(printed(&replies[0]), b"Bad rcon_password.\n");
}

#[test]
fn long_output_is_split_into_print_packets_of_at_most_1400_bytes() {
    let server = Server::start();
    let sock = client();
    let c = challenge(&sock, server.addr);
    let replies = exchange(
        &sock,
        server.addr,
        format!("rcon {c} secret cvarlist\n").as_bytes(),
    );
    assert!(replies.len() >= 2, "got {} packets", replies.len());
    let mut text = Vec::new();
    for packet in &join_splits(&replies) {
        // The text fits the 1399-byte redirect buffer; the header and the NULs come on top.
        let part = printed(packet);
        assert!(part.len() <= 1399, "text of {} bytes", part.len());
        text.extend_from_slice(part);
    }
    let text = String::from_utf8_lossy(&text);
    assert!(text.contains("sv_gravity"), "output: {text:.200}");
}

#[test]
fn addip_from_rcon_bans_the_address_at_the_net_thread_and_removeip_lifts_it() {
    let server = Server::start();
    let rcon = client();
    let c = challenge(&rcon, server.addr);
    let added = exchange(
        &rcon,
        server.addr,
        format!("rcon {c} secret addip 0 127.0.0.2\n").as_bytes(),
    );
    assert_eq!(added.len(), 1);
    assert_eq!(
        printed(&added[0]),
        b"Ban: \"127.0.0.2\" was added to the IP ban list permanently\n"
    );

    let listed = exchange(
        &rcon,
        server.addr,
        format!("rcon {c} secret listip\n").as_bytes(),
    );
    assert_eq!(
        printed(&listed[0]),
        b"IP filter list:\n127.  0.  0.  2 : permanent\n"
    );

    // A datagram from the banned address gets the original SV_SendBan reply, and nothing else.
    let banned = UdpSocket::bind("127.0.0.2:0").unwrap();
    banned
        .set_read_timeout(Some(Duration::from_millis(150)))
        .unwrap();
    let replies = exchange(&banned, server.addr, b"getchallenge\n");
    assert_eq!(replies, vec![ipfilter::ban_reply()]);

    let removed = exchange(
        &rcon,
        server.addr,
        format!("rcon {c} secret removeip 127.0.0.2\n").as_bytes(),
    );
    assert_eq!(printed(&removed[0]), b"IP filter removed.\n");
    // Back to normal: the banned address now gets a challenge.
    let _ = challenge(&banned, server.addr);
}

/// With the engine fixes the filter runs on connectionless packets alone, so a banned address still
/// reaches its client with in-band packets and gets no ban reply for them.
#[test]
fn a_banned_address_gets_no_ban_reply_for_an_in_band_packet() {
    let server = Server::start();
    let rcon = client();
    let c = challenge(&rcon, server.addr);
    exchange(
        &rcon,
        server.addr,
        format!("rcon {c} secret addip 0 127.0.0.2\n").as_bytes(),
    );
    let banned = UdpSocket::bind("127.0.0.2:0").unwrap();
    banned
        .set_read_timeout(Some(Duration::from_millis(150)))
        .unwrap();
    banned
        .send_to(&[1, 0, 0, 0, 0, 0, 0, 0], server.addr)
        .unwrap();
    let mut buf = [0u8; 64];
    assert!(
        banned.recv_from(&mut buf).is_err(),
        "an in-band packet got a reply"
    );
}

/// SV_CheckRconAllowed: with a user list, an address outside it that knows the password gets
/// the no-privilege reply and a ban.
#[test]
fn rcon_from_outside_the_user_list_is_refused_and_banned() {
    let server = Server::start();
    let admin = client();
    let c = challenge(&admin, server.addr);
    let added = exchange(
        &admin,
        server.addr,
        format!("rcon {c} secret rcon_adduser 127.0.0.1\n").as_bytes(),
    );
    assert_eq!(printed(&added[0]), b"");
    let listed = exchange(
        &admin,
        server.addr,
        format!("rcon {c} secret rcon_users\n").as_bytes(),
    );
    assert_eq!(
        printed(&listed[0]),
        b"Rcon user IP list:\n127.  0.  0.  1\n"
    );

    let outsider = UdpSocket::bind("127.0.0.3:0").unwrap();
    outsider
        .set_read_timeout(Some(Duration::from_millis(150)))
        .unwrap();
    let c = challenge(&outsider, server.addr);
    let replies = exchange(
        &outsider,
        server.addr,
        format!("rcon {c} secret echo hi\n").as_bytes(),
    );
    assert_eq!(printed(&replies[0]), b"Bad rcon_password.\nNo privilege.\n");
}

/// rcon_adduser, rcon_users and rcon_deluser, with the texts of SV_RconUsers_f: the old form
/// leaves out the entries that need a CIDR, and the new one filters by address.
#[test]
fn the_rcon_user_commands_print_what_the_reference_prints() {
    let server = Server::start();
    let sock = client();
    let c = challenge(&sock, server.addr);
    let run = |cmd: &str| {
        let body = format!("rcon {c} secret {cmd}\n");
        let replies = exchange(&sock, server.addr, body.as_bytes());
        String::from_utf8(printed(&replies[0]).to_vec()).unwrap()
    };
    assert_eq!(run("rcon_users"), "Rcon user IP list: empty\n");
    for user in ["127.0.0.1", "10.0.0.0/8", "10.1.0.0/20", "10.1.2.3"] {
        assert_eq!(run(&format!("rcon_adduser {user}")), "");
    }
    assert_eq!(
        run("rcon_users"),
        "Rcon user IP list:\n127.  0.  0.  1\n 10.  0.  0.  0\n 10.  1.  2.  3\n"
    );
    assert_eq!(
        run("rcon_users 10.1.0.0/20"),
        "Rcon user IP list for 10.1.0.0/20:\n10.1.0.0/20       \n10.1.2.3          \n"
    );
    assert_eq!(
        run("rcon_deluser 10.9.9.9"),
        "rcon_deluser: couldn't find 10.9.9.9.\n"
    );
    assert_eq!(
        run("rcon_deluser 10.1.0.0/20 removeAll"),
        "Rcon user IP removed.\n"
    );
    assert_eq!(
        run("rcon_users all"),
        "Rcon user IP list:\n127.0.0.1         \n10.0.0.0          \n"
    );
}

/// Cmd_CvarListPrintCvar: the long cvarlist print crosses NET_SendLong's packet limit, so its first
/// redirected reply has the 0xfe split header and reassembles exactly.
#[test]
fn a_long_cvarlist_splits_its_rcon_redirect_and_reassembles() {
    let server = Server::start();
    let sock = client();
    let c = challenge(&sock, server.addr);
    // The 25-byte heading and ten 137-byte rows make the first redirected print 1395 bytes.
    let run = format!("rcon {c} secret cvarlist split_\n");
    let replies = exchange(&sock, server.addr, run.as_bytes());
    assert_eq!(replies.len(), 3);
    for (i, piece) in replies.iter().take(2).enumerate() {
        assert_eq!(&piece[..4], [0xfe, 0xff, 0xff, 0xff]);
        assert_eq!(piece[8], (i << 4) as u8 + 2);
    }
    let whole = join_splits(&replies);
    assert_eq!(whole.len(), 2);
    assert_eq!(printed(&whole[0]).len(), 1395);
    let end = b" 10 CVars for [split_]\nCvarList ? for syntax\n";
    assert!(printed(&whole[1]).ends_with(end));
}

/// Cmd_Argv(0) decides, so spaces and quotes around the word do no harm.
#[test]
fn a_connect_packet_is_told_by_its_first_token() {
    let server = Server::start();
    let sock = client();
    for (body, taken) in [
        (&b"connect 48"[..], true),
        (b" connect 48", true),
        (b"\"connect\" 48", true),
        (b"connect\r 48", true),
        (b"connectx 48", false),
        (b"CONNECT 48", false),
    ] {
        exchange(&sock, server.addr, body);
        assert_eq!(server.connects.try_recv().is_ok(), taken, "{body:?}");
    }
}
