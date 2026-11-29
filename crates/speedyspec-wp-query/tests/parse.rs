//! `QueryParserApi` against WordPress 7.2-RC2: the compat/query-parse steps replayed on the memory hooks, a `Wpdb`
//! whose `prepare()` is WordPress's, an options double fed by each step's options, and port doubles answering from
//! the seed (`support/site.rs`). Each step's state is rebuilt from its recorded diff and compared in order, every
//! field but PHP's engine warnings and deprecations (`php_errors`).
//!
//! The steps here are the PHP semantics (`compat_php`), `fill_query_vars()`, `init()`, `get()`, `set()`,
//! `set_404()`, `query_vars_hash`, and every `parse_query()` and `parse_tax_query()` step: plain, hooked (setup.php's
//! helpers as Rust twins), overridden (a `$this` that answers as `Compat_Query_Override` does and records each
//! overridden call) and with odd values; and compat/query-parse-rest's, during a REST request.

mod support;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query::{
    NoPostObjects, NoRequest, NoTaxonomies, NoTerms, NoTranslations, NobodyLoggedIn, ParserPorts,
    PlainFormatting, PlainObjects, QueryExposure, QueryParserApi, QueryThis, VarsRef, php_builtins,
    query_vars_hash,
};
use speedyspec_wp_query_contracts::conformance::query_parser_suite;
use speedyspec_wp_query_contracts::{QueryError, QueryFlags, QueryParser, QueryState};
use support::date::TestOptions;
use support::parse::{
    Baselines, entries, field, flags, owner, parse_scenarios, plain, reported, rest_scenarios,
    set_prop,
};
use support::replay::{
    OverrideQuery, RecordedState, World, answer, args, assert_state, assert_state_of, attempt,
    prefix, recorded_state, returned, state_from, without_php_errors,
};
use support::site::SiteStrings;
use support::{Scenario, TestWpdb, assoc, hooks, list, php_key, s};

#[test]
fn php_semantics_match_recording() {
    let mut replayed = 0;
    for scenario in parse_scenarios() {
        for (i, step) in scenario.steps.iter().enumerate() {
            if step["call"] != "compat_php" {
                continue;
            }
            let call = args(step);
            let PhpValue::Str(function) = &call[0] else {
                panic!("a function name");
            };
            let function = std::str::from_utf8(function).unwrap();
            let given: Vec<PhpValue> = entries(&call[1]).iter().map(|(_, v)| v.clone()).collect();
            let outcome = php_builtins::call(&SiteStrings, function, &given);
            let mut report = match (function, outcome) {
                ("sort", Ok(sorted)) => vec![("returned", PhpValue::Bool(true)), ("array", sorted)],
                (_, outcome) => attempt(outcome),
            };
            report.push(("notices", list(vec![])));
            assert_eq!(
                assoc(report),
                without_php_errors(&returned(&scenario, i)),
                "{} step {i}: {function}({given:?})",
                scenario.name
            );
            replayed += 1;
        }
    }
    assert_eq!(replayed, 169, "every compat_php step");
}

#[test]
fn fill_and_init_match_recording() {
    let scenarios = parse_scenarios();
    let baselines = Baselines::recorded(&scenarios);
    let world = World::new();

    // The defaults scenario: a fresh query, and fill_query_vars( array() ).
    assert_eq!(
        reported(&QueryState::default()),
        baselines.props,
        "new WP_Query()'s properties"
    );
    assert_eq!(
        world
            .api
            .fill_query_vars(&PhpValue::Array(Vec::new()))
            .unwrap(),
        PhpValue::Array(baselines.fill.clone()),
        "fill_query_vars( array() )"
    );

    let mut fills = 0;
    let mut inits = 0;
    for scenario in &scenarios {
        for (i, step) in scenario.steps.iter().enumerate() {
            let context = format!("{} step {i}", scenario.name);
            match step["call"].as_str().unwrap() {
                "compat_fill_query_vars" => {
                    let mut report = attempt(world.api.fill_query_vars(&args(step)[0]));
                    report.push(("notices", world.notices()));
                    assert_eq!(
                        assoc(report),
                        without_php_errors(&returned(scenario, i)),
                        "{context}"
                    );
                    fills += 1;
                }
                "compat_init" => {
                    let recorded = field(&returned(scenario, i), "init").cloned().unwrap();
                    world.environment(&PhpValue::Null, false, &PhpValue::Null, false, 0);
                    let mut state = QueryState::default();
                    for (k, v) in entries(&args(step)[0]) {
                        let PhpKey::Str(name) = k else {
                            panic!("a property name")
                        };
                        set_prop(&mut state, std::str::from_utf8(name).unwrap(), v.clone());
                    }
                    world.api.init(&mut state);
                    assert_eq!(
                        field(&recorded, "returned"),
                        Some(&PhpValue::Null),
                        "{context}"
                    );
                    let expected = recorded_state(&baselines, field(&recorded, "state").unwrap());
                    assert_state(&context, &world, &state, &expected);
                    // init() unsets eight properties and resets the rest, whatever they held.
                    for (name, slot) in [
                        ("posts", &state.posts),
                        ("query", &state.query),
                        ("queried_object", &state.queried_object),
                        ("queried_object_id", &state.queried_object_id),
                        ("request", &state.request),
                        ("post", &state.post),
                        ("comments", &state.comments),
                        ("comment", &state.comment),
                    ] {
                        assert_eq!(*slot, None, "{context}: {name} is unset");
                    }
                    assert_eq!(
                        state.query_vars,
                        Some(PhpValue::Array(Vec::new())),
                        "{context}"
                    );
                    assert_eq!(state.current_post, Some(PhpValue::Int(-1)), "{context}");
                    inits += 1;
                }
                _ => {}
            }
        }
    }
    assert_eq!(
        (fills, inits),
        (3, 2),
        "every fill_query_vars and init step"
    );
}

