//! `dlfile` requests: which file a client asks for, and how many it may ask for.

use crate::cmd::Args;
use crate::cvars::Cvars;
use gs_hooks::surface::CvarRef;

/// MAX_DLFILE_EMPTY_STRIKES: refused requests in a row before the client is dropped.
const MAX_EMPTY_STRIKES: u32 = 100;

/// DLFILE_BUCKET_MARGIN: requests beyond one for each resource of the map.
const BUCKET_MARGIN: f32 = 16.0;

/// What to do with a request.
#[derive(Debug, PartialEq)]
pub(crate) enum Verdict {
    Answer,
    Ignore,
    /// The client has had this many requests ignored in a row.
    Drop(u32),
}

/// The requests that one client has left. Each costs a token, and tokens come back with time.
#[derive(Debug, Default)]
pub(crate) struct RateLimiter {
    tokens: f32,
    last_refill: f64,
    empty_strikes: u32,
}

impl RateLimiter {
    pub fn client_connected(cvars: &Cvars, resources: usize, realtime: f64) -> Self {
        Self {
            tokens: bucket_capacity(cvars, resources),
            last_refill: realtime,
            empty_strikes: 0,
        }
    }

    pub fn issued(&mut self, cvars: &Cvars, resources: usize, realtime: f64) -> Verdict {
        if cvars.float(CvarRef::Name("sv_tinyhlds_dlfile_bucket_size")) < 0.0 {
            return Verdict::Answer;
        }
        let refill = cvars.float(CvarRef::Name("sv_tinyhlds_dlfile_refillrate"));
        if refill > 0.0 && realtime > self.last_refill {
            self.tokens += ((realtime - self.last_refill) * f64::from(refill)) as f32;
        }
        self.last_refill = realtime;
        let capacity = bucket_capacity(cvars, resources);
        if self.tokens > capacity {
            self.tokens = capacity;
        }
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            self.empty_strikes = 0;
            return Verdict::Answer;
        }
        self.empty_strikes += 1;
        if self.empty_strikes < MAX_EMPTY_STRIKES {
            return Verdict::Ignore;
        }
        Verdict::Drop(std::mem::take(&mut self.empty_strikes))
    }
}

fn bucket_capacity(cvars: &Cvars, resources: usize) -> f32 {
    let size = cvars.float(CvarRef::Name("sv_tinyhlds_dlfile_bucket_size"));
    if size > 0.0 {
        return size;
    }
    resources as f32 + BUCKET_MARGIN
}

/// The rest of the line, so that a path may have spaces. None refuses the request: a path
/// that does not fit in `size` bytes with its NUL is not cut into the name of another file.
pub(crate) fn requested_name(args: &Args, size: usize) -> Option<&[u8]> {
    let rest = args.args();
    if rest.is_empty() || rest[0] == b'"' {
        return Some(args.argv(1));
    }
    let end = rest
        .iter()
        .position(|&c| c == b'\n' || c == b'\r')
        .unwrap_or(rest.len());
    if end >= size {
        return None;
    }
    let len = rest[..end].iter().rposition(|&c| c > b' ')? + 1;
    Some(&rest[..len])
}

#[cfg(test)]
mod tests {
    use super::*;

    // Test: Download.DlFileTokenBucket
    #[test]
    fn the_bucket_holds_a_whole_batch_again_after_each_connect() {
        let cvars = Cvars::engine();
        let batch = |now: f64| {
            let mut limiter = RateLimiter::client_connected(&cvars, 0, now);
            for n in 0..16 {
                assert_eq!(limiter.issued(&cvars, 0, now), Verdict::Answer, "{n}");
            }
            assert_eq!(limiter.issued(&cvars, 0, now), Verdict::Ignore);
            limiter
        };
        // 50 come back each second.
        assert_eq!(batch(1000.0).issued(&cvars, 0, 1000.5), Verdict::Answer);
        batch(1000.5);
    }

