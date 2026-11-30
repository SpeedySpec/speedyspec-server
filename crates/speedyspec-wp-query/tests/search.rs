//! `parse_search()`, `parse_search_terms()`, `get_search_stopwords()`, `parse_search_order()`, `parse_orderby()` and
//! `parse_order()` against WordPress 7.2-RC2: the compat/query-parse steps replayed on the shared world
//! (`support/replay.rs`), whose wpdb is WordPress's own `prepare()` with the recorder's fixed placeholder escape and
//! whose `_x()` runs the gettext filters, so the stopwords translate through setup.php's fixed table.
//!
//! The SQL is compared byte for byte, as are the query vars `parse_search()` changes by reference, the state the
//! query is left in (the private `stopwords` included), the hooks the helpers saw (`post_search_columns` with the
//! query's state at that moment) and the notices. Replays ignore only PHP's engine warnings (`php_errors`).

mod support;

use std::cell::RefCell;
use std::collections::BTreeMap;

use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query::VarsRef;
use speedyspec_wp_query_contracts::QueryState;
use support::parse::{Baselines, entries, field, parse_scenarios, plain, set_prop};
use support::replay::{
    OverrideQuery, World, answer, args, assert_state, assert_state_of, attempt, prefix,
    recorded_state, returned, without_php_errors,
};
use support::{Scenario, assoc, list, s};

/// The replayed steps, by scenario prefix.
type Counts = BTreeMap<String, usize>;

/// Runs `replay` on every step of every scenario whose call is `call`, one world per scenario with its setup steps
/// (hooks added and removed, globals replaced) run in order; answers the steps replayed, by prefix.
fn replay_calls(
    call: &str,
    replay: impl Fn(&World, &Baselines, &Scenario, usize) -> bool,
) -> Counts {
    let scenarios = parse_scenarios();
    let baselines = Baselines::recorded(&scenarios);
    let mut counts = Counts::new();
    for scenario in &scenarios {
        let world = World::new();
        for (i, step) in scenario.steps.iter().enumerate() {
            if world.setup_step(step) {
                continue;
            }
            if step["call"] == call && replay(&world, &baselines, scenario, i) {
                *counts.entry(prefix(scenario)).or_insert(0) += 1;
            }
        }
    }
    counts
}

/// The step's current user, which the driver sets for a step that names one.
fn step_user(world: &World, step: &serde_json::Value) {
    if let Some(user) = step.get("user").and_then(serde_json::Value::as_i64) {
        world.users.current.set(user);
    }
}

/// `compat_query_call()`'s answer for a by-reference method: `[ result, query_vars ]`.
fn by_reference(result: PhpValue, query_vars: PhpValue) -> PhpValue {
    list(vec![result, query_vars])
}

/// Replays `compat_parse_search` step `i`: a new query with the step's properties (in WP_Query's scope) after the
/// search environment, then `parse_search( $qv )`, its SQL and the changed vars, and the state, compared with the
/// recording.
fn replay_parse_search(
    world: &World,
    baselines: &Baselines,
    scenario: &Scenario,
    i: usize,
) -> bool {
    let context = format!("{} step {i}", scenario.name);
    let step = &scenario.steps[i];
    let given = args(step);
    world.reset_notices();
    step_user(world, step);
    let props = world.search_environment(given.get(1).unwrap_or(&PhpValue::Null));
    let mut state = QueryState::default();
    for (name, value) in props {
        let PhpKey::Str(name) = name else {
            panic!("a property name")
        };
        set_prop(&mut state, std::str::from_utf8(&name).unwrap(), value);
    }
    let mut query_vars = given[0].clone();
    let outcome =
        world
            .api
            .parse_search_with(&world.this(), &mut state, VarsRef::Given(&mut query_vars));
    let outcome = outcome.map(|sql| by_reference(PhpValue::Str(sql), query_vars.clone()));
    let recorded = returned(scenario, i);
    assert_eq!(
        assoc(attempt(outcome)),
        answer(&recorded),
        "{context}: {:?}",
        given[0]
    );
    if let Some(PhpValue::Array(pair)) = field(&recorded, "returned") {
        // The vars the SQL is built from, named: what the rest of get_posts() reads.
        for name in [
            "s",
            "search_terms",
            "search_terms_count",
            "search_orderby_title",
        ] {
            assert_eq!(
                field(&query_vars, name).map(plain),
                field(&pair[1].1, name).cloned(),
                "{context}: {name}"
            );
        }
    }
    let expected = recorded_state(baselines, field(&recorded, "state").unwrap());
    assert_state(&context, world, &state, &expected);
    true
}