#[test]
fn init_unsets_and_reparse() {
    let scenarios = parse_scenarios();
    let baselines = Baselines::recorded(&scenarios);
    let scenario = scenarios
        .iter()
        .find(|sc| sc.name == "init-and-reparse")
        .unwrap();
    for (i, step) in scenario.steps.iter().enumerate() {
        let context = format!("{} step {i}", scenario.name);
        let world = World::new();
        let recorded = returned(scenario, i);
        let given = args(step);
        match step["call"].as_str().unwrap() {
            "compat_init" => {
                world.environment(&PhpValue::Null, false, &PhpValue::Null, false, 0);
                let mut state = QueryState::default();
                for (k, v) in entries(&given[0]) {
                    let PhpKey::Str(name) = k else {
                        panic!("a property name")
                    };
                    set_prop(&mut state, std::str::from_utf8(name).unwrap(), v.clone());
                }
                world.api.init(&mut state);
                world.notices();
                let reparsed = field(&recorded, "reparsed").unwrap();
                let expected = recorded_state(&baselines, field(reparsed, "state").unwrap());
                world.tax.expect(
                    expected
                        .props
                        .iter()
                        .find(|(n, _)| n == "tax_query")
                        .map(|(_, v)| v.clone()),
                );
                let outcome = world
                    .api
                    .parse_query_with(&world.this(), &mut state, &s(""));
                assert_eq!(
                    attempt(outcome.map(|()| PhpValue::Null))[0].1,
                    PhpValue::Null,
                    "{context}"
                );
                assert_state(&context, &world, &state, &expected);
            }
            "compat_parse_twice" => {
                world.environment(&PhpValue::Null, false, &PhpValue::Null, false, 0);
                let mut state = QueryState::default();
                for (part, query) in [("first", Some(&given[0])), ("second", None)] {
                    let report = field(&recorded, part).unwrap();
                    let expected = recorded_state(&baselines, field(report, "state").unwrap());
                    world.tax.expect(
                        expected
                            .props
                            .iter()
                            .find(|(n, _)| n == "tax_query")
                            .map(|(_, v)| v.clone()),
                    );
                    if query.is_none() {
                        for (k, v) in entries(&given[1]) {
                            let key = match k {
                                PhpKey::Int(i) => PhpValue::Int(*i),
                                PhpKey::Str(t) => PhpValue::Str(t.clone()),
                            };
                            world.api.set(&mut state, &key, v.clone()).unwrap();
                        }
                    }
                    world.object.seen.borrow_mut().clear();
                    let query = query.cloned().unwrap_or(s(""));
                    world
                        .api
                        .parse_query_with(&world.this(), &mut state, &query)
                        .unwrap();
                    assert_state(&format!("{context} {part}"), &world, &state, &expected);
                }
            }
            other => panic!("{context}: an unexpected step {other}"),
        }
    }
}

#[test]
fn get_set_404_match_recording() {
    let scenarios = parse_scenarios();
    let baselines = Baselines::recorded(&scenarios);
    let mut replayed = 0;
    let mut hooked = 0;
    for scenario in &scenarios {
        let world = World::new();
        for (i, step) in scenario.steps.iter().enumerate() {
            let context = format!("{} step {i}", scenario.name);
            if world.setup_step(step) {
                continue;
            }
            let given = || args(step);
            match step["call"].as_str().unwrap() {
                "compat_get" => {
                    let given = given();
                    world.notices();
                    let state = QueryState {
                        query_vars: Some(given[0].clone()),
                        ..QueryState::default()
                    };
                    let mut report = attempt(world.api.get(&state, &given[1], &given[2]));
                    report.push(("notices", world.notices()));
                    assert_eq!(
                        assoc(report),
                        without_php_errors(&returned(scenario, i)),
                        "{context}"
                    );
                    replayed += 1;
                }
                "compat_set" => {
                    let given = given();
                    world.notices();
                    let mut state = QueryState {
                        query_vars: Some(given[0].clone()),
                        ..QueryState::default()
                    };
                    let outcome = world.api.set(&mut state, &given[1], given[2].clone());
                    let mut report = attempt(outcome.map(|()| PhpValue::Null));
                    report.push(("query_vars", plain(state.query_vars.as_ref().unwrap())));
                    report.push(("notices", world.notices()));
                    assert_eq!(
                        assoc(report),
                        without_php_errors(&returned(scenario, i)),
                        "{context}"
                    );
                    replayed += 1;
                }
                "compat_set_404" => {
                    // The query set_404() is given: as parse_query() left it. The step records the state after and
                    // the flags before; set_404() changes nothing but the flags (and runs its hook), so the state
                    // after with the flags before is the state it was given.
                    world.environment(&PhpValue::Null, false, &PhpValue::Null, false, 0);
                    let recorded = returned(scenario, i);
                    let expected = recorded_state(&baselines, field(&recorded, "state").unwrap());
                    let before = field(&recorded, "before").cloned().unwrap();
                    let mut state = state_from(&expected.props);
                    for (k, v) in entries(&before) {
                        let PhpKey::Str(name) = k else {
                            panic!("a flag name")
                        };
                        set_prop(&mut state, std::str::from_utf8(name).unwrap(), v.clone());
                    }
                    assert_eq!(flags(&state), before, "{context}: the flags before");
                    let outcome = world.api.set_404_with(&world.this(), &mut state);
                    // What compat_attempt() recorded: `returned`, or `threw` and `message`.
                    let answer = PhpValue::Array(
                        entries(&recorded)
                            .iter()
                            .filter(|(k, _)| {
                                ["returned", "threw", "message"]
                                    .iter()
                                    .any(|n| *k == php_key(n))
                            })
                            .cloned()
                            .collect(),
                    );
                    assert_eq!(
                        assoc(attempt(outcome.map(|()| PhpValue::Null))),
                        answer,
                        "{context}"
                    );
                    assert_state(&context, &world, &state, &expected);
                    hooked += expected.hooks.len();
                    replayed += 1;
                }
                _ => {}
            }
        }
    }
    assert_eq!(replayed, 3 + 2 + 4, "every get, set and set_404 step");
    assert_eq!(hooked, 1, "hooks-set_404's recorder saw the query's state");
}

#[test]
fn query_vars_hash_matches() {
    let scenarios = parse_scenarios();
    let baselines = Baselines::recorded(&scenarios);
    let mut hashed = Vec::new();
    for scenario in &scenarios {
        for (i, step) in scenario.steps.iter().enumerate() {
            let text = step["args"].to_string();
            // A recorded object is its class and properties, which serialize() would not give back.
            if step["call"] != "compat_parse_query"
                || text.contains("compat_object")
                || text.contains("compat_stringable")
            {
                continue;
            }
            let Some(state) = field(&returned(scenario, i), "state").cloned() else {
                continue;
            };
            let props = baselines.state(&state);
            let prop = |n: &str| props.iter().find(|(p, _)| p == n).map(|(_, v)| v.clone());
            let Some(hash @ PhpValue::Str(_)) = prop("query_vars_hash") else {
                continue;
            };
            let vars = prop("query_vars").unwrap();
            assert_eq!(
                query_vars_hash(&PlainObjects, &vars).unwrap(),
                hash,
                "{} step {i}: md5( serialize( {vars:?} ) )",
                scenario.name
            );
            hashed.push(format!("{} {i}", scenario.name));
        }
    }
    assert!(
        hashed.len() >= 5,
        "five recorded hashes, at least: {hashed:?}"
    );
}

