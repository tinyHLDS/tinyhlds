//! `hl.database`: the databases of `configs/databases.toml`, one thread and one queue
//! each, so queries keep their order. Values go to the database as bound parameters,
//! never as text of the query. The password stays here: no error text has it.

// Without the drivers, calls are only checked and refused.
#![cfg_attr(not(feature = "database"), allow(dead_code))]

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::cfg::{Doc, Val};

/// The longest query text, and the values and statements of one call.
pub(crate) const MAX_SQL: usize = 1 << 20;
pub(crate) const MAX_PARAMS: usize = 1000;
pub(crate) const MAX_STATEMENTS: usize = 1000;
/// What one call may get back.
const MAX_ROWS: usize = 10_000;
const MAX_BYTES: usize = 4 << 20;
const MAX_SETS: usize = 64;
/// The calls that wait for one database.
pub(crate) const QUEUE: usize = 1024;
/// The databases with a thread.
pub(crate) const MAX_DATABASES: usize = 16;

#[derive(Clone, PartialEq)]
pub(crate) enum Kind {
    /// The data folder, and the file's names below it.
    Sqlite { data: PathBuf, file: String },
    Mysql {
        host: String,
        port: u16,
        user: String,
        password: String,
        database: String,
        charset: String,
    },
}

/// One entry of `databases.toml`. It has no `Debug`, so the password cannot be printed.
#[derive(Clone, PartialEq)]
pub(crate) struct Config {
    pub(crate) kind: Kind,
    pub(crate) connect_timeout: Duration,
    pub(crate) query_timeout: Duration,
}

impl Config {
    /// The entry `name` of the file. Errors name keys, never values.
    pub(crate) fn read(doc: Option<&Doc>, name: &str, data: &Path) -> Result<Config, String> {
        let fail = |what: &str| format!("database {name}: {what}");
        let Some(Val::Table(t)) = doc.and_then(|d| d.get(name)).map(|i| &i.value) else {
            return Err(fail("there is no such entry in configs/databases.toml"));
        };
        let text = |key: &str, default: &str| match t.get(key).map(|i| &i.value) {
            None => Ok(default.to_string()),
            Some(Val::Str(s)) => Ok(s.clone()),
            Some(_) => Err(fail(&format!("{key} is a text"))),
        };
        let number = |key: &str, default: i64, most: i64| match t.get(key).map(|i| &i.value) {
            None => Ok(default),
            Some(Val::Int(n)) if (1..=most).contains(n) => Ok(*n),
            Some(_) => Err(fail(&format!("{key} is a number from 1 to {most}"))),
        };
        let known = [
            "type",
            "file",
            "host",
            "port",
            "user",
            "password",
            "database",
            "charset",
            "connect_timeout",
            "query_timeout",
        ];
        if t.keys().any(|k| !known.contains(&k.as_str())) {
            return Err(fail("it has a key that is not known"));
        }
        let kind = match text("type", "")?.as_str() {
            "sqlite" => {
                let file = text("file", "")?;
                let part = |p: &str| !p.is_empty() && p != "." && p != "..";
                if !file.split('/').all(part) || file.contains(['\\', ':', '\0']) {
                    return Err(fail("file is a path inside addons/th/data"));
                }
                Kind::Sqlite {
                    data: data.to_path_buf(),
                    file,
                }
            }
            "mysql" => {
                let charset = text("charset", "utf8mb4")?;
                // In these a quote or a backslash is never part of another character.
                if !["utf8mb4", "utf8", "latin1"].contains(&charset.as_str()) {
                    return Err(fail("charset is utf8mb4, utf8 or latin1"));
                }
                Kind::Mysql {
                    host: text("host", "127.0.0.1")?,
                    port: number("port", 3306, 65535)? as u16,
                    user: text("user", "")?,
                    password: text("password", "")?,
                    database: text("database", "")?,
                    charset,
                }
            }
            _ => return Err(fail("type is sqlite or mysql")),
        };
        Ok(Config {
            kind,
            connect_timeout: Duration::from_secs(number("connect_timeout", 5, 60)? as u64),
            query_timeout: Duration::from_secs(number("query_timeout", 10, 300)? as u64),
        })
    }

    /// `text` safe between quotes in a query of this database. Bound parameters are
    /// the better way.
    pub(crate) fn escape(&self, text: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = Vec::with_capacity(text.len());
        for &b in text {
            match (&self.kind, b) {
                (Kind::Sqlite { .. }, 0) => return Err("a zero byte".to_string()),
                (Kind::Sqlite { .. }, b'\'') => out.extend_from_slice(b"''"),
                (Kind::Sqlite { .. }, b) => out.push(b),
                (_, 0) => out.extend_from_slice(b"\\0"),
                (_, b'\n') => out.extend_from_slice(b"\\n"),
                (_, b'\r') => out.extend_from_slice(b"\\r"),
                (_, 0x1a) => out.extend_from_slice(b"\\Z"),
                (_, b @ (b'\\' | b'\'' | b'"')) => out.extend_from_slice(&[b'\\', b]),
                (_, b) => out.push(b),
            }
        }
        Ok(out)
    }
}