/// Replays a `compat_query_subclass` step whose method is `parse_search`: the request keys of the overrides as the
/// environment, then `parse_search( $qv )` through [`OverrideQuery`], so an overridden `is_main_query()`,
/// `get_search_stopwords()` or `parse_search_terms()` answers where WordPress calls it (and not where PHP's
/// short-circuit skips it), compared with the recording with the overridden calls.
fn replay_override_search(
    world: &World,
    baselines: &Baselines,
    scenario: &Scenario,
    i: usize,
) -> bool {
    let given = args(&scenario.steps[i]);
    if given[1] != s("parse_search") {
        return false;
    }
    let context = format!("{} step {i}", scenario.name);
    let request = |name: &str| field(&given[0], name).cloned();
    let empty = PhpValue::Array(Vec::new());
    world.environment(
        &request("__options").unwrap_or(empty.clone()),
        request("__main").is_some_and(|v| !is_empty(&v)),
        &request("__get").unwrap_or(empty),
        false,
        0,
    );
    let mut overrides = entries(&given[0]).to_vec();
    overrides.retain(|(k, _)| !matches!(k, PhpKey::Str(n) if n.starts_with(b"__")));
    let this = OverrideQuery {
        api: &world.api,
        object: &world.object,
        overrides,
        calls: RefCell::new(Vec::new()),
    };
    let mut query_vars = entries(&given[2])[0].1.clone();
    let mut state = QueryState::default();
    let outcome = world
        .api
        .parse_search_with(&this, &mut state, VarsRef::Given(&mut query_vars))
        .map(|sql| by_reference(PhpValue::Str(sql), query_vars.clone()));
    let recorded = returned(scenario, i);
    assert_eq!(assoc(attempt(outcome)), answer(&recorded), "{context}");
    let expected = recorded_state(baselines, field(&recorded, "state").unwrap());
    assert_state_of(&context, world, "Compat_Query_Override", &state, &expected);
    assert_eq!(
        Some(list(this.calls.take())),
        expected.calls,
        "{context}: the overridden calls"
    );
    true
}

/// Replays `compat_parse_search_terms` step `i`: `parse_search_terms( $terms )` on a new query.
fn replay_search_terms(
    world: &World,
    baselines: &Baselines,
    scenario: &Scenario,
    i: usize,
) -> bool {
    let context = format!("{} step {i}", scenario.name);
    world.reset_notices();
    let mut state = QueryState::default();
    let outcome =
        world
            .api
            .parse_search_terms_with(&world.this(), &mut state, &args(&scenario.steps[i])[0]);
    let recorded = returned(scenario, i);
    assert_eq!(assoc(attempt(outcome)), answer(&recorded), "{context}");
    let expected = recorded_state(baselines, field(&recorded, "state").unwrap());
    assert_state(&context, world, &state, &expected);
    true
}

#[test]
fn search_sql_bytes() {
    let searches = replay_calls("compat_parse_search", replay_parse_search);
    eprintln!("parse_search steps replayed, by prefix: {searches:?}");
    assert_eq!(
        searches.values().sum::<usize>(),
        90,
        "every compat_parse_search step: {searches:?}"
    );
    assert_eq!(searches.get("search"), Some(&70), "the search-* scenarios");
    assert_eq!(searches.get("hooks"), Some(&13), "the hooked searches");

    let overridden = replay_calls("compat_query_subclass", replay_override_search);
    assert_eq!(
        overridden.get("override"),
        Some(&7),
        "the overridden parse_search() steps: {overridden:?}"
    );

    let terms = replay_calls("compat_parse_search_terms", replay_search_terms);
    assert_eq!(
        terms.values().sum::<usize>(),
        5 + 2,
        "every compat_parse_search_terms step: {terms:?}"
    );
}

