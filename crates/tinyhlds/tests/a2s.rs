//! A started server answers A2S_INFO on localhost. The query is the Source one the probe
//! sends (0xFF x4 then "TSource Engine Query" and a NUL, as in tools/probe's session code).

mod common;

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use tinyhlds::start;

const A2S_INFO_QUERY: &[u8] = b"\xff\xff\xff\xffTSource Engine Query\0";

#[test]
fn a_started_server_answers_a2s_info_on_localhost() {
    let Some(game) = common::game_dir_or_skip("a_started_server_answers_a2s_info_on_localhost")
    else {
        return;
    };
    let mut options = common::dust2(game, 0);
    // The server.cfg of the game folder sets a hostname of its own.
    let no_file = ("servercfgfile".to_string(), "no-such.cfg".to_string());
    options.cvars.push(no_file);
    let running = start(options, common::quiet()).expect("start");
    let port = running.local_addr().port();
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind client");
    sock.set_read_timeout(Some(Duration::from_secs(5)))
        .expect("set timeout");
    sock.send_to(
        A2S_INFO_QUERY,
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)),
    )
    .expect("send A2S_INFO");
    let mut buf = [0u8; 1400];
    let (n, _) = sock.recv_from(&mut buf).expect("A2S_INFO reply");
    let reply = &buf[..n];
    running.stop().expect("stop");

    assert_eq!(&reply[..5], b"\xff\xff\xff\xffI", "not an A2S_INFO reply");
    // The protocol byte follows the 'I'; the hostname starts after it.
    let body = &reply[6..];
    let name_end = body.iter().position(|&b| b == 0).expect("hostname");
    assert_eq!(&body[..name_end], b"Half-Life", "hostname");
    let rest = &body[name_end + 1..];
    assert!(
        rest.starts_with(b"de_dust2\0"),
        "map field: {:?}",
        &rest[..rest.len().min(16)]
    );
}

/// The C ABI's `port` comes this way.
#[test]
fn the_port_and_address_of_the_options_are_used() {
    let Some(game) = common::game_dir_or_skip("the_port_and_address_of_the_options_are_used")
    else {
        return;
    };
    let free = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
    let port = free.local_addr().expect("address").port();
    drop(free);
    let mut options = common::dust2(game, port);
    options.ip = Some(Ipv4Addr::LOCALHOST);
    let running = start(options, common::quiet()).expect("start");
    let expected = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    assert_eq!(running.local_addr(), expected);
    running.stop().expect("stop");
}

/// The shortest time from a command to its reply, and from one reply to the next.
fn fastest_fake_lag_rcon_round_trip(
    test: &str,
    fakelag: &str,
    sys_ticrate: Option<&str>,
    frame_phase: Duration,
) -> Option<(Duration, Duration)> {
    let game = common::game_dir_or_skip(test)?;
    let mut options = common::dust2(game, 0);
    options.cvars.extend([
        ("servercfgfile".to_string(), "no-such.cfg".to_string()),
        ("rcon_password".to_string(), "secret".to_string()),
        ("sv_cheats".to_string(), "1".to_string()),
        ("fakelag".to_string(), fakelag.to_string()),
    ]);
    if let Some(sys_ticrate) = sys_ticrate {
        options
            .cvars
            .push(("sys_ticrate".to_string(), sys_ticrate.to_string()));
    }
    let running = start(options, common::quiet()).expect("start");
    let to = SocketAddr::V4(running.local_addr());
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind client");
    sock.set_read_timeout(Some(Duration::from_millis(400)))
        .expect("set timeout");

    // `NET_AdjustLag` converges at 200 ms/s, so this lets the setting settle first.
    std::thread::sleep(Duration::from_millis(600));
    sock.send_to(b"\xff\xff\xff\xffchallenge rcon\n", to)
        .expect("send rcon challenge");
    let mut buf = [0; 1400];
    let (len, _) = sock.recv_from(&mut buf).expect("rcon challenge reply");
    let reply = String::from_utf8_lossy(&buf[4..len]);
    let challenge = reply
        .strip_prefix("challenge rcon ")
        .and_then(|text| text.strip_suffix("\n\0"))
        .expect("rcon challenge")
        .to_owned();

    // The reply leaves from a frame boundary. Aim each command at the following frame, so it
    // observes one lag interval rather than the old two-frame handoff delay. Taking the fastest
    // of several rounds keeps a descheduled CI frame from being mistaken for changed packet order.
    let mut warm = vec![0xff; 4];
    warm.extend_from_slice(format!("rcon {challenge} secret echo warm\n").as_bytes());
    sock.send_to(&warm, to).expect("send warm rcon");
    let (len, _) = sock.recv_from(&mut buf).expect("warm rcon reply");
    assert!(String::from_utf8_lossy(&buf[4..len]).starts_with("lwarm"));
    let mut replied = Instant::now();
    let mut fastest = (Duration::MAX, Duration::MAX);
    for _ in 0..5 {
        std::thread::sleep(frame_phase);
        let sent = Instant::now();
        let mut command = vec![0xff; 4];
        command.extend_from_slice(format!("rcon {challenge} secret echo frame\n").as_bytes());
        sock.send_to(&command, to).expect("send rcon");
        let (len, _) = sock.recv_from(&mut buf).expect("rcon reply");
        assert!(String::from_utf8_lossy(&buf[4..len]).starts_with("lframe"));
        let now = Instant::now();
        fastest.0 = fastest.0.min(now - sent);
        fastest.1 = fastest.1.min(now - replied);
        replied = now;
    }
    running.stop().expect("stop");
    Some(fastest)
}

