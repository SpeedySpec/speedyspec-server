//! `MetaQueryApi` against WordPress 7.2-RC2: every recorded compat/meta-query step replayed on the memory hooks and
//! a `Wpdb` whose `prepare()` is WordPress's, single site and multisite; the filters' order; the clauses' alias
//! and cast; and the contract's conformance suite.

mod support;

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_php_serialize::semantics::get;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_db_contracts::Wpdb;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query::{MetaQueryApi, WpdbMetaTables};
use speedyspec_wp_query_contracts::MetaTables;
use speedyspec_wp_query_contracts::{MetaQueries, MetaQueryState, QueryError};
use support::{Calls, Scenario, TestWpdb, add_named_filter, assoc, decode, list, s};

fn sql_value(sql: &PhpValue) -> PhpValue {
    sql.clone()
}

/// `get_sql()`'s `join` and `where` as text.
struct Parts {
    join: String,
    where_: String,
}

fn parts(sql: PhpValue) -> Parts {
    let PhpValue::Array(items) = &sql else {
        panic!("get_sql() gave {sql:?}");
    };
    let text = |name: &str| match items
        .iter()
        .find(|(k, _)| *k == speedyspec_php_serialize::PhpKey::Str(name.as_bytes().to_vec()))
    {
        Some((_, PhpValue::Str(s))) => String::from_utf8_lossy(s).into_owned(),
        other => panic!("{name}: {other:?}"),
    };
    Parts {
        join: text("join"),
        where_: text("where"),
    }
}

/// A step's arguments 1-4 for `compat_meta_query()` and `compat_get_meta_sql()`: type, table, column, context.
fn sql_args(args: &[serde_json::Value]) -> (String, String, String, HookValue) {
    let text = |i: usize| args[i].as_str().unwrap().to_owned();
    let context = args.get(4).map_or(HookValue::Null, |c| {
        speedyspec_php_serialize::to_hook_value(&decode(c))
    });
    (text(1), text(2), text(3), context)
}

