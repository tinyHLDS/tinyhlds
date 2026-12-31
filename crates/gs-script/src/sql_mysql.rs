//! MySQL and servers that speak its protocol. Without TLS, so the server belongs on the
//! same computer or a network that is trusted. A query with values is a prepared
//! statement; one without may hold several statements.

use gs_proto::text::Text as _;
use mysql::consts::ColumnType;
use mysql::prelude::Queryable;
use mysql::{Conn, Opts, OptsBuilder, Params, QueryResult, TxOpts, Value};

use crate::db::{Answered, Budget, Cell, Config, Connection, Kind, Param, Request, Set};

pub(crate) struct Mysql(Conn);

fn say(e: mysql::Error) -> String {
    e.to_string()
}

pub(crate) fn open(config: &Config) -> Result<Mysql, String> {
    let Kind::Mysql {
        host,
        port,
        user,
        password,
        database,
        charset,
    } = &config.kind
    else {
        return Err("not a MySQL database".to_string());
    };
    let some = |s: &String| (!s.is_empty()).then(|| s.clone());
    let opts = OptsBuilder::new()
        .ip_or_hostname(Some(host.clone()))
        .tcp_port(*port)
        .user(some(user))
        .pass(some(password))
        .db_name(some(database))
        .prefer_socket(false)
        .tcp_connect_timeout(Some(config.connect_timeout))
        .read_timeout(Some(config.query_timeout))
        .write_timeout(Some(config.query_timeout))
        .init(vec![
            format!("SET NAMES {charset}"),
            // With it, a backslash would not escape and `db:escape` would be wrong.
            "SET SESSION sql_mode = REPLACE(@@sql_mode, 'NO_BACKSLASH_ESCAPES', '')".to_string(),
        ]);
    Conn::new(Opts::from(opts)).map(Mysql).map_err(say)
}

fn value(p: &Param) -> Value {
    match p {
        Param::Null => Value::NULL,
        Param::Bool(b) => Value::Int(i64::from(*b)),
        Param::Int(n) => Value::Int(*n),
        Param::Num(n) => Value::Double(*n),
        Param::Bytes(b) => Value::Bytes(b.clone()),
    }
}

/// The part of a second as the column has it: `decimals` digits, which the text protocol
/// writes too.
fn fraction(micros: u32, decimals: u8) -> String {
    match usize::from(decimals) {
        digits @ 1..=6 => format!(".{:0digits$}", micros / 10u32.pow(6 - digits as u32)),
        _ => String::new(),
    }
}

/// A value of a column of `kind`. The text protocol sends numbers and dates as text;
/// a prepared statement gets them as values, which are written here the same way.
fn cell(value: Value, kind: ColumnType, decimals: u8) -> Cell {
    use ColumnType::*;
    match value {
        Value::NULL => Cell::Null,
        Value::Int(n) => Cell::Int(n),
        Value::UInt(n) => i64::try_from(n)
            .map_or_else(|_| Cell::Bytes(n.to_string().raw().into_owned()), Cell::Int),
        Value::Float(n) => Cell::Num(f64::from(n)),
        Value::Double(n) => Cell::Num(n),
        Value::Bytes(b) => {
            let text = std::str::from_utf8(&b).ok();
            let number = match kind {
                MYSQL_TYPE_TINY | MYSQL_TYPE_SHORT | MYSQL_TYPE_LONG | MYSQL_TYPE_INT24
                | MYSQL_TYPE_LONGLONG | MYSQL_TYPE_YEAR => {
                    text.and_then(|t| t.parse().ok()).map(Cell::Int)
                }
                MYSQL_TYPE_FLOAT | MYSQL_TYPE_DOUBLE => {
                    text.and_then(|t| t.parse().ok()).map(Cell::Num)
                }
                _ => None,
            };
            number.unwrap_or(Cell::Bytes(b))
        }
        Value::Date(y, mo, d, h, mi, s, micros) => {
            let mut text = format!("{y:04}-{mo:02}-{d:02}");
            if !matches!(kind, MYSQL_TYPE_DATE | MYSQL_TYPE_NEWDATE) {
                text += &format!(" {h:02}:{mi:02}:{s:02}{}", fraction(micros, decimals));
            }
            Cell::Bytes(text.raw().into_owned())
        }
        Value::Time(negative, days, h, m, s, micros) => {
            let sign = if negative { "-" } else { "" };
            let hours = u64::from(days) * 24 + u64::from(h);
            let fraction = fraction(micros, decimals);
            Cell::Bytes(
                format!("{sign}{hours:02}:{m:02}:{s:02}{fraction}")
                    .raw()
                    .into_owned(),
            )
        }
    }
}