/// Under fakelag, SV_ReadPackets handles the released rcon datagram and sends its reply in one
/// frame. A later frame makes an admin-visible rcon round trip exceed the lag by two 10 ms frames.
/// A command sent 8 ms after a reply is read in the next frame. The lag of 95 ms ends between two
/// frames, so the tenth frame after that answers it: 110 ms from reply to reply, or 120 ms with one
/// frame too many and 100 ms with a lag clock that starts a frame too early. That time does not
/// depend on how long the sleep of this test lasts.
#[test]
fn fake_lag_sends_an_rcon_reply_in_its_release_frame() {
    let Some((_, fastest)) = fastest_fake_lag_rcon_round_trip(
        "fake_lag_sends_an_rcon_reply_in_its_release_frame",
        "95",
        None,
        Duration::from_millis(8),
    ) else {
        eprintln!("skipped fake_lag_sends_an_rcon_reply_in_its_release_frame: no game data");
        return;
    };
    assert!(
        fastest <= Duration::from_millis(115),
        "an rcon reply came {:?} after the last one, not one fake-lag frame",
        fastest
    );
    assert!(
        fastest >= Duration::from_millis(105),
        "an rcon reply came {:?} after the last one; the lag clock started before its read frame",
        fastest
    );
}

/// At 1000 Hz, the sim's read wake prevents the packet thread's 10 ms socket poll from adding a
/// frame to the 100 ms fake-lag release. `NET_LagPacket` releases at the inclusive 100 ms deadline,
/// so a command read in its next 1 ms frame may round trip in any interval from 100 to 101 ms. Five
/// frame-aligned RCON trips make the measurement robust to a descheduled test process while still
/// detecting a missing wake.
#[test]
fn fake_lag_read_wake_keeps_1000_hz_rcon_at_one_lag_frame() {
    let Some((fastest, _)) = fastest_fake_lag_rcon_round_trip(
        "fake_lag_read_wake_keeps_1000_hz_rcon_at_one_lag_frame",
        "100",
        Some("1000"),
        Duration::from_micros(50),
    ) else {
        eprintln!("skipped fake_lag_read_wake_keeps_1000_hz_rcon_at_one_lag_frame: no game data");
        return;
    };
    assert!(
        fastest <= Duration::from_millis(106),
        "fastest 1000 Hz rcon reply took {:?}, not one fake-lag frame",
        fastest
    );
    assert!(
        fastest >= Duration::from_millis(100),
        "1000 Hz rcon reply took {:?}; 100 ms fake lag released too early",
        fastest
    );
}

fn answers_info(sock: &UdpSocket, to: SocketAddr) -> Option<Duration> {
    let sent = Instant::now();
    sock.send_to(A2S_INFO_QUERY, to).expect("send A2S_INFO");
    let mut buf = [0; 1400];
    sock.recv_from(&mut buf).ok().map(|_| sent.elapsed())
}

