//! `DateQueryApi` against WordPress 7.2-RC2: every recorded compat/date-query step replayed (single site and
//! multisite) on the memory hooks, a `Wpdb` whose `prepare()` is WordPress's, the options table setup.php
//! empties, a recording `Notices` and a `DateParser` answering from the recordings; the notices per step; the time
//! zone from `gmt_offset`; the `TypeError`s; and the contract's conformance suite.

mod support;

use std::rc::Rc;

use speedyspec_php_serialize::semantics::get;
use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_query::wp_timezone_string;
use speedyspec_wp_query_contracts::{DateQueries, DateQueryState, QueryError};
use support::date::{
    CLOCK, DateTable, DateWorld, TestOptions, date_table, date_world, notice_list,
};
use support::{Calls, Scenario, add_named_filter, assoc, decode, list, s};

/// The `WP_Date_Query` object the `get_date_sql` filter receives as `$query`: its public properties.
fn owner(state: &DateQueryState) -> HookValue {
    to_hook_value(&PhpValue::Object {
        class: "WP_Date_Query".into(),
        properties: vec![
            (PhpKey::Str(b"queries".to_vec()), state.queries.clone()),
            (PhpKey::Str(b"relation".to_vec()), state.relation.clone()),
            (PhpKey::Str(b"column".to_vec()), state.column.clone()),
            (PhpKey::Str(b"compare".to_vec()), state.compare.clone()),
            (PhpKey::Str(b"time_keys".to_vec()), state.time_keys.clone()),
        ],
    })
}

fn text_arg(value: &serde_json::Value) -> String {
    value.as_str().expect("a string argument").to_owned()
}

/// What a step returns, as setup.php's helper reports it (its notices included), or the `TypeError` WordPress
/// raised.
fn run_step(
    world: &DateWorld,
    calls: &Calls,
    step: &serde_json::Value,
) -> Result<PhpValue, QueryError> {
    let args = step["args"].as_array().unwrap();
    let arg = |i: usize| args.get(i).map_or(PhpValue::Null, decode);
    let api = &world.api;
    world
        .dates
        .clock
        .set(step["clock"].as_i64().unwrap_or(CLOCK));
    world.notices.take();
    world.wpdb.take_notices();
    let with_notices = |mut fields: Vec<(&str, PhpValue)>| {
        let mut notices = world.notices.take();
        // wpdb::prepare()'s own notices, which no recorded date step raises.
        if let PhpValue::Array(prepared) = world.wpdb.take_notices() {
            assert!(prepared.is_empty(), "prepare() raised {prepared:?}");
        }
        fields.push(("notices", notice_list(std::mem::take(&mut notices))));
        assoc(fields)
    };
    let fresh = DateQueryState::default();
    match step["call"].as_str().unwrap() {
        "add_filter" => Ok(PhpValue::Bool(add_named_filter(
            &world.hooks,
            calls,
            args[0].as_str().unwrap(),
            args[1].as_str().unwrap(),
            args[2].as_i64().unwrap(),
            args[3].as_i64().unwrap(),
        ))),
        "update_option" => Ok(PhpValue::Bool(
            world
                .options
                .update_option(&text_arg(&args[0]), to_hook_value(&arg(1)), HookValue::Null)
                .unwrap(),
        )),
        "compat_set_timezone" => {
            for (name, value) in [("timezone_string", arg(0)), ("gmt_offset", arg(1))] {
                world
                    .options
                    .update_option(name, to_hook_value(&value), HookValue::Null)
                    .unwrap();
            }
            Ok(PhpValue::Bool(true))
        }
        "compat_date_query" => {
            let column = args.get(1).map_or("post_date".to_owned(), text_arg);
            let state = api.construct(&arg(0), column.as_bytes())?;
            let sql = api.get_sql(&state, &owner(&state))?;
            Ok(with_notices(vec![
                ("queries", state.queries.clone()),
                ("relation", state.relation.clone()),
                ("column", state.column.clone()),
                ("compare", state.compare.clone()),
                ("sql", sql),
            ]))
        }
        "compat_date_build_value" => {
            let compare = text_arg(&args[0]);
            let value = api
                .build_value(compare.as_bytes(), &arg(1))
                .unwrap_or(PhpValue::Bool(false));
            Ok(with_notices(vec![("value", value)]))
        }
        "compat_date_build_mysql_datetime" => {
            let max = args
                .get(1)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let value = api.build_mysql_datetime(&arg(0), max)?;
            Ok(with_notices(vec![(
                "value",
                value.map_or(PhpValue::Bool(false), |v| s(&v)),
            )]))
        }
        "compat_date_build_time_query" => {
            let value = api.build_time_query(
                text_arg(&args[0]).as_bytes(),
                text_arg(&args[1]).as_bytes(),
                &arg(2),
                &arg(3),
                &arg(4),
            )?;
            Ok(with_notices(vec![(
                "value",
                value.map_or(PhpValue::Bool(false), PhpValue::Str),
            )]))
        }
        "compat_date_validate_column" => {
            let value = api.validate_column(text_arg(&args[0]).as_bytes())?;
            Ok(with_notices(vec![("value", s(&value))]))
        }
        "compat_date_validate_values" => {
            let value = api.validate_date_values(&arg(0))?;
            Ok(with_notices(vec![("value", PhpValue::Bool(value))]))
        }
        "compat_date_compare" => {
            let compare = api.get_compare(&fresh, &arg(0))?;
            let relation = api.sanitize_relation(&arg(1))?;
            Ok(with_notices(vec![
                ("compare", PhpValue::Str(compare)),
                ("relation", s(&relation)),
            ]))
        }
        other => panic!("an unknown step {other}"),
    }
}