#[test]
fn stopwords_match_recording() {
    let seen = RefCell::new(Vec::new());
    let counts = replay_calls(
        "compat_search_stopwords",
        |world, baselines, scenario, i| {
            let context = format!("{} step {i}", scenario.name);
            let given = args(&scenario.steps[i]);
            world.reset_notices();
            let locale = if given[0] == s("") {
                PhpValue::Array(Vec::new())
            } else {
                assoc(vec![("compat_locale", given[0].clone())])
            };
            assert!(world.search_environment(&locale).is_empty());
            let mut state = QueryState::default();
            if let Some(preset) = given.get(1) {
                state.stopwords = Some(preset.clone());
            }
            // Twice: the second answer is the cached one.
            let mut twice = || {
                world
                    .api
                    .get_search_stopwords_with(&world.this(), &mut state)
            };
            let outcome = twice().and_then(|first| Ok(list(vec![first, twice()?])));
            let recorded = returned(scenario, i);
            assert_eq!(assoc(attempt(outcome)), answer(&recorded), "{context}");
            let expected = recorded_state(baselines, field(&recorded, "state").unwrap());
            assert_state(&context, world, &state, &expected);
            let kind = match (given.get(1), scenario.name.as_str()) {
                (Some(_), _) => "cached",
                (None, "hooks-stopwords") => "filtered",
                (None, "hooks-stopwords_scalar") => "scalar-filtered",
                (None, _) if given[0] == s("") => "default",
                (None, _) => "translated",
            };
            seen.borrow_mut().push(kind);
            true
        },
    );
    assert_eq!(
        counts.values().sum::<usize>(),
        5 + 3,
        "every compat_search_stopwords step: {counts:?}"
    );
    let seen = seen.take();
    for kind in [
        "default",
        "translated",
        "filtered",
        "scalar-filtered",
        "cached",
    ] {
        assert!(seen.contains(&kind), "a {kind} step: {seen:?}");
    }
}

#[test]
fn search_order_matches_recording() {
    let counts = replay_calls("compat_parse_search_order", |world, _, scenario, i| {
        let context = format!("{} step {i}", scenario.name);
        world.reset_notices();
        let query_vars = args(&scenario.steps[i])[0].clone();
        let state = QueryState::default();
        let outcome = world
            .api
            .parse_search_order_with(
                &world.this(),
                &state,
                VarsRef::Given(&mut query_vars.clone()),
            )
            .map(|sql| by_reference(PhpValue::Str(sql), query_vars.clone()));
        let mut report = attempt(outcome);
        report.push(("notices", world.notices()));
        assert_eq!(
            assoc(report),
            without_php_errors(&returned(scenario, i)),
            "{context}"
        );
        true
    });
    assert_eq!(
        counts.get("search"),
        Some(&10),
        "every compat_parse_search_order step: {counts:?}"
    );
}

#[test]
fn orderby_matches_recording() {
    let counts = replay_calls("compat_parse_orderby", |world, _, scenario, i| {
        let context = format!("{} step {i}", scenario.name);
        let given = args(&scenario.steps[i]);
        world.reset_notices();
        let recorded = returned(scenario, i);
        // setup.php compiles a WP_Meta_Query of the step's meta query and records its get_clauses(); the
        // parser reads them as the object's clauses. `false` is WP_Query's own default.
        let clauses = field(&recorded, "clauses").cloned().unwrap();
        let mut state = QueryState {
            query_vars: Some(given[2].clone()),
            ..QueryState::default()
        };
        state.meta_query = Some(if given[1] == PhpValue::Bool(false) {
            assert_eq!(
                clauses,
                PhpValue::Null,
                "{context}: no clauses without a meta query"
            );
            PhpValue::Bool(false)
        } else {
            PhpValue::Object {
                class: "WP_Meta_Query".into(),
                properties: vec![(PhpKey::Str(b"clauses".to_vec()), clauses.clone())],
            }
        });
        let outcome = world
            .api
            .parse_orderby_with(&world.this(), &mut state, &given[0])
            .map(|clause| clause.map_or(PhpValue::Bool(false), PhpValue::Str));
        let mut report = attempt(outcome);
        report.push(("clauses", plain(&clauses)));
        report.push(("notices", world.notices()));
        assert_eq!(
            assoc(report),
            without_php_errors(&recorded),
            "{context}: {:?}",
            given[0]
        );
        true
    });
    assert_eq!(
        counts.get("orderby"),
        Some(&60),
        "the orderby-* steps: {counts:?}"
    );
    assert_eq!(
        counts.values().sum::<usize>(),
        60 + 2 + 1,
        "every compat_parse_orderby step: {counts:?}"
    );
}