#[test]
fn conformance() {
    let api = QueryParserApi::new(ParserPorts {
        hooks: hooks(),
        wpdb: Rc::new(TestWpdb::new()),
        options: Rc::new(TestOptions::default()),
        tax_query: Rc::new(NoTaxonomies),
        terms: Rc::new(NoTerms),
        users: Rc::new(NobodyLoggedIn),
        posts: Rc::new(NoPostObjects),
        request: Rc::new(NoRequest),
        formatting: Rc::new(PlainFormatting),
        translator: Rc::new(NoTranslations),
        objects: Rc::new(PlainObjects),
        strings: Rc::new(speedyspec_wp_query::NoObjectStrings),
    });
    query_parser_suite(&api);
    parser_cases(&api);
}

/// The `query_parser_suite` cases phase 2 fills, run here against the neutral parser until the platform's suite
/// holds them: WordPress 7.2-RC2's answers from the `fill-get-set`, `errors` and `init-and-reparse` scenarios.
fn parser_cases(p: &dyn QueryParser) {
    let on = || Some(PhpValue::Bool(true));
    let filled = |given: Vec<(&str, PhpValue)>| {
        let given = match assoc(given) {
            PhpValue::Array(items) => items,
            _ => unreachable!(),
        };
        let PhpValue::Array(defaults) = p.fill_query_vars(&PhpValue::Array(Vec::new())).unwrap()
        else {
            panic!("an array");
        };
        let rest = defaults
            .into_iter()
            .filter(|(k, _)| !given.iter().any(|(g, _)| g == k));
        PhpValue::Array(given.clone().into_iter().chain(rest).collect())
    };

    // fill_query_vars(): 52 vars, a null one filled in place, a set one kept (even false).
    let PhpValue::Array(empty) = p.fill_query_vars(&PhpValue::Array(Vec::new())).unwrap() else {
        panic!("an array");
    };
    assert_eq!(empty.len(), 52, "fill_empty");
    assert_eq!(empty[0], (php_key("error"), s("")), "fill_empty");
    assert_eq!(
        empty[51],
        (php_key("search_columns"), list(vec![])),
        "fill_empty"
    );
    let nulls = assoc(vec![
        ("p", PhpValue::Null),
        ("cat", PhpValue::Int(5)),
        ("post__in", PhpValue::Null),
    ]);
    assert_eq!(
        p.fill_query_vars(&nulls).unwrap(),
        filled(vec![
            ("p", s("")),
            ("cat", PhpValue::Int(5)),
            ("post__in", list(vec![]))
        ]),
        "fill_nulls_in_place"
    );
    let kept = vec![("tag__in", s("6")), ("error", PhpValue::Bool(false))];
    assert_eq!(
        p.fill_query_vars(&assoc(kept.clone())).unwrap(),
        filled(kept),
        "fill_keeps_set_values"
    );

    // get() and set().
    let holding = |vars: PhpValue| QueryState {
        query_vars: Some(vars),
        ..QueryState::default()
    };
    let get = |vars: PhpValue, var: &str, default: PhpValue| {
        p.get(&holding(vars), &s(var), &default).unwrap()
    };
    assert_eq!(
        get(assoc(vec![("cat", s("5"))]), "cat", s("")),
        s("5"),
        "get_set_var"
    );
    assert_eq!(
        get(assoc(vec![("cat", PhpValue::Null)]), "cat", s("d")),
        s("d"),
        "get_null_is_default"
    );
    assert_eq!(
        get(list(vec![]), "missing", list(vec![s("d")])),
        list(vec![s("d")]),
        "get_missing"
    );
    assert!(
        matches!(p.get(&holding(list(vec![])), &list(vec![]), &s("")),
            Err(QueryError::Type(m)) if m == "Cannot access offset of type array on array"),
        "get_array_key_type_error"
    );
    let mut state = holding(assoc(vec![("cat", s("5"))]));
    p.set(&mut state, &s("cat"), s("6")).unwrap();
    assert_eq!(
        state.query_vars,
        Some(assoc(vec![("cat", s("6"))])),
        "set_replaces"
    );
    let mut state = holding(list(vec![]));
    p.set(&mut state, &s("new"), assoc(vec![("a", PhpValue::Int(1))]))
        .unwrap();
    assert_eq!(
        state.query_vars,
        Some(assoc(vec![("new", assoc(vec![("a", PhpValue::Int(1))]))])),
        "set_appends"
    );

    // set_404(): every flag reset but is_feed, then is_404.
    let mut state = QueryState::default();
    p.set_404(&mut state, &HookValue::Null).unwrap();
    assert_eq!(
        state.flags,
        QueryFlags {
            is_404: on(),
            ..QueryFlags::default()
        },
        "set_404_fresh"
    );
    let mut state = QueryState::default();
    state.flags.is_single = on();
    state.flags.is_feed = on();
    state.flags.is_comment_feed = on();
    state.flags.is_singular = on();
    p.set_404(&mut state, &HookValue::Null).unwrap();
    assert_eq!(
        state.flags,
        QueryFlags {
            is_feed: on(),
            is_404: on(),
            ..QueryFlags::default()
        },
        "set_404_keeps_feed"
    );

    // init() unsets eight properties, resets the rest and keeps is_embed; init_query_flags() keeps it too.
    let mut state = QueryState {
        posts: Some(list(vec![])),
        query: Some(assoc(vec![("p", PhpValue::Int(1))])),
        queried_object: Some(s("x")),
        queried_object_id: Some(PhpValue::Int(3)),
        request: Some(s("SELECT 1")),
        post_count: Some(PhpValue::Int(4)),
        query_vars: Some(assoc(vec![("cat", s("5"))])),
        ..QueryState::default()
    };
    state.flags.is_embed = on();
    state.flags.is_404 = on();
    p.init(&mut state);
    let mut want = QueryState {
        posts: None,
        query: None,
        queried_object: None,
        queried_object_id: None,
        request: None,
        post: None,
        comments: None,
        comment: None,
        ..QueryState::default()
    };
    want.flags.is_embed = on();
    assert_eq!(state, want, "init_unsets_and_resets");
    let mut state = QueryState::default();
    state.flags.is_embed = on();
    state.flags.is_home = on();
    p.init_query_flags(&mut state);
    assert_eq!(
        state.flags,
        QueryFlags {
            is_embed: on(),
            ..QueryFlags::default()
        },
        "init_query_flags_keeps_embed"
    );

    assert!(!p.is_main_query(&HookValue::Null), "not_the_main_query");

    parse_cases(p);
    search_cases(p);
    queried_cases(p);
}

