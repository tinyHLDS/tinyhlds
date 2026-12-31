//! The network while no map runs: rcon works, and nothing else gets an answer.

use std::io;
use std::net::UdpSocket;
use std::time::Instant;

use crate::cmd::{Args, Console, Env};
use crate::connectionless::{read_string_line, Challenges};
use crate::ipfilter::{self, SharedFilters};
use crate::log::Sink;
use crate::net::{self, Outgoing, RecvBatch, SplitSeq, BATCH};
use crate::rcon::{self, Rcon, RconRequest};
use crate::signon::HostStatsSampler;
use crate::tick::HostClock;
use gs_hooks::surface::CvarRef;

/// What the server keeps from its start to the first map. The running server goes on with it,
/// so a challenge and the failed rcon passwords stay valid, and a ban lasts as long as it must.
pub struct Idle {
    /// When the program started.
    pub start: Instant,
    pub clock: HostClock,
    pub challenges: Challenges,
    pub rcon: Rcon,
    /// The static Host_UpdateStats sampler, retained through maps and idle periods.
    pub host_stats: HostStatsSampler,
    /// The last process frame's duration, which `stats` turns into FPS.
    pub host_frametime: f64,
    /// `oldrealtime`, measured in the scaled host clock as Host_FilterTime does.
    last_frame: f64,
    /// The process-wide NET_SendLong sequence, retained across idle and map states.
    pub(crate) seq: SplitSeq,
}

impl Default for Idle {
    fn default() -> Self {
        let start = Instant::now();
        Self {
            start,
            clock: HostClock::new(start),
            challenges: Challenges::new(),
            rcon: Rcon::default(),
            host_stats: HostStatsSampler::default(),
            host_frametime: 0.0,
            last_frame: 1.0,
            seq: SplitSeq::default(),
        }
    }
}

impl Idle {
    /// Restores the process-wide state that a server map leaves behind.
    pub fn resume(
        start: Instant,
        clock: HostClock,
        challenges: Challenges,
        rcon: Rcon,
        host_stats: HostStatsSampler,
        host_frametime: f64,
        seq: SplitSeq,
    ) -> Self {
        let last_frame = clock.time;
        Self {
            start,
            clock,
            challenges,
            rcon,
            host_stats,
            host_frametime,
            last_frame,
            seq,
        }
    }

    /// Advances one process frame. CPU and uptime retain real monotonic time, while the frame
    /// duration is `host_frametime`: the scaled, 0.25-second-clamped host clock delta.
    pub fn advance(&mut self, now: Instant, scale: f32) {
        self.clock.advance(now, scale);
        let delta = self.clock.time - self.last_frame;
        self.last_frame = self.clock.time;
        self.host_frametime = delta.min(0.25);
    }