/// The recorded result without `php_errors` (PHP's own warnings and deprecations, which the port does not raise).
fn comparable(recorded: &serde_json::Value) -> PhpValue {
    match decode(recorded) {
        PhpValue::Array(items) => PhpValue::Array(
            items
                .into_iter()
                .filter(|(k, _)| *k != PhpKey::Str(b"php_errors".to_vec()))
                .collect(),
        ),
        other => other,
    }
}

/// Where two results first differ, field by field.
fn difference(actual: &PhpValue, expected: &PhpValue) -> String {
    if let (PhpValue::Array(a), PhpValue::Array(e)) = (actual, expected) {
        for (k, ev) in e {
            let av = a.iter().find(|(ak, _)| ak == k).map(|(_, v)| v);
            if av != Some(ev) {
                return format!("field {k:?}:\n  actual   {av:?}\n  recorded {ev:?}");
            }
        }
        if a.len() != e.len() {
            return format!("extra fields: {a:?}");
        }
    }
    format!("actual {actual:?}\nrecorded {expected:?}")
}

/// Both recordings' scenarios, and the `date_create()` table built from them.
fn recordings() -> (Vec<Scenario>, Vec<Scenario>, Rc<DateTable>) {
    let single = support::scenarios("date-query", false);
    let multi = support::scenarios("date-query", true);
    let mut table = date_table(&single);
    table.extend(date_table(&multi));
    (single, multi, Rc::new(table))
}

/// One replayed step: where it is, what the port did, and what WordPress recorded.
struct Replayed {
    at: String,
    outcome: Result<PhpValue, QueryError>,
    recorded: serde_json::Value,
}

/// Replays every step of `scenarios`, each scenario in a fresh world.
fn replay(scenarios: &[Scenario], multisite: bool, table: &Rc<DateTable>) -> Vec<Replayed> {
    let mut out = Vec::new();
    for scenario in scenarios {
        let world = date_world(multisite, table.clone());
        let calls: Calls = Rc::default();
        assert_eq!(
            scenario.steps.len(),
            scenario.recorded.len(),
            "{}: a result per step",
            scenario.name
        );
        for (i, (step, record)) in scenario.steps.iter().zip(&scenario.recorded).enumerate() {
            assert_eq!(
                record["invocations"],
                serde_json::json!([]),
                "{}[{i}]: no fixture callbacks",
                scenario.name
            );
            out.push(Replayed {
                at: format!("{}[{i}]", scenario.name),
                outcome: run_step(&world, &calls, step),
                recorded: record["returned"].clone(),
            });
        }
    }
    out
}