/// The `get_queried_object()` and `get_queried_object_id()` cases of `query_parser_suite`, WordPress 7.2-RC2's
/// answers over the neutral ports, where no term, post, post type or user is found (`get_term()` null,
/// `get_term_by()`, `get_user_by()` and `get_userdata()` false) and `page_for_posts` is unset. The cache is
/// `isset( $this->queried_object )`, and the ID `queried_object_id ?? 0`.
fn queried_cases(p: &dyn QueryParser) {
    let on = || Some(PhpValue::Bool(true));
    let fresh = |set: &dyn Fn(&mut QueryState)| {
        let mut state = QueryState::default();
        p.init(&mut state);
        set(&mut state);
        state
    };
    let object = |class: &str, props: Vec<(&str, PhpValue)>| PhpValue::Object {
        class: class.into(),
        properties: match assoc(props) {
            PhpValue::Array(items) => items,
            _ => unreachable!(),
        },
    };
    let tax_query = |queried_terms: PhpValue| {
        Some(object(
            "WP_Tax_Query",
            vec![("queried_terms", queried_terms)],
        ))
    };
    // Both calls, as the recording makes them: the object, then the ID (and the state after).
    let both = |state: &mut QueryState| -> (PhpValue, PhpValue) {
        let object = p.get_queried_object(state).unwrap();
        (object, p.get_queried_object_id(state).unwrap())
    };
    let nothing = (PhpValue::Null, PhpValue::Int(0));

    // No query: null, and both slots set to null.
    let mut state = fresh(&|_| {});
    assert_eq!(both(&mut state), nothing, "queried_nothing");
    assert_eq!(
        (state.queried_object, state.queried_object_id),
        (Some(PhpValue::Null), Some(PhpValue::Null)),
        "queried_nothing_sets_null"
    );

    // The cache: anything set but null is the answer, with the ID as it is.
    let post = object("WP_Post", vec![("ID", s("7"))]);
    let mut state = fresh(&|st| {
        st.queried_object = Some(s("junk"));
        st.queried_object_id = Some(PhpValue::Int(5));
    });
    assert_eq!(
        both(&mut state),
        (s("junk"), PhpValue::Int(5)),
        "queried_cached"
    );
    let mut state = fresh(&|st| {
        st.queried_object = Some(assoc(vec![("ID", PhpValue::Int(1))]));
        st.queried_object_id = Some(PhpValue::Null);
    });
    assert_eq!(
        both(&mut state),
        (assoc(vec![("ID", PhpValue::Int(1))]), PhpValue::Int(0)),
        "queried_cached_null_id_is_0"
    );
    let mut state = fresh(&|st| {
        st.flags.is_singular = on();
        st.post = Some(post.clone());
        st.queried_object = Some(PhpValue::Null);
        st.queried_object_id = Some(PhpValue::Int(99));
    });
    assert_eq!(
        both(&mut state),
        (post.clone(), PhpValue::Int(7)),
        "queried_explicit_null_recomputes"
    );

    // Terms: nothing found.
    for (name, set) in [
        ("queried_cat", ("is_category", "cat", s("5"))),
        (
            "queried_category_name",
            ("is_category", "category_name", s("cat-a")),
        ),
        ("queried_tag_id", ("is_tag", "tag_id", s("6"))),
        ("queried_tag", ("is_tag", "tag", s("tag-a"))),
        ("queried_cat_empty", ("is_category", "cat", s("0"))),
    ] {
        let (flag, var, value) = set;
        let mut state = fresh(&|st| {
            match flag {
                "is_category" => st.flags.is_category = on(),
                _ => st.flags.is_tag = on(),
            }
            st.query_vars = Some(assoc(vec![(var, value.clone())]));
        });
        assert_eq!(both(&mut state), nothing, "{name}");
    }
    let mut state = fresh(&|st| st.flags.is_tax = on());
    assert_eq!(both(&mut state), nothing, "queried_tax_without_tax_query");
    let first_clause = |terms: PhpValue, field: &str| {
        assoc(vec![(
            "testtax",
            assoc(vec![("terms", terms), ("field", s(field))]),
        )])
    };
    for (name, queried_terms) in [
        (
            "queried_tax_term_id",
            first_clause(list(vec![PhpValue::Int(7)]), "term_id"),
        ),
        (
            "queried_tax_slug",
            first_clause(list(vec![s("tax-slug2")]), "slug"),
        ),
        ("queried_tax_no_terms", first_clause(list(vec![]), "slug")),
        (
            "queried_tax_string_clause",
            assoc(vec![("testtax", s("abc"))]),
        ),
        (
            "queried_tax_object_terms",
            first_clause(object("stdClass", vec![("a", s("x"))]), "slug"),
        ),
    ] {
        let mut state = fresh(&|st| {
            st.flags.is_tax = on();
            st.tax_query = tax_query(queried_terms.clone());
        });
        assert_eq!(both(&mut state), nothing, "{name}");
    }
    // PHP's errors: array_key_first() of a string, reset() of a string, and an offset of an object.
    for (name, queried_terms, error) in [
        (
            "queried_tax_terms_not_an_array",
            s("abc"),
            "array_key_first(): Argument #1 ($array) must be of type array, string given",
        ),
        (
            "queried_tax_terms_string",
            first_clause(s("abc"), "slug"),
            "reset(): Argument #1 ($array) must be of type array, string given",
        ),
    ] {
        let mut state = fresh(&|st| {
            st.flags.is_tax = on();
            st.tax_query = tax_query(queried_terms.clone());
        });
        assert!(
            matches!(p.get_queried_object(&mut state), Err(QueryError::Type(m)) if m == error),
            "{name}"
        );
    }
    let mut state = fresh(&|st| {
        st.flags.is_tax = on();
        st.tax_query = tax_query(assoc(vec![("testtax", object("stdClass", vec![]))]));
    });
    assert!(
        matches!(p.get_queried_object(&mut state),
            Err(QueryError::Thrown { class, message })
                if class == "Error" && message == "Cannot use object of type stdClass as array"),
        "queried_tax_object_clause"
    );

    // Post types, the posts page and singular queries.
    for (name, post_type) in [
        ("queried_post_type", s("book")),
        ("queried_post_types", list(vec![s("post"), s("book")])),
        ("queried_post_types_empty", list(vec![])),
    ] {
        let mut state = fresh(&|st| {
            st.flags.is_post_type_archive = on();
            st.query_vars = Some(assoc(vec![("post_type", post_type.clone())]));
        });
        assert_eq!(both(&mut state), nothing, "{name}");
    }
    let mut state = fresh(&|st| st.flags.is_posts_page = on());
    assert_eq!(both(&mut state), nothing, "queried_posts_page");
    let mut state = fresh(&|st| {
        st.flags.is_singular = on();
        st.post = Some(post.clone());
    });
    assert_eq!(
        both(&mut state),
        (post.clone(), PhpValue::Int(7)),
        "queried_singular_post"
    );
    let mut state = fresh(&|st| st.flags.is_singular = on());
    assert_eq!(both(&mut state), nothing, "queried_singular_without_post");
    let mut state = fresh(&|st| {
        st.flags.is_singular = on();
        st.post = Some(s("x"));
    });
    assert_eq!(
        both(&mut state),
        (s("x"), PhpValue::Int(0)),
        "queried_singular_not_an_object"
    );

    // Authors: by ID the ID stays though no user is found; by name nothing.
    for (name, vars, id) in [
        ("queried_author_id", vec![("author", s("2"))], 2),
        ("queried_author_ids", vec![("author", s("2,3"))], 2),
        ("queried_author_negative", vec![("author", s("-2"))], -2),
        ("queried_author_name", vec![("author_name", s("user-a"))], 0),
        ("queried_author_zero", vec![("author", s("0"))], 0),
    ] {
        let mut state = fresh(&|st| {
            st.flags.is_author = on();
            st.query_vars = Some(assoc(vars.clone()));
        });
        assert_eq!(
            both(&mut state),
            (PhpValue::Null, PhpValue::Int(id)),
            "{name}"
        );
    }
}

