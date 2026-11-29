//! `QueryParserApi` against WordPress 7.2-RC2: the compat/query-parse steps replayed on the memory hooks, a `Wpdb`
//! whose `prepare()` is WordPress's, an options double fed by each step's options, and port doubles answering from
//! the seed (`support/site.rs`). Each step's state is rebuilt from its recorded diff and compared in order, every
//! field but PHP's engine warnings and deprecations (`php_errors`).
//!
//! The steps here are the PHP semantics (`compat_php`), `fill_query_vars()`, `init()`, `get()`, `set()`,
//! `set_404()` and `query_vars_hash`; the `parse_query()` steps are replayed where `parse_query()` is ported.

mod support;

use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_query::{
    NativeQuery, NoPostObjects, NoRequest, NoTaxonomies, NoTerms, NoTranslations, NobodyLoggedIn,
    ParserPorts, PlainFormatting, PlainObjects, QueryParserApi, php_builtins, query_vars_hash,
};
use speedyspec_wp_query_contracts::conformance::query_parser_suite;
use speedyspec_wp_query_contracts::{QueryError, QueryFlags, QueryParser, QueryState};
use support::date::TestOptions;
use support::parse::{
    Baselines, SeenHook, TestObject, add_recorder, arg, entries, field, flags, owner,
    parse_scenarios, plain, record, recorded_hooks, reported, set_prop,
};
use support::site::{SitePosts, SiteRequest, SiteStrings, SiteTaxQuery, SiteTerms, SiteUsers};
use support::{Scenario, TestWpdb, assoc, hooks, list, php_key, s};

/// One scenario's world: the hooks, wpdb, options and site doubles, and the parser over them.
struct World {
    hooks: Rc<WpHookApi>,
    wpdb: Rc<TestWpdb>,
    options: Rc<TestOptions>,
    users: Rc<SiteUsers>,
    request: Rc<SiteRequest>,
    tax: Rc<SiteTaxQuery>,
    object: Rc<TestObject>,
    api: QueryParserApi,
}

impl World {
    fn new() -> World {
        let hooks = hooks();
        let wpdb = Rc::new(TestWpdb::new());
        let options = Rc::new(TestOptions::default());
        let users = Rc::new(SiteUsers::default());
        let request = Rc::new(SiteRequest::default());
        let tax = Rc::new(SiteTaxQuery::default());
        let api = QueryParserApi::new(ParserPorts {
            hooks: hooks.clone(),
            wpdb: wpdb.clone(),
            options: options.clone(),
            tax_query: tax.clone(),
            terms: Rc::new(SiteTerms),
            users: users.clone(),
            posts: Rc::new(SitePosts),
            request: request.clone(),
            formatting: Rc::new(PlainFormatting),
            translator: Rc::new(NoTranslations),
            objects: Rc::new(PlainObjects),
            strings: Rc::new(SiteStrings),
        });
        World {
            hooks,
            wpdb,
            options,
            users,
            request,
            tax,
            object: Rc::new(TestObject::default()),
            api,
        }
    }

    /// The `$this` of the step's `WP_Query`, written to and read from [`TestObject`] around each hook.
    fn this(&self) -> NativeQuery<'_> {
        self.api.native(owner()).exposed(&*self.object)
    }

    /// setup.php's `compat_query_environment()`: the options (as the strings MySQL holds), the main query, `$_GET`,
    /// the admin screen and the current user.
    fn environment(&self, options: &PhpValue, main: bool, get: &PhpValue, admin: bool, user: i64) {
        for name in [
            "show_on_front",
            "page_on_front",
            "page_for_posts",
            "wp_page_for_privacy_policy",
            "permalink_structure",
        ] {
            self.options.delete_option(name).unwrap();
        }
        if let PhpValue::Array(items) = options {
            for (k, v) in items {
                let name = String::from_utf8(speedyspec_php_serialize::semantics::to_php_string(
                    &match k {
                        PhpKey::Int(i) => PhpValue::Int(*i),
                        PhpKey::Str(t) => PhpValue::Str(t.clone()),
                    },
                ))
                .unwrap();
                let stored = speedyspec_php_serialize::semantics::to_php_string(v);
                self.options
                    .force(&name, to_hook_value(&PhpValue::Str(stored)));
            }
        }
        self.request.main.set(main);
        self.request.admin.set(admin);
        *self.request.get.borrow_mut() = match get {
            PhpValue::Array(items) => items
                .iter()
                .map(|(k, v)| {
                    let name = match k {
                        PhpKey::Int(i) => i.to_string().into_bytes(),
                        PhpKey::Str(t) => t.clone(),
                    };
                    (name, v.clone())
                })
                .collect(),
            _ => Vec::new(),
        };
        self.users.current.set(user);
        self.object.seen.borrow_mut().clear();
        self.wpdb.take_notices();
    }

    /// A step that only sets the scenario up: `add_action()` of setup.php's recorder.
    fn setup_step(&self, step: &serde_json::Value) -> bool {
        let args = step["args"].as_array().unwrap();
        match step["call"].as_str().unwrap() {
            "add_action" | "add_filter" if args[1] == "compat_action_record" => {
                add_recorder(
                    &self.hooks,
                    &self.object,
                    args[0].as_str().unwrap(),
                    args[2].as_i64().unwrap(),
                );
                true
            }
            _ => false,
        }
    }

    /// The notices since the last step, as setup.php's `compat_diagnostics()` lists them.
    fn notices(&self) -> PhpValue {
        self.wpdb.take_notices()
    }
}

