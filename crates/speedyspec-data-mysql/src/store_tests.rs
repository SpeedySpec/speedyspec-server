//! The store's sessions over a fake wire: init statements fail closed (P42), the read-only access mode is sent as
//! written and read back (P43), and a request's read-only lock lasts until the reset (P41).

use std::cell::RefCell;
use std::rc::Rc;

use mysql::Value;
use speedyspec_data::{DbError, DbValue, ExecResult, Row, Rows, SqlStore};
use speedyspec_data_query::parse_one;

use super::{Dial, Init, MySqlStore, READ_ONLY_SESSION, Wire};
use crate::SessionAccess;

/// What the fake server does, shared by every session it opens.
#[derive(Default)]
struct Server {
    /// Every statement each session received, as `"{session}: {sql}"`, and `"{session}: reset"`.
    log: Vec<String>,
    /// Sessions opened so far.
    sessions: usize,
    /// Statements to fail once each: an SQL prefix and the error code.
    fail: Vec<(&'static str, u16)>,
    /// Whether the server lacks `transaction_read_only` (MariaDB before 11.1).
    no_transaction_read_only: bool,
    /// What the session's access mode reads back as after `SET SESSION TRANSACTION READ ONLY`; `None` honours it.
    reads_back: Option<&'static str>,
}

type Shared = Rc<RefCell<Server>>;

struct FakeDial(Shared);

struct FakeWire {
    server: Shared,
    session: usize,
    read_only: bool,
}

fn error(code: u16) -> mysql::Error {
    mysql::Error::MySqlError(mysql::MySqlError {
        state: "HY000".into(),
        message: format!("fake error {code}"),
        code,
    })
}

fn one(value: &str) -> Rows {
    let mut rows = Rows::default();
    rows.rows.push(Row::new(
        Rc::from(vec!["v".to_string()]),
        vec![DbValue::Text(value.into())],
    ));
    rows
}

impl Dial for FakeDial {
    fn dial(&self) -> mysql::Result<Box<dyn Wire>> {
        let mut server = self.0.borrow_mut();
        server.sessions += 1;
        Ok(Box::new(FakeWire {
            server: self.0.clone(),
            session: server.sessions,
            read_only: false,
        }))
    }
}

impl Wire for FakeWire {
    fn query(&mut self, sql: &str, _: Vec<Value>) -> mysql::Result<(Rows, ExecResult)> {
        let mut server = self.server.borrow_mut();
        server.log.push(format!("{}: {sql}", self.session));
        if let Some(at) = server
            .fail
            .iter()
            .position(|(prefix, _)| sql.starts_with(prefix))
        {
            let (_, code) = server.fail.remove(at);
            return Err(error(code));
        }
        let exec = ExecResult {
            rows_affected: 0,
            insert_id: None,
        };
        let mode = || {
            server
                .reads_back
                .unwrap_or(if self.read_only { "1" } else { "0" })
        };
        match sql {
            READ_ONLY_SESSION => {
                self.read_only = true;
                Ok((Rows::default(), exec))
            }
            "SELECT @@session.transaction_read_only" if server.no_transaction_read_only => {
                Err(error(1193))
            }
            "SELECT @@session.transaction_read_only" | "SELECT @@session.tx_read_only" => {
                Ok((one(mode()), exec))
            }
            _ => Ok((Rows::default(), exec)),
        }
    }