/// The search, stopword, orderby and order cases of `query_parser_suite`, WordPress 7.2-RC2's answers (the
/// `search-sentence-and-exact`, `search-order`, `search-terms`, `search-stopwords`, `orderby-allowed-keys`,
/// `orderby-rand-and-unknown`, `odd-values` and `order` scenarios) over the neutral ports: nobody logged in, no
/// translation, an ASCII lowercase. The search is exact, so its SQL holds no placeholder escape.
fn search_cases(p: &dyn QueryParser) {
    // parse_order().
    assert_eq!(p.parse_order(&s("asc")), "ASC", "parse_order_asc");
    assert_eq!(p.parse_order(&s("Asc")), "ASC", "parse_order_asc");
    assert_eq!(p.parse_order(&s(" asc")), "DESC", "parse_order_padded");
    assert_eq!(
        p.parse_order(&list(vec![s("ASC")])),
        "DESC",
        "parse_order_not_a_string"
    );
    assert_eq!(
        p.parse_order(&PhpValue::Null),
        "DESC",
        "parse_order_not_a_string"
    );

    // parse_orderby() over a meta query without clauses.
    let mut state = QueryState {
        meta_query: Some(PhpValue::Object {
            class: "WP_Meta_Query".into(),
            properties: vec![(PhpKey::Str(b"clauses".to_vec()), list(vec![]))],
        }),
        ..QueryState::default()
    };
    let mut orderby = |value: PhpValue| p.parse_orderby(&mut state, &value).unwrap();
    assert_eq!(
        orderby(s("post_date")),
        Some(b"wp_posts.post_date".to_vec()),
        "parse_orderby_post_column"
    );
    assert_eq!(
        orderby(s("title")),
        Some(b"wp_posts.post_title".to_vec()),
        "parse_orderby_alias"
    );
    assert_eq!(
        orderby(s("rand")),
        Some(b"RAND()".to_vec()),
        "parse_orderby_rand"
    );
    assert_eq!(
        orderby(s("rand(05)")),
        Some(b"RAND(5)".to_vec()),
        "parse_orderby_rand_seed"
    );
    assert_eq!(orderby(s("Title")), None, "parse_orderby_unknown");
    assert_eq!(orderby(PhpValue::Int(5)), None, "parse_orderby_unknown");
    assert!(
        matches!(p.parse_orderby(&mut QueryState::default(), &s("title")),
            Err(QueryError::Thrown { class, message }) if class == "Error"
                && message == "Call to a member function get_clauses() on false"),
        "parse_orderby_without_meta_query"
    );

    // get_search_stopwords(): the list, then the cached answer.
    let mut state = QueryState::default();
    let stopwords = p.get_search_stopwords(&mut state).unwrap();
    assert_eq!(entries(&stopwords).len(), 29, "stopwords_default");
    assert_eq!(entries(&stopwords)[0].1, s("about"), "stopwords_default");
    assert_eq!(entries(&stopwords)[28].1, s("www"), "stopwords_default");
    assert_eq!(
        state.stopwords.as_ref(),
        Some(&stopwords),
        "stopwords_default"
    );
    let mut state = QueryState {
        stopwords: Some(list(vec![s("x")])),
        ..QueryState::default()
    };
    assert_eq!(
        p.get_search_stopwords(&mut state).unwrap(),
        list(vec![s("x")]),
        "stopwords_cached"
    );

    // parse_search_terms().
    let terms = list(
        [
            "\"foo\"",
            "\" spaced \"",
            "'quoted'",
            "a",
            "-",
            "The",
            "x",
            "9",
        ]
        .into_iter()
        .map(s)
        .collect(),
    );
    assert_eq!(
        p.parse_search_terms(&mut QueryState::default(), &terms)
            .unwrap(),
        list(vec![s("foo"), s(" spaced "), s("quoted"), s("9")]),
        "search_terms_checked"
    );

    // parse_search(): an exact search, anonymous.
    let mut state = QueryState::default();
    let mut vars = assoc(vec![("s", s("foo bar")), ("exact", s("1"))]);
    let sql = p
        .parse_search(&mut state, &HookValue::Null, &mut vars)
        .unwrap();
    assert_eq!(
        String::from_utf8(sql).unwrap(),
        " AND (((wp_posts.post_title LIKE 'foo') OR (wp_posts.post_excerpt LIKE 'foo') OR \
         (wp_posts.post_content LIKE 'foo')) AND ((wp_posts.post_title LIKE 'bar') OR \
         (wp_posts.post_excerpt LIKE 'bar') OR (wp_posts.post_content LIKE 'bar')))  AND \
         (wp_posts.post_password = '') ",
        "parse_search_exact_anonymous"
    );
    assert_eq!(
        vars,
        assoc(vec![
            ("s", s("foo bar")),
            ("exact", s("1")),
            ("search_terms_count", PhpValue::Int(2)),
            ("search_terms", list(vec![s("foo"), s("bar")])),
            ("search_orderby_title", list(vec![])),
        ]),
        "parse_search_exact_anonymous"
    );

    // parse_search_order().
    let order = |vars: PhpValue| {
        String::from_utf8(p.parse_search_order(&QueryState::default(), &vars).unwrap()).unwrap()
    };
    assert_eq!(
        order(assoc(vec![
            ("search_terms_count", PhpValue::Int(1)),
            ("search_orderby_title", list(vec![s("x")])),
            ("s", s("x")),
        ])),
        "x DESC",
        "search_order_one_term"
    );
    assert_eq!(
        order(assoc(vec![
            ("search_terms_count", s("2")),
            ("search_orderby_title", list(vec![s("x"), s("y")])),
            ("s", s("a\t-b")),
        ])),
        "(CASE WHEN x AND y THEN 2 WHEN x OR y THEN 3 ELSE 6 END)",
        "search_order_excluded_term"
    );
}