fn rcon_echo(sock: &UdpSocket, to: SocketAddr, word: &str) -> Option<String> {
    let mut buf = [0; 1400];
    sock.send_to(b"\xff\xff\xff\xffchallenge rcon\n", to).ok()?;
    let (len, _) = sock.recv_from(&mut buf).ok()?;
    let reply = String::from_utf8_lossy(&buf[4..len]);
    let challenge = reply
        .strip_prefix("challenge rcon ")?
        .trim_end_matches(['\n', '\0']);
    let mut command = vec![0xff; 4];
    command.extend_from_slice(format!("rcon {challenge} secret echo {word}\n").as_bytes());
    sock.send_to(&command, to).ok()?;
    let (len, _) = sock.recv_from(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf[4..len]).into_owned())
}

fn rcon_challenge(sock: &UdpSocket, to: SocketAddr) -> String {
    let mut buf = [0; 1400];
    sock.send_to(b"\xff\xff\xff\xffchallenge rcon\n", to)
        .expect("send rcon challenge");
    let (len, _) = sock.recv_from(&mut buf).expect("rcon challenge reply");
    String::from_utf8_lossy(&buf[4..len])
        .strip_prefix("challenge rcon ")
        .and_then(|text| text.strip_suffix("\n\0"))
        .expect("rcon challenge")
        .to_owned()
}

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort_unstable();
    samples[samples.len() / 2]
}

fn connect_packet(challenge: &str, name: usize) -> Vec<u8> {
    let mut packet = vec![0xff; 4];
    packet.extend(
        format!(
            "connect 48 {challenge} \"\\prot\\3\\raw\\steam\\cdkey\\{}\" \"\\name\\wake{name}\"\n",
            "0".repeat(32)
        )
        .bytes(),
    );
    // The certificate follows the line and is only measured for the test's protocol-3 client.
    packet.extend([0; 16]);
    packet
}

/// A map server runs the real `run_sim` and packet worker. Both SV_Rcon and SV_ConnectClient
/// build their reply in the sim frame, so omitting its wake leaves the reply in the worker's
/// ten-millisecond socket poll. Medians make that scheduling assertion robust.
#[test]
fn no_lag_rcon_and_connect_replies_wake_the_packet_worker() {
    let Some(game) =
        common::game_dir_or_skip("no_lag_rcon_and_connect_replies_wake_the_packet_worker")
    else {
        return;
    };
    for (ticrate, limit) in [
        ("100", Duration::from_millis(8)),
        ("1000", Duration::from_millis(8)),
    ] {
        let mut options = common::dust2(game.clone(), 0);
        options.cvars.extend([
            ("servercfgfile".to_string(), "no-such.cfg".to_string()),
            ("rcon_password".to_string(), "secret".to_string()),
            ("sys_ticrate".to_string(), ticrate.to_string()),
            ("max_queries_sec".to_string(), "1000".to_string()),
            ("max_queries_sec_global".to_string(), "1000".to_string()),
            (
                "sv_tinyhlds_maxclients_from_single_ip".to_string(),
                "32".to_string(),
            ),
        ]);
        let running = start(options, common::quiet()).expect("start");
        let to = SocketAddr::V4(running.local_addr());
        let rcon = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind rcon client");
        rcon.set_read_timeout(Some(Duration::from_millis(200)))
            .expect("set rcon timeout");
        let challenge = rcon_challenge(&rcon, to);
        let mut rcon_times = Vec::new();
        for sample in 0..21 {
            // Walk the request through the 10 ms frame instead of phase-locking each round
            // just after the previous reply. Three walks, so that a few late sleeps on a busy
            // machine do not move the median.
            std::thread::sleep(Duration::from_micros(1_100 + sample % 7 * 1_371));
            let started = Instant::now();
            let mut request = vec![0xff; 4];
            request.extend(format!("rcon {challenge} secret echo wake\n").bytes());
            rcon.send_to(&request, to).expect("send rcon");
            let mut reply = [0; 1400];
            let (len, _) = rcon.recv_from(&mut reply).expect("rcon reply");
            assert!(reply[..len].starts_with(b"\xff\xff\xff\xfflwake"));
            rcon_times.push(started.elapsed());
        }

        let mut connect_times = Vec::new();
        for sample in 0..21 {
            let client = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind connect client");
            client
                .set_read_timeout(Some(Duration::from_millis(200)))
                .expect("set connect timeout");
            std::thread::sleep(Duration::from_micros(1_100 + sample % 7 * 1_371));
            let started = Instant::now();
            client
                .send_to(&connect_packet(&challenge, sample as usize), to)
                .expect("send connect");
            let mut reply = [0; 1400];
            let (len, _) = client.recv_from(&mut reply).expect("connect reply");
            assert!(
                reply[..len].starts_with(b"\xff\xff\xff\xffB"),
                "reply: {:?}",
                &reply[..len]
            );
            connect_times.push(started.elapsed());
        }
        let rcon_median = median(rcon_times);
        let connect_median = median(connect_times);
        assert!(
            rcon_median < limit,
            "{ticrate} Hz rcon median {rcon_median:?} retained the packet worker poll"
        );
        assert!(
            connect_median < limit,
            "{ticrate} Hz connect median {connect_median:?} retained the packet worker poll"
        );
        running.stop().expect("stop");
    }
}

