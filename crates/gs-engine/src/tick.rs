//! The clock of the simulation: the main loop of the dedicated launcher.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The time between two looks of the launcher at the clock: its sleep of a millisecond and the time
/// Linux takes to wake it, measured.
const LOOK: Duration = Duration::from_micros(1_077);
/// How much longer than asked a sleep lasts.
const WAKE: Duration = Duration::from_micros(90);

/// The end of a precise wait, which reads the clock without a sleep.
/// A sleep on Linux ends 70 microseconds late, 86 in the worst of a hundred, measured. One on
/// Windows ends up to half a millisecond late, and one below that lasts as long.
const POLL: Duration = Duration::from_micros(if cfg!(target_os = "linux") {
    100
} else if cfg!(windows) {
    1_000
} else {
    500
});

/// The longest sleep in one piece, so that a stop does not wait for a long frame.
const STOP_LOOK: Duration = Duration::from_millis(50);

/// The host clock, `realtime`. It starts at 1 and outlives the maps. A double, so no
/// `sys_timescale` can break it.
#[derive(Debug, Clone, Copy)]
pub struct HostClock {
    /// When `time` was last moved, in real time.
    pub real: Instant,
    pub time: f64,
}

impl HostClock {
    pub fn new(real: Instant) -> Self {
        Self { real, time: 1.0 }
    }

    /// Goes on to the real time `now`, `scale` times as fast.
    pub fn advance(&mut self, now: Instant, scale: f32) {
        let passed = now.saturating_duration_since(self.real);
        self.real = now;
        self.time += f64::from(scale) * passed.as_secs_f64();
    }
}

/// What tells the sleep of `-pingboost 3` that a datagram came in and no frame has read it,
/// which is when the `select` of NET_Sleep_Timeout finds the server socket readable.
#[derive(Default)]
pub struct PacketBell {
    /// Set by a ticker that listens, so that without `-pingboost 3` the packet worker takes no
    /// lock.
    on: AtomicBool,
    waiting: Mutex<bool>,
    came: Condvar,
}

impl PacketBell {
    /// Says that a datagram came in.
    pub fn ring(&self) {
        if self.on.load(Ordering::Relaxed) {
            *self.waiting.lock().unwrap_or_else(PoisonError::into_inner) = true;
            self.came.notify_one();
        }
    }

    /// Sleeps for `time`, or until a datagram waits.
    fn sleep(&self, time: Duration) {
        let waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        drop(self.came.wait_timeout_while(waiting, time, |came| !*came));
    }

    #[cfg(test)]
    pub(crate) fn waiting(&self) -> bool {
        *self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The frame reads what came in.
    fn read(&self) {
        *self.waiting.lock().unwrap_or_else(PoisonError::into_inner) = false;
    }
}

/// The state NET_Sleep_Timeout keeps between calls: which of them listen to the socket.
struct NetSleep {
    bell: Arc<PacketBell>,
    fps: i32,
    /// What Sys_FloatTime counts from.
    started: Instant,
    last_time: i32,
    frames: i32,
    stagger: i32,
}

impl NetSleep {
    /// One call at `now` seconds: whether a packet ends its sleep. From two whole seconds
    /// after the last time, the next `fps` calls listen, but for every `fps / 100 + 1`th.
    fn listens(&mut self, now: i32) -> bool {
        if self.last_time == 0 {
            self.last_time = now;
        } else if now.wrapping_sub(self.last_time) > 1 {
            self.last_time = now;
            self.frames = self.fps;
            self.stagger = self.fps / 100 + 1;
        }
        let listens = self.frames > 0 && self.frames % self.stagger != 0;
        self.frames = self.frames.saturating_sub(1);
        listens
    }
}

/// The look of a launcher with `-pingboost 3`, whose sleep is NET_Sleep_Timeout: a thousandth of a
/// second divided into `sys_ticrate`, in whole milliseconds, and one microsecond above 1000. None
/// where the original divides by zero.
pub fn net_sleep_look(ticrate: f32) -> Option<Duration> {
    let fps = ticrate as i32;
    let millis = 1000i32.checked_div(fps)?;
    let micros = u64::try_from(millis * 1000).unwrap_or(0).max(1);
    Some(Duration::from_micros(micros) + WAKE)
}

pub struct Ticker {
    period: Duration,
    /// The time between two looks at the clock.
    look: Duration,
    /// Ends each wait on time instead of at a look of the launcher, at the cost of a busier
    /// core. The launcher takes a look for every frame on top of its work, which gives fewer
    /// frames than asked.
    pub precise: bool,
    last: Instant,
    /// With `-pingboost 3`: each look is one call of NET_Sleep_Timeout.
    net: Option<NetSleep>,
}

impl Ticker {
    pub fn new(period: Duration) -> Self {
        #[cfg(windows)]
        crate::win::fine_timer();
        Self {
            period,
            look: LOOK,
            precise: false,
            last: Instant::now(),
            net: None,
        }
    }