    #[test]
    fn a_client_gets_a_whole_batch_and_then_one_request_for_each_token() {
        let mut cvars = Cvars::engine();
        let name = CvarRef::Name("sv_tinyhlds_dlfile_bucket_size");
        cvars.set_float(name, 8.0).expect("registered");
        let mut limiter = RateLimiter::client_connected(&cvars, 500, 1.0);
        for _ in 0..8 {
            assert_eq!(limiter.issued(&cvars, 500, 1.0), Verdict::Answer);
        }
        assert_eq!(limiter.issued(&cvars, 500, 1.0), Verdict::Ignore);
        // 50 come back each second.
        assert_eq!(limiter.issued(&cvars, 500, 1.021), Verdict::Answer);
        for n in 1..100 {
            assert_eq!(limiter.issued(&cvars, 500, 1.021), Verdict::Ignore, "{n}");
        }
        assert_eq!(limiter.issued(&cvars, 500, 1.021), Verdict::Drop(100));
        // Without a size of its own, the bucket holds the resources of the map and 16 more.
        cvars.set_float(name, 0.0).expect("registered");
        let mut limiter = RateLimiter::client_connected(&cvars, 3, 1.0);
        for _ in 0..19 {
            assert_eq!(limiter.issued(&cvars, 3, 1.0), Verdict::Answer);
        }
        assert_eq!(limiter.issued(&cvars, 3, 1.0), Verdict::Ignore);
        // A negative size turns the limit off.
        cvars.set_float(name, -1.0).expect("registered");
        assert_eq!(limiter.issued(&cvars, 3, 1.0), Verdict::Answer);
    }

    // Test: Download.SpacedPathReconstruct, Download.OverlongPathRejected
    #[test]
    fn a_path_with_spaces_is_one_name() {
        let name = |line: &str, size: usize| {
            let mut args = Args::default();
            args.tokenize(line.as_bytes());
            requested_name(&args, size).map(|name| String::from_utf8_lossy(name).into_owned())
        };
        for (line, expected) in [
            // unchanged without whitespace
            ("dlfile models/model.mdl", "models/model.mdl"),
            // the reported bug
            (
                "dlfile models/my models/model.mdl",
                "models/my models/model.mdl",
            ),
            ("dlfile sound/cool song.wav", "sound/cool song.wav"),
            // runs are preserved, not collapsed
            ("dlfile sound/a  b.wav", "sound/a  b.wav"),
            ("dlfile sound/a\tb.wav", "sound/a\tb.wav"),
            // COM_Parse breaks out ()'{}, as single-character tokens
            (
                "dlfile models/momoko/fangzi (3).mdl",
                "models/momoko/fangzi (3).mdl",
            ),
            ("dlfile models/a,b.mdl", "models/a,b.mdl"),
            ("dlfile models/it's {ok}.mdl", "models/it's {ok}.mdl"),
            // already complete in argv(1)
            ("dlfile \"sound/cool song.wav\"", "sound/cool song.wav"),
            // a client-embedded newline must not leak in
            ("dlfile sound/cool song.wav\nkick", "sound/cool song.wav"),
            // trailing whitespace is trimmed
            ("dlfile sound/cool song.wav   ", "sound/cool song.wav"),
            // customizations are untouched
            (
                "dlfile !MD50123456789abcdef0123456789abcdef",
                "!MD50123456789abcdef0123456789abcdef",
            ),
            // Three cases of our own.
            ("dlfile sound/a b.wav  ", "sound/a b.wav"),
            ("dlfile \"sound/a b.wav\" x", "sound/a b.wav"),
            ("dlfile a.wav\nsay hi", "a.wav"),
        ] {
            assert_eq!(name(line, 260).as_deref(), Some(expected), "{line:?}");
        }
        let long = |len: usize| format!("dlfile {}", "a".repeat(len));
        assert_eq!(name(&long(100), 64), None);
        assert_eq!(name(&long(259), 260), Some("a".repeat(259)));
        assert_eq!(name(&long(260), 260), None);
    }
}