/// The `parse_query()` and `parse_tax_query()` cases of `query_parser_suite`, WordPress 7.2-RC2's answers (the
/// `dates`, `m-values`, `feeds-and-the-rest`, `author-values`, `p-values`, `robots-favicon-sitemap` and
/// `tax-vars-category-and-tag` scenarios) over the neutral ports: no taxonomy API, so `tax_query` stays null and
/// no term flag is set.
fn parse_cases(p: &dyn QueryParser) {
    let parse = |query: Vec<(&str, PhpValue)>| {
        let mut state = QueryState::default();
        p.parse_query(&mut state, &HookValue::Null, &assoc(query))
            .unwrap();
        state
    };
    let on = || Some(PhpValue::Bool(true));
    let var =
        |state: &QueryState, name: &str| field(state.query_vars.as_ref().unwrap(), name).cloned();
    let only = |flags: QueryFlags| QueryFlags {
        is_random: Some(false),
        ..flags
    };

    let state = parse(vec![]);
    assert_eq!(
        state.flags,
        only(QueryFlags {
            is_home: on(),
            ..QueryFlags::default()
        }),
        "parse_empty_is_home"
    );
    assert_eq!(state.query, Some(list(vec![])), "parse_empty_is_home");
    assert_eq!(
        var(&state, "p"),
        Some(PhpValue::Int(0)),
        "parse_empty_is_home"
    );
    assert_eq!(state.tax_query, Some(PhpValue::Null), "parse_empty_is_home");
    assert!(
        matches!(&state.query_vars_hash, Some(PhpValue::Str(h)) if h.len() == 32),
        "parse_empty_is_home"
    );
    assert_eq!(
        state.query_vars_changed,
        Some(PhpValue::Bool(false)),
        "parse_empty_is_home"
    );

    let state = parse(vec![("year", s("2026"))]);
    assert_eq!(
        state.flags,
        only(QueryFlags {
            is_archive: on(),
            is_date: on(),
            is_year: on(),
            ..QueryFlags::default()
        }),
        "parse_year_archive"
    );
    assert_eq!(
        var(&state, "year"),
        Some(PhpValue::Int(2026)),
        "parse_year_archive"
    );

    let state = parse(vec![
        ("year", s("2026")),
        ("monthnum", s("02")),
        ("day", s("30")),
    ]);
    assert_eq!(
        state.flags,
        only(QueryFlags {
            is_404: on(),
            ..QueryFlags::default()
        }),
        "parse_invalid_day_is_404"
    );
    assert_eq!(
        var(&state, "error"),
        Some(s("404")),
        "parse_invalid_day_is_404"
    );

    let state = parse(vec![("m", s("2026-01"))]);
    assert_eq!(var(&state, "m"), Some(s("202601")), "parse_m_month");
    assert_eq!(
        state.flags,
        only(QueryFlags {
            is_archive: on(),
            is_date: on(),
            is_month: on(),
            ..QueryFlags::default()
        }),
        "parse_m_month"
    );
    let state = parse(vec![("m", s("2026010112"))]);
    assert_eq!(state.flags.is_time, on(), "parse_m_time");

    let state = parse(vec![("feed", s("comments-rss2"))]);
    assert_eq!(var(&state, "feed"), Some(s("rss2")), "parse_comments_feed");
    assert_eq!(
        var(&state, "withcomments"),
        Some(PhpValue::Int(1)),
        "parse_comments_feed"
    );
    assert_eq!(
        state.flags,
        only(QueryFlags {
            is_feed: on(),
            is_comment_feed: on(),
            ..QueryFlags::default()
        }),
        "parse_comments_feed"
    );

    let state = parse(vec![("paged", s("3"))]);
    assert_eq!(
        state.flags,
        only(QueryFlags {
            is_home: on(),
            is_paged: on(),
            ..QueryFlags::default()
        }),
        "parse_paged_home"
    );

    let state = parse(vec![("author", s("2"))]);
    assert_eq!(
        state.flags,
        only(QueryFlags {
            is_archive: on(),
            is_author: on(),
            ..QueryFlags::default()
        }),
        "parse_author_archive"
    );

    let state = parse(vec![("p", s("-1"))]);
    assert_eq!(
        var(&state, "p"),
        Some(PhpValue::Int(0)),
        "parse_negative_p_is_404"
    );
    assert_eq!(
        state.flags,
        only(QueryFlags {
            is_404: on(),
            ..QueryFlags::default()
        }),
        "parse_negative_p_is_404"
    );

    let state = parse(vec![("robots", s("1"))]);
    assert_eq!(
        state.flags,
        only(QueryFlags {
            is_robots: on(),
            ..QueryFlags::default()
        }),
        "parse_robots_is_not_home"
    );

    let state = parse(vec![("cat", s("5"))]);
    assert_eq!(
        state.flags.is_category,
        Some(PhpValue::Bool(false)),
        "parse_cat_without_taxonomies"
    );
    assert_eq!(state.flags.is_home, on(), "parse_cat_without_taxonomies");

    // parse_tax_query() on vars given by reference.
    let tax = |vars: Vec<(&str, PhpValue)>| {
        let mut state = QueryState::default();
        let mut vars = p.fill_query_vars(&assoc(vars)).unwrap();
        p.parse_tax_query(&mut state, &HookValue::Null, &mut vars)
            .unwrap();
        (state, vars)
    };
    let (state, vars) = tax(vec![("cat", s("5,-1"))]);
    assert_eq!(field(&vars, "cat"), Some(&s("-1,5")), "tax_cat_sorted");
    assert_eq!(state.tax_query, Some(PhpValue::Null), "tax_cat_sorted");
    let (_, vars) = tax(vec![("category__and", list(vec![s("7")]))]);
    assert_eq!(
        field(&vars, "category__in"),
        Some(&list(vec![PhpValue::Int(7)])),
        "tax_category_and_moved"
    );
    assert_eq!(
        field(&vars, "category__and"),
        None,
        "tax_category_and_moved"
    );
    let (_, vars) = tax(vec![("tag_slug__in", list(vec![s("b"), s("a"), s("b")]))]);
    assert_eq!(
        field(&vars, "tag_slug__in"),
        Some(&list(vec![s("a"), s("b")])),
        "tax_tag_slugs_sorted"
    );
}

