//! Language tools: `hl.regex`, case and classes of all alphabets, whole characters and
//! hashes. Every work here is bounded, since the watchdog cannot stop it in the middle.

use gs_proto::text::Text as _;
use std::collections::VecDeque;
use std::ffi::{c_int, CStr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use luajit_sys::*;
use regex::bytes::{Captures, Regex, RegexBuilder};
use regex_automata::util::{primitives::NonMaxUsize, syntax};
use regex_automata::{meta, Anchored, Input};
use sha2::Digest;

use crate::api::{arg_bytes, guarded_raw};
use crate::saving::{failed, push_bytes};

const MAX_PATTERN: usize = 1024;
const MAX_SUBJECT: usize = 16 * 1024;
/// The compiled size of one expression, and of the cache of its fast matcher.
const MAX_COMPILED: usize = 256 * 1024;
/// The expressions a plugin keeps compiled; the oldest goes first.
const MAX_KEPT: usize = 64;
const MAX_MATCHES: usize = 1000;
const MAX_OUTPUT: usize = 1 << 20;
/// How long a search for further matches may go on.
const MAX_TIME: Duration = Duration::from_millis(5);

#[derive(Default)]
pub(crate) struct Compiled {
    list: VecDeque<Expression>,
    /// Where [`Compiled::find`] found the last one.
    last: usize,
}

struct Expression {
    pattern: Vec<u8>,
    flags: Vec<u8>,
    re: Arc<Regex>,
    /// The same expression for [`Compiled::find`].
    quick: Option<Quick>,
    /// Whether a group has a name.
    named: bool,
}

impl Expression {
    fn is(&self, pattern: &[u8], flags: &[u8]) -> bool {
        self.pattern == pattern && self.flags == flags
    }
}

impl Compiled {
    fn get(&mut self, pattern: &[u8], flags: &[u8]) -> Result<Arc<Regex>, String> {
        if let Some(kept) = self.list.iter().find(|k| k.is(pattern, flags)) {
            return Ok(Arc::clone(&kept.re));
        }
        let re = Arc::new(compile(pattern, flags)?);
        if self.list.len() >= MAX_KEPT {
            self.list.pop_front();
        }
        self.list.push_back(Expression {
            pattern: pattern.to_vec(),
            flags: flags.to_vec(),
            named: re.capture_names().flatten().next().is_some(),
            quick: Quick::new(pattern, flags),
            re: Arc::clone(&re),
        });
        Ok(re)
    }

    /// Puts the places of the match in `text` from its byte `start`, counted from 1, into
    /// `spans`, -1 for a group that took no part. The count of the groups, 0 for no match.
    /// None when it is not compiled, a group has a name, or something does not fit.
    pub(crate) fn find(
        &mut self,
        pattern: &[u8],
        flags: &[u8],
        text: &[u8],
        start: f64,
        spans: &mut [i32],
    ) -> Option<usize> {
        if !(self.list.get(self.last)).is_some_and(|k| k.is(pattern, flags)) {
            self.last = self.list.iter().position(|k| k.is(pattern, flags))?;
        }
        let kept = self.list.get_mut(self.last)?;
        if kept.named || text.len() > MAX_SUBJECT {
            return None;
        }
        let Quick { re, cache, slots } = kept.quick.as_mut()?;
        let spans = spans.get_mut(..slots.len())?;
        let start = (start.max(0.0) as usize).saturating_sub(1);
        if start > text.len() {
            return Some(0);
        }
        // A match at the start is the first one there is, and looking for that alone takes
        // half the time.
        let rest = Input::new(text).range(start..);
        let here = rest.clone().anchored(Anchored::Yes);
        if re.search_slots_with(cache, &here, slots).is_none()
            && re.search_slots_with(cache, &rest, slots).is_none()
        {
            return Some(0);
        }
        for (span, slot) in spans.iter_mut().zip(slots.iter()) {
            *span = slot.map_or(-1, |at| at.get() as i32);
        }
        Some(slots.len() / 2)
    }
}

/// An expression with its own working memory, which `Regex` would borrow for each search.
struct Quick {
    re: meta::Regex,
    cache: meta::Cache,
    /// The places of the last match.
    slots: Vec<Option<NonMaxUsize>>,
}

impl Quick {
    /// None for a pattern that [`compile`] refuses. The settings are those `Regex` has.
    fn new(pattern: &[u8], flags: &[u8]) -> Option<Self> {
        let has = |flag| flags.contains(&flag);
        let config = meta::Config::new()
            .utf8_empty(false)
            .nfa_size_limit(Some(MAX_COMPILED))
            .hybrid_cache_capacity(MAX_COMPILED);
        let syntax = syntax::Config::new()
            .utf8(false)
            .nest_limit(50)
            .case_insensitive(has(b'i'))
            .multi_line(has(b'm'))
            .dot_matches_new_line(has(b's'))
            .ignore_whitespace(has(b'x'))
            .swap_greed(has(b'U'));
        let re = (meta::Builder::new().configure(config).syntax(syntax))
            .build(std::str::from_utf8(pattern).ok()?)
            .ok()?;
        Some(Self {
            cache: re.create_cache(),
            slots: vec![None; re.group_info().slot_len()],
            re,
        })
    }
}

fn compile(pattern: &[u8], flags: &[u8]) -> Result<Regex, String> {
    if pattern.len() > MAX_PATTERN {
        return Err(format!("the pattern is longer than {MAX_PATTERN} bytes"));
    }
    let pattern = std::str::from_utf8(pattern).map_err(|_| "the pattern is not UTF-8")?;
    let mut builder = RegexBuilder::new(pattern);
    builder
        .size_limit(MAX_COMPILED)
        .dfa_size_limit(MAX_COMPILED)
        .nest_limit(50);
    for flag in flags {
        match flag {
            b'i' => builder.case_insensitive(true),
            b'm' => builder.multi_line(true),
            b's' => builder.dot_matches_new_line(true),
            b'x' => builder.ignore_whitespace(true),
            b'U' => builder.swap_greed(true),
            _ => return Err("the flags are i, m, s, x and U".to_string()),
        };
    }
    builder.build().map_err(|e| e.to_string())
}

/// Pushes one match: [0] the whole text, then the groups by number and by name, and
/// where it starts and ends.
unsafe fn push_match(l: *mut lua_State, re: &Regex, found: &Captures<'_>) {
    lua_checkstack(l, 4);
    lua_createtable(l, found.len() as c_int, 4);
    let whole = found.get(0).map_or((0, 0), |m| (m.start(), m.end()));
    lua_pushnumber(l, (whole.0 + 1) as f64);
    lua_setfield(l, -2, c"from".as_ptr());
    lua_pushnumber(l, whole.1 as f64);
    lua_setfield(l, -2, c"to".as_ptr());
    for (i, name) in re.capture_names().enumerate() {
        let Some(group) = found.get(i) else {
            continue;
        };
        // lossy: a match of a byte regex
        push_bytes(l, group.as_bytes());
        lua_rawseti(l, -2, i as c_int);
        if let Some(name) = name {
            push_bytes(l, &name.raw());
            // lossy: a match of a byte regex
            push_bytes(l, group.as_bytes());
            lua_rawset(l, -3);
        }
    }
}

fn subject(bytes: &[u8]) -> Result<&[u8], String> {
    if bytes.len() > MAX_SUBJECT {
        return Err(format!(
            "hl.regex: the text is longer than {MAX_SUBJECT} bytes"
        ));
    }
    Ok(bytes)
}

unsafe fn whole_at(l: *mut lua_State, idx: c_int, or: usize) -> usize {
    match lua_type(l, idx) {
        LUA_TNUMBER => lua_tonumberx(l, idx, std::ptr::null_mut()).max(0.0) as usize,
        _ => or,
    }
}

/// `regex(op, pattern, flags, text, more)`.
unsafe extern "C-unwind" fn regex(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |host, l| {
        lua_settop(l, 5);
        let op = arg_bytes(l, 1)?;
        let re = match host.regexes.get(arg_bytes(l, 2)?, arg_bytes(l, 3)?) {
            Ok(re) => re,
            Err(e) => return Ok(failed(l, &e)),
        };
        if op == b"check" {
            lua_pushboolean(l, 1);
            return Ok(1);
        }
        let text = subject(arg_bytes(l, 4)?)?;
        match op {
            b"match" => {
                let start = whole_at(l, 5, 1).saturating_sub(1);
                match (start <= text.len())
                    .then(|| re.captures_at(text, start))
                    .flatten()
                {
                    Some(found) => push_match(l, &re, &found),
                    None => lua_pushnil(l),
                }
                Ok(1)
            }
            b"all" => {
                let limit = whole_at(l, 5, MAX_MATCHES).min(MAX_MATCHES);
                lua_createtable(l, 0, 0);
                let began = Instant::now();
                for (i, found) in re.captures_iter(text).take(limit).enumerate() {
                    if began.elapsed() > MAX_TIME {
                        return Err("hl.regex: the search takes too long".to_string());
                    }
                    push_match(l, &re, &found);
                    lua_rawseti(l, -2, i as c_int + 1);
                }
                Ok(1)
            }
            b"replace" => {
                // The replacement text, then how many at most.
                lua_settop(l, 6);
                let with = arg_bytes(l, 5)?.to_vec();
                if with.len() > MAX_PATTERN {
                    return Err("hl.regex: the replacement is too long".to_string());
                }
                let limit = whole_at(l, 6, MAX_MATCHES).min(MAX_MATCHES);
                let (mut out, mut at, mut count) = (Vec::new(), 0, 0);
                let began = Instant::now();
                for found in re.captures_iter(text).take(limit) {
                    let Some(whole) = found.get(0) else {
                        continue;
                    };
                    out.extend_from_slice(&text[at..whole.start()]);
                    found.expand(&with, &mut out);
                    at = whole.end();
                    count += 1;
                    if out.len() > MAX_OUTPUT || began.elapsed() > MAX_TIME {
                        return Err("hl.regex: the result is too large or slow".to_string());
                    }
                }
                out.extend_from_slice(&text[at..]);
                push_bytes(l, &out);
                lua_pushnumber(l, f64::from(count));
                Ok(2)
            }
            _ => Err("hl.regex: there is no such call".to_string()),
        }
    })
}