/// What a step returns, as setup.php's helper reports it, or the `TypeError` WordPress raised.
fn run_step(
    api: &MetaQueryApi,
    wpdb: &TestWpdb,
    hooks: &speedyspec_wp_hooks::WpHookApi,
    calls: &Calls,
    step: &serde_json::Value,
) -> Result<PhpValue, QueryError> {
    let args = step["args"].as_array().unwrap();
    let owner = HookValue::Null;
    wpdb.take_notices();
    match step["call"].as_str().unwrap() {
        "add_filter" => Ok(PhpValue::Bool(add_named_filter(
            hooks,
            calls,
            args[0].as_str().unwrap(),
            args[1].as_str().unwrap(),
            args[2].as_i64().unwrap(),
            args[3].as_i64().unwrap(),
        ))),
        "compat_meta_query" => {
            let (ty, table, column, context) = sql_args(args);
            let mut state = api.construct(&decode(&args[0]))?;
            let sql = api.get_sql(
                &mut state,
                &owner,
                ty.as_bytes(),
                table.as_bytes(),
                column.as_bytes(),
                &context,
            )?;
            Ok(assoc(vec![
                ("queries", state.queries.clone()),
                ("relation", state.relation.clone()),
                ("sql", sql_value(&sql)),
                ("clauses", state.clauses.clone()),
                ("has_or_relation", state.has_or_relation.clone()),
                ("meta_table", state.meta_table.clone()),
                ("meta_id_column", state.meta_id_column.clone()),
                ("primary_table", state.primary_table.clone()),
                ("primary_id_column", state.primary_id_column.clone()),
                ("table_aliases", state.table_aliases.clone()),
                ("notices", wpdb.take_notices()),
            ]))
        }
        "compat_meta_query_vars" => {
            let mut state = MetaQueryState::default();
            api.parse_query_vars(&mut state, &decode(&args[0]))?;
            let sql = api.get_sql(
                &mut state,
                &owner,
                b"post",
                b"wp_posts",
                b"ID",
                &HookValue::Null,
            )?;
            Ok(assoc(vec![
                ("queries", state.queries.clone()),
                ("relation", state.relation.clone()),
                ("has_or_relation", state.has_or_relation.clone()),
                ("sql", sql_value(&sql)),
                ("clauses", state.clauses.clone()),
                ("notices", wpdb.take_notices()),
            ]))
        }
        "compat_get_meta_sql" => {
            // get_meta_sql() (meta.php L1337): a new WP_Meta_Query's get_sql().
            let (ty, table, column, context) = sql_args(args);
            let mut state = api.construct(&decode(&args[0]))?;
            let sql = api.get_sql(
                &mut state,
                &owner,
                ty.as_bytes(),
                table.as_bytes(),
                column.as_bytes(),
                &context,
            )?;
            Ok(assoc(vec![
                ("sql", sql_value(&sql)),
                ("notices", wpdb.take_notices()),
            ]))
        }
        "compat_cast" => Ok(s(&api.get_cast_for_type(&decode(&args[0]))?)),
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

/// Replays every scenario of one recording; returns (steps passed, steps), panicking with every failure.
fn replay(multisite: bool, only_filters: Option<bool>) -> (usize, usize) {
    let mut failures = Vec::new();
    let (mut passed, mut total) = (0, 0);
    for Scenario {
        name,
        steps,
        recorded,
        ..
    } in support::scenarios("meta-query", multisite)
    {
        let has_filter = steps.iter().any(|st| st["call"] == "add_filter");
        if only_filters.is_some_and(|f| f != has_filter) {
            continue;
        }
        let (hooks, wpdb, api) = support::world(multisite);
        let calls: Calls = Rc::new(RefCell::new(Vec::new()));
        assert_eq!(steps.len(), recorded.len(), "{name}: a result per step");
        for (i, (step, record)) in steps.iter().zip(&recorded).enumerate() {
            total += 1;
            let returned = &record["returned"];
            let outcome = run_step(&api, &wpdb, &hooks, &calls, step);
            let ok = match (&outcome, returned.get("threw")) {
                (Err(QueryError::Type(message)), Some(_)) => {
                    if message == returned["message"].as_str().unwrap() {
                        true
                    } else {
                        failures.push(format!(
                            "{name}[{i}]: TypeError {message:?}, recorded {returned}"
                        ));
                        false
                    }
                }
                (Ok(actual), None) => {
                    let expected = comparable(returned);
                    if *actual == expected {
                        true
                    } else {
                        failures.push(format!("{name}[{i}]: {}", difference(actual, &expected)));
                        false
                    }
                }
                (outcome, _) => {
                    failures.push(format!("{name}[{i}]: {outcome:?}, recorded {returned}"));
                    false
                }
            };
            // The recorder logs only its own fixture callbacks; setup.php's named callbacks are not among them.
            assert_eq!(
                record["invocations"],
                serde_json::json!([]),
                "{name}[{i}]: no fixture callbacks"
            );
            if ok {
                passed += 1;
            }
        }
    }
    eprintln!(
        "{} {}: {passed}/{total} steps match",
        if multisite {
            "multisite"
        } else {
            "single site"
        },
        match only_filters {
            Some(true) => "(filtered scenarios)",
            Some(false) => "(unfiltered scenarios)",
            None => "(all scenarios)",
        }
    );
    assert!(
        failures.is_empty(),
        "{} of {total} steps differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    (passed, total)
}

#[test]
fn replays_recording() {
    replay(false, Some(false));
}

#[test]
fn replays_multisite_recording() {
    replay(true, None);
}

#[test]
fn filters_fire_in_order() {
    // The filtered scenarios' results match WordPress's.
    replay(false, Some(true));

    // And the hooks run as WordPress runs them: the alias filter once per first-order clause, in order, then
    // get_meta_sql once with the query's other arguments.
    let (hooks, _wpdb, api) = support::world(false);
    let calls: Calls = Rc::new(RefCell::new(Vec::new()));
    add_named_filter(
        &hooks,
        &calls,
        "get_meta_sql",
        "compat_filter_meta_sql",
        10,
        6,
    );
    add_named_filter(
        &hooks,
        &calls,
        "meta_query_find_compatible_table_alias",
        "compat_filter_alias",
        10,
        4,
    );
    let query = assoc(vec![
        ("relation", s("OR")),
        ("0", assoc(vec![("key", s("a")), ("value", s("x"))])),
        ("1", assoc(vec![("key", s("force")), ("value", s("y"))])),
    ]);
    let mut state = api.construct(&query).unwrap();
    let sql = parts(
        api.get_sql(
            &mut state,
            &HookValue::Str("the WP_Meta_Query".into()),
            b"post",
            b"wp_posts",
            b"ID",
            &HookValue::Str("c".into()),
        )
        .unwrap(),
    );
    assert!(
        sql.join
            .ends_with(" /* filtered post wp_posts.ID string */"),
        "{}",
        sql.join
    );

    let calls = calls.borrow();
    let names: Vec<&str> = calls.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "compat_filter_alias",
            "compat_filter_alias",
            "compat_filter_meta_sql"
        ]
    );

    // The first clause: no alias found yet, its compare and compare_key already set, the parent holding it.
    let (_, first) = &calls[0];
    assert_eq!(first[0], PhpValue::Bool(false));
    assert_eq!(
        first[1],
        assoc(vec![
            ("key", s("a")),
            ("value", s("x")),
            ("compare", s("=")),
            ("compare_key", s("="))
        ])
    );
    let PhpValue::Array(parent) = &first[2] else {
        panic!("the parent is an array")
    };
    assert_eq!(get(parent, "relation"), Some(&s("OR")));
    assert_eq!(
        parent[0].1, first[1],
        "the parent holds the clause as it is being changed"
    );
    assert_eq!(
        first[3],
        s("the WP_Meta_Query"),
        "the owner is passed on as $this"
    );

    // The second clause shares the first's join (OR, both '='), and sees the first with its alias and cast.
    let (_, second) = &calls[1];
    assert_eq!(second[0], s("wp_postmeta"));
    let PhpValue::Array(parent) = &second[2] else {
        panic!("the parent is an array")
    };
    assert_eq!(
        parent[0].1,
        assoc(vec![
            ("key", s("a")),
            ("value", s("x")),
            ("compare", s("=")),
            ("compare_key", s("=")),
            ("alias", s("wp_postmeta")),
            ("cast", s("CHAR")),
        ])
    );

    // get_meta_sql: the SQL, the queries, the type, the tables and the context.
    let (_, meta) = &calls[2];
    assert_eq!(meta.len(), 6);
    assert_eq!(meta[1], state.queries);
    assert_eq!(&meta[2..], &[s("post"), s("wp_posts"), s("ID"), s("c")]);
}

#[test]
fn clauses_carry_alias_and_cast() {
    let (_hooks, _wpdb, api) = support::world(false);
    let query = PhpValue::Array(vec![
        (
            PhpKey::Str(b"a".to_vec()),
            assoc(vec![("key", s("k1")), ("type", s("NUMERIC"))]),
        ),
        (PhpKey::Int(0), assoc(vec![("key", s("k2"))])),
    ]);
    let mut state = api.construct(&query).unwrap();
    let sql = parts(
        api.get_sql(
            &mut state,
            &HookValue::Null,
            b"post",
            b"wp_posts",
            b"ID",
            &HookValue::Null,
        )
        .unwrap(),
    );
    assert_eq!(
        state.clauses,
        assoc(vec![
            (
                "a",
                assoc(vec![
                    ("key", s("k1")),
                    ("type", s("NUMERIC")),
                    ("compare", s("=")),
                    ("compare_key", s("=")),
                    ("alias", s("wp_postmeta")),
                    ("cast", s("SIGNED")),
                ])
            ),
            (
                "mt1",
                assoc(vec![
                    ("key", s("k2")),
                    ("compare", s("=")),
                    ("compare_key", s("=")),
                    ("alias", s("mt1")),
                    ("cast", s("CHAR")),
                ])
            ),
        ])
    );
    assert_eq!(state.table_aliases, list(vec![s("wp_postmeta"), s("mt1")]));
    assert_eq!(
        sql.join,
        " INNER JOIN wp_postmeta ON ( wp_posts.ID = wp_postmeta.post_id )  \
         INNER JOIN wp_postmeta AS mt1 ON ( wp_posts.ID = mt1.post_id )"
    );
    // The queries keep none of it: get_sql() walks a copy.
    assert_eq!(
        state.queries,
        PhpValue::Array(vec![
            (
                PhpKey::Str(b"a".to_vec()),
                assoc(vec![("key", s("k1")), ("type", s("NUMERIC"))])
            ),
            (PhpKey::Int(0), assoc(vec![("key", s("k2"))])),
            (PhpKey::Str(b"relation".to_vec()), s("AND")),
        ])
    );

    // As recorded: clause-keys-and-casts step 0, named clauses with their casts, in WordPress's key order.
    let scenario = support::scenarios("meta-query", false)
        .into_iter()
        .find(|sc| sc.name == "clause-keys-and-casts")
        .unwrap();
    let mut state = api
        .construct(&decode(&scenario.steps[0]["args"][0]))
        .unwrap();
    api.get_sql(
        &mut state,
        &HookValue::Null,
        b"post",
        b"wp_posts",
        b"ID",
        &HookValue::Null,
    )
    .unwrap();
    let PhpValue::Array(recorded) = decode(&scenario.recorded[0]["returned"]) else {
        panic!("a result")
    };
    assert_eq!(Some(&state.clauses), get(&recorded, "clauses"));
}

#[test]
fn meta_tables_are_wpdbs_properties() {
    // The wpdb double names any table, as speedyspec-wp-db does: whether a type has one is the port's answer.
    let wpdb = Rc::new(TestWpdb::new());
    assert_eq!(wpdb.table_name("foometa"), "wp_foometa");
    let mut single = WpdbMetaTables::new(wpdb.clone(), false);
    single.register("thing", "wp_thingmeta");
    for (ty, table) in [
        ("post", Some("wp_postmeta")),
        ("comment", Some("wp_commentmeta")),
        ("term", Some("wp_termmeta")),
        ("user", Some("wp_usermeta")),
        ("thing", Some("wp_thingmeta")),
        ("blog", None),
        ("site", None),
        ("foo", None),
        ("Post", None),
        ("", None),
        ("my-type", None),
    ] {
        assert_eq!(
            single.meta_table(ty.as_bytes()).as_deref(),
            table.map(str::as_bytes),
            "single site: {ty:?}"
        );
    }
    let multisite = WpdbMetaTables::new(wpdb.clone(), true);
    assert_eq!(
        multisite.meta_table(b"blog").as_deref(),
        Some(b"wp_blogmeta".as_slice())
    );
    assert_eq!(
        multisite.meta_table(b"site").as_deref(),
        Some(b"wp_sitemeta".as_slice())
    );
    assert_eq!(multisite.meta_table(b"thing"), None, "not registered here");

    // get_sql() for a type without a meta table is WordPress's false, though wpdb would name `wp_foometa`.
    let (_hooks, _wpdb, api) = support::world(false);
    let mut state = api
        .construct(&list(vec![assoc(vec![("key", s("a"))])]))
        .unwrap();
    let sql = api.get_sql(
        &mut state,
        &HookValue::Null,
        b"foo",
        b"wp_foo",
        b"ID",
        &HookValue::Null,
    );
    assert!(matches!(sql, Ok(PhpValue::Bool(false))), "{sql:?}");
    assert_eq!(state.meta_table, PhpValue::Null);
}

/// WordPress 7.1.5's `sanitize_relation()` (L272): an array, a number or an unknown word is `AND`, never
/// `strtoupper()`'s `TypeError`, wherever a relation is read: the constructor, `sanitize_query()` at every level, a
/// first-order clause's own `relation`, `parse_query_vars()`, and the walk of a query that bypassed
/// `sanitize_query()`.
#[test]
fn relations_are_sanitized_as_wordpress_7_2_does() {
    let (_hooks, _wpdb, api) = support::world(false);
    let relation = assoc(vec![
        ("relation", list(vec![s("OR")])),
        ("0", assoc(vec![("key", s("a"))])),
        ("1", assoc(vec![("key", s("b"))])),
    ]);
    let state = api.construct(&relation).unwrap();
    assert_eq!(state.relation, s("AND"));
    assert_eq!(state.has_or_relation, PhpValue::Bool(false));
    let nested = api.construct(&list(vec![relation.clone()])).unwrap();
    assert_eq!(
        nested.has_or_relation,
        PhpValue::Bool(false),
        "a nested array relation is AND"
    );
    let mut vars = MetaQueryState::default();
    api.parse_query_vars(&mut vars, &assoc(vec![("meta_query", relation.clone())]))
        .unwrap();
    assert_eq!(vars.relation, s("AND"));

    // A first-order clause keeps its own relation, sanitized.
    let state = api
        .construct(&list(vec![assoc(vec![
            ("key", s("a")),
            ("relation", s("or")),
        ])]))
        .unwrap();
    let PhpValue::Array(items) = &state.queries else {
        panic!("{:?}", state.queries);
    };
    assert_eq!(
        items[0].1,
        assoc(vec![("key", s("a")), ("relation", s("OR"))])
    );

    // A query written to the property without sanitize_query(): its relation is sanitized by the walk, so an
    // unknown word never reaches the SQL.
    let mut state = MetaQueryState {
        queries: assoc(vec![
            ("0", assoc(vec![("key", s("a"))])),
            ("1", assoc(vec![("key", s("b"))])),
            ("relation", s("XOR 1=1 OR")),
        ]),
        ..MetaQueryState::default()
    };
    let sql = parts(
        api.get_sql(
            &mut state,
            &HookValue::Null,
            b"post",
            b"wp_posts",
            b"ID",
            &HookValue::Null,
        )
        .unwrap(),
    );
    assert!(
        sql.where_.contains("\n  AND \n") && !sql.where_.contains("XOR"),
        "{}",
        sql.where_
    );

    // An empty value leaves a clause that is no longer first-order: sanitized as a nested query.
    let state = api
        .construct(&list(vec![assoc(vec![
            ("value", list(Vec::new())),
            ("compare", s("IN")),
        ])]))
        .unwrap();
    assert_eq!(
        state.queries,
        assoc(vec![("0", list(Vec::new())), ("relation", s("OR"))])
    );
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
    let (_hooks, _wpdb, api) = support::world(false);
    let strtoupper = "strtoupper(): Argument #1 ($string) must be of type string, array given";
    let ab = || list(vec![s("a"), s("b")]);
    let one = |clause: Vec<(&str, PhpValue)>| list(vec![assoc(clause)]);
    let sql = |query: PhpValue| {
        let mut state = api.construct(&query).unwrap();
        api.get_sql(
            &mut state,
            &HookValue::Null,
            b"post",
            b"wp_posts",
            b"ID",
            &HookValue::Null,
        )
    };

    // get_cast_for_type() and get_sql() agree on an array type: strtoupper( $type ) (L324).
    assert_eq!(
        type_error(api.get_cast_for_type(&list(vec![s("DATE")]))),
        strtoupper
    );
    assert_eq!(
        api.get_cast_for_type(&list(Vec::new())).unwrap(),
        "CHAR",
        "empty() first"
    );
    assert_eq!(
        type_error(sql(one(vec![
            ("key", s("a")),
            ("type", list(vec![s("DATE")]))
        ]))),
        strtoupper
    );

    // strtoupper( $clause['compare'] ), strtoupper( $clause['compare_key'] ) (L542, L575), and the type_key test
    // of the REGEXP families (L684).
    assert_eq!(
        type_error(sql(one(vec![("key", s("a")), ("compare", ab())]))),
        strtoupper
    );
    assert_eq!(
        type_error(sql(one(vec![("key", s("a")), ("compare_key", ab())]))),
        strtoupper
    );
    assert_eq!(
        type_error(sql(one(vec![
            ("key", s("a")),
            ("compare_key", s("REGEXP")),
            ("type_key", ab())
        ]))),
        strtoupper
    );

    // trim( $clause['key'] ) (L671), count( $clause['key'] ) (L678), addcslashes() in esc_like() (L755).
    assert_eq!(
        type_error(sql(one(vec![("key", ab()), ("compare_key", s("="))]))),
        "trim(): Argument #1 ($string) must be of type string, array given"
    );
    assert_eq!(
        type_error(sql(one(vec![("key", s("k")), ("compare_key", s("IN"))]))),
        "count(): Argument #1 ($value) must be of type Countable|array, string given"
    );
    assert_eq!(
        type_error(sql(one(vec![
            ("key", s("k")),
            ("value", ab()),
            ("compare", s("LIKE"))
        ]))),
        "addcslashes(): Argument #1 ($string) must be of type string, array given"
    );
    // addcslashes() of an array key in the NOT EXISTS ... LIKE join (L602).
    assert_eq!(
        type_error(sql(one(vec![
            ("key", ab()),
            ("compare", s("NOT EXISTS")),
            ("compare_key", s("LIKE"))
        ]))),
        "addcslashes(): Argument #1 ($string) must be of type string, array given"
    );
    // preg_split() of an object value under IN (L735).
    let object = PhpValue::Object {
        class: "stdClass".into(),
        properties: Vec::new(),
    };
    assert_eq!(
        type_error(sql(one(vec![
            ("key", s("k")),
            ("value", object),
            ("compare", s("IN"))
        ]))),
        "preg_split(): Argument #2 ($subject) must be of type string, stdClass given"
    );
}

#[test]
fn get_sql_for_clause_called_directly() {
    let (_hooks, _wpdb, api) = support::world(false);
    let mut state = api
        .construct(&list(vec![assoc(vec![("key", s("a"))])]))
        .unwrap();
    api.get_sql(
        &mut state,
        &HookValue::Null,
        b"post",
        b"wp_posts",
        b"ID",
        &HookValue::Null,
    )
    .unwrap();
    // A numeric string key is stored as PHP stores it, as an int; an empty one falls back to the alias.
    let mut clause = assoc(vec![("key", s("b")), ("value", list(vec![s("1"), s("2")]))]);
    let parent = assoc(vec![("relation", s("AND"))]);
    let sql = api
        .get_sql_for_clause(&mut state, &HookValue::Null, &mut clause, &parent, "7")
        .unwrap();
    assert_eq!(
        sql.join,
        [b" INNER JOIN wp_postmeta AS mt1 ON ( wp_posts.ID = mt1.post_id )".as_slice()]
    );
    assert_eq!(
        sql.where_,
        [b"( mt1.meta_key = 'b' AND mt1.meta_value IN ('1','2') )".as_slice()]
    );
    let PhpValue::Array(clauses) = &state.clauses else {
        panic!("clauses")
    };
    assert!(clauses.iter().any(|(k, _)| *k == PhpKey::Int(7)));
    assert_eq!(
        get(
            match &clause {
                PhpValue::Array(c) => c,
                _ => unreachable!(),
            },
            "compare"
        ),
        Some(&s("IN"))
    );
}

#[test]
fn conformance() {
    let (_hooks, _wpdb, api) = support::world(false);
    speedyspec_wp_query_contracts::conformance::meta_queries_suite(&api);
}

/// SQL text is bytes: a latin1 meta key and value (`caf\xE9`, `\xE9t\xE9`), which are not UTF-8, reach the SQL
/// byte for byte, and so do a latin1 type, primary table and column.
#[test]
fn latin1_bytes_reach_the_sql_unchanged() {
    let (_hooks, _wpdb, api) = support::world(false);
    let b = |bytes: &[u8]| PhpValue::Str(bytes.to_vec());
    let query = list(vec![assoc(vec![
        ("key", b(b"caf\xE9")),
        ("value", b(b"\xE9t\xE9")),
    ])]);
    let mut state = api.construct(&query).unwrap();
    let sql = api
        .get_sql(
            &mut state,
            &HookValue::Null,
            b"post",
            b"wp_p\xE9sts",
            b"\xE9D",
            &HookValue::Null,
        )
        .unwrap();
    assert_eq!(
        sql,
        assoc(vec![
            (
                "join",
                b(b" INNER JOIN wp_postmeta ON ( wp_p\xE9sts.\xE9D = wp_postmeta.post_id )")
            ),
            (
                "where",
                b(b" AND ( \n  ( wp_postmeta.meta_key = 'caf\xE9' AND wp_postmeta.meta_value = '\xE9t\xE9' )\n)")
            ),
        ])
    );
    assert_eq!(state.primary_table, b(b"wp_p\xE9sts"));

    // The clause fragments the contract hands a Rust caller are the same bytes.
    let mut clause = assoc(vec![("key", b(b"caf\xE9")), ("compare_key", s("NOT LIKE"))]);
    let fragments = api
        .get_sql_for_clause(
            &mut state,
            &HookValue::Null,
            &mut clause,
            &assoc(vec![]),
            "",
        )
        .unwrap();
    assert_eq!(
        fragments.join,
        [b" INNER JOIN wp_postmeta AS mt1 ON ( wp_p\xE9sts.\xE9D = mt1.post_id )".as_slice()]
    );
    assert_eq!(
        fragments.where_,
        [b"NOT EXISTS (SELECT 1 FROM wp_postmeta mt2 WHERE mt2.post_ID = mt1.post_ID AND mt2.meta_key LIKE '{placeholder}caf\xE9{placeholder}' LIMIT 1)"
            .as_slice()]
    );
}