#[test]
fn order_matches_recording() {
    let counts = replay_calls("compat_parse_order", |world, _, scenario, i| {
        let context = format!("{} step {i}", scenario.name);
        world.reset_notices();
        let order = &args(&scenario.steps[i])[0];
        let answer = world.api.parse_order_with(&world.this(), order);
        let report = assoc(vec![("returned", s(answer)), ("notices", world.notices())]);
        assert_eq!(
            report,
            without_php_errors(&returned(scenario, i)),
            "{context}: {order:?}"
        );
        true
    });
    assert_eq!(
        counts.get("order"),
        Some(&13),
        "every compat_parse_order step: {counts:?}"
    );
}

#[test]
fn orderby_switch_compares_loosely() {
    // PHP 8.5.12: `switch ( '1e1' )` takes `case '10':` (two numeric strings compare as numbers), so a meta clause
    // keyed `1e1` whose key is `10` orders by the primary meta value, not by the clause's CAST (the `default` arm a
    // strict comparison would reach).
    let world = World::new();
    let clause = assoc(vec![
        ("key", s("10")),
        ("compare", s("=")),
        ("alias", s("mt1")),
        ("cast", s("CHAR")),
    ]);
    let mut state = QueryState {
        meta_query: Some(PhpValue::Object {
            class: "WP_Meta_Query".into(),
            properties: vec![(
                PhpKey::Str(b"clauses".to_vec()),
                assoc(vec![("1e1", clause)]),
            )],
        }),
        ..QueryState::default()
    };
    let orderby = |state: &mut QueryState, value: &str| {
        world
            .api
            .parse_orderby_with(&world.this(), state, &s(value))
            .unwrap()
    };
    assert_eq!(orderby(&mut state, "1e1"), Some(b"mt1.meta_value".to_vec()));
    assert_eq!(orderby(&mut state, "10"), Some(b"mt1.meta_value".to_vec()));
    assert_eq!(orderby(&mut state, "1e2"), None, "not an allowed key");
}

/// A [`QueryExposure`](speedyspec_wp_query::QueryExposure) that counts its writes and reads.
#[derive(Default)]
struct CountingObject {
    writes: std::cell::Cell<usize>,
    reads: std::cell::Cell<usize>,
}

impl speedyspec_wp_query::QueryExposure for CountingObject {
    fn write(
        &self,
        _state: &QueryState,
        _given: Option<&PhpValue>,
    ) -> Result<(), speedyspec_wp_query_contracts::QueryError> {
        self.writes.set(self.writes.get() + 1);
        Ok(())
    }

    fn read(
        &self,
        _state: &mut QueryState,
        _given: Option<&mut PhpValue>,
    ) -> Result<(), speedyspec_wp_query_contracts::QueryError> {
        self.reads.set(self.reads.get() + 1);
        Ok(())
    }
}

#[test]
fn unhooked_search_columns_skip_the_object() {
    let counted = |world: &World| {
        let object = CountingObject::default();
        let mut state = QueryState::default();
        let mut query_vars = assoc(vec![("s", s("foo bar"))]);
        world
            .api
            .parse_search_with(
                &world.api.native(support::parse::owner()).exposed(&object),
                &mut state,
                VarsRef::Given(&mut query_vars),
            )
            .unwrap();
        (object.writes.get(), object.reads.get())
    };
    let world = World::new();
    assert_eq!(counted(&world), (0, 0), "nothing hooked: no write, no read");
    world.setup_step(&serde_json::json!({
        "call": "add_filter", "args": ["wp_search_stopwords", "compat_filter_stopwords", 10, 1]
    }));
    // A hooked filter not given `$this` is a decision-4 boundary: the state is written before it and read after.
    assert_eq!(
        counted(&world),
        (1, 1),
        "a filter not given $this: one write, one read"
    );
    world.setup_step(&serde_json::json!({
        "call": "add_filter", "args": ["post_search_columns", "compat_filter_search_columns", 10, 3]
    }));
    assert_eq!(
        counted(&world),
        (2, 2),
        "post_search_columns hooked beside it"
    );
}

