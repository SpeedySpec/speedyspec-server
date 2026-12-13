//! The steps behind `wpdb`'s private methods: `_escape_identifier_value()` and `_do_query()`.

mod support;

use speedyspec_wp_db::{MemoryWpdbHost, WpdbState, escape_identifier_value};
use speedyspec_wp_db_contracts::WpValue;
use support::{Answer, filter, rig, rig_with, rows};

fn num_queries(state: &dyn WpdbState) -> u64 {
    let mut out = 0;
    state.read(&mut |s| out = s.num_queries);
    out
}

#[test]
fn escape_doubles_backticks_only() {
    assert_eq!(escape_identifier_value(b"a`b"), b"a``b".to_vec());
    assert_eq!(escape_identifier_value(b"plain"), b"plain".to_vec());
    // Byte-safe, as str_replace() is: invalid UTF-8 passes through untouched.
    assert_eq!(escape_identifier_value(b"\xff`"), b"\xff``".to_vec());
}

#[test]
fn quote_identifier_uses_the_escape() {
    assert_eq!(speedyspec_wp_db::quote_identifier("a`b"), "`a``b`");
}

#[test]
fn do_query_skips_the_query_filter() {
    let r = rig();
    filter(&r.hooks, "query", "rewrite", |_| {
        panic!("_do_query() does not filter")
    });
    r.store.answer(Answer::Rows(rows(&["a"], &[&[Some("1")]])));
    assert!(r.db.do_query(b"SELECT 1"));
    assert_eq!(num_queries(&*r.state), 1);
    assert_eq!(r.store.seen.borrow().len(), 1);
}

#[test]
fn do_query_counts_a_rejected_statement() {
    let r = rig();
    assert!(!r.db.do_query(b"NOT SQL AT ALL ("));
    // WordPress sends the text and MySQL rejects it: it still counts.
    assert_eq!(num_queries(&*r.state), 1);
    assert!(r.store.seen.borrow().is_empty());
}

#[test]
fn do_query_leaves_the_results_alone() {
    let r = rig();
    r.store.answer(Answer::Rows(rows(&["a"], &[&[Some("1")]])));
    r.db.query("SELECT a FROM t").unwrap();
    r.store
        .answer(Answer::Rows(rows(&["b"], &[&[Some("2")], &[Some("3")]])));
    assert!(r.db.do_query(b"SELECT b FROM u"));
    // query() reads the result into last_result; _do_query() only runs the statement.
    let mut n = 0;
    r.state.read(&mut |s| n = s.num_rows);
    assert_eq!(n, 1);
}

#[test]
fn do_query_logs_under_savequeries() {
    let host = MemoryWpdbHost::new();
    host.define("SAVEQUERIES", WpValue::Bool(true));
    let r = rig_with(host);
    assert!(r.db.do_query(b"SELECT 7"));
    let log = r.db.query_log();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].query, "SELECT 7");
}

#[test]
fn do_query_logs_a_rejected_statement_under_savequeries() {
    let host = MemoryWpdbHost::new();
    host.define("SAVEQUERIES", WpValue::Bool(true));
    let r = rig_with(host);
    // _do_query() times and logs whatever it sends, even text MySQL rejects.
    assert!(!r.db.do_query(b"NOT SQL AT ALL ("));
    let log = r.db.query_log();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].query, "NOT SQL AT ALL (");
    assert!(log[0].emitted.is_empty());
}

#[test]
fn do_query_never_logs_an_earlier_statements_timing() {
    let host = MemoryWpdbHost::new();
    host.define("SAVEQUERIES", WpValue::Bool(true));
    let r = rig_with(host);
    // set_sql_mode() runs on the store without logging, leaving its timing behind.
    r.db.set_sql_mode(&["ANSI".to_string()]).unwrap();
    let before = speedyspec_wp_db::microtime();
    assert!(!r.db.do_query(b"NOT SQL AT ALL ("));
    let log = r.db.query_log();
    assert_eq!(log.len(), 1);
    assert!(
        log[0].start >= before,
        "the rejected statement logged an earlier start"
    );
    assert!(log[0].emitted.is_empty());
}
