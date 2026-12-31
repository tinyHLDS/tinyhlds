//! Fake lag through the packet thread. Each simulation-frame pass follows the original engine's
//! `SV_ReadPackets`: every `NET_GetPacket` attempt reads one fresh datagram from the socket.

use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gs_engine::connect::Lobby;
use gs_engine::connectionless::{RateConfig, Responder, ServerInfo};
use gs_engine::ipfilter::SharedFilters;
use gs_engine::log::Sink;
use gs_engine::net::SplitSeq;
use gs_engine::netthread::{self, reply_queue, FrameWake, SimLinks};
use gs_engine::rcon::{RconRequest, RCON_QUEUE};

struct FakeLagServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    frames: Arc<AtomicU64>,
    frame_wake: FrameWake,
    net: Option<JoinHandle<()>>,
}

impl FakeLagServer {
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
        let (connect_tx, _connects) = mpsc::sync_channel(8);
        let (_route_tx, route_rx) = mpsc::channel();
        let mut lobby = Lobby::new(8, connect_tx, route_rx);
        let (_reply_tx, reply_rx) = reply_queue(1);
        let (rcon_tx, _rcon_rx) = mpsc::sync_channel::<RconRequest>(RCON_QUEUE);
        let stop = Arc::new(AtomicBool::new(false));
        let filters: SharedFilters = Arc::default();
        let lag = gs_engine::net::LagCvars::shared();
        lag.set(100.0, 0.0, true);
        let frames = Arc::new(AtomicU64::new(0));
        let completed_frames = Arc::new(AtomicU64::new(0));
        let (frame_pass, _frame_pass_rx) = mpsc::sync_channel(1);
        let frame_wake = FrameWake::new().unwrap();
        // The load case drives exactly 1,000 pings/s, so limits cannot hide packet loss.
        let mut responder = Responder::new(info).with_rate(RateConfig {
            max_queries_sec: 100_000.0,
            max_queries_sec_global: 100_000.0,
            max_queries_window: 60.0,
        });
        let net_log: Sink = Arc::new(|_, _| {});
        let net_stop = Arc::clone(&stop);
        let net_filters = Arc::clone(&filters);
        let net_lag = Arc::clone(&lag);
        let net_frames = Arc::clone(&frames);
        let net_completed_frames = Arc::clone(&completed_frames);
        let net_wake = frame_wake.clone();
        let net = thread::spawn(move || {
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
        Self {
            addr,
            stop,
            frames,
            frame_wake,
            net: Some(net),
        }
    }

    fn frame(&self) {
        self.frames.fetch_add(1, Ordering::Release);
        self.frame_wake.notify();
    }

    fn warm_lag(&self) {
        // `NET_AdjustLag` converges at 200 ms/s, so this reaches fakelag 100 first.
        for _ in 0..60 {
            self.frame();
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for FakeLagServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.frame_wake.notify();
        if let Some(net) = self.net.take() {
            let _ = net.join();
        }
    }
}

fn receive_load(
    outstanding: &mut Vec<(usize, Instant, UdpSocket)>,
    free: &mut Vec<UdpSocket>,
    got: &mut Vec<(usize, u128)>,
) {
    let mut still_waiting = Vec::with_capacity(outstanding.len());
    let mut buf = [0; 1500];
    for (frame, at, client) in outstanding.drain(..) {
        match client.recv_from(&mut buf) {
            Ok(_) => {
                got.push((frame, at.elapsed().as_millis()));
                free.push(client);
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                still_waiting.push((frame, at, client));
            }
            Err(error) => panic!("UDP receive failed: {error}"),
        }
    }
    *outstanding = still_waiting;
}

#[test]
fn fake_lag_paces_a_udp_burst_like_reference_frames() {
    let server = FakeLagServer::start();
    server.warm_lag();
    let client = UdpSocket::bind("127.0.0.1:0").unwrap();
    client.set_nonblocking(true).unwrap();
    let sent = Instant::now();
    for _ in 0..20 {
        client
            .send_to(b"\xff\xff\xff\xffping\n", server.addr)
            .unwrap();
    }
    let mut times = Vec::new();
    let mut buf = [0; 1500];
    for _ in 0..40 {
        server.frame();
        thread::sleep(Duration::from_millis(10));
        while client.recv_from(&mut buf).is_ok() {
            times.push(sent.elapsed().as_millis());
        }
    }

    assert_eq!(times.len(), 20, "all delayed queries must be answered");
    let first = times[0] as i64;
    assert!(
        first >= 80,
        "fakelag 100 must delay the burst by about 100 ms: {times:?}"
    );
    // lagsim.py's transliteration of the original gives these offsets at 100 fps. One scheduling
    // frame either way is allowed; a bulk drain gives all zero offsets.
    let expected = [
        0, 10, 20, 30, 40, 50, 60, 80, 90, 90, 100, 100, 110, 110, 120, 120, 130, 130, 140, 140,
    ];
    for (got, want) in times.iter().zip(expected) {
        assert!(
            ((i64::try_from(*got).unwrap() - first) - want).abs() <= 20,
            "the original engine's frame spacing differs at {want} ms: {times:?}"
        );
    }
}

#[test]
fn fake_lag_load_stays_near_requested_delay_without_losing_the_steady_second() {
    let server = FakeLagServer::start();
    server.warm_lag();
    let mut free = Vec::new();
    let mut outstanding = Vec::new();
    let mut got = Vec::new();

    // Ten client pings per 10 ms is ordinary cl_cmdrate 100 traffic. Each pool socket carries
    // one outstanding ping, so a reply can be matched exactly even if an earlier UDP packet was
    // dropped; this is the live-probe arrangement too. The median margin is generous for CI.
    for frame in 0..300 {
        receive_load(&mut outstanding, &mut free, &mut got);
        for _ in 0..10 {
            let client = free.pop().unwrap_or_else(|| {
                let client = UdpSocket::bind("127.0.0.1:0").unwrap();
                client.set_nonblocking(true).unwrap();
                client
            });
            client
                .send_to(b"\xff\xff\xff\xffping\n", server.addr)
                .unwrap();
            outstanding.push((frame, Instant::now(), client));
        }
        server.frame();
        thread::sleep(Duration::from_millis(10));
        receive_load(&mut outstanding, &mut free, &mut got);
    }
    // Let the final 100 ms of delayed traffic leave, with a large scheduling margin.
    for _ in 0..50 {
        server.frame();
        thread::sleep(Duration::from_millis(10));
        receive_load(&mut outstanding, &mut free, &mut got);
    }

    let mut last_second = got
        .iter()
        .filter_map(|(frame, rtt)| (*frame >= 200 && *frame < 300).then_some(*rtt))
        .collect::<Vec<_>>();
    last_second.sort_unstable();
    assert_eq!(
        last_second.len(),
        1_000,
        "every last-second ping is answered"
    );
    assert!(
        last_second[last_second.len() / 2] <= 130,
        "fakelag 100 must settle near 100 ms: {last_second:?}"
    );
    let steady = got
        .iter()
        .filter(|(frame, _)| (150..250).contains(frame))
        .count();
    assert_eq!(
        steady, 1_000,
        "every ping from 1.5 s through 2.5 s is answered"
    );
}

#[test]
fn fake_lag_uses_every_one_millisecond_simulation_frame() {
    let server = FakeLagServer::start();
    server.warm_lag();
    let client = UdpSocket::bind("127.0.0.1:0").unwrap();
    client.set_nonblocking(true).unwrap();
    let sent = Instant::now();
    for _ in 0..20 {
        client
            .send_to(b"\xff\xff\xff\xffping\n", server.addr)
            .unwrap();
    }
    let mut times = Vec::new();
    let mut buf = [0; 1500];
    for _ in 0..250 {
        server.frame();
        thread::sleep(Duration::from_millis(1));
        while client.recv_from(&mut buf).is_ok() {
            times.push(sent.elapsed().as_millis());
        }
    }

    assert_eq!(times.len(), 20, "all delayed queries must be answered");
    assert!(times[0] >= 80, "fakelag must delay the burst: {times:?}");
    assert!(
        times.last().unwrap() - times[0] <= 40,
        "1000 Hz sim frames must not be collapsed into 10 ms polls: {times:?}"
    );

    // This mutation guard is part of the 1 kHz case, which already fails on the old fixed-poll
    // implementation. The review mutation that ignores simulation frames instead fails here.
    client
        .send_to(b"\xff\xff\xff\xffping\n", server.addr)
        .unwrap();
    // A fixed net-thread timer would consume and later release this packet. The original engine
    // calls SV_ReadPackets from a host frame, so without the next frame it must remain in the
    // kernel.
    thread::sleep(Duration::from_millis(150));
    assert!(
        matches!(
            client.recv_from(&mut buf),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock
        ),
        "lagged packets must wait for the next simulation frame"
    );
}