/// The connection's socket, to close it while a result borrows the connection.
/// The client library gives it on unix only: elsewhere a result that is too large is read to
/// its end, and only then refused.
#[derive(Clone, Copy)]
struct Socket(#[cfg(unix)] std::os::fd::RawFd);

impl Socket {
    fn of(_conn: &Conn) -> Socket {
        Socket(
            #[cfg(unix)]
            std::os::fd::AsRawFd::as_raw_fd(_conn),
        )
    }

    /// Nothing more is read: a result that is dropped reads all of its rows otherwise.
    fn close(self) {
        // SAFETY: the number is that of the socket the connection holds open, which
        // outlives the query, and shutdown leaves it open.
        #[cfg(unix)]
        unsafe {
            libc::shutdown(self.0, libc::SHUT_RDWR);
        }
    }
}

fn read<P: mysql::prelude::Protocol>(
    mut result: QueryResult<'_, '_, '_, P>,
    budget: &mut Budget,
    socket: Socket,
) -> Result<Vec<Set>, String> {
    let over = |e| {
        socket.close();
        e
    };
    let mut sets = Vec::new();
    while let Some(rows) = result.iter() {
        budget.set().map_err(over)?;
        let columns = rows.columns();
        let columns = columns.as_ref();
        let mut set = Set {
            columns: columns.iter().map(|c| c.name_str().into_owned()).collect(),
            rows: Vec::new(),
            affected: rows.affected_rows(),
            insert_id: rows.last_insert_id().unwrap_or(0) as i64,
        };
        let kinds: Vec<_> = columns
            .iter()
            .map(|c| (c.column_type(), c.decimals()))
            .collect();
        for row in rows {
            let cells: Vec<Cell> = row
                .map_err(say)?
                .unwrap()
                .into_iter()
                .zip(&kinds)
                .map(|(v, &(kind, decimals))| cell(v, kind, decimals))
                .collect();
            budget.row(&cells).map_err(over)?;
            set.rows.push(cells);
        }
        sets.push(set);
    }
    Ok(sets)
}

fn query(
    conn: &mut impl Queryable,
    sql: &str,
    params: &[Param],
    budget: &mut Budget,
    socket: Socket,
) -> Result<Vec<Set>, String> {
    if params.is_empty() {
        return read(conn.query_iter(sql).map_err(say)?, budget, socket);
    }
    let params = Params::Positional(params.iter().map(value).collect());
    let statement = conn.prep(sql).map_err(say)?;
    let result = conn.exec_iter(statement, params).map_err(say)?;
    read(result, budget, socket)
}

impl Mysql {
    fn all(&mut self, request: &Request) -> Answered {
        let mut budget = Budget::default();
        let socket = Socket::of(&self.0);
        if !request.transaction {
            return request
                .queries
                .iter()
                .map(|(sql, p)| query(&mut self.0, sql, p, &mut budget, socket))
                .collect();
        }
        // Dropped without a commit, it rolls back.
        let mut tx = self.0.start_transaction(TxOpts::default()).map_err(say)?;
        let out = request
            .queries
            .iter()
            .map(|(sql, p)| query(&mut tx, sql, p, &mut budget, socket))
            .collect::<Answered>()?;
        tx.commit().map_err(say)?;
        Ok(out)
    }
}

impl Connection for Mysql {
    fn run(&mut self, request: &Request) -> (Answered, bool) {
        let out = self.all(request);
        // After an error the protocol may be out of step: connect anew.
        let keep = out.is_ok() || self.0.ping().is_ok();
        (out, keep)
    }
}

/// Against a small server of the test's own that speaks the protocol, on loopback.
#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc::{channel, Sender};
    use std::time::Duration;

    use super::*;
    use crate::db::State;

    fn send(to: &mut TcpStream, seq: &mut u8, payload: &[u8]) {
        let mut packet = (payload.len() as u32).to_le_bytes()[..3].to_vec();
        packet.push(*seq);
        packet.extend_from_slice(payload);
        *seq = seq.wrapping_add(1);
        let _ = to.write_all(&packet);
    }

    fn receive(from: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
        let mut head = [0; 4];
        from.read_exact(&mut head).ok()?;
        let mut body = vec![0; u32::from_le_bytes([head[0], head[1], head[2], 0]) as usize];
        from.read_exact(&mut body).ok()?;
        Some((head[3], body))
    }

    const OK: &[u8] = &[0, 0, 0, 2, 0, 0, 0];
    const EOF: &[u8] = &[0xfe, 0, 0, 2, 0];

    /// A column of whole numbers named `n`.
    fn column() -> Vec<u8> {
        let mut c = b"\x03def\x00\x00\x00\x01n\x00\x0c\x21\x00".to_vec();
        c.extend_from_slice(&[11, 0, 0, 0, 3, 0, 0, 0, 0, 0]);
        c
    }

    fn serve(mut stream: TcpStream, seen: Sender<(u8, Vec<u8>)>) {
        let mut hello = b"\x0a8.0.0\0\x01\0\0\0abcdefgh\0".to_vec();
        // Protocol 41, secure connection, plugin auth, multi statements and results.
        let capabilities: u32 = 0x000f_a20f;
        hello.extend_from_slice(&capabilities.to_le_bytes()[..2]);
        hello.extend_from_slice(&[0x21, 2, 0]);
        hello.extend_from_slice(&capabilities.to_le_bytes()[2..]);
        hello.push(21);
        hello.extend_from_slice(&[0; 10]);
        hello.extend_from_slice(b"ijklmnopqrst\0mysql_native_password\0");
        send(&mut stream, &mut 0, &hello);
        let Some((seq, login)) = receive(&mut stream) else {
            return;
        };
        let _ = seen.send((0, login));
        send(&mut stream, &mut (seq + 1), OK);
        while let Some((_, body)) = receive(&mut stream) {
            let (&command, rest) = body.split_first().expect("a command");
            let _ = seen.send((command, rest.to_vec()));
            let seq = &mut 1;
            let text = gs_proto::text::decode(rest).into_owned();
            match command {
                1 => return,
                // A query.
                3 if text.starts_with("SELECT @@") || text.starts_with("select n") => {
                    let value: &[u8] = if text.starts_with("SELECT @@") {
                        b"\x0816777216"
                    } else {
                        b"\x015"
                    };
                    send(&mut stream, seq, &[1]);
                    send(&mut stream, seq, &column());
                    send(&mut stream, seq, EOF);
                    send(&mut stream, seq, value);
                    send(&mut stream, seq, EOF);
                }
                // More rows than a result may have, and then no end for a while.
                3 if text == "select many" => {
                    send(&mut stream, seq, &[1]);
                    send(&mut stream, seq, &column());
                    send(&mut stream, seq, EOF);
                    for _ in 0..10_100 {
                        send(&mut stream, seq, b"\x015");
                    }
                    std::thread::sleep(Duration::from_secs(4));
                    return;
                }
                3 if text == "bad" => {
                    send(&mut stream, seq, b"\xff\x28\x04#42000near s3cret\nx");
                }
                // Prepare: one value, no columns.
                0x16 => {
                    send(&mut stream, seq, &[0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0]);
                    send(&mut stream, seq, &column());
                    send(&mut stream, seq, EOF);
                }
                // Execute: one row changed, id 7.
                0x17 => send(&mut stream, seq, &[0, 1, 7, 2, 0, 0, 0]),
                // Closing a statement gets no answer.
                0x19 => {}
                _ => send(&mut stream, seq, OK),
            }
        }
    }

    fn holds(bytes: &[u8], part: &str) -> bool {
        bytes.windows(part.len()).any(|w| w == part.as_bytes())
    }

    #[test]
    fn o2_dates_of_a_prepared_statement_read_as_the_text_of_the_server() {
        let text = |value, kind, decimals| match cell(value, kind, decimals) {
            Cell::Bytes(b) => String::from_utf8(b).expect("text"),
            _ => panic!("not a text"),
        };
        let day = Value::Date(1970, 1, 2, 0, 0, 0, 0);
        assert_eq!(text(day, ColumnType::MYSQL_TYPE_DATE, 0), "1970-01-02");
        let at = Value::Date(2026, 3, 29, 2, 30, 0, 12_000);
        let whole = text(at.clone(), ColumnType::MYSQL_TYPE_DATETIME, 0);
        assert_eq!(whole, "2026-03-29 02:30:00");
        let millis = text(at, ColumnType::MYSQL_TYPE_DATETIME, 3);
        assert_eq!(millis, "2026-03-29 02:30:00.012");
        let span = Value::Time(true, 34, 22, 59, 59, 500_000);
        assert_eq!(text(span, ColumnType::MYSQL_TYPE_TIME, 1), "-838:59:59.5");
    }

    #[test]
    fn o2_o3_mysql_sends_values_apart_from_the_query_and_hides_the_password() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let (tx, seen) = channel();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, tx.clone());
            }
        });
        let config = Config {
            kind: Kind::Mysql {
                host: "127.0.0.1".into(),
                port,
                user: "th".into(),
                password: "s3cret".into(),
                database: "th".into(),
                charset: "utf8mb4".into(),
            },
            connect_timeout: Duration::from_secs(5),
            query_timeout: Duration::from_secs(5),
        };
        let mut state = State::default();
        let mut run = |sql: &str, params: Vec<Param>| {
            let request = Request {
                queries: vec![(sql.to_string(), params)],
                transaction: false,
            };
            state.run(config.clone(), &request)
        };
        let hostile = "x'); drop table t; --";
        let insert = "insert into t values (?)";
        let sets = run(insert, vec![Param::Bytes(hostile.into())]).expect("runs");
        assert_eq!((sets[0][0].affected, sets[0][0].insert_id), (1, 7));
        let sets = run("select n from t", Vec::new()).expect("runs");
        assert!(matches!(sets[0][0].rows[0][0], Cell::Int(5)));
        // The rest of a result that is too large is not waited for.
        let start = std::time::Instant::now();
        let error = run("select many", Vec::new()).err().expect("too large");
        assert!(error.contains("too large"), "{error}");
        // The client library gives no access to its socket on Windows, so the rows are read.
        assert!(cfg!(windows) || start.elapsed() < Duration::from_secs(3));
        run("select n from t", Vec::new()).expect("a new connection");
        let error = run("bad", Vec::new()).err().expect("an error");
        assert!(error.contains("***") && !error.contains("s3cret") && !error.contains('\n'));
        let seen: Vec<_> = seen.try_iter().collect();
        for (command, body) in &seen {
            assert!(!holds(body, "s3cret"), "the password went as text");
            // Only the execution of the statement has the value.
            assert_eq!(holds(body, hostile), *command == 0x17, "command {command}");
        }
        assert!(seen
            .iter()
            .any(|(c, b)| *c == 0x16 && b == insert.as_bytes()));
        assert!(seen
            .iter()
            .any(|(c, b)| *c == 3 && holds(b, "NO_BACKSLASH_ESCAPES")));
        assert!(!seen.iter().any(|(c, b)| *c == 3 && holds(b, "insert")));
    }
}