    /// When the last wait ended.
    pub fn last(&self) -> Instant {
        self.last
    }

    /// Changes the least time between two frames.
    pub fn set_period(&mut self, period: Duration) {
        self.period = period;
    }

    /// Takes the look of `-pingboost 3`, or the launcher's own.
    pub fn set_look(&mut self, look: Option<Duration>) {
        self.look = look.unwrap_or(LOOK);
    }

    /// Lets the packets that `bell` tells of end the sleep of `-pingboost 3`. `fps` is
    /// `(int)sys_ticrate`, and None without the option.
    pub fn set_net_sleep(&mut self, fps: Option<i32>, bell: &Arc<PacketBell>) {
        let Some(fps) = fps else {
            self.net = None;
            return;
        };
        bell.on.store(true, Ordering::Relaxed);
        let net = self.net.get_or_insert_with(|| NetSleep {
            bell: Arc::clone(bell),
            fps,
            started: Instant::now(),
            last_time: 0,
            frames: 0,
            stagger: 1,
        });
        net.fps = fps;
    }

    /// How long to sleep when the frame is due in `left`: until the look that starts it.
    fn until_look(&self, left: Duration) -> Duration {
        let looks = left.as_nanos().div_ceil(self.look.as_nanos()).max(1);
        left.max((self.look * looks as u32).saturating_sub(WAKE))
    }

