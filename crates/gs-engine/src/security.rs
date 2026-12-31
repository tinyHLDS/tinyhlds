//! The limits on what one client may send: how many movement and text commands in a time, and
//! how far the time of its commands may run away from the time of the server.

use crate::cvars::{engine_cvar, Cvars};
use gs_hooks::surface::{CvarHandle, CvarRef};

/// Rates are averaged over at least this many seconds.
const AVERAGE_PERIOD: f64 = 0.5;
/// A burst counts over at least this many seconds, as a short time gives too high a rate.
const MIN_BURST_PERIOD: f64 = 0.2;

/// MAX_EX_INTERP and MAX_EX_INTERP_SPECTATOR in milliseconds.
const MAX_LERP_MSEC: i16 = 100;
const MAX_LERP_MSEC_PROXY: i16 = 200;

/// The float of an engine cvar, which is found while compiling.
macro_rules! cvar {
    ($cvars:expr, $name:literal) => {{
        const CVAR: CvarHandle = engine_cvar($name);
        $cvars.float(CvarRef::Handle(CVAR))
    }};
}

/// A client went past a limit and has to go.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Abuse {
    /// What the player is told: `Kicked for` or `Banned for` this.
    pub what: &'static str,
    pub rate: f64,
    /// The ban in minutes: 0 is for ever, and below 0 there is none.
    pub minutes: f32,
}

/// Which commands a [`CommandRate`] counts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Counted {
    Moves,
    Strings,
}

/// How fast one client sends one kind of command.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CommandRate {
    average: f32,
    current: u32,
}

impl CommandRate {
    /// Counts `commands` more. `last_check` is the time of the last [`CommandRate::frame`].
    pub fn issued(
        &mut self,
        kind: Counted,
        commands: u32,
        cvars: &Cvars,
        active: bool,
        since_check: f64,
    ) -> Result<(), Abuse> {
        self.current = self.current.saturating_add(commands);
        let max = match kind {
            Counted::Moves => cvar!(cvars, "sv_tinyhlds_movecmdrate_max_burst"),
            Counted::Strings => cvar!(cvars, "sv_tinyhlds_stringcmdrate_max_burst"),
        };
        if !active || max <= 0.0 {
            return Ok(());
        }
        // A `sys_timescale` can make the clock a NaN. That passes every limit, as in the original.
        let since_check = if since_check < MIN_BURST_PERIOD {
            MIN_BURST_PERIOD
        } else {
            since_check
        };
        let rate = f64::from(self.current) / since_check;
        if rate <= f64::from(max) || rate.is_nan() {
            return Ok(());
        }
        let (what, minutes) = match kind {
            Counted::Moves => (
                "move commands flooding (burst)",
                cvar!(cvars, "sv_tinyhlds_movecmdrate_burst_punish"),
            ),
            Counted::Strings => (
                "string commands flooding (burst)",
                cvar!(cvars, "sv_tinyhlds_stringcmdrate_burst_punish"),
            ),
        };
        Err(Abuse {
            what,
            rate,
            minutes,
        })
    }

    /// Takes the commands of the last `dt` seconds into the average.
    pub fn average(
        &mut self,
        kind: Counted,
        cvars: &Cvars,
        active: bool,
        dt: f64,
    ) -> Result<(), Abuse> {
        let current = f64::from(std::mem::take(&mut self.current));
        self.average = (2.0 * f64::from(self.average) / 3.0 + current / dt / 3.0) as f32;
        let max = match kind {
            Counted::Moves => cvar!(cvars, "sv_tinyhlds_movecmdrate_max_avg"),
            Counted::Strings => cvar!(cvars, "sv_tinyhlds_stringcmdrate_max_avg"),
        };
        if !active || max <= 0.0 || self.average <= max || self.average.is_nan() {
            return Ok(());
        }
        let (what, minutes) = match kind {
            Counted::Moves => (
                "move commands flooding (Avg)",
                cvar!(cvars, "sv_tinyhlds_movecmdrate_avg_punish"),
            ),
            Counted::Strings => (
                "string commands flooding (Avg)",
                cvar!(cvars, "sv_tinyhlds_stringcmdrate_avg_punish"),
            ),
        };
        Err(Abuse {
            what,
            rate: f64::from(self.average),
            minutes,
        })
    }
}

/// When the average rates were last taken. One clock serves both kinds of command, as both are
/// always taken together.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RateClock {
    last_check: f64,
}

impl RateClock {
    pub fn since(&self, realtime: f64) -> f64 {
        realtime - self.last_check
    }

    /// The seconds to average over, once enough have passed.
    pub fn due(&mut self, realtime: f64) -> Option<f64> {
        let dt = self.since(realtime);
        if dt < AVERAGE_PERIOD {
            return None;
        }
        self.last_check = realtime;
        Some(dt)
    }
}