/// `text` with `change` applied to its characters; bytes that are no UTF-8 stay.
fn map_chars(text: &[u8], mut change: impl FnMut(char, &mut String)) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for chunk in text.utf8_chunks() {
        let mut part = String::new();
        chunk.valid().chars().for_each(|c| change(c, &mut part));
        out.extend_from_slice(&part.raw());
        out.extend_from_slice(chunk.invalid());
    }
    out
}

fn change_case(how: &[u8], text: &[u8]) -> Vec<u8> {
    let mut inside = false;
    map_chars(text, |c, out| match how {
        b"upper" => out.extend(c.to_uppercase()),
        b"lower" => out.extend(c.to_lowercase()),
        _ => {
            if inside {
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_uppercase());
            }
            inside = c.is_alphanumeric() || c == '\'';
        }
    })
}

/// The places where characters start; a byte that is no UTF-8 counts as one.
fn starts(text: &[u8]) -> Vec<usize> {
    let mut at = 0;
    let mut out = Vec::new();
    for chunk in text.utf8_chunks() {
        out.extend(chunk.valid().char_indices().map(|(i, _)| at + i));
        at += chunk.valid().len();
        out.extend((0..chunk.invalid().len()).map(|i| at + i));
        at += chunk.invalid().len();
    }
    out
}