    /// Waits until the launcher would see that `period` has passed since the last frame began.
    /// So a frame comes up to a look late, and a slow frame moves the later ones. The launcher
    /// wakes for every look; this sleeps once, until the look that starts the frame.
    /// Returns how late the frame is. None once `stop` says so, which a long wait asks often.
    pub fn wait(&mut self, stop: impl Fn() -> bool) -> Option<Duration> {
        while !stop() {
            let left = self.period.saturating_sub(self.last.elapsed());
            if let (Some(net), false) = (&mut self.net, self.precise) {
                // One call a look, so that the calls that listen are those of the launcher.
                let time = self.look.saturating_sub(WAKE);
                if net.listens(net.started.elapsed().as_secs() as i32) {
                    net.bell.sleep(time);
                } else {
                    std::thread::sleep(time);
                }
            } else if left > STOP_LOOK {
                std::thread::sleep(STOP_LOOK);
                continue;
            } else if self.precise {
                // A sleep on macOS lasts half as long again as asked, measured, so one of the
                // whole wait could go past the end. Within `POLL` the loop only reads the clock.
                let nap = left.saturating_sub(POLL).min(left * 3 / 5);
                if !nap.is_zero() {
                    std::thread::sleep(nap);
                }
            } else {
                std::thread::sleep(self.until_look(left));
            }
            let now = Instant::now();
            let passed = now.duration_since(self.last);
            if passed >= self.period {
                self.last = now;
                if let Some(net) = &self.net {
                    net.bell.read();
                }
                return Some(passed - self.period);
            }
        }
        None
    }
}

/// Pins the calling thread to one CPU core.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn pin_to_core(core: usize) -> io::Result<()> {
    // SAFETY: cpu_set_t is plain data; zeroed is a valid empty set. sched_setaffinity
    // reads it for the size we pass and only touches the calling thread (pid 0).
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_ZERO(&mut set);
        libc::CPU_SET(core, &mut set);
        if libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set) != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Pins the calling thread to one CPU core.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn pin_to_core(_core: usize) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "core pinning needs Linux or Android",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net_sleep(fps: i32) -> NetSleep {
        NetSleep {
            bell: Arc::default(),
            fps,
            started: Instant::now(),
            last_time: 0,
            frames: 0,
            stagger: 1,
        }
    }

    /// numFrames and staggerFrames.
    #[test]
    fn net_sleep_listens_for_a_ticrate_of_calls_after_two_seconds() {
        let mut net = net_sleep(200);
        assert!(!net.listens(1) && !net.listens(2), "nothing set yet");
        let calls: Vec<bool> = (0..202).map(|_| net.listens(3)).collect();
        // Frames 200 down to 1 with a stagger of 3, then none.
        let want: Vec<bool> = (0..202)
            .map(|i| 200 - i > 0 && (200 - i) % 3 != 0)
            .collect();
        assert_eq!(calls, want);
        assert!(!net.listens(4), "one second is not enough");
        assert!(net.listens(5));
    }

    #[test]
    fn a_packet_ends_a_listening_sleep_and_no_other() {
        let wait = |listening: bool| {
            let bell: Arc<PacketBell> = Arc::default();
            let mut ticker = Ticker::new(Duration::from_millis(1));
            ticker.set_look(Some(Duration::from_millis(400)));
            ticker.set_net_sleep(Some(100), &bell);
            if listening {
                let net = ticker.net.as_mut().unwrap();
                (net.frames, net.stagger) = (1, 2);
            }
            let ringer = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(20));
                bell.ring();
            });
            let began = Instant::now();
            ticker.wait(|| false).unwrap();
            ringer.join().unwrap();
            began.elapsed()
        };
        let heard = wait(true);
        assert!(heard < Duration::from_millis(300), "{heard:?}");
        let unheard = wait(false);
        assert!(unheard >= Duration::from_millis(390), "{unheard:?}");
    }

    /// NET_Sleep_Timeout sleeps (1000 / (int)sys_ticrate) * 1000 microseconds, at least one.
    #[test]
    fn pingboost_3_sleeps_a_thousandth_of_the_ticrate() {
        for (ticrate, micros) in [
            (100.0, 10_000),
            (300.5, 3_000),
            (1000.0, 1_000),
            (1001.0, 1),
            (-5.0, 1),
        ] {
            let want = Some(Duration::from_micros(micros) + WAKE);
            assert_eq!(net_sleep_look(ticrate), want, "{ticrate}");
        }
        assert_eq!(net_sleep_look(0.5), None);
        // At sys_ticrate 100 one sleep reaches the frame; the launcher's own sleep takes ten.
        let mut t = Ticker::new(Duration::from_micros(9_901));
        let ten = t.until_look(t.period);
        t.set_look(net_sleep_look(100.0));
        let one = t.until_look(t.period);
        assert_eq!(one, Duration::from_micros(10_000));
        assert!(ten > Duration::from_micros(10_600), "{ten:?}");
    }

    /// A client with 20 updates a second gets one every 5 frames only when no frame is
    /// shorter than the period.
    #[test]
    fn a_frame_is_never_shorter_than_the_period() {
        let period = Duration::from_millis(5);
        let mut t = Ticker::new(period);
        std::thread::sleep(Duration::from_millis(8));
        t.wait(|| false);
        let late = Instant::now();
        t.wait(|| false);
        assert!(
            late.elapsed() + Duration::from_millis(1) > period,
            "{:?}",
            late.elapsed()
        );
    }

    #[test]
    fn ticks_arrive_at_the_requested_rate() {
        let mut t = Ticker::new(Duration::from_millis(5));
        let start = Instant::now();
        for _ in 0..20 {
            t.wait(|| false);
        }
        let elapsed = start.elapsed();
        // 20 ticks at 200 Hz is 100 ms; allow generous slack for a loaded CI host.
        assert!(elapsed >= Duration::from_millis(95), "{elapsed:?}");
        assert!(elapsed < Duration::from_millis(400), "{elapsed:?}");
    }

    /// Some waits, the shortest first.
    fn waits(period: Duration, precise: bool) -> Vec<Duration> {
        let mut t = Ticker::new(period);
        t.precise = precise;
        let wait = |_| {
            let start = Instant::now();
            t.wait(|| false);
            start.elapsed()
        };
        let mut waits: Vec<_> = (0..50).map(wait).collect();
        waits.sort_unstable();
        waits
    }

    /// The work of a frame is part of its period, where the launcher adds a look to it.
    #[test]
    fn a_precise_wait_holds_the_rate_with_work_in_the_frames() {
        let period = Duration::from_millis(1);
        let run = || {
            let mut t = Ticker::new(period);
            t.precise = true;
            let start = Instant::now();
            for _ in 0..50 {
                let work = Instant::now();
                while work.elapsed() < Duration::from_micros(400) {
                    std::hint::spin_loop();
                }
                t.wait(|| false);
            }
            start.elapsed()
        };
        let best = (0..10).map(|_| run()).min().expect("some runs");
        assert!(best >= period * 50, "{best:?}");
        // With the launcher's looks: 50 times 0.4 ms of work and 0.987 ms of sleep, 69 ms.
        assert!(best < Duration::from_millis(60), "{best:?}");
    }

    #[test]
    fn a_precise_wait_ends_on_time_at_any_rate() {
        for period in [2_000, 3_333, 10_000].map(Duration::from_micros) {
            let wait = waits(period, true)[25];
            assert!(wait < period + Duration::from_micros(50), "{wait:?}");
        }
    }

    /// The frame times of the launcher, at high rates too: ten looks for 9.9 ms, two for more
    /// than one look, and one with no limit. Each ends `WAKE` early, which the wake makes up for.
    #[test]
    fn other_waits_end_at_a_look_of_the_launcher() {
        for (period, at_least) in [(9_900, 10_680), (1_500, 2_064), (999, 987), (0, 987)] {
            let wait = waits(Duration::from_micros(period), false)[0];
            assert!(
                wait >= Duration::from_micros(at_least),
                "{period} us: {wait:?}"
            );
        }
    }
}