/// A recorded step's report without `php_errors` (PHP's engine warnings and deprecations), which replays ignore.
fn without_php_errors(report: &PhpValue) -> PhpValue {
    PhpValue::Array(
        entries(report)
            .iter()
            .filter(|(k, _)| *k != php_key("php_errors"))
            .cloned()
            .collect(),
    )
}

/// What `compat_attempt()` reports for an answer: `returned`, or `threw` and `message` for PHP's throwable.
fn attempt(outcome: Result<PhpValue, QueryError>) -> Vec<(&'static str, PhpValue)> {
    match outcome {
        Ok(value) => vec![("returned", plain(&value))],
        Err(QueryError::Type(message)) => {
            vec![("threw", s("TypeError")), ("message", s(&message))]
        }
        Err(QueryError::Thrown { class, message }) => {
            vec![("threw", s(&class)), ("message", s(&message))]
        }
        Err(other) => panic!("an error PHP does not raise here: {other}"),
    }
}

/// A recorded state, rebuilt in full: its class, the properties, the hooks and the notices.
struct RecordedState {
    class: PhpValue,
    props: Vec<(String, PhpValue)>,
    hooks: Vec<SeenHook>,
    notices: PhpValue,
}

fn recorded_state(baselines: &Baselines, state: &PhpValue) -> RecordedState {
    RecordedState {
        class: field(state, "class").cloned().unwrap(),
        props: baselines.state(state),
        hooks: recorded_hooks(baselines, field(state, "hooks").unwrap()),
        notices: field(state, "notices").cloned().unwrap(),
    }
}

/// Asserts a replayed query's state equals the recorded one, property by property in order, then the hooks the
/// recorders saw and the notices.
fn assert_state(context: &str, world: &World, state: &QueryState, recorded: &RecordedState) {
    assert_eq!(recorded.class, s("WP_Query"), "{context}: class");
    let actual = reported(state);
    for (i, (expected, got)) in recorded.props.iter().zip(actual.iter()).enumerate() {
        assert_eq!(expected, got, "{context}: property {i}");
    }
    assert_eq!(
        recorded.props.len(),
        actual.len(),
        "{context}: the set properties"
    );
    assert_eq!(
        *world.object.seen.borrow(),
        recorded.hooks,
        "{context}: hooks"
    );
    assert_eq!(world.notices(), recorded.notices, "{context}: notices");
}

/// A recorded step's `returned` value.
fn returned(scenario: &Scenario, i: usize) -> PhpValue {
    record(&scenario.recorded[i]["returned"])
}

/// The arguments of a step, decoded as setup.php's `compat_value()` makes them.
fn args(step: &serde_json::Value) -> Vec<PhpValue> {
    step["args"].as_array().unwrap().iter().map(arg).collect()
}

/// A [`QueryState`] holding the recorded properties: each declared property from `props`, unset where missing.
fn state_from(props: &[(String, PhpValue)]) -> QueryState {
    let mut state = QueryState::default();
    for (name, _) in support::parse::slots(&QueryState::default()) {
        if !props.iter().any(|(n, _)| n == name) {
            unset_prop(&mut state, name);
        }
    }
    for (name, value) in props {
        set_prop(&mut state, name, value.clone());
    }
    state
}

/// `unset( $q->$name )` of a declared property.
fn unset_prop(state: &mut QueryState, name: &str) {
    match name {
        "query" => state.query = None,
        "queried_object" => state.queried_object = None,
        "queried_object_id" => state.queried_object_id = None,
        "request" => state.request = None,
        "posts" => state.posts = None,
        "post" => state.post = None,
        "comments" => state.comments = None,
        "comment" => state.comment = None,
        other => panic!("the recordings unset no {other}"),
    }
}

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
            let outcome = php_builtins::call(function, &given);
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
#[ignore = "parse_query() is not ported yet"]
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

/// The `query_parser_suite` cases this task fills, run here against the neutral parser until the platform's suite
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
}