    /// Waits up to `wait_ms` for packets and answers them. No query limit applies here.
    pub fn poll(
        &mut self,
        sock: &UdpSocket,
        wait_ms: i32,
        filters: &SharedFilters,
        env: &mut Env,
        console: &mut Console,
        log: &Sink,
    ) -> io::Result<()> {
        let mut batch = RecvBatch::new(BATCH);
        let developer = env.cvars.float(CvarRef::Name("developer")) != 0.0;
        let show_packets = developer && env.cvars.float(CvarRef::Name("net_showpackets")) == 4.0;
        let received = match net::recv_batch(sock, &mut batch, wait_ms) {
            Ok(received) => received,
            Err(error) => {
                net::report_receive_error(log, developer, &error);
                if wait_ms > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(wait_ms as u64));
                }
                return Ok(());
            }
        };
        if received == 0 {
            return Ok(());
        }
        let mut out: Vec<Outgoing> = Vec::new();
        let mut args = Args::default();
        let clock = self.clock.time;
        for (from, data) in batch.iter() {
            let ip = *from.ip();
            if let Some(reason) = net::server_refuses_datagram(data) {
                net::report_datagram_drop(log, developer, from, reason);
                continue;
            }
            if ipfilter::lock(filters).filter_packet(ip.octets(), clock) {
                out.push(Outgoing {
                    to: from,
                    data: ipfilter::ban_reply(),
                });
                continue;
            }
            let Some(body) = data.strip_prefix(&[0xff; 4]) else {
                continue;
            };
            args.tokenize(read_string_line(body));
            if let Some(challenge) = rcon::rcon_challenge(&args) {
                let request = RconRequest {
                    from,
                    body: body.to_vec(),
                    challenge_ok: self.challenges.matches(ip, challenge),
                    connects: 0,
                };
                let mut replies = Vec::new();
                self.rcon
                    .run(&request, clock, env, console, log, &mut replies);
                for reply in replies {
                    net::frame_owned_with_log(&mut self.seq, reply, &mut out, show_packets, log);
                }
            } else if let Some(reply) = self.challenges.answer_rcon(ip, &args) {
                // Without a map g_psv is not active, so `getchallenge` goes unanswered.
                // NET_SendLong framing handles this reply like every other outbound packet.
                net::frame_with_log(&mut self.seq, from, &reply, &mut out, show_packets, log);
            }
        }
        if !out.is_empty() {
            let sent = net::send_batch(sock, &out);
            net::report_send_errors(log, &sent);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cvars::Cvars;
    use std::net::{Ipv4Addr, SocketAddrV4};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    use std::time::Instant;

    #[test]
    fn idle_frame_time_uses_the_scaled_clock_and_clamps() {
        let mut idle = Idle::default();
        let start = idle.clock.real;
        idle.advance(start + Duration::from_millis(100), 2.0);
        assert_eq!(idle.host_frametime, idle.clock.time - 1.0);
        idle.advance(start + Duration::from_secs(1), 2.0);
        assert_eq!(idle.host_frametime, 0.25);
    }

    #[test]
    fn split_sequence_survives_idle_resume() {
        let mut idle = Idle::default();
        let to = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 27015);
        let mut out = Vec::new();
        crate::net::frame(
            &mut idle.seq,
            to,
            &[0; crate::net::MAX_ROUTEABLE_PACKET + 1],
            &mut out,
        );
        assert_eq!(&out[0].data[4..8], &2_i32.to_le_bytes());

        let mut resumed = Idle::resume(
            idle.start,
            idle.clock,
            idle.challenges,
            idle.rcon,
            idle.host_stats,
            idle.host_frametime,
            idle.seq,
        );
        out.clear();
        crate::net::frame(
            &mut resumed.seq,
            to,
            &[0; crate::net::MAX_ROUTEABLE_PACKET + 1],
            &mut out,
        );
        assert_eq!(&out[0].data[4..8], &3_i32.to_le_bytes());
    }

    #[test]
    fn idle_uses_developer_and_net_showpackets_for_split_diagnostics() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client
            .set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let to = server.local_addr().unwrap();
        let filters = Arc::default();
        let mut idle = Idle::default();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&lines);
        let log: Sink = Arc::new(move |_, line| captured.lock().unwrap().push(line.to_owned()));

        let mut cvars = Cvars::engine();
        cvars.set_string(CvarRef::Name("rcon_password"), "secret");
        cvars.set_string(CvarRef::Name("net_showpackets"), "4");
        for i in 0..80 {
            cvars.register(&format!("idle_split_{i:02}"), &"x".repeat(80), 0);
        }
        let mut text = String::new();
        let mut env = Env {
            cvars: &mut cvars,
            files: None,
            out: &mut text,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        let mut console = Console::new();

        let challenge = |idle: &mut Idle, env: &mut Env, console: &mut Console| {
            client
                .send_to(b"\xff\xff\xff\xffchallenge rcon\n", to)
                .unwrap();
            idle.poll(&server, 10, &filters, env, console, &log)
                .unwrap();
            let mut reply = [0; 1400];
            let (len, _) = client.recv_from(&mut reply).unwrap();
            let text = String::from_utf8_lossy(&reply[4..len]);
            text.strip_prefix("challenge rcon ")
                .and_then(|text| text.strip_suffix("\n\0"))
                .unwrap()
                .to_owned()
        };
        let rcon = |challenge: &str, idle: &mut Idle, env: &mut Env, console: &mut Console| {
            let mut request = vec![0xff; 4];
            request.extend_from_slice(format!("rcon {challenge} secret cvarlist\n").as_bytes());
            client.send_to(&request, to).unwrap();
            idle.poll(&server, 10, &filters, env, console, &log)
                .unwrap();
            let mut reply = [0; 2048];
            while client.recv_from(&mut reply).is_ok() {}
        };

        env.cvars.set_string(CvarRef::Name("developer"), "0");
        let challenge = challenge(&mut idle, &mut env, &mut console);
        rcon(&challenge, &mut idle, &mut env, &mut console);
        assert!(
            !lines
                .lock()
                .unwrap()
                .iter()
                .any(|line| line.starts_with("Sending split ")),
            "net_showpackets needs developer"
        );

        lines.lock().unwrap().clear();
        env.cvars.set_string(CvarRef::Name("developer"), "1");
        rcon(&challenge, &mut idle, &mut env, &mut console);
        assert!(
            lines
                .lock()
                .unwrap()
                .iter()
                .any(|line| line.starts_with("Sending split ")),
            "developer net_showpackets 4 must report each split reply"
        );
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn a_lasting_receive_error_is_paced_by_the_idle_wait() {
        // A device is no socket, so every receive fails with ENOTSOCK. Closing a real socket
        // would leave its descriptor number for a test running beside this one to reuse.
        let device = std::fs::File::open("/dev/null").unwrap();
        let socket = UdpSocket::from(std::os::fd::OwnedFd::from(device));
        let lines = Arc::new(Mutex::new(Vec::new()));
        let captured = Arc::clone(&lines);
        let log: Sink = Arc::new(move |_, line| captured.lock().unwrap().push(line.to_owned()));
        let filters = Arc::default();
        let mut idle = Idle::default();
        let mut cvars = Cvars::engine();
        let mut text = String::new();
        let mut env = Env {
            cvars: &mut cvars,
            files: None,
            out: &mut text,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        let mut console = Console::new();
        let until = Instant::now() + Duration::from_millis(105);
        while Instant::now() < until {
            idle.poll(&socket, 10, &filters, &mut env, &mut console, &log)
                .unwrap();
        }
        assert!(
            lines.lock().unwrap().len() <= 12,
            "a lasting error must be attempted at most once per 10 ms idle wait"
        );
    }
}