#[test]
fn objects_reset_and_foreach_as_php_8_5_does() {
    // PHP 8.5.12: `reset()` of an object is deprecated, not an error, and `foreach` over one visits its public
    // properties. Only a caller, an override or a hook handing over objects reaches these.
    let world = World::new();
    let object = |properties: Vec<(&[u8], PhpValue)>| PhpValue::Object {
        class: "A".into(),
        properties: properties
            .into_iter()
            .map(|(k, v)| (PhpKey::Str(k.to_vec()), v))
            .collect(),
    };

    // parse_search_order()'s single-term arm: `reset( $q['search_orderby_title'] ) . ' DESC'`.
    let titles = object(vec![(b"a", s("(t LIKE 'x')")), (b"b", s("y"))]);
    let vars = assoc(vec![
        ("search_terms_count", PhpValue::Int(1)),
        ("search_orderby_title", titles),
    ]);
    assert_eq!(
        world
            .api
            .parse_search_order_with(
                &world.this(),
                &QueryState::default(),
                VarsRef::Given(&mut vars.clone()),
            )
            .unwrap(),
        b"(t LIKE 'x') DESC".to_vec()
    );

    // parse_search_terms(): `foreach ( $terms as $term )` sees `foo` and `a` (dropped, one letter), not the
    // private `bar`.
    let terms = object(vec![
        (b"\0A\0p", s("bar")),
        (b"r", s("foo")),
        (b"s", s("a")),
    ]);
    let mut state = QueryState::default();
    assert_eq!(
        world
            .api
            .parse_search_terms_with(&world.this(), &mut state, &terms)
            .unwrap(),
        list(vec![s("foo")])
    );

    // parse_orderby(): `reset()` takes clauses that are an object, and `array_keys()` raises PHP's TypeError.
    let clauses = PhpValue::Object {
        class: "stdClass".into(),
        properties: vec![(PhpKey::Str(b"c".to_vec()), assoc(vec![("key", s("k"))]))],
    };
    let mut state = QueryState {
        meta_query: Some(PhpValue::Object {
            class: "WP_Meta_Query".into(),
            properties: vec![(PhpKey::Str(b"clauses".to_vec()), clauses)],
        }),
        ..QueryState::default()
    };
    match world
        .api
        .parse_orderby_with(&world.this(), &mut state, &s("k"))
    {
        Err(speedyspec_wp_query_contracts::QueryError::Type(m)) => assert_eq!(
            m,
            "array_keys(): Argument #1 ($array) must be of type array, stdClass given"
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn live_objects_are_walked_by_the_objects_port() {
    // A live object (the PHP binding's marker) is walked by the objects port, as PHP walks the object itself:
    // `reset()` answers its first property whatever its visibility, and `foreach` visits its public ones.
    let world = World::new();
    let live = |properties: Vec<(&[u8], PhpValue)>| {
        world.objects.live(PhpValue::Object {
            class: "A".into(),
            properties: properties
                .into_iter()
                .map(|(k, v)| (PhpKey::Str(k.to_vec()), v))
                .collect(),
        })
    };

    // parse_search_order()'s single-term arm: `reset()` takes the private first property.
    let titles = live(vec![(b"\0A\0p", s("(t LIKE 'x')")), (b"b", s("y"))]);
    let vars = assoc(vec![
        ("search_terms_count", PhpValue::Int(1)),
        ("search_orderby_title", titles),
    ]);
    assert_eq!(
        world
            .api
            .parse_search_order_with(
                &world.this(),
                &QueryState::default(),
                VarsRef::Given(&mut vars.clone()),
            )
            .unwrap(),
        b"(t LIKE 'x') DESC".to_vec()
    );

    // parse_search_terms(): `foreach` sees the public `foo`, `"bar baz"` (its quotes trimmed), `about` (a stopword)
    // and `a` (one letter), not the private or protected ones.
    let terms = live(vec![
        (b"\0A\0p", s("secret")),
        (b"\0*\0q", s("kept")),
        (b"r", s("foo")),
        (b"s", s("\"bar baz\"")),
        (b"t", s("about")),
        (b"u", s("a")),
    ]);
    let mut state = QueryState::default();
    assert_eq!(
        world
            .api
            .parse_search_terms_with(&world.this(), &mut state, &terms)
            .unwrap(),
        list(vec![s("foo"), s("bar baz")])
    );

    // An empty live object: `reset()` is `false`, which interpolates as `''`; `foreach` visits nothing.
    let empty = live(vec![]);
    let vars = assoc(vec![
        ("search_terms_count", PhpValue::Int(1)),
        ("search_orderby_title", empty.clone()),
    ]);
    assert_eq!(
        world
            .api
            .parse_search_order_with(
                &world.this(),
                &QueryState::default(),
                VarsRef::Given(&mut vars.clone()),
            )
            .unwrap(),
        b" DESC".to_vec()
    );
    assert_eq!(
        world
            .api
            .parse_search_terms_with(&world.this(), &mut QueryState::default(), &empty)
            .unwrap(),
        list(vec![])
    );
}