/// The characters `first` to `last`, counted as `string.sub` counts.
fn sub(text: &[u8], first: f64, last: f64) -> &[u8] {
    let starts = starts(text);
    let n = starts.len() as i64;
    let place = |i: f64| {
        let i = i as i64;
        if i < 0 {
            n + i + 1
        } else {
            i
        }
    };
    let (first, last) = (place(first).max(1), place(last).min(n));
    if first > last {
        return b"";
    }
    let end = starts.get(last as usize).copied().unwrap_or(text.len());
    &text[starts[first as usize - 1]..end]
}

/// `text` cut to at most `bytes` bytes, between characters.
pub(crate) fn cut(text: &[u8], bytes: usize) -> &[u8] {
    if text.len() <= bytes {
        return text;
    }
    let end = starts(text)
        .into_iter()
        .take_while(|&s| s <= bytes)
        .last()
        .unwrap_or(0);
    &text[..end]
}

/// `text(op, s, a, b)`.
unsafe extern "C-unwind" fn text(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |_, l| {
        lua_settop(l, 4);
        let op = arg_bytes(l, 1)?;
        let s = arg_bytes(l, 2)?;
        if s.len() > MAX_OUTPUT {
            return Err("hl: the text is too long".to_string());
        }
        let number = |idx, or: f64| match lua_type(l, idx) {
            LUA_TNUMBER => lua_tonumberx(l, idx, std::ptr::null_mut()),
            _ => or,
        };
        match op {
            b"upper" | b"lower" | b"title" => push_bytes(l, &change_case(op, s)),
            b"len" => lua_pushnumber(l, starts(s).len() as f64),
            b"sub" => push_bytes(l, sub(s, number(3, 1.0), number(4, -1.0))),
            b"cut" => push_bytes(l, cut(s, number(3, 0.0).max(0.0) as usize)),
            _ => return Err("hl: there is no such text call".to_string()),
        }
        Ok(1)
    })
}