    fn reset(&mut self) -> mysql::Result<()> {
        self.server
            .borrow_mut()
            .log
            .push(format!("{}: reset", self.session));
        self.read_only = false;
        Ok(())
    }
}

fn names() -> Init {
    Init::Statement(Box::new(parse_one("SET NAMES 'utf8mb4'").unwrap()))
}

/// A store over a fake server; read-only when `read_only`.
fn store(server: &Shared, read_only: bool) -> Result<MySqlStore, DbError> {
    let mut init = vec![names()];
    if read_only {
        init.push(Init::ReadOnly);
    }
    MySqlStore::over(
        "default",
        Box::new(FakeDial(server.clone())),
        init,
        Default::default(),
    )
}

fn query(store: &MySqlStore, sql: &str) -> Result<Rows, DbError> {
    store.query(&parse_one(sql).unwrap())
}

fn log(server: &Shared) -> Vec<String> {
    server.borrow().log.clone()
}

/// The read-only statement and its read-back, on `session`.
fn locked(session: usize) -> Vec<String> {
    vec![
        format!("{session}: SET SESSION TRANSACTION READ ONLY"),
        format!("{session}: SELECT @@session.transaction_read_only"),
    ]
}

#[test]
fn the_read_only_mode_is_sent_as_written_and_read_back() {
    let server = Shared::default();
    let store = store(&server, true).unwrap();
    query(&store, "SELECT 1").unwrap();
    let got = log(&server);
    assert!(got[0].starts_with("1: SET NAMES"), "{got:?}");
    assert_eq!(got[1..3], locked(1)[..], "{got:?}");
    assert_eq!(got[3], "1: SELECT 1", "{got:?}");
}

#[test]
fn a_server_without_transaction_read_only_reads_tx_read_only() {
    let server = Shared::default();
    server.borrow_mut().no_transaction_read_only = true;
    let store = store(&server, true).unwrap();
    query(&store, "SELECT 1").unwrap();
    let got = log(&server);
    assert_eq!(
        got[1..],
        [
            "1: SET SESSION TRANSACTION READ ONLY",
            "1: SELECT @@session.transaction_read_only",
            "1: SELECT @@session.tx_read_only",
            "1: SELECT 1",
        ],
        "{got:?}"
    );
}

#[test]
fn a_session_that_does_not_read_back_read_only_is_never_served() {
    let server = Shared::default();
    server.borrow_mut().reads_back = Some("0");
    let refused = store(&server, true)
        .err()
        .expect("a read-write session was kept");
    assert!(
        matches!(&refused, DbError::Connection { message, .. } if message.contains("read-only")),
        "{refused:?}"
    );
    // Every later attempt fails the same way, and no statement reaches a session.
    let store = MySqlStore::over(
        "default",
        Box::new(FakeDial(server.clone())),
        vec![names(), Init::ReadOnly],
        Default::default(),
    );
    assert!(store.is_err());
    assert!(
        !log(&server).iter().any(|l| l.ends_with("SELECT 1")),
        "{:?}",
        log(&server)
    );
}

#[test]
fn an_init_failure_at_connect_opens_nothing() {
    let server = Shared::default();
    server.borrow_mut().fail.push(("SET NAMES", 1115));
    let refused = store(&server, false).err().expect("connected");
    assert!(matches!(refused, DbError::Connection { .. }), "{refused:?}");
}

#[test]
fn a_reconnect_whose_init_fails_is_dropped_and_never_served() {
    let server = Shared::default();
    let store = store(&server, true).unwrap();
    // The connection is lost.
    server.borrow_mut().fail.push(("SELECT 1", 2006));
    assert!(query(&store, "SELECT 1").is_err());
    // The next session's read-only mode fails: the statement is refused and never sent.
    server
        .borrow_mut()
        .fail
        .push(("SET SESSION TRANSACTION READ ONLY", 1105));
    let refused = query(&store, "SELECT 2").expect_err("served");
    assert!(matches!(refused, DbError::Connection { .. }), "{refused:?}");
    assert!(
        !log(&server).iter().any(|l| l.ends_with("SELECT 2")),
        "{:?}",
        log(&server)
    );
    // The one after opens a fresh session, read-only before it serves.
    query(&store, "SELECT 3").unwrap();
    let got = log(&server);
    let at = got.iter().position(|l| l == "3: SELECT 3").expect("served");
    assert_eq!(got[at - 2..at], locked(3)[..], "{got:?}");
}

#[test]
fn a_reset_whose_init_fails_drops_the_connection() {
    let server = Shared::default();
    let store = store(&server, true).unwrap();
    server
        .borrow_mut()
        .fail
        .push(("SET SESSION TRANSACTION READ ONLY", 1105));
    assert!(store.reset().is_err());
    // The reset session is gone: the next statement opens a fresh one, read-only first.
    query(&store, "SELECT 1").unwrap();
    let got = log(&server);
    assert!(got.contains(&"1: reset".to_string()), "{got:?}");
    assert!(!got.contains(&"1: SELECT 1".to_string()), "{got:?}");
    let at = got.iter().position(|l| l == "2: SELECT 1").expect("served");
    assert_eq!(got[at - 2..at], locked(2)[..], "{got:?}");
}

#[test]
fn a_request_lock_makes_a_read_write_session_read_only_until_the_reset() {
    let server = Shared::default();
    let access = SessionAccess::new();
    let store = Rc::new(store(&server, false).unwrap().locked_by(&access));
    access.track(&store);
    access.read_only().unwrap();
    // The handler's statement runs after the lock.
    query(&store, "INSERT INTO t VALUES (1)").unwrap();
    store.reset().unwrap();
    query(&store, "SELECT 1").unwrap();
    let got = log(&server);
    assert_eq!(
        got[1..],
        [
            "1: SET SESSION TRANSACTION READ ONLY",
            "1: SELECT @@session.transaction_read_only",
            "1: INSERT INTO t VALUES (1)",
            "1: reset",
            "1: SET NAMES 'utf8mb4'",
            "1: SELECT 1",
        ],
        "{got:?}"
    );
}

#[test]
fn a_session_reopened_under_a_request_lock_is_read_only() {
    let server = Shared::default();
    let access = SessionAccess::new();
    let store = Rc::new(store(&server, false).unwrap().locked_by(&access));
    access.track(&store);
    access.read_only().unwrap();
    server.borrow_mut().fail.push(("SELECT 1", 2006));
    assert!(query(&store, "SELECT 1").is_err());
    query(&store, "INSERT INTO t VALUES (1)").unwrap();
    let got = log(&server);
    let at = got
        .iter()
        .position(|l| l == "2: INSERT INTO t VALUES (1)")
        .expect("served");
    assert_eq!(got[at - 2..at], locked(2)[..], "{got:?}");
}

#[test]
fn a_request_lock_that_fails_drops_the_session() {
    let server = Shared::default();
    let access = SessionAccess::new();
    let store = Rc::new(store(&server, false).unwrap().locked_by(&access));
    access.track(&store);
    server
        .borrow_mut()
        .fail
        .push(("SET SESSION TRANSACTION READ ONLY", 1105));
    assert!(access.read_only().is_err());
    // Nothing runs on the session that failed to lock; the next one locks before it serves.
    query(&store, "INSERT INTO t VALUES (1)").unwrap();
    let got = log(&server);
    assert!(
        !got.contains(&"1: INSERT INTO t VALUES (1)".to_string()),
        "{got:?}"
    );
    let at = got
        .iter()
        .position(|l| l == "2: INSERT INTO t VALUES (1)")
        .expect("served");
    assert_eq!(got[at - 2..at], locked(2)[..], "{got:?}");
}
