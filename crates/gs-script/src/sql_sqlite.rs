//! SQLite, built in. The file stays in the data folder: links are not followed, and a
//! query cannot attach another file.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rusqlite::fallible_iterator::FallibleIterator;
use rusqlite::limits::Limit;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Batch, OpenFlags};

use crate::db::{Answered, Budget, Cell, Config, Connection, Param, Request, Set};
use crate::hub::lock;

pub(crate) struct Sqlite {
    conn: rusqlite::Connection,
    /// When the running call is given up.
    end: Arc<Mutex<Instant>>,
    timeout: std::time::Duration,
}

fn say(e: rusqlite::Error) -> String {
    e.to_string()
}

pub(crate) fn open(config: &Config, data: &Path, file: &str) -> Result<Sqlite, String> {
    std::fs::create_dir_all(data).map_err(|e| e.kind().to_string())?;
    let path = data.canonicalize().map_err(|e| e.kind().to_string())?;
    let path = path.join(file);
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    if let Some(folder) = path.parent() {
        // A folder that is a link could lead out; SQLite then refuses the file.
        let _ = std::fs::create_dir(folder);
    }
    let mut conn = rusqlite::Connection::open_with_flags(path, flags).map_err(say)?;
    conn.busy_timeout(config.connect_timeout).map_err(say)?;
    conn.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)
        .map_err(say)?;
    let end = Arc::new(Mutex::new(Instant::now()));
    let until = Arc::clone(&end);
    conn.progress_handler(1000, Some(move || Instant::now() > *lock(&until)))
        .map_err(say)?;
    Ok(Sqlite {
        conn,
        end,
        timeout: config.query_timeout,
    })
}

fn value(p: &Param) -> Value {
    match p {
        Param::Null => Value::Null,
        Param::Bool(b) => Value::Integer(i64::from(*b)),
        Param::Int(n) => Value::Integer(*n),
        Param::Num(n) => Value::Real(*n),
        Param::Bytes(b) => match std::str::from_utf8(b) {
            Ok(text) => Value::Text(text.to_string()),
            Err(_) => Value::Blob(b.clone()),
        },
    }
}

impl Sqlite {
    /// The statements of one query, which take the values in order.
    fn query(&self, sql: &str, params: &[Param], budget: &mut Budget) -> Result<Vec<Set>, String> {
        let mut batch = Batch::new(&self.conn, sql);
        let mut params = params.iter();
        let mut sets = Vec::new();
        while let Some(mut statement) = batch.next().map_err(say)? {
            budget.set()?;
            for i in 1..=statement.parameter_count() {
                let p = params.next().ok_or("too few values for the query")?;
                statement.raw_bind_parameter(i, value(p)).map_err(say)?;
            }
            let columns: Vec<String> = statement.column_names().map(str::to_string).collect();
            let reads = statement.readonly();
            let before = self.conn.total_changes();
            let mut set = Set {
                columns,
                ..Set::default()
            };
            if set.columns.is_empty() {
                statement.raw_execute().map_err(say)?;
            } else {
                let mut rows = statement.raw_query();
                while let Some(row) = rows.next().map_err(say)? {
                    let mut cells = Vec::with_capacity(set.columns.len());
                    for i in 0..set.columns.len() {
                        cells.push(match row.get_ref(i).map_err(say)? {
                            ValueRef::Null => Cell::Null,
                            ValueRef::Integer(n) => Cell::Int(n),
                            ValueRef::Real(n) => Cell::Num(n),
                            ValueRef::Text(b) | ValueRef::Blob(b) => Cell::Bytes(b.to_vec()),
                        });
                    }
                    budget.row(&cells)?;
                    set.rows.push(cells);
                }
            }
            // A statement that changes no rows leaves the counts of the one before.
            if !reads && self.conn.total_changes() != before {
                set.affected = self.conn.changes();
                set.insert_id = self.conn.last_insert_rowid();
            }
            sets.push(set);
        }
        if params.next().is_some() {
            return Err("too many values for the query".to_string());
        }
        Ok(sets)
    }

    fn all(&self, request: &Request) -> Answered {
        let mut budget = Budget::default();
        let run = |budget: &mut Budget| {
            request
                .queries
                .iter()
                .map(|(sql, params)| self.query(sql, params, budget))
                .collect::<Answered>()
        };
        if !request.transaction {
            return run(&mut budget);
        }
        self.conn.execute_batch("BEGIN").map_err(say)?;
        let out = run(&mut budget)?;
        // A query of the list that ends the transaction itself leaves nothing to end.
        if self.conn.is_autocommit() {
            return Err("a transaction cannot end itself".to_string());
        }
        self.conn.execute_batch("COMMIT").map_err(say)?;
        Ok(out)
    }
}

impl Connection for Sqlite {
    fn run(&mut self, request: &Request) -> (Answered, bool) {
        *lock(&self.end) = Instant::now() + self.timeout;
        let out = self.all(request);
        // Nothing stays open for the next caller, who may be another plugin.
        let mut keep = true;
        if !self.conn.is_autocommit() {
            *lock(&self.end) = Instant::now() + self.timeout;
            keep = self.conn.execute_batch("ROLLBACK").is_ok();
            if out.is_ok() {
                let e = "the query left a transaction open; it is undone";
                return (Err(e.to_string()), keep);
            }
        }
        (out, keep)
    }
}