// ---- parse_query() and parse_tax_query() ----

/// Replays `compat_parse_query` step `i` of `scenario` on `world` (a REST request when `rest`): the environment,
/// `new WP_Tax_Query()` answering the recorded tax query, then `parse_query()` on a new query, its answer and the
/// state compared with the recording. Answers the state and the recorded state.
fn replay_parse_query(
    world: &World,
    baselines: &Baselines,
    scenario: &Scenario,
    i: usize,
    rest: bool,
) -> (QueryState, RecordedState) {
    let context = format!("{} step {i}", scenario.name);
    let given = args(&scenario.steps[i]);
    world.step_environment(&given);
    world.request.rest.set(rest);
    let recorded = returned(scenario, i);
    let expected = recorded_state(baselines, field(&recorded, "state").unwrap());
    world.tax.expect(expected.built_tax_query());
    let mut state = QueryState::default();
    let outcome = world
        .api
        .parse_query_with(&world.this(), &mut state, &given[0]);
    assert_eq!(
        assoc(attempt(outcome.map(|()| PhpValue::Null))),
        answer(&recorded),
        "{context}: {:?}",
        given[0]
    );
    assert_state(
        &format!("{context}: {:?}", given[0]),
        world,
        &state,
        &expected,
    );
    (state, expected)
}

/// Replays a `compat_query_subclass` step whose method is `parse_query` (`compat_query_subclass()`): the request
/// keys of the overrides as the environment, then `$q->parse_query( $args[0] )` through [`OverrideQuery`], its
/// answer, the state and the overridden calls compared with the recording. Answers false for another method.
fn replay_override(
    world: &World,
    baselines: &Baselines,
    scenario: &Scenario,
    i: usize,
    rest: bool,
) -> bool {
    let given = args(&scenario.steps[i]);
    if given[1] != s("parse_query") {
        return false;
    }
    let context = format!("{} step {i}", scenario.name);
    let mut overrides = entries(&given[0]).to_vec();
    let request = |name: &str| field(&given[0], name).cloned();
    let empty = PhpValue::Array(Vec::new());
    world.environment(
        &request("__options").unwrap_or(empty.clone()),
        request("__main").is_some_and(|v| !is_empty(&v)),
        &request("__get").unwrap_or(empty),
        false,
        0,
    );
    world.request.rest.set(rest);
    overrides.retain(|(k, _)| !matches!(k, PhpKey::Str(n) if n.starts_with(b"__")));
    let recorded = returned(scenario, i);
    let expected = recorded_state(baselines, field(&recorded, "state").unwrap());
    world.tax.expect(expected.built_tax_query());
    let this = OverrideQuery {
        api: &world.api,
        object: &world.object,
        overrides,
        calls: RefCell::new(Vec::new()),
    };
    let query = entries(&given[2]).first().map_or(s(""), |(_, v)| v.clone());
    let mut state = QueryState::default();
    let outcome = this.parse_query(&mut state, &query);
    assert_eq!(
        assoc(attempt(outcome.map(|()| PhpValue::Null))),
        answer(&recorded),
        "{context}"
    );
    assert_state_of(&context, world, "Compat_Query_Override", &state, &expected);
    assert_eq!(
        Some(list(this.calls.take())),
        expected.calls,
        "{context}: the overridden calls"
    );
    true
}

/// Replays every `parse_query()` step of `scenarios` (a REST request when `rest`), one world per scenario with its
/// setup steps run in order; answers the steps replayed, by scenario prefix.
fn replay_parse_steps(
    scenarios: &[Scenario],
    rest: bool,
    only: impl Fn(&Scenario) -> bool,
) -> BTreeMap<String, usize> {
    let baselines = Baselines::recorded(scenarios);
    let mut counts = BTreeMap::new();
    for scenario in scenarios.iter().filter(|sc| only(sc)) {
        let world = World::new();
        for (i, step) in scenario.steps.iter().enumerate() {
            if world.setup_step(step) {
                continue;
            }
            let replayed = match step["call"].as_str().unwrap() {
                "compat_parse_query" => {
                    replay_parse_query(&world, &baselines, scenario, i, rest);
                    true
                }
                "compat_query_subclass" => replay_override(&world, &baselines, scenario, i, rest),
                _ => false,
            };
            if replayed {
                *counts.entry(prefix(scenario)).or_insert(0) += 1;
            }
        }
    }
    counts
}

#[test]
fn parse_query_matches_recording() {
    let counts = replay_parse_steps(&parse_scenarios(), false, |_| true);
    eprintln!("parse_query steps replayed, by prefix: {counts:?}");
    let total: usize = counts.values().sum();
    // 911 compat_parse_query steps, and the 9 compat_query_subclass steps whose method is parse_query.
    assert_eq!(total, 911 + 9, "every parse_query() step: {counts:?}");
    assert_eq!(
        counts.get("override"),
        Some(&9),
        "the overridden parse_query() steps"
    );
    assert_eq!(counts.get("odd"), Some(&32), "the odd values");
}