/// What becomes of one movement command.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum CmdVerdict {
    Run,
    Skip,
    Drop(Abuse),
}

/// The parts of a movement command that the limits read.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CmdTiming {
    pub msec: u8,
    pub lerp_msec: i16,
}

/// Compares the time of one client's movement commands with the time of the server.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CmdTimeLimiter {
    ticks_this_frame: u32,
    null_streak: u32,
    /// Where the client's commands have got to, in milliseconds of the server's clock.
    msec_time: u64,
    last_update: u64,
    avg_msec: f64,
    avg_server_time: f64,
    stable_msec: f64,
    samples: u64,
    speedhack_warnings: u32,
    slowmo_warnings: u32,
}

impl CmdTimeLimiter {
    /// A new frame, in which the client may send as many commands again.
    pub fn frame(&mut self) {
        self.ticks_this_frame = 0;
    }

    pub fn check(
        &mut self,
        cvars: &Cvars,
        realtime: f64,
        proxy: bool,
        cmd: CmdTiming,
    ) -> CmdVerdict {
        let max_ticks = cvar!(cvars, "sv_tinyhlds_movecmd_max_ticks");
        if max_ticks > 0.0 {
            if self.ticks_this_frame >= max_ticks as u32 {
                return CmdVerdict::Skip;
            }
            self.ticks_this_frame += 1;
        }

        // A very fast client may send a few commands of no time, but not many in a row.
        let max_streak = cvar!(cvars, "sv_tinyhlds_movecmd_max_null_streak");
        if max_streak > 0.0 {
            if cmd.msec == 0 {
                self.null_streak = self.null_streak.saturating_add(1);
                if self.null_streak > max_streak as u32 {
                    return CmdVerdict::Skip;
                }
            } else {
                self.null_streak = 0;
            }
        }

        if cvar!(cvars, "sv_tinyhlds_movecmd_clamp_interp") > 0.0 {
            let max = if proxy {
                MAX_LERP_MSEC_PROXY
            } else {
                MAX_LERP_MSEC
            };
            if !(0..=max).contains(&cmd.lerp_msec) {
                return CmdVerdict::Skip;
            }
        }

        let window = cvar!(cvars, "sv_tinyhlds_movecmdtime_samples");
        if window <= 0.0 {
            return CmdVerdict::Run;
        }
        let now = (realtime * 1000.0) as u64;
        let msec = u64::from(cmd.msec);
        if self.msec_time == 0 {
            self.msec_time = now;
        }
        if self.last_update == 0 {
            self.last_update = now;
        }
        self.msec_time = self.msec_time.wrapping_add(msec);
        if self.samples < window as u64 {
            self.avg_msec += f64::from(cmd.msec);
            self.avg_server_time += now.wrapping_sub(self.last_update) as f64;
            self.samples += 1;
        } else {
            let window = (window as u64) as f64;
            self.avg_msec /= window;
            self.avg_server_time /= window;
            self.samples = 0;
        }
        self.last_update = now;

        // How far the client is ahead, and how much faster its time runs.
        let ahead = time_difference(now, self.msec_time) * 1000.0;
        let ratio = if self.avg_msec != 0.0 && self.avg_server_time != 0.0 {
            self.avg_msec / self.avg_server_time
        } else {
            0.0
        };
        let max_scale = f64::from(cvar!(cvars, "sv_tinyhlds_movecmdtime_max_scale"));
        let min_scale = f64::from(cvar!(cvars, "sv_tinyhlds_movecmdtime_min_scale"));
        let max_error = cvar!(cvars, "sv_tinyhlds_movecmdtime_max_error");
        let mut abuse = None;
        if ahead > f64::from(max_error) {
            if ratio > max_scale {
                abuse = Some(("speedhack", &mut self.speedhack_warnings));
            }
        } else if ahead < f64::from(-max_error) {
            if ahead < f64::from(-(max_error * 2.0)) {
                self.msec_time = now;
            }
            if ratio < min_scale {
                abuse = Some(("slowmo", &mut self.slowmo_warnings));
            }
        }

        if let Some((what, warnings)) = abuse {
            self.msec_time = self.msec_time.wrapping_sub(msec);
            let max_warnings = cvar!(cvars, "sv_tinyhlds_movecmdtime_max_warnings");
            if max_warnings >= 0.0 {
                *warnings = warnings.saturating_add(1);
                if *warnings > max_warnings as u32 {
                    return CmdVerdict::Drop(Abuse {
                        what,
                        rate: ratio,
                        minutes: cvar!(cvars, "sv_tinyhlds_movecmdtime_punish"),
                    });
                }
            }
            return CmdVerdict::Skip;
        }

        if ratio <= max_scale && ratio >= min_scale {
            self.stable_msec += f64::from(cmd.msec);
            if self.stable_msec >= f64::from(window * 2.0) {
                self.speedhack_warnings = self.speedhack_warnings.saturating_sub(1);
                self.slowmo_warnings = self.slowmo_warnings.saturating_sub(1);
                self.stable_msec = 0.0;
            }
        } else {
            self.stable_msec = 0.0;
        }
        CmdVerdict::Run
    }
}