/// The hashes that `hl.hash` and `hl.hash_file` know.
#[derive(Clone, Copy)]
pub(crate) enum Hash {
    Md5,
    Sha1,
    Sha256,
    Crc32,
    /// SHA-3 and the older Keccak of the same sizes, in bits.
    Sha3(u16),
    Keccak(u16),
}

impl Hash {
    pub(crate) fn named(name: &[u8]) -> Option<Hash> {
        match name {
            b"md5" => Some(Hash::Md5),
            b"sha1" => Some(Hash::Sha1),
            b"sha256" => Some(Hash::Sha256),
            b"crc32" => Some(Hash::Crc32),
            _ => {
                let name = std::str::from_utf8(name).ok()?;
                let (kind, bits) = name.split_once('_')?;
                let bits = match bits {
                    "224" => 224,
                    "256" => 256,
                    "384" => 384,
                    "512" => 512,
                    _ => return None,
                };
                match kind {
                    "sha3" => Some(Hash::Sha3(bits)),
                    "keccak" => Some(Hash::Keccak(bits)),
                    _ => None,
                }
            }
        }
    }

    /// The hash of all that `from` gives, in hexadecimal.
    pub(crate) fn of(self, mut from: impl std::io::Read) -> std::io::Result<Vec<u8>> {
        fn feed(from: &mut impl std::io::Read, mut take: impl FnMut(&[u8])) -> std::io::Result<()> {
            let mut block = [0; 4096];
            loop {
                match from.read(&mut block)? {
                    0 => return Ok(()),
                    n => take(&block[..n]),
                }
            }
        }
        fn digest<D: Digest>(from: &mut impl std::io::Read) -> std::io::Result<Vec<u8>> {
            let mut d = D::new();
            feed(from, |b| d.update(b))?;
            Ok(d.finalize().to_vec())
        }
        let bytes = match self {
            Hash::Md5 => digest::<md5::Md5>(&mut from)?,
            Hash::Sha1 => digest::<sha1::Sha1>(&mut from)?,
            Hash::Sha256 => digest::<sha2::Sha256>(&mut from)?,
            Hash::Crc32 => {
                let mut c = crc32fast::Hasher::new();
                feed(&mut from, |b| c.update(b))?;
                c.finalize().to_be_bytes().to_vec()
            }
            Hash::Sha3(224) => digest::<sha3::Sha3_224>(&mut from)?,
            Hash::Sha3(256) => digest::<sha3::Sha3_256>(&mut from)?,
            Hash::Sha3(384) => digest::<sha3::Sha3_384>(&mut from)?,
            Hash::Sha3(_) => digest::<sha3::Sha3_512>(&mut from)?,
            Hash::Keccak(224) => digest::<sha3::Keccak224>(&mut from)?,
            Hash::Keccak(256) => digest::<sha3::Keccak256>(&mut from)?,
            Hash::Keccak(384) => digest::<sha3::Keccak384>(&mut from)?,
            Hash::Keccak(_) => digest::<sha3::Keccak512>(&mut from)?,
        };
        Ok(bytes
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            .raw()
            .into_owned())
    }
}

/// `hash(kind, text)`.
unsafe extern "C-unwind" fn hash(l: *mut lua_State) -> lua_Ret {
    guarded_raw(l, |_, l| {
        let kind = Hash::named(arg_bytes(l, 1)?)
            .ok_or("hl.hash: the kinds are md5, sha1, sha256, crc32, sha3_256 and the like")?;
        let out = kind.of(arg_bytes(l, 2)?).map_err(|e| e.to_string())?;
        push_bytes(l, &out);
        Ok(1)
    })
}

pub(crate) const FUNCTIONS: [(&CStr, lua_CFunction); 3] =
    [(c"regex", regex), (c"text", text), (c"hash", hash)];