/// Checks every replayed step against its recording; returns (passed, total) and panics with every failure.
fn check(label: &str, steps: &[Replayed]) -> (usize, usize) {
    let mut failures = Vec::new();
    let mut threw = 0;
    for step in steps {
        let failure = match (&step.outcome, step.recorded.get("threw")) {
            (Err(QueryError::Type(message)), Some(_)) => {
                threw += 1;
                (message != step.recorded["message"].as_str().unwrap())
                    .then(|| format!("TypeError {message:?}, recorded {}", step.recorded))
            }
            (Ok(actual), None) => {
                let expected = comparable(&step.recorded);
                (*actual != expected).then(|| difference(actual, &expected))
            }
            (outcome, _) => Some(format!("{outcome:?}, recorded {}", step.recorded)),
        };
        if let Some(f) = failure {
            failures.push(format!("{}: {f}", step.at));
        }
    }
    let passed = steps.len() - failures.len();
    eprintln!(
        "{label}: {passed}/{} steps match ({threw} TypeErrors raised where WordPress raised them)",
        steps.len()
    );
    assert!(
        failures.is_empty(),
        "{} of {} steps differ:\n{}",
        failures.len(),
        steps.len(),
        failures.join("\n\n")
    );
    (passed, steps.len())
}

#[test]
fn replays_recording() {
    let (single, _, table) = recordings();
    let (passed, total) = check("single site", &replay(&single, false, &table));
    assert_eq!((passed, total), (745, 745));
    let threw = single
        .iter()
        .flat_map(|sc| &sc.recorded)
        .filter(|r| r["returned"].get("threw").is_some())
        .count();
    assert_eq!(threw, 5, "the recording's TypeErrors");
}

#[test]
fn replays_multisite_recording() {
    let (_, multi, table) = recordings();
    let (passed, total) = check("multisite", &replay(&multi, true, &table));
    assert_eq!((passed, total), (84, 84));
}

#[test]
fn notices_match_recording() {
    let (single, multi, table) = recordings();
    let mut with_notices = 0;
    for (scenarios, multisite) in [(&single, false), (&multi, true)] {
        for step in replay(scenarios, multisite, &table) {
            if step.recorded.get("threw").is_some() {
                continue;
            }
            let PhpValue::Array(recorded) = comparable(&step.recorded) else {
                continue;
            };
            let Some(expected) = get(&recorded, "notices") else {
                continue;
            };
            let Ok(PhpValue::Array(actual)) = &step.outcome else {
                panic!("{}: a result with notices, got {:?}", step.at, step.outcome);
            };
            assert_eq!(
                get(actual, "notices"),
                Some(expected),
                "{}: the notices",
                step.at
            );
            if !matches!(expected, PhpValue::Array(n) if n.is_empty()) {
                with_notices += 1;
            }
        }
    }
    // 70 single-site steps and 1 multisite step raise _doing_it_wrong() notices.
    assert_eq!(with_notices, 71);
}

#[test]
fn timezone_from_gmt_offset() {
    let options = TestOptions::default();
    assert_eq!(wp_timezone_string(&options).unwrap(), s("+00:00"));
    for (offset, zone) in [
        ("5.5", "+05:30"),
        ("-3.75", "-03:45"),
        ("14", "+14:00"),
        ("-0.5", "-00:30"),
        ("", "+00:00"),
    ] {
        options
            .update_option(
                "timezone_string",
                HookValue::Str(String::new()),
                HookValue::Null,
            )
            .unwrap();
        options
            .update_option("gmt_offset", HookValue::Str(offset.into()), HookValue::Null)
            .unwrap();
        assert_eq!(
            wp_timezone_string(&options).unwrap(),
            s(zone),
            "gmt_offset {offset:?}"
        );
    }
    // A time zone name wins over the offset.
    options
        .update_option(
            "timezone_string",
            HookValue::Str("America/Chicago".into()),
            HookValue::Null,
        )
        .unwrap();
    assert_eq!(wp_timezone_string(&options).unwrap(), s("America/Chicago"));
}

/// The `TypeError` a call raises, with PHP's message.
fn type_error<T: std::fmt::Debug>(outcome: Result<T, QueryError>) -> String {
    match outcome {
        Err(QueryError::Type(message)) => message,
        other => panic!("expected a TypeError, got {other:?}"),
    }
}