pub(crate) enum Param {
    Null,
    Bool(bool),
    Int(i64),
    Num(f64),
    Bytes(Vec<u8>),
}

pub(crate) enum Cell {
    Null,
    Int(i64),
    Num(f64),
    Bytes(Vec<u8>),
}

/// One result of one statement.
#[derive(Default)]
pub(crate) struct Set {
    pub(crate) columns: Vec<String>,
    pub(crate) rows: Vec<Vec<Cell>>,
    pub(crate) affected: u64,
    pub(crate) insert_id: i64,
}

pub(crate) struct Request {
    pub(crate) queries: Vec<(String, Vec<Param>)>,
    pub(crate) transaction: bool,
}

/// What a call gets: the sets of each of its queries.
pub(crate) type Answered = Result<Vec<Vec<Set>>, String>;

/// Counts what a call gets back, over all its sets.
#[derive(Default)]
pub(crate) struct Budget {
    rows: usize,
    bytes: usize,
    sets: usize,
}

impl Budget {
    pub(crate) fn set(&mut self) -> Result<(), String> {
        self.sets += 1;
        match self.sets > MAX_SETS + MAX_STATEMENTS {
            true => Err("too many results".to_string()),
            false => Ok(()),
        }
    }

    pub(crate) fn row(&mut self, row: &[Cell]) -> Result<(), String> {
        self.rows += 1;
        self.bytes += row
            .iter()
            .map(|c| match c {
                Cell::Bytes(b) => 16 + b.len(),
                _ => 16,
            })
            .sum::<usize>();
        match self.rows > MAX_ROWS || self.bytes > MAX_BYTES {
            true => Err("the result is too large; ask for less".to_string()),
            false => Ok(()),
        }
    }
}

/// A connection, made and used on the thread of its database.
pub(crate) trait Connection {
    /// The answer, and whether the connection is to be kept.
    fn run(&mut self, request: &Request) -> (Answered, bool);
}

/// What the thread of one database holds.
#[derive(Default)]
pub(crate) struct State(Option<(Config, Box<dyn Connection>)>);

#[cfg(feature = "database")]
fn connect(config: &Config) -> Result<Box<dyn Connection>, String> {
    Ok(match &config.kind {
        Kind::Sqlite { data, file } => {
            Box::new(crate::sql_sqlite::open(config, data, file)?) as Box<dyn Connection>
        }
        Kind::Mysql { .. } => Box::new(crate::sql_mysql::open(config)?),
    })
}

#[cfg(not(feature = "database"))]
fn connect(_: &Config) -> Result<Box<dyn Connection>, String> {
    Err("this build has no databases".to_string())
}

impl State {
    /// Runs `request`, connecting first when needed. Nothing is run twice: a write
    /// whose answer was lost may have been done.
    pub(crate) fn run(&mut self, config: Config, request: &Request) -> Answered {
        let password = match &config.kind {
            Kind::Mysql { password, .. } => password.clone(),
            Kind::Sqlite { .. } => String::new(),
        };
        let out = match self.0.take() {
            Some((old, conn)) if old == config => Ok(conn),
            _ => connect(&config),
        }
        .and_then(|mut conn| {
            let (out, keep) = conn.run(request);
            if keep {
                self.0 = Some((config, conn));
            }
            out
        });
        out.map_err(|e| scrub(&e, &password))
    }
}

/// An error text without the password, on one line.
fn scrub(error: &str, password: &str) -> String {
    let error = match password {
        "" => error.to_string(),
        password => error.replace(password, "***"),
    };
    let line = error.chars().map(|c| if c.is_control() { ' ' } else { c });
    line.take(400).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o3_escape_keeps_text_inside_its_quotes() {
        let config = |kind| Config {
            kind,
            connect_timeout: Duration::from_secs(1),
            query_timeout: Duration::from_secs(1),
        };
        let sqlite = config(Kind::Sqlite {
            data: PathBuf::new(),
            file: "a".into(),
        });
        assert_eq!(sqlite.escape(b"a'\\b").unwrap(), b"a''\\b");
        assert!(sqlite.escape(b"a\0").is_err());
        let mysql = config(Kind::Mysql {
            host: String::new(),
            port: 1,
            user: String::new(),
            password: "hunter2".into(),
            database: String::new(),
            charset: "utf8mb4".into(),
        });
        assert_eq!(mysql.escape(b"a'\\\"\0\n").unwrap(), b"a\\'\\\\\\\"\\0\\n");
        assert_eq!(scrub("no\nhunter2", "hunter2"), "no ***");
    }
}
