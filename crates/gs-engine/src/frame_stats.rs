//! Frame-phase timing for `--stats`. Each tick is cut into four phases, and each phase
//! and the whole tick go into an HDR histogram in microseconds. The sim thread prints
//! the quantiles every 10 s and once more at exit.

use std::time::{Duration, Instant};

use hdrhistogram::Histogram;

use crate::log::{stderr_sink, Level, Sink};

/// The phases of one tick, in order. They are consecutive, so their sum is the tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickPhase {
    /// The read pass: every client's inbox and usercmds.
    Net,
    /// From the end of the read to the start of the build: the drain, the prepare pass
    /// (the game's per-client calls) and the net-info refresh.
    Sim,
    /// The build of every due datagram.
    Snapshot,
    /// The send pass, in slot order.
    Send,
}

const PHASES: [TickPhase; 4] = [
    TickPhase::Net,
    TickPhase::Sim,
    TickPhase::Snapshot,
    TickPhase::Send,
];

/// How often the sim thread prints the quantiles.
const REPORT_EVERY: Duration = Duration::from_secs(10);

/// Quantiles of one histogram, in microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Quantiles {
    pub mean: u64,
    pub p50: u64,
    pub p99: u64,
    pub max: u64,
}

pub struct FrameStats {
    phases: [Histogram<u64>; 4],
    tick: Histogram<u64>,
    frame_start: Instant,
    mark: Instant,
    next_report: Instant,
    log: Sink,
}

impl FrameStats {
    /// Prints to stderr until `with_log` sets the server's sink.
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            phases: PHASES.map(|_| histogram()),
            tick: histogram(),
            frame_start: now,
            mark: now,
            next_report: now + REPORT_EVERY,
            log: stderr_sink(),
        }
    }

    /// Sends the quantile lines to `log`.
    pub fn with_log(mut self, log: Sink) -> Self {
        self.log = log;
        self
    }

    /// Starts a tick. The first phase is timed from here.
    pub fn begin(&mut self) {
        let now = Instant::now();
        self.frame_start = now;
        self.mark = now;
    }

    /// Ends the phase that started at the previous mark.
    pub fn lap(&mut self, phase: TickPhase) {
        let now = Instant::now();
        self.record(phase, now - self.mark);
        self.mark = now;
    }

    /// Ends the tick: records the whole tick and prints the quantiles when they are due.
    pub fn end_tick(&mut self) {
        let now = Instant::now();
        self.tick.saturating_record(micros(now - self.frame_start));
        if now >= self.next_report {
            self.print("10s");
            self.next_report = now + REPORT_EVERY;
        }
    }

    /// Records one phase duration. `lap` calls this with the clock's reading.
    pub fn record(&mut self, phase: TickPhase, took: Duration) {
        self.phases[phase as usize].saturating_record(micros(took));
    }

    pub fn phase(&self, phase: TickPhase) -> Quantiles {
        quantiles(&self.phases[phase as usize])
    }

    pub fn tick(&self) -> Quantiles {
        quantiles(&self.tick)
    }

    /// Ticks recorded so far.
    pub fn ticks(&self) -> u64 {
        self.tick.len()
    }

    /// Prints one line with the tick's and each phase's p50, p99 and max.
    pub fn print(&self, when: &str) {
        let mut line = format!("tinyhlds: stats {when} ticks={}", self.ticks());
        let mut field = |name: &str, q: Quantiles| {
            line.push_str(&format!(
                " {name}_mean_us={} {name}_p50_us={} {name}_p99_us={} {name}_max_us={}",
                q.mean, q.p50, q.p99, q.max
            ));
        };
        field("tick", self.tick());
        for phase in PHASES {
            field(phase_name(phase), self.phase(phase));
        }
        (self.log)(Level::Diag, &line);
    }
}

impl Default for FrameStats {
    fn default() -> Self {
        Self::new()
    }
}

fn histogram() -> Histogram<u64> {
    // 1 us to 1 minute. `saturating_record` never resizes: it cuts a value to the range.
    Histogram::new_with_bounds(1, 60_000_000, 3).expect("valid histogram bounds")
}

/// A duration in whole microseconds, at least 1 so a fast phase is still counted.
fn micros(d: Duration) -> u64 {
    (d.as_micros() as u64).max(1)
}

fn quantiles(h: &Histogram<u64>) -> Quantiles {
    if h.is_empty() {
        return Quantiles::default();
    }
    Quantiles {
        mean: h.mean() as u64,
        p50: h.value_at_quantile(0.50),
        p99: h.value_at_quantile(0.99),
        max: h.max(),
    }
}

fn phase_name(phase: TickPhase) -> &'static str {
    match phase {
        TickPhase::Net => "net",
        TickPhase::Sim => "sim",
        TickPhase::Snapshot => "snapshot",
        TickPhase::Send => "send",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histograms_report_the_recorded_durations() {
        let mut stats = FrameStats::new();
        // The net phase sees 1 to 100 us, one per tick.
        for us in 1..=100u64 {
            stats.record(TickPhase::Net, Duration::from_micros(us));
        }
        let net = stats.phase(TickPhase::Net);
        assert_eq!(net.p50, 50);
        assert_eq!(net.p99, 99);
        assert_eq!(net.max, 100);
        // A phase with nothing recorded reads as zeros.
        assert_eq!(stats.phase(TickPhase::Send), Quantiles::default());
    }

    /// A slow phase reads as its real length, to three digits.
    #[test]
    fn a_slow_phase_is_not_cut_off() {
        let mut stats = FrameStats::new();
        stats.record(TickPhase::Net, Duration::from_millis(300));
        let net = stats.phase(TickPhase::Net);
        assert!((300_000..301_000).contains(&net.max), "{net:?}");
    }

    #[test]
    fn the_tick_is_recorded_on_its_own() {
        let mut stats = FrameStats::new();
        stats.begin();
        stats.lap(TickPhase::Net);
        stats.lap(TickPhase::Sim);
        stats.lap(TickPhase::Snapshot);
        stats.lap(TickPhase::Send);
        stats.end_tick();
        assert_eq!(stats.ticks(), 1);
        assert!(stats.tick().max >= 1);
    }
}
