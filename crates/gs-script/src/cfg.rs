//! TOML files of `addons/th`: read with a size limit, keys in file order with their lines.

use gs_proto::text::Text as _;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use toml::de::{DeTable, DeValue};

/// The largest TOML file that is read.
pub(crate) const MAX_FILE: u64 = 256 * 1024;

/// A setting's value.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Val {
    Bool(bool),
    Int(i64),
    Num(f64),
    Str(String),
    List(Vec<Val>),
    Table(Doc),
}

/// A value and the line of its key.
#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub(crate) value: Val,
    pub(crate) line: usize,
    /// The place among the keys of its table.
    pub(crate) at: usize,
}

/// Equal values are equal settings, wherever they stand.
impl PartialEq for Item {
    fn eq(&self, other: &Item) -> bool {
        self.value == other.value
    }
}

pub(crate) type Doc = BTreeMap<String, Item>;

/// The entries of `doc` in the order of the file.
pub(crate) fn in_order(doc: &Doc) -> Vec<(&String, &Item)> {
    let mut list: Vec<_> = doc.iter().collect();
    list.sort_by_key(|(_, item)| item.at);
    list
}

fn line_of(text: &str, at: usize) -> usize {
    1 + text.as_bytes()[..at.min(text.len())] // lossy: only the line ends are counted
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

/// Parses `text`. The error is `line N: what`.
pub(crate) fn parse(text: &str) -> Result<Doc, String> {
    let root = DeTable::parse(text).map_err(|e| {
        let line = e.span().map_or(1, |s| line_of(text, s.start));
        format!("line {line}: {}", e.message())
    })?;
    table(text, root.get_ref())
}

fn table(text: &str, t: &DeTable<'_>) -> Result<Doc, String> {
    let mut keys: Vec<_> = t.iter().collect();
    keys.sort_by_key(|(k, _)| k.span().start);
    let mut out = Doc::new();
    for (at, (key, value)) in keys.into_iter().enumerate() {
        let line = line_of(text, key.span().start);
        let value = val(text, value.get_ref(), line)?;
        out.insert(key.get_ref().to_string(), Item { value, line, at });
    }
    Ok(out)
}

fn val(text: &str, v: &DeValue<'_>, line: usize) -> Result<Val, String> {
    let bad = || format!("line {line}: this value is not supported");
    Ok(match v {
        DeValue::Boolean(b) => Val::Bool(*b),
        DeValue::Integer(i) => {
            Val::Int(i64::from_str_radix(i.as_str(), i.radix()).map_err(|_| bad())?)
        }
        DeValue::Float(f) => Val::Num(f.as_str().parse().map_err(|_| bad())?),
        DeValue::String(s) => Val::Str(s.to_string()),
        DeValue::Datetime(d) => Val::Str(d.to_string()),
        DeValue::Array(a) => Val::List(
            a.iter()
                .map(|x| val(text, x.get_ref(), line))
                .collect::<Result<_, _>>()?,
        ),
        DeValue::Table(t) => Val::Table(table(text, t)?),
    })
}

/// The text of `path`. None when there is no such file.
pub(crate) fn read_text(path: &Path) -> Result<Option<String>, String> {
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("not a file".to_string());
    }
    let mut text = String::new();
    file.take(MAX_FILE + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX_FILE {
        return Err(format!("larger than {} KiB", MAX_FILE / 1024));
    }
    Ok(Some(text))
}

/// `value` as TOML writes it.
pub(crate) fn render(value: &Val) -> String {
    match value {
        Val::Bool(b) => b.to_string(),
        Val::Int(i) => i.to_string(),
        Val::Num(n) => format!("{n:?}"),
        Val::Str(s) => quote(s),
        Val::List(l) => format!("[{}]", l.iter().map(render).collect::<Vec<_>>().join(", ")),
        Val::Table(t) => {
            let parts: Vec<String> = in_order(t)
                .into_iter()
                .map(|(k, v)| format!("{} = {}", quote(k), render(&v.value)))
                .collect();
            format!("{{ {} }}", parts.join(", "))
        }
    }
}

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Whether `name` matches `pattern`, where `*` is any run and `?` any one character.
pub(crate) fn matches(pattern: &str, name: &str) -> bool {
    let (p, n) = (pattern.raw(), name.raw());
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < n.len() {
        if i < p.len() && (p[i] == b'?' || p[i].eq_ignore_ascii_case(&n[j])) {
            (i, j) = (i + 1, j + 1);
        } else if i < p.len() && p[i] == b'*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((s, m)) = star {
            (i, j) = (s + 1, m + 1);
            star = Some((s, m + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == b'*')
}