#[test]
fn type_errors_carry_php_messages() {
    let world = date_world(false, Rc::default());
    let api = &world.api;
    let sql = |query: PhpValue| {
        let state = api.construct(&query, b"post_date")?;
        api.get_sql(&state, &HookValue::Null)
    };
    let one = |clause: Vec<(&str, PhpValue)>| list(vec![assoc(clause)]);
    let ab = || list(vec![s("a"), s("b")]);

    // mktime( 0, 0, 0, 12, 31, $_year ) in validate_date_values() (L318), from __construct() and directly.
    let mktime = "mktime(): Argument #6 ($year) must be of type ?int, string given";
    assert_eq!(
        type_error(api.construct(
            &one(vec![("year", s("x")), ("month", PhpValue::Int(2))]),
            b"post_date"
        )),
        mktime
    );
    assert_eq!(
        type_error(api.validate_date_values(&assoc(vec![("year", s("2026abc"))]))),
        mktime
    );
    assert_eq!(
        type_error(
            api.validate_date_values(&assoc(vec![("after", assoc(vec![("year", s("abc"))]))]))
        ),
        mktime,
        "in a nested after"
    );
    assert_eq!(
        type_error(api.validate_date_values(&assoc(vec![("year", list(vec![list(vec![])]))]))),
        "mktime(): Argument #6 ($year) must be of type ?int, array given",
        "an array year's first value"
    );
    assert_eq!(
        type_error(api.validate_date_values(&assoc(vec![("year", PhpValue::Float(1e30))]))),
        "mktime(): Argument #6 ($year) must be of type ?int, float given"
    );
    assert_eq!(
        type_error(api.validate_date_values(&s("2026"))),
        "array_key_exists(): Argument #2 ($array) must be of type array, string given"
    );

    // strtoupper( $relation ) (L1068): at the top, nested, and directly.
    let strtoupper = "strtoupper(): Argument #1 ($string) must be of type string, array given";
    assert_eq!(type_error(api.sanitize_relation(&ab())), strtoupper);
    assert_eq!(
        type_error(api.construct(
            &assoc(vec![("relation", ab()), ("month", PhpValue::Int(3))]),
            b"post_date"
        )),
        strtoupper
    );
    assert_eq!(
        type_error(api.construct(
            &list(vec![assoc(vec![
                ("relation", ab()),
                ("0", assoc(vec![("month", PhpValue::Int(3))]))
            ])]),
            b"post_date"
        )),
        strtoupper,
        "a nested relation"
    );

    // str_contains( $column, '.' ) (L503) for an array column a caller put in the state: esc_sql() keeps it an
    // array.
    let state = DateQueryState {
        queries: list(vec![assoc(vec![
            ("month", PhpValue::Int(3)),
            ("column", ab()),
        ])]),
        ..DateQueryState::default()
    };
    assert_eq!(
        type_error(api.get_sql(&state, &HookValue::Null)),
        "str_contains(): Argument #1 ($haystack) must be of type string, array given"
    );
    // Through the constructor WordPress never gets there: the array column is a nested query that inherits it,
    // without end, until PHP's memory runs out (compat/date-query/breaks.json). The port raises Recursion.
    for key in ["column", "compare"] {
        let outcome = sql(one(vec![("month", PhpValue::Int(3)), (key, ab())]));
        assert!(
            matches!(&outcome, Err(QueryError::Recursion(m)) if m.contains(key)),
            "{key}: {outcome:?}"
        );
    }

    // preg_match() of an object in build_mysql_datetime() (L911).
    let object = PhpValue::Object {
        class: "stdClass".into(),
        properties: Vec::new(),
    };
    assert_eq!(
        type_error(api.build_mysql_datetime(&object, false)),
        "preg_match(): Argument #2 ($subject) must be of type string, stdClass given"
    );

    // sanitize_query() of a value that is not an array: PHP's errors for writing $queries['column'].
    let state = DateQueryState::default();
    assert_eq!(
        type_error(api.sanitize_query(&state, &s("x"), None)),
        "Cannot access offset of type string on string"
    );
    // An Error, not a TypeError.
    match api.sanitize_query(&state, &PhpValue::Int(5), None) {
        Err(QueryError::Thrown { class, message }) => {
            assert_eq!(
                (class.as_str(), message.as_str()),
                ("Error", "Cannot use a scalar value as an array")
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        api.sanitize_query(&state, &PhpValue::Null, None).unwrap(),
        assoc(vec![
            ("column", s("post_date")),
            ("compare", s("=")),
            ("relation", s("AND"))
        ]),
        "null becomes an array"
    );
}

#[test]
fn filters_fire_with_their_arguments() {
    let world = date_world(false, Rc::default());
    let calls: Calls = Rc::default();
    add_named_filter(
        &world.hooks,
        &calls,
        "get_date_sql",
        "compat_filter_date_sql",
        10,
        2,
    );
    add_named_filter(
        &world.hooks,
        &calls,
        "date_query_valid_columns",
        "compat_filter_date_columns",
        10,
        1,
    );
    let state = world
        .api
        .construct(
            &assoc(vec![
                ("month", PhpValue::Int(3)),
                ("column", s("custom_date")),
            ]),
            b"post_date",
        )
        .unwrap();
    let sql = world.api.get_sql(&state, &owner(&state)).unwrap();
    assert_eq!(
        sql,
        s(" AND ( \n  MONTH( custom_date ) = 3\n) /* filtered wp_posts.post_date */")
    );
    let calls = calls.borrow();
    let names: Vec<&str> = calls.iter().map(|(n, _)| n.as_str()).collect();
    // The constructor validates `post_date`, the clause its own column, then get_sql() filters the where.
    assert_eq!(
        names,
        [
            "compat_filter_date_columns",
            "compat_filter_date_columns",
            "compat_filter_date_sql"
        ]
    );
    let PhpValue::Array(columns) = &calls[0].1[0] else {
        panic!("the valid columns")
    };
    assert_eq!(columns.len(), 7, "single site: the seven core columns");
    assert_eq!(calls[2].1.len(), 2, "the where and the WP_Date_Query");
    drop(calls);

    // On multisite wp_blogs' columns are valid and prefixed.
    let multi = date_world(true, Rc::default());
    assert_eq!(
        multi.api.validate_column(b"registered").unwrap(),
        "wp_blogs.registered"
    );
    assert_eq!(
        world.api.validate_column(b"last_updated").unwrap(),
        "wp_posts.post_date"
    );
}

#[test]
fn conformance() {
    let world = date_world(false, Rc::default());
    let notices = || {
        world
            .notices
            .take()
            .into_iter()
            .map(|(_, message, _)| message)
            .collect()
    };
    speedyspec_wp_query_contracts::conformance::date_queries_suite(&world.api, &notices);
}

#[test]
fn runaway_is_detected_where_it_starts_and_deep_queries_pass() {
    let world = date_world(false, Rc::default());
    let api = &world.api;

    // 300 levels of nesting, as WordPress 7.2-RC2 builds them (PHP 8.5: 181536 bytes of SQL).
    let mut deep = assoc(vec![("month", PhpValue::Int(3))]);
    for _ in 0..300 {
        deep = list(vec![deep]);
    }
    let state = api.construct(&deep, b"post_date").unwrap();
    let PhpValue::Str(sql) = api.get_sql(&state, &HookValue::Null).unwrap() else {
        panic!("not a string");
    };
    let sql = String::from_utf8(sql).unwrap();
    assert_eq!(sql.len(), 181_536);
    assert_eq!(sql.matches("MONTH( wp_posts.post_date ) = 3").count(), 1);

    // An array column with its own column is a nested query that ends, as in WordPress: the clause keeps the
    // query's column.
    let ends = list(vec![assoc(vec![
        ("month", PhpValue::Int(3)),
        (
            "column",
            assoc(vec![("column", s("comment_date")), ("x", PhpValue::Int(1))]),
        ),
    ])]);
    let state = api.construct(&ends, b"post_date").unwrap();
    assert_eq!(
        api.get_sql(&state, &HookValue::Null).unwrap(),
        s(" AND ( \n  MONTH( wp_posts.post_date ) = 3\n)")
    );

    // The endless case, a level down: the nested array lacks its own compare.
    let endless = list(vec![assoc(vec![
        ("month", PhpValue::Int(3)),
        (
            "column",
            assoc(vec![
                ("column", s("comment_date")),
                ("compare", list(vec![])),
            ]),
        ),
    ])]);
    assert!(matches!(
        api.construct(&endless, b"post_date"),
        Err(QueryError::Recursion(_))
    ));
}

#[test]
fn esc_html_is_given_the_raw_values() {
    let world = date_world(false, Rc::default());
    world
        .api
        .validate_date_values(&assoc(vec![
            ("month", PhpValue::Int(13)),
            ("year", PhpValue::Int(2026)),
            ("week", PhpValue::Int(54)),
        ]))
        .unwrap();
    let asked = world.escaper.asked.borrow().clone();
    assert_eq!(
        asked,
        [
            // month 13: the value, the key, then the int bounds.
            PhpValue::Int(13),
            s("month"),
            PhpValue::Int(1),
            PhpValue::Int(12),
            // week 54: its maximum is gmdate( 'W' )'s string.
            PhpValue::Int(54),
            s("week"),
            PhpValue::Int(1),
            s("53"),
        ]
    );
}

#[test]
fn a_bad_timezone_throws_as_date_time_zone_does() {
    let world = date_world(false, Rc::default());
    world
        .options
        .force("timezone_string", HookValue::Str("Not/AZone".into()));
    let expected = "DateTimeZone::__construct(): Unknown or bad timezone (Not/AZone)";
    for outcome in [
        world
            .api
            .build_mysql_datetime(&s("2026-03-15 yesterday"), false),
        // current_time( 'Y' ) for a partial array.
        world
            .api
            .build_mysql_datetime(&assoc(vec![("month", PhpValue::Int(3))]), false),
    ] {
        match outcome {
            Err(QueryError::Thrown { class, message }) => {
                assert_eq!(
                    (class.as_str(), message.as_str()),
                    ("DateInvalidTimeZoneException", expected)
                );
            }
            other => panic!("{other:?}"),
        }
    }
    // The forms WordPress reads itself never ask for the zone.
    assert_eq!(
        world
            .api
            .build_mysql_datetime(&s("2026-03"), false)
            .unwrap()
            .as_deref(),
        Some("2026-03-01 00:00:00")
    );
}

#[test]
fn option_failures_propagate() {
    let world = date_world(false, Rc::default());
    let options_error = |outcome: Result<String, QueryError>| match outcome {
        Err(QueryError::Options(message)) => message,
        other => panic!("expected an options failure, got {other:?}"),
    };
    *world.options.failing.borrow_mut() = Some("start_of_week".into());
    let state = world
        .api
        .construct(&assoc(vec![("week", PhpValue::Int(12))]), b"post_date")
        .unwrap();
    assert!(
        options_error(
            world
                .api
                .get_sql(&state, &HookValue::Null)
                .map(|_| String::new())
        )
        .contains("start_of_week")
    );
    *world.options.failing.borrow_mut() = Some("timezone_string".into());
    assert!(
        options_error(
            world
                .api
                .build_mysql_datetime(&s("2026-03-15 yesterday"), false)
                .map(Option::unwrap_or_default)
        )
        .contains("timezone_string")
    );
    assert!(
        options_error(wp_timezone_string(&*world.options).map(|_| String::new()))
            .contains("timezone_string")
    );
}

/// SQL text is bytes: a latin1 date string reaches `date_create()` (the [`DateParser`] port) byte for byte, and a
/// latin1 compare reaches the SQL unchanged.
///
/// [`DateParser`]: speedyspec_wp_query_contracts::DateParser
#[test]
fn latin1_bytes_reach_the_parser_and_the_sql_unchanged() {
    let world = date_world(false, Rc::default());
    let api = &world.api;
    let b = |bytes: &[u8]| PhpValue::Str(bytes.to_vec());
    let state = api
        .construct(
            &list(vec![assoc(vec![("before", b(b"\xE9t\xE9"))])]),
            b"post_date",
        )
        .unwrap();
    assert_eq!(
        api.get_sql(&state, &HookValue::Null).unwrap(),
        s(" AND ( \n  wp_posts.post_date < '1970-01-01 00:00:00'\n)")
    );
    assert_eq!(
        *world.dates.asked_bytes.borrow(),
        vec![b"\xE9t\xE9".to_vec()]
    );

    // `$this->compare` set to latin1 bytes, used where the clause's own compare is not valid.
    let mut state = api
        .construct(
            &list(vec![assoc(vec![("year", PhpValue::Int(2026))])]),
            b"post_date",
        )
        .unwrap();
    state.compare = b(b"\xE9");
    if let PhpValue::Array(queries) = &mut state.queries
        && let Some((_, PhpValue::Array(clause))) = queries.first_mut()
        && let Some(slot) = clause
            .iter_mut()
            .find(|(k, _)| *k == PhpKey::Str(b"compare".to_vec()))
    {
        slot.1 = s("none");
    }
    assert_eq!(
        api.get_sql(&state, &HookValue::Null).unwrap(),
        b(b" AND ( \n  YEAR( wp_posts.post_date ) \xE9 2026\n)")
    );
    assert_eq!(api.get_compare(&state, &assoc(vec![])).unwrap(), b"\xE9");
    assert_eq!(
        api.build_time_query(
            b"wp_p\xE9sts.post_date",
            b"=",
            &PhpValue::Int(9),
            &PhpValue::Null,
            &PhpValue::Null
        )
        .unwrap(),
        Some(b"HOUR( wp_p\xE9sts.post_date ) = 9".to_vec())
    );
}