#[test]
fn front_page_matrix() {
    let scenarios = parse_scenarios();
    let baselines = Baselines::recorded(&scenarios);
    let mut replayed = 0;
    for scenario in scenarios.iter().filter(|sc| sc.name.starts_with("front-")) {
        let world = World::new();
        for i in 0..scenario.steps.len() {
            let context = format!("{} step {i}", scenario.name);
            let (state, expected) = replay_parse_query(&world, &baselines, scenario, i, false);
            let fresh = QueryState::default();
            for (name, value) in reported(&state) {
                if name.starts_with("is_") || name == "query_vars" || name == "queried_object_id" {
                    let recorded = expected.prop(&name).cloned().unwrap_or_else(|| {
                        reported(&fresh)
                            .into_iter()
                            .find(|(n, _)| *n == name)
                            .map(|(_, v)| v)
                            .unwrap()
                    });
                    assert_eq!(value, recorded, "{context}: {name}");
                }
            }
            assert_eq!(
                state.queried_object_id.is_some(),
                expected.prop("queried_object_id").is_some(),
                "{context}: queried_object_id is set"
            );
            replayed += 1;
        }
    }
    // show_on_front unset, posts or page × page_on_front × page_for_posts × the privacy page, 14 requests each.
    assert_eq!(replayed, 24 * 14, "the front-page matrix");
}

#[test]
fn tax_query_matches_recording() {
    let scenarios = parse_scenarios();
    let baselines = Baselines::recorded(&scenarios);
    let mut replayed = 0;
    for scenario in &scenarios {
        let world = World::new();
        for (i, step) in scenario.steps.iter().enumerate() {
            if step["call"] != "compat_parse_tax_query" {
                continue;
            }
            let context = format!("{} step {i}", scenario.name);
            world.environment(&PhpValue::Null, false, &PhpValue::Null, false, 0);
            let recorded = returned(scenario, i);
            let expected = recorded_state(&baselines, field(&recorded, "state").unwrap());
            world.tax.expect(expected.built_tax_query());
            let mut query_vars = args(step)[0].clone();
            let mut state = QueryState::default();
            let outcome = world.api.parse_tax_query_with(
                &world.this(),
                &mut state,
                VarsRef::Given(&mut query_vars),
            );
            // compat_query_call() answers `[ result, query_vars ]` for a by-reference method.
            let outcome = outcome.map(|()| list(vec![PhpValue::Null, query_vars.clone()]));
            assert_eq!(assoc(attempt(outcome)), answer(&recorded), "{context}");
            assert_state(&context, &world, &state, &expected);
            replayed += 1;
        }
    }
    assert_eq!(replayed, 3, "every parse_tax_query step");
}

#[test]
fn hooks_fire_in_order() {
    let scenarios = parse_scenarios();
    let baselines = Baselines::recorded(&scenarios);
    let mut seen = 0;
    let mut stateful = 0;
    for scenario in scenarios.iter().filter(|sc| sc.name.starts_with("hooks-")) {
        let world = World::new();
        for (i, step) in scenario.steps.iter().enumerate() {
            if world.setup_step(step) || step["call"] != "compat_parse_query" {
                continue;
            }
            // replay_parse_query() compares the hooks (names, order, the state each saw, what each helper was
            // given) with the rest of the state.
            let (_, expected) = replay_parse_query(&world, &baselines, scenario, i, false);
            seen += expected.hooks.len();
            stateful += expected.hooks.iter().filter(|h| h.state.is_some()).count();
        }
    }
    assert!(seen >= 20, "the hooks scenarios record their hooks: {seen}");
    assert!(
        stateful >= 8,
        "the recorders saw the query's state: {stateful}"
    );
}

#[test]
fn rest_main_query_not_home() {
    let counts = replay_parse_steps(&rest_scenarios(), true, |_| true);
    let total: usize = counts.values().sum();
    // 2 + 2 + 7 + 2 compat_parse_query steps and the 4 rest-overrides steps.
    assert_eq!(
        total,
        13 + 4,
        "every compat/query-parse-rest step: {counts:?}"
    );
}

/// A [`QueryExposure`] that counts its writes and reads.
#[derive(Default)]
struct CountingObject {
    writes: std::cell::Cell<usize>,
    reads: std::cell::Cell<usize>,
}

impl QueryExposure for CountingObject {
    fn write(&self, _state: &QueryState, _given: Option<&PhpValue>) -> Result<(), QueryError> {
        self.writes.set(self.writes.get() + 1);
        Ok(())
    }

    fn read(&self, _state: &mut QueryState) -> Result<(), QueryError> {
        self.reads.set(self.reads.get() + 1);
        Ok(())
    }
}

#[test]
fn unhooked_actions_skip_the_object() {
    // `cat=5` reaches both the parse_tax_query and the parse_query action.
    let counted = |world: &World| {
        let object = CountingObject::default();
        let mut state = QueryState::default();
        world
            .api
            .parse_query_with(
                &world.api.native(owner()).exposed(&object),
                &mut state,
                &assoc(vec![("cat", s("5"))]),
            )
            .unwrap();
        (object.writes.get(), object.reads.get())
    };
    let world = World::new();
    assert_eq!(counted(&world), (0, 0), "nothing hooked: no write, no read");
    world.setup_step(&serde_json::json!({
        "call": "add_action", "args": ["parse_tax_query", "compat_action_record", 10, 1]
    }));
    assert_eq!(counted(&world), (1, 1), "parse_tax_query hooked");
    world.setup_step(&serde_json::json!({
        "call": "add_action", "args": ["all", "compat_action_record", 10, 1]
    }));
    assert_eq!(counted(&world), (2, 2), "`all` hooked: both actions");
}

#[test]
fn stringable_query_var_terms_sort_as_php() {
    // PHP 8.5.12: `sort( [ 'z', S('m'), 'a' ] )` is `a, m, z`, so a taxonomy query var given that array becomes
    // the terms `a`, `m`, `z` (`implode()`, then `preg_split( '/[,]+/' )`).
    let world = World::new();
    world.tax.expect(None);
    let mut state = QueryState::default();
    let query = assoc(vec![(
        "testtax",
        list(vec![s("z"), support::parse::stringable("m"), s("a")]),
    )]);
    world
        .api
        .parse_query_with(&world.this(), &mut state, &query)
        .unwrap();
    let PhpValue::Object { properties, .. } = state.tax_query.unwrap() else {
        panic!("the tax query is built");
    };
    let queries = &properties
        .iter()
        .find(|(k, _)| *k == php_key("queries"))
        .unwrap()
        .1;
    let clause = &entries(queries)[0].1;
    assert_eq!(field(clause, "taxonomy"), Some(&s("testtax")));
    assert_eq!(
        field(clause, "terms"),
        Some(&list(vec![s("a"), s("m"), s("z")]))
    );
    assert_eq!(state.flags.is_tax, Some(PhpValue::Bool(true)));
}