/// The seconds from `start` to `end`, below zero when `end` is the earlier one.
fn time_difference(start: u64, end: u64) -> f64 {
    if end > start {
        (end - start) as f64 / 1000.0
    } else {
        -((start - end) as f64 / 1000.0)
    }
}

/// What one player slot has sent. It belongs to the slot: a fake client that takes the slot of
/// a network client carries it on.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SlotLimits {
    pub moves: CommandRate,
    pub strings: CommandRate,
    pub time: CmdTimeLimiter,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(cvars: &mut Cvars, name: &str, value: f32) {
        cvars
            .set_float(CvarRef::Name(name), value)
            .expect("registered");
    }

    #[test]
    fn a_burst_counts_over_a_fifth_of_a_second_or_more() {
        let mut cvars = Cvars::engine();
        let burst = |rate: &mut CommandRate, cvars: &Cvars, n, since| {
            rate.issued(Counted::Strings, n, cvars, true, since)
        };
        // 500 in a second are 100 in 0.2 seconds.
        let mut rate = CommandRate::default();
        assert_eq!(burst(&mut rate, &cvars, 100, 0.0), Ok(()));
        let abuse = burst(&mut rate, &cvars, 1, 0.0).unwrap_err();
        assert_eq!(abuse.what, "string commands flooding (burst)");
        assert_eq!((abuse.rate, abuse.minutes), (101.0 / 0.2, 5.0));
        let mut rate = CommandRate::default();
        assert_eq!(burst(&mut rate, &cvars, 200, 0.4), Ok(()));
        assert!(burst(&mut rate, &cvars, 1, 0.4).is_err());
        // Moves have a limit of their own.
        let mut rate = CommandRate::default();
        let mut moves = |n| rate.issued(Counted::Moves, n, &cvars, true, 0.2);
        assert_eq!(moves(1100), Ok(()));
        assert_eq!(
            moves(u32::MAX).unwrap_err().what,
            "move commands flooding (burst)"
        );
        // No limit holds on a clock that is no number.
        let mut rate = CommandRate::default();
        assert_eq!(burst(&mut rate, &cvars, 5000, f64::NAN), Ok(()));
        let average = rate.average(Counted::Strings, &cvars, true, f64::NAN);
        assert_eq!(average, Ok(()));
        // A client that is not in the game yet is counted but not punished.
        let mut rate = CommandRate::default();
        let early = rate.issued(Counted::Strings, 5000, &cvars, false, 0.0);
        assert_eq!(early, Ok(()));
        assert!(burst(&mut rate, &cvars, 1, 0.0).is_err());
        set(&mut cvars, "sv_tinyhlds_stringcmdrate_max_burst", 0.0);
        assert_eq!(burst(&mut rate, &cvars, 5000, 0.0), Ok(()));
    }

    #[test]
    fn the_average_takes_a_third_of_the_newest_rate() {
        let cvars = Cvars::engine();
        let mut rate = CommandRate::default();
        // 400 in a second: 133.3, 222.2, then 281.5, which is over 250.
        for over in [false, false, true] {
            let _ = rate.issued(Counted::Strings, 200, &cvars, true, 0.5);
            let got = rate.average(Counted::Strings, &cvars, true, 0.5);
            assert_eq!(got.is_err(), over, "{got:?}");
            if let Err(abuse) = got {
                assert_eq!(abuse.what, "string commands flooding (Avg)");
                assert_eq!(format!("{:.1}", abuse.rate), "281.5");
            }
        }
        // Without commands it fades, and a slot without a client is left alone.
        assert_eq!(rate.average(Counted::Strings, &cvars, false, 0.5), Ok(()));
        assert_eq!(rate.average(Counted::Strings, &cvars, true, 0.5), Ok(()));

        let mut clock = RateClock::default();
        assert_eq!(clock.due(1.0), Some(1.0));
        assert_eq!(clock.due(1.49), None);
        assert_eq!(clock.due(1.5), Some(0.5));
    }

    /// Commands of `msec` each, `gap` milliseconds apart, until one does not run.
    fn until_stopped(
        limiter: &mut CmdTimeLimiter,
        cvars: &Cvars,
        msec: u8,
        gap: f64,
    ) -> Option<(u32, CmdVerdict)> {
        let cmd = CmdTiming { msec, lerp_msec: 0 };
        (0..2000).find_map(|n| {
            limiter.frame();
            let at = 10.0 + f64::from(n) * gap / 1000.0;
            let verdict = limiter.check(cvars, at, false, cmd);
            (verdict != CmdVerdict::Run).then_some((n, verdict))
        })
    }

    #[test]
    fn a_client_whose_time_runs_too_fast_or_too_slow_is_stopped() {
        let mut cvars = Cvars::engine();
        let run = |cvars: &Cvars, msec, gap| {
            until_stopped(&mut CmdTimeLimiter::default(), cvars, msec, gap)
        };
        assert_eq!(run(&cvars, 10, 10.0), None);
        // Twice the speed is inside the scale of 3, four times is not: 300 ms ahead comes
        // with the command that makes it 40 * 11 - 10 * 10.
        assert_eq!(run(&cvars, 20, 10.0), None);
        assert_eq!(run(&cvars, 40, 10.0), Some((9, CmdVerdict::Skip)));
        assert_eq!(run(&cvars, 4, 10.0), Some((51, CmdVerdict::Skip)));
        // With warnings the client goes after the last one.
        set(&mut cvars, "sv_tinyhlds_movecmdtime_max_warnings", 0.0);
        let Some((_, CmdVerdict::Drop(abuse))) = run(&cvars, 40, 10.0) else {
            panic!("not dropped");
        };
        assert_eq!((abuse.what, abuse.minutes), ("speedhack", -1.0));
        let Some((_, CmdVerdict::Drop(abuse))) = run(&cvars, 4, 10.0) else {
            panic!("not dropped");
        };
        assert_eq!(abuse.what, "slowmo");
    }

    #[test]
    fn one_frame_runs_24_commands_and_the_lerp_has_bounds() {
        let mut cvars = Cvars::engine();
        let check = |limiter: &mut CmdTimeLimiter, cvars: &Cvars, proxy, msec, lerp_msec| {
            limiter.check(cvars, 10.0, proxy, CmdTiming { msec, lerp_msec })
        };
        let mut limiter = CmdTimeLimiter::default();
        for _ in 0..24 {
            let verdict = check(&mut limiter, &cvars, false, 1, 0);
            assert_eq!(verdict, CmdVerdict::Run);
        }
        assert_eq!(check(&mut limiter, &cvars, false, 1, 0), CmdVerdict::Skip);
        limiter.frame();
        for (proxy, lerp, runs) in [
            (false, 100, true),
            (false, 101, false),
            (false, -1, false),
            (true, 200, true),
            (true, 201, false),
            (false, i16::MIN, false),
        ] {
            let verdict = check(&mut limiter, &cvars, proxy, 1, lerp);
            assert_eq!(verdict == CmdVerdict::Run, runs, "{proxy} {lerp}");
        }
        set(&mut cvars, "sv_tinyhlds_movecmd_clamp_interp", 0.0);
        assert_eq!(
            check(&mut limiter, &cvars, false, 1, i16::MAX),
            CmdVerdict::Run
        );
        // Commands of no time are only counted with a limit.
        set(&mut cvars, "sv_tinyhlds_movecmd_max_null_streak", 2.0);
        for verdict in [CmdVerdict::Run, CmdVerdict::Run, CmdVerdict::Skip] {
            assert_eq!(check(&mut limiter, &cvars, false, 0, 0), verdict);
        }
        assert_eq!(check(&mut limiter, &cvars, false, 1, 0), CmdVerdict::Run);
        assert_eq!(check(&mut limiter, &cvars, false, 0, 0), CmdVerdict::Run);
    }

    /// Every field is the client's and every cvar the operator's: no value may panic.
    #[test]
    fn no_command_and_no_cvar_value_breaks_the_limits() {
        let mut cvars = Cvars::engine();
        let names = [
            "sv_tinyhlds_movecmd_max_ticks",
            "sv_tinyhlds_movecmdtime_samples",
            "sv_tinyhlds_movecmdtime_max_error",
            "sv_tinyhlds_movecmdtime_max_warnings",
            "sv_tinyhlds_movecmdtime_min_scale",
        ];
        for value in [0.0, 0.5, 1.0, -1.0, 1e30, f32::INFINITY, f32::NAN] {
            for name in names {
                set(&mut cvars, name, value);
            }
            let mut limiter = CmdTimeLimiter::default();
            for n in 0..3000_u32 {
                let cmd = CmdTiming {
                    msec: (n * 37) as u8,
                    lerp_msec: (n * 11) as i16,
                };
                let at = f64::from(n % 7) * 0.001;
                limiter.check(&cvars, at, n & 1 != 0, cmd);
            }
        }
    }
}