/// A lag-off server can have a coalesced read wake pending when an admin enables fakelag. The
/// original engine's next host frame still reads packets, so the transition must keep answering.
#[test]
fn enabling_fakelag_after_lag_off_frames_keeps_the_server_answering() {
    let Some(game) = common::game_dir_or_skip("enabling_fakelag_after_lag_off_frames") else {
        return;
    };
    let mut options = common::dust2(game, 0);
    options.cvars.extend([
        ("servercfgfile".to_string(), "no-such.cfg".to_string()),
        ("max_queries_sec".to_string(), "1000".to_string()),
    ]);
    let running = start(options, common::quiet()).expect("start");
    let to = SocketAddr::V4(running.local_addr());
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind client");
    sock.set_read_timeout(Some(Duration::from_millis(1000)))
        .expect("set timeout");

    std::thread::sleep(Duration::from_millis(300));
    assert!(answers_info(&sock, to).is_some(), "no reply with lag off");
    running.send_console("sv_cheats 1").expect("enable cheats");
    running.send_console("fakelag 100").expect("enable fakelag");
    std::thread::sleep(Duration::from_millis(700));

    let replies: Vec<_> = (0..3).map(|_| answers_info(&sock, to)).collect();
    if replies.iter().any(Option::is_none) {
        // The broken worker cannot observe stop; do not make teardown wait on the deadlock.
        std::mem::forget(running);
        panic!("the server stopped answering after `fakelag 100`: {replies:?}");
    }
    running.stop().expect("stop");
}

/// A refused fakelag request must clear its snap without stopping the later simulation frames.
#[test]
fn refused_fakelag_at_high_ticrate_keeps_the_frames_running() {
    let Some(game) = common::game_dir_or_skip("refused_fakelag_at_high_ticrate") else {
        return;
    };
    let mut options = common::dust2(game, 0);
    options.cvars.extend([
        ("servercfgfile".to_string(), "no-such.cfg".to_string()),
        ("rcon_password".to_string(), "secret".to_string()),
        ("sys_ticrate".to_string(), "1000".to_string()),
    ]);
    let running = start(options, common::quiet()).expect("start");
    let to = SocketAddr::V4(running.local_addr());
    let sock = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind client");
    sock.set_read_timeout(Some(Duration::from_millis(1000)))
        .expect("set timeout");

    std::thread::sleep(Duration::from_millis(300));
    assert!(
        rcon_echo(&sock, to, "before").is_some(),
        "no rcon reply before"
    );
    running
        .send_console("fakelag 100")
        .expect("request fakelag");
    std::thread::sleep(Duration::from_millis(300));
    let after = rcon_echo(&sock, to, "after");
    if after.is_none() {
        // The broken sim is blocked in its frame handoff and cannot be joined.
        std::mem::forget(running);
        panic!("the frames stopped after a refused `fakelag 100`");
    }
    running.stop().expect("stop");
}
