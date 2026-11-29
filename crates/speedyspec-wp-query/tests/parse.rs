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
use speedyspec_wp_query::{
    NoPostObjects, NoRequest, NoTaxonomies, NoTerms, NoTranslations, NobodyLoggedIn, ParserPorts,
    PlainFormatting, PlainObjects, QueryExposure, QueryParserApi, QueryThis, VarsRef, php_builtins,
    query_vars_hash,
};
use speedyspec_wp_query_contracts::conformance::query_parser_suite;
use speedyspec_wp_query_contracts::{QueryError, QueryParser, QueryState};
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
    let outcome = this.parse_query(&mut state, Some(&query));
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

    fn read(
        &self,
        _state: &mut QueryState,
        _given: Option<&mut PhpValue>,
    ) -> Result<(), QueryError> {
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
