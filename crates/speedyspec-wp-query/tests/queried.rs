//! `get_queried_object()` and `get_queried_object_id()` against WordPress 7.2-RC2: the compat/query-parse steps
//! that ask for the queried object replayed on the shared world (`support/replay.rs`). Each query is parsed by the
//! Rust `parse_query()` first (its answer and state compared too), as setup.php's `compat_queried_object()` parses
//! it; a step on the kept query `q` runs on the state the scenario left.
//!
//! Each step compares the answer of both calls (the queried object as its class and properties, and the ID), the
//! state, the hooks and the notices with the recording, and the lookups the term, post and user doubles were asked
//! with what WordPress asks for that state: `get_term()`, `get_term_by()` and `_make_cat_compat()`,
//! `get_post_type_object()`, `get_post( get_option( 'page_for_posts' ) )`, `get_user_by()` and `get_userdata()`.
//! The `get_queried_object_id()` call asks nothing more when the first call cached an object.

mod support;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_query::QueryThis;
use speedyspec_wp_query_contracts::QueryState;
use support::parse::{Baselines, entries, field, parse_scenarios, plain, set_prop};
use support::replay::{
    OverrideQuery, RecordedState, World, answer, args, assert_state, assert_state_of, attempt,
    prefix, recorded_state, returned,
};
use support::site::{POSTS, TERMS, wp_post, wp_term};
use support::{Scenario, assoc, list, php_key, s};

/// One lookup a double was asked: the function and its arguments (objects as `compat_plain()` reports them).
type Lookup = (String, Vec<PhpValue>);

/// The properties `_make_cat_compat()` adds to a category.
const CAT_COMPAT: [&str; 6] = [
    "cat_ID",
    "category_count",
    "category_description",
    "cat_name",
    "category_nicename",
    "category_parent",
];

fn truthy(value: &PhpValue) -> bool {
    !is_empty(value)
}

fn lookup(function: &str, args: Vec<PhpValue>) -> Lookup {
    (function.to_owned(), args)
}

/// The lookups the doubles noted since the last call, objects reported as `compat_plain()` reports them.
fn taken(world: &World) -> Vec<Lookup> {
    world
        .lookups
        .take()
        .into_iter()
        .map(|(f, a)| (f, a.iter().map(plain).collect()))
        .collect()
}

/// A reported category term without `_make_cat_compat()`'s properties: the term `get_term()` answered.
fn raw_term(reported: &PhpValue) -> PhpValue {
    let props = entries(field(reported, "props").unwrap())
        .iter()
        .filter(|(k, _)| !CAT_COMPAT.iter().any(|c| *k == php_key(c)))
        .cloned()
        .collect();
    assoc(vec![
        ("class", s("WP_Term")),
        ("props", PhpValue::Array(props)),
    ])
}

/// `get_option( 'page_for_posts' )` on a site with `options`: the string MySQL holds, `false` when unset.
fn page_for_posts(options: &PhpValue) -> PhpValue {
    field(options, "page_for_posts")
        .map_or(PhpValue::Bool(false), |v| PhpValue::Str(to_php_string(v)))
}

/// What WordPress 7.2-RC2's `get_queried_object()` asks the ports (L4029-L4110) for a query in `recorded`'s state,
/// its `$this->get()` answered by `get`: written from the method's text and the recorded flags, query vars,
/// `tax_query->queried_terms` and post. The recorded answer says what a lookup found where a later one depends on
/// it: `_make_cat_compat()` of the category term found, `get_userdata()` of the user `get_user_by()` found.
fn expected_lookups(
    recorded: &RecordedState,
    get: &dyn Fn(&str) -> PhpValue,
    page_for_posts: PhpValue,
) -> Vec<Lookup> {
    let on = |name: &str| recorded.prop(name).is_some_and(truthy);
    let mut lookups = Vec::new();
    let by_id_or_slug = |id: &str, slug: &str, taxonomy: &str| -> Vec<Lookup> {
        if truthy(&get(id)) {
            vec![lookup("get_term", vec![get(id), s(taxonomy)])]
        } else if truthy(&get(slug)) {
            vec![lookup(
                "get_term_by",
                vec![s("slug"), get(slug), s(taxonomy)],
            )]
        } else {
            Vec::new()
        }
    };
    if on("is_category") || on("is_tag") || on("is_tax") {
        if on("is_category") {
            lookups.extend(by_id_or_slug("cat", "category_name", "category"));
        } else if on("is_tag") {
            lookups.extend(by_id_or_slug("tag_id", "tag", "post_tag"));
        } else if let Some(PhpValue::Array(queried)) = recorded
            .prop("tax_query")
            .and_then(|t| field(t, "queried_terms"))
            && let Some((taxonomy, query)) = queried.first()
            && let Some(PhpValue::Array(terms)) = field(query, "terms")
            && let Some((_, first)) = terms.first()
        {
            let taxonomy = match taxonomy {
                PhpKey::Int(i) => s(&i.to_string()),
                PhpKey::Str(t) => PhpValue::Str(t.clone()),
            };
            let by = field(query, "field").cloned().unwrap_or(PhpValue::Null);
            lookups.push(if by == s("term_id") {
                lookup("get_term", vec![first.clone(), taxonomy])
            } else {
                lookup("get_term_by", vec![by, first.clone(), taxonomy])
            });
        }
        if on("is_category")
            && let Some(object) = recorded.prop("queried_object")
            && field(object, "class") == Some(&s("WP_Term"))
            && field(field(object, "props").unwrap(), "taxonomy") == Some(&s("category"))
        {
            lookups.push(lookup("make_cat_compat", vec![raw_term(object)]));
        }
    } else if on("is_post_type_archive") {
        let post_type = match get("post_type") {
            PhpValue::Array(items) => items
                .first()
                .map_or(PhpValue::Bool(false), |(_, v)| v.clone()),
            other => other,
        };
        lookups.push(lookup("post_type_object", vec![post_type]));
    } else if on("is_posts_page") {
        lookups.push(lookup("get_post", vec![page_for_posts]));
    } else if on("is_singular") && recorded.prop("post").is_some_and(truthy) {
        // The post itself: nothing to look up.
    } else if on("is_author") {
        let author = to_php_int(&get("author"));
        if author != 0 {
            lookups.push(lookup("get_userdata", vec![PhpValue::Int(author)]));
        } else if truthy(&get("author_name")) {
            lookups.push(lookup("get_user_by", vec![s("slug"), get("author_name")]));
            if let Some(id) = recorded.prop("queried_object_id").filter(|id| truthy(id)) {
                lookups.push(lookup("get_userdata", vec![id.clone()]));
            }
        }
    }
    lookups
}

/// `isset( $q->queried_object )`.
fn cached(state: &QueryState) -> bool {
    state
        .queried_object
        .as_ref()
        .is_some_and(|o| !matches!(o, PhpValue::Null))
}

/// `$query_vars[ $name ] ?? ''` of a recorded state, as `get()` answers it.
fn recorded_get(recorded: &RecordedState, name: &str) -> PhpValue {
    recorded
        .prop("query_vars")
        .and_then(|vars| field(vars, name))
        .filter(|v| !matches!(v, PhpValue::Null))
        .cloned()
        .unwrap_or_else(|| s(""))
}

/// Replays `compat_parse_query` step `i` (`compat_parse_query()`): the environment, then `parse_query()` on a new
/// query, compared with the recording. Answers the state, which the scenario keeps as `q`.
fn parse_step(world: &World, baselines: &Baselines, scenario: &Scenario, i: usize) -> QueryState {
    let context = format!("{} step {i}", scenario.name);
    let given = args(&scenario.steps[i]);
    world.step_environment(&given);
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
        "{context}"
    );
    assert_state(&context, world, &state, &expected);
    state
}

/// Asserts the lookups of both calls: `expected` for the first (none when it found an object cached), and for the
/// `get_queried_object_id()` call the same again only where the first left no object to cache.
fn assert_lookups(
    context: &str,
    first: Vec<Lookup>,
    second: Vec<Lookup>,
    expected: Vec<Lookup>,
    cached_before: bool,
    cached_after: bool,
) {
    let once = if cached_before { Vec::new() } else { expected };
    assert_eq!(first, once, "{context}: the lookups");
    let again = if cached_after { Vec::new() } else { once };
    assert_eq!(second, again, "{context}: the cached call's lookups");
}

/// Replays `compat_queried_object` step `i` (`compat_queried_object()`): on the kept query `q` with the step's
/// options, or on a query the step parses first; with `$q->post` set to the step's post; then
/// `get_queried_object()` and `get_queried_object_id()`, both answers, the state and the lookups compared.
fn queried_step(
    world: &World,
    baselines: &Baselines,
    scenario: &Scenario,
    i: usize,
    kept: &mut Option<QueryState>,
) {
    let context = format!("{} step {i}", scenario.name);
    let step = &scenario.steps[i];
    let raw = step["args"].as_array().unwrap();
    let options = support::parse::arg(&raw[1]);
    let recorded = returned(scenario, i);
    let expected = recorded_state(baselines, field(&recorded, "state").unwrap());

    let mut state = if raw[0].get("var").is_some() {
        world.set_options(&options);
        world.reset_notices();
        kept.take().expect("the kept query")
    } else {
        world.environment(&options, false, &PhpValue::Null, false, 0);
        world.tax.expect(expected.built_tax_query());
        let mut state = QueryState::default();
        world
            .api
            .parse_query_with(&world.this(), &mut state, &support::parse::arg(&raw[0]))
            .unwrap_or_else(|e| panic!("{context}: parse_query(): {e}"));
        world.reset_notices();
        state
    };
    if let Some(post_id) = raw.get(2).and_then(serde_json::Value::as_i64) {
        state.post = Some(wp_post(POSTS.iter().find(|p| p.id == post_id).unwrap()));
    }
    world.lookups.take();

    let cached_before = cached(&state);
    let this = world.this();
    let first = this.get_queried_object(&mut state);
    let first_lookups = taken(world);
    let cached_after = cached(&state);
    let outcome = first.and_then(|object| {
        let id = world.api.get_queried_object_id_with(&this, &mut state)?;
        Ok(list(vec![object, id]))
    });
    let second_lookups = taken(world);

    assert_eq!(assoc(attempt(outcome)), answer(&recorded), "{context}");
    assert_state(&context, world, &state, &expected);
    let get = |name: &str| recorded_get(&expected, name);
    assert_lookups(
        &context,
        first_lookups,
        second_lookups,
        expected_lookups(&expected, &get, page_for_posts(&options)),
        cached_before,
        cached_after,
    );
    *kept = Some(state);
}

/// Replays a `compat_query_subclass` step whose method is `get_queried_object` or `get_queried_object_id`
/// (`compat_query_subclass()`): the request keys of the overrides as the environment, `parse_query( $args[0] )`,
/// then the method, through [`OverrideQuery`]; the answer, the state, the overridden calls and the lookups compared.
/// Answers false for another method.
fn override_step(world: &World, baselines: &Baselines, scenario: &Scenario, i: usize) -> bool {
    let given = args(&scenario.steps[i]);
    let method = given[1].clone();
    if method != s("get_queried_object") && method != s("get_queried_object_id") {
        return false;
    }
    let context = format!("{} step {i}", scenario.name);
    let request = |name: &str| field(&given[0], name).cloned();
    let empty = PhpValue::Array(Vec::new());
    let options = request("__options").unwrap_or(empty.clone());
    world.environment(
        &options,
        request("__main").is_some_and(|v| truthy(&v)),
        &request("__get").unwrap_or(empty),
        false,
        0,
    );
    let mut overrides = entries(&given[0]).to_vec();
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
    this.parse_query(&mut state, Some(&query))
        .unwrap_or_else(|e| panic!("{context}: parse_query(): {e}"));
    world.lookups.take();

    let outcome = if method == s("get_queried_object") {
        this.get_queried_object(&mut state)
    } else {
        world.api.get_queried_object_id_with(&this, &mut state)
    };
    let lookups = taken(world);
    assert_eq!(assoc(attempt(outcome)), answer(&recorded), "{context}");
    assert_state_of(&context, world, "Compat_Query_Override", &state, &expected);
    assert_eq!(
        Some(list(this.calls.take())),
        expected.calls,
        "{context}: the overridden calls"
    );

    let wanted = match this.entry("get_queried_object") {
        // The override answers get_post() of its entry, and asks nothing else.
        Some(post) => vec![lookup("get_post", vec![post])],
        None => {
            let gets = this.entry("get");
            let get = |name: &str| {
                gets.as_ref()
                    .and_then(|g| field(g, name).cloned())
                    .unwrap_or_else(|| recorded_get(&expected, name))
            };
            expected_lookups(&expected, &get, page_for_posts(&options))
        }
    };
    assert_eq!(lookups, wanted, "{context}: the lookups");
    true
}

#[test]
fn queried_object_matches_recording() {
    let scenarios = parse_scenarios();
    let baselines = Baselines::recorded(&scenarios);
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut cache_steps = 0;
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for scenario in &scenarios {
        let calls: Vec<&str> = scenario
            .steps
            .iter()
            .map(|st| st["call"].as_str().unwrap())
            .collect();
        if !calls
            .iter()
            .any(|c| *c == "compat_queried_object" || *c == "compat_query_subclass")
        {
            continue;
        }
        let world = World::new();
        let mut kept: Option<QueryState> = None;
        for (i, step) in scenario.steps.iter().enumerate() {
            if world.setup_step(step) {
                continue;
            }
            let replayed = match step["call"].as_str().unwrap() {
                "compat_parse_query" => {
                    kept = Some(parse_step(&world, &baselines, scenario, i));
                    false
                }
                "$q->set" => {
                    let given = args(step);
                    let state = kept.as_mut().expect("the kept query");
                    world
                        .api
                        .set_with(&world.this(), state, &given[0], given[1].clone())
                        .unwrap();
                    false
                }
                call @ ("set:$q->queried_object" | "set:$q->queried_object_id") => {
                    let state = kept.as_mut().expect("the kept query");
                    set_prop(state, &call["set:$q->".len()..], args(step)[0].clone());
                    false
                }
                "compat_queried_object" => {
                    if step["args"][0].get("var").is_some() {
                        cache_steps += 1;
                    }
                    queried_step(&world, &baselines, scenario, i, &mut kept);
                    let recorded = returned(scenario, i);
                    let object = entries(field(&recorded, "returned").unwrap())[0].1.clone();
                    let kind = match field(&object, "class") {
                        Some(PhpValue::Str(class)) => String::from_utf8(class.clone()).unwrap(),
                        _ => format!("{object:?}"),
                    };
                    *kinds.entry(kind).or_insert(0) += 1;
                    true
                }
                "compat_query_subclass" => override_step(&world, &baselines, scenario, i),
                _ => false,
            };
            if replayed {
                *counts.entry(prefix(scenario)).or_insert(0) += 1;
            }
        }
    }
    eprintln!("queried-object steps replayed, by prefix: {counts:?}; answers by class: {kinds:?}");
    let total: usize = counts.values().sum();
    // 96 compat_queried_object steps, and the 5 compat_query_subclass steps whose method is one of the two.
    assert_eq!(total, 96 + 5, "every queried-object step: {counts:?}");
    assert_eq!(counts.get("override"), Some(&5), "the overridden steps");
    assert_eq!(cache_steps, 7, "the steps on the kept query");
    for class in ["WP_Term", "WP_Post", "WP_Post_Type", "WP_User", "Null"] {
        assert!(
            kinds.contains_key(class),
            "a {class} is answered: {kinds:?}"
        );
    }
}

/// A category query for `cat=5`, parsed, with `queried_object` and `queried_object_id` as `init()` left them.
fn category_query(world: &World) -> QueryState {
    world.environment(&PhpValue::Null, false, &PhpValue::Null, false, 0);
    world.tax.expect(None);
    let mut state = QueryState::default();
    world
        .api
        .parse_query_with(&world.this(), &mut state, &assoc(vec![("cat", s("5"))]))
        .unwrap();
    world.lookups.take();
    state
}

/// Term 5 as the category query's queried object: `get_term()`'s answer with `_make_cat_compat()`'s properties.
fn cat_a() -> PhpValue {
    let term = wp_term(TERMS.iter().find(|t| t.id == 5).unwrap());
    let PhpValue::Object {
        class,
        mut properties,
    } = term
    else {
        unreachable!()
    };
    let own = |name: &str| {
        properties
            .iter()
            .find(|(k, _)| *k == php_key(name))
            .map(|(_, v)| v.clone())
            .unwrap()
    };
    let compat: Vec<(PhpKey, PhpValue)> = CAT_COMPAT
        .iter()
        .zip(["term_id", "count", "description", "name", "slug", "parent"])
        .map(|(c, from)| (php_key(c), own(from)))
        .collect();
    properties.extend(compat);
    PhpValue::Object { class, properties }
}

#[test]
fn explicit_null_recomputes() {
    let world = World::new();
    let mut state = category_query(&world);
    let this = world.this();
    let looked_up = |world: &World| taken(world).into_iter().map(|(f, _)| f).collect::<Vec<_>>();
    let both = vec!["get_term".to_owned(), "make_cat_compat".to_owned()];

    // Unset by init(): computed, then cached.
    assert_eq!(state.queried_object, None);
    assert_eq!(this.get_queried_object(&mut state).unwrap(), cat_a());
    assert_eq!(state.queried_object_id, Some(PhpValue::Int(5)));
    assert_eq!(looked_up(&world), both);
    assert_eq!(this.get_queried_object(&mut state).unwrap(), cat_a());
    assert_eq!(looked_up(&world), Vec::<String>::new(), "cached");

    // An explicit null is not isset(): computed again.
    state.queried_object = Some(PhpValue::Null);
    state.queried_object_id = Some(PhpValue::Int(99));
    assert_eq!(this.get_queried_object(&mut state).unwrap(), cat_a());
    assert_eq!(state.queried_object_id, Some(PhpValue::Int(5)));
    assert_eq!(looked_up(&world), both);

    // Anything else set is the answer, whatever it is, and the ID is left as it is.
    state.queried_object = Some(s("junk"));
    assert_eq!(this.get_queried_object(&mut state).unwrap(), s("junk"));
    assert_eq!(
        world
            .api
            .get_queried_object_id_with(&this, &mut state)
            .unwrap(),
        PhpValue::Int(5)
    );
    assert_eq!(looked_up(&world), Vec::<String>::new());

    // `queried_object_id ?? 0`: a null or unset ID is 0.
    state.queried_object = Some(assoc(vec![("ID", PhpValue::Int(1))]));
    for id in [Some(PhpValue::Null), None] {
        state.queried_object_id = id;
        assert_eq!(
            world
                .api
                .get_queried_object_id_with(&this, &mut state)
                .unwrap(),
            PhpValue::Int(0)
        );
    }
    assert_eq!(looked_up(&world), Vec::<String>::new());

    // A query that finds nothing caches nothing: get_queried_object_id() asks again.
    let mut none = QueryState::default();
    world.api.init_with(&this, &mut none);
    none.flags.is_category = Some(PhpValue::Bool(true));
    none.query_vars = Some(assoc(vec![("cat", s("6"))]));
    assert_eq!(
        world
            .api
            .get_queried_object_id_with(&this, &mut none)
            .unwrap(),
        PhpValue::Int(0)
    );
    assert_eq!(none.queried_object, Some(PhpValue::Null));
    assert_eq!(none.queried_object_id, Some(PhpValue::Null));
    assert_eq!(looked_up(&world), vec!["get_term".to_owned()]);
}

/// `is_wp_error()`: a `WP_Error` from `get_term()` (an unregistered taxonomy) fires `is_wp_error_instance` with it,
/// and is not the queried object.
#[test]
fn wp_error_fires_is_wp_error_instance() {
    let world = World::new();
    let seen: Rc<RefCell<Vec<HookValue>>> = Rc::default();
    let record = seen.clone();
    world
        .hooks
        .add_filter(
            &HookName::from("is_wp_error_instance"),
            Callback::rust("compat_seen_wp_error", move |args: &[HookValue]| {
                record.borrow_mut().extend(args.iter().cloned());
                Ok(HookValue::Null)
            }),
            &HookValue::Int(10),
            1,
        )
        .unwrap();
    let mut state = QueryState::default();
    world.api.init_with(&world.this(), &mut state);
    state.flags.is_tax = Some(PhpValue::Bool(true));
    let terms = assoc(vec![
        ("terms", list(vec![PhpValue::Int(1)])),
        ("field", s("term_id")),
    ]);
    state.tax_query = Some(PhpValue::Object {
        class: "WP_Tax_Query".into(),
        properties: vec![(php_key("queried_terms"), assoc(vec![("nope_tax", terms)]))],
    });
    let this = world.this();
    assert_eq!(this.get_queried_object(&mut state).unwrap(), PhpValue::Null);
    assert_eq!(
        taken(&world),
        vec![lookup("get_term", vec![PhpValue::Int(1), s("nope_tax")])]
    );
    let seen = seen.borrow();
    assert_eq!(seen.len(), 1, "is_wp_error_instance fired once");
    let error = speedyspec_php_serialize::from_hook_value(&seen[0]).unwrap();
    assert!(
        matches!(&error, PhpValue::Object { class, .. } if class == "WP_Error"),
        "{error:?}"
    );
}

/// `$this->get()` and `$this->tax_query->queried_terms` go through `$this`: a `$this` answering them itself changes
/// the lookups and the queried object, and `get_queried_object_id()` calls `$this->get_queried_object()`.
#[test]
fn this_answers_get_and_queried_terms() {
    type Error = speedyspec_wp_query_contracts::QueryError;

    /// The native `$this`, but for `get()` (`tag` is `tag-a`, the rest `''`), the queried terms (`wptests_tax`'s
    /// `child` by slug) and `get_queried_object()`, which it counts.
    struct Answering<'a> {
        api: &'a speedyspec_wp_query::QueryParserApi,
        native: speedyspec_wp_query::NativeQuery<'a>,
        gets: RefCell<Vec<PhpValue>>,
        queried: std::cell::Cell<usize>,
    }

    impl QueryThis for Answering<'_> {
        fn owner(&self) -> HookValue {
            self.native.owner()
        }
        fn before_hook(&self, state: &QueryState, given: Option<&PhpValue>) -> Result<(), Error> {
            self.native.before_hook(state, given)
        }
        fn after_hook(
            &self,
            state: &mut QueryState,
            given: Option<&mut PhpValue>,
        ) -> Result<(), Error> {
            self.native.after_hook(state, given)
        }
        fn init(&self, state: &mut QueryState) -> Result<(), Error> {
            self.native.init(state)
        }
        fn fill_query_vars(
            &self,
            state: &mut QueryState,
            query_vars: &PhpValue,
        ) -> Result<PhpValue, Error> {
            self.native.fill_query_vars(state, query_vars)
        }
        fn parse_tax_query(
            &self,
            state: &mut QueryState,
            vars: speedyspec_wp_query::VarsRef<'_>,
        ) -> Result<(), Error> {
            self.native.parse_tax_query(state, vars)
        }
        fn is_main_query(&self, state: &mut QueryState) -> Result<bool, Error> {
            self.native.is_main_query(state)
        }
        fn set_404(&self, state: &mut QueryState) -> Result<(), Error> {
            self.native.set_404(state)
        }
        fn get(
            &self,
            _state: &mut QueryState,
            query_var: &PhpValue,
            _default_value: Option<&PhpValue>,
        ) -> Result<PhpValue, Error> {
            self.gets.borrow_mut().push(query_var.clone());
            Ok(if *query_var == s("tag") {
                s("tag-a")
            } else {
                s("")
            })
        }
        fn parse_search_terms(
            &self,
            state: &mut QueryState,
            terms: &PhpValue,
        ) -> Result<PhpValue, Error> {
            self.native.parse_search_terms(state, terms)
        }
        fn get_search_stopwords(&self, state: &mut QueryState) -> Result<PhpValue, Error> {
            self.native.get_search_stopwords(state)
        }
        fn parse_query(
            &self,
            state: &mut QueryState,
            query: Option<&PhpValue>,
        ) -> Result<(), Error> {
            self.native.parse_query(state, query)
        }
        fn get_queried_object(&self, state: &mut QueryState) -> Result<PhpValue, Error> {
            self.queried.set(self.queried.get() + 1);
            self.api.get_queried_object_with(self, state)
        }
        fn meta_clauses(&self, state: &mut QueryState) -> Result<PhpValue, Error> {
            self.native.meta_clauses(state)
        }
        fn tax_queries(&self, state: &mut QueryState) -> Result<PhpValue, Error> {
            self.native.tax_queries(state)
        }
        fn tax_queried_terms(&self, _state: &mut QueryState) -> Result<PhpValue, Error> {
            Ok(assoc(vec![(
                "wptests_tax",
                assoc(vec![
                    ("terms", list(vec![s("child")])),
                    ("field", s("slug")),
                ]),
            )]))
        }
    }

    let world = World::new();
    let this = Answering {
        api: &world.api,
        native: world.this(),
        gets: RefCell::new(Vec::new()),
        queried: std::cell::Cell::new(0),
    };
    let child = wp_term(TERMS.iter().find(|t| t.id == 9).unwrap());
    let tag_a = wp_term(TERMS.iter().find(|t| t.id == 6).unwrap());

    // A taxonomy query: the terms `$this` answers, not the (null) tax_query's.
    let mut state = QueryState::default();
    world.api.init_with(&this, &mut state);
    state.flags.is_tax = Some(PhpValue::Bool(true));
    assert_eq!(
        world
            .api
            .get_queried_object_id_with(&this, &mut state)
            .unwrap(),
        PhpValue::Int(9)
    );
    assert_eq!(state.queried_object, Some(child));
    assert_eq!(
        this.queried.get(),
        1,
        "get_queried_object_id() calls $this->get_queried_object()"
    );
    assert_eq!(
        taken(&world),
        vec![lookup(
            "get_term_by",
            vec![s("slug"), s("child"), s("wptests_tax")]
        )]
    );

    // A tag query: `get( 'tag_id' )` then `get( 'tag' )`, both through `$this`.
    let mut state = QueryState::default();
    world.api.init_with(&this, &mut state);
    state.flags.is_tag = Some(PhpValue::Bool(true));
    assert_eq!(this.get_queried_object(&mut state).unwrap(), tag_a);
    assert_eq!(*this.gets.borrow(), vec![s("tag_id"), s("tag")]);
    assert_eq!(
        taken(&world),
        vec![lookup(
            "get_term_by",
            vec![s("slug"), s("tag-a"), s("post_tag")]
        )]
    );
}

/// A taxonomy query whose first clause is `clause` on `taxonomy`, with `queried_object` unset by `init()`.
fn tax_query_state(world: &World, taxonomy: &str, clause: PhpValue) -> QueryState {
    let mut state = QueryState::default();
    world.api.init_with(&world.this(), &mut state);
    state.flags.is_tax = Some(PhpValue::Bool(true));
    state.tax_query = Some(PhpValue::Object {
        class: "WP_Tax_Query".into(),
        properties: vec![(php_key("queried_terms"), assoc(vec![(taxonomy, clause)]))],
    });
    state
}

/// `reset( $query['terms'] )` of a live object (the PHP binding's marker) asks the objects port, which answers the
/// first property whatever its visibility, as PHP's `reset()` does.
#[test]
fn live_terms_reset_through_the_objects_port() {
    let world = World::new();
    let terms = world.objects.live(PhpValue::Object {
        class: "A".into(),
        properties: vec![
            (PhpKey::Str(b"\0A\0p".to_vec()), s("child")),
            (PhpKey::Str(b"r".to_vec()), s("other")),
        ],
    });
    let clause = assoc(vec![("terms", terms), ("field", s("slug"))]);
    let mut state = tax_query_state(&world, "wptests_tax", clause);
    let this = world.this();
    let child = wp_term(TERMS.iter().find(|t| t.id == 9).unwrap());
    assert_eq!(this.get_queried_object(&mut state).unwrap(), child);
    assert_eq!(
        taken(&world),
        vec![lookup(
            "get_term_by",
            vec![s("slug"), s("child"), s("wptests_tax")]
        )]
    );
}

/// RC2's `get_term_by()` (taxonomy.php L1127-L1188) is given `$query['field']` as it is. It tests `$field`
/// strictly against `'term_taxonomy_id'` (to skip `taxonomy_exists()`), `'slug'` and `'name'` (to reject an empty
/// value) and the ID fields, then through a loose `switch` of `slug`, `name` and `term_taxonomy_id`. So a
/// `Stringable` or `true` takes another path than its text:
///
/// - a `Stringable` `term_id`, `id` or `ID` passes no test and no `case`: `false`, where the string looks the
///   term up by ID;
/// - a `Stringable` or `true` `slug`, or a `Stringable` `name`, skips the empty-value check and reaches
///   `get_terms()`, which ignores an empty slug or name (class-wp-term-query.php L556-L579) and answers the
///   taxonomy's first term, where the string answers `false`;
/// - a `Stringable` `term_taxonomy_id` checks `taxonomy_exists()`, which the string skips.
///
/// The PHP 8.5.12 CLI agrees, running RC2's own `get_term_by()` over stubbed lookups.
#[test]
fn get_term_by_field_compares_as_php_does() {
    let world = World::new();
    let stringable = |text: &str| PhpValue::Object {
        class: "Compat_Stringable".into(),
        properties: vec![(PhpKey::Str(b"text".to_vec()), s(text))],
    };
    let term = |id: i64| wp_term(TERMS.iter().find(|t| t.id == id).unwrap());
    let ask = |taxonomy: &str, field: PhpValue, value: PhpValue| {
        let clause = assoc(vec![
            ("terms", list(vec![value.clone()])),
            ("field", field.clone()),
        ]);
        let mut state = tax_query_state(&world, taxonomy, clause);
        let object = world.this().get_queried_object(&mut state).unwrap();
        // The double is given `$field` as it is.
        let asked = vec![lookup(
            "get_term_by",
            vec![plain(&field), value, s(taxonomy)],
        )];
        assert_eq!(taken(&world), asked, "{field:?}");
        object
    };
    let nine = PhpValue::Int(9);

    // The ID fields: only the strings take them.
    for text in ["term_id", "id", "ID"] {
        assert_eq!(
            ask("wptests_tax", stringable(text), nine.clone()),
            PhpValue::Null,
            "Stringable {text}"
        );
    }
    for text in ["id", "ID"] {
        assert_eq!(ask("wptests_tax", s(text), nine.clone()), term(9), "{text}");
    }

    // A slug or name: the string rejects an empty one, a Stringable or `true` reaches get_terms(), which ignores
    // it and answers the taxonomy's first term by `name ASC` (9, `Child`, before `Parent`).
    for field in ["slug", "name"] {
        assert_eq!(
            ask("wptests_tax", s(field), s("")),
            PhpValue::Null,
            "{field}"
        );
        assert_eq!(
            ask("wptests_tax", stringable(field), s("")),
            term(9),
            "Stringable {field}"
        );
    }
    assert_eq!(
        ask("wptests_tax", PhpValue::Bool(true), s("")),
        term(9),
        "true"
    );
    assert_eq!(
        ask("wptests_tax", stringable("slug"), s("child")),
        term(9),
        "Stringable slug"
    );
    assert_eq!(
        ask("wptests_tax", PhpValue::Bool(true), s("child")),
        term(9),
        "true"
    );

    // term_taxonomy_id: the string skips taxonomy_exists(), a Stringable does not.
    assert_eq!(
        ask("nope_tax", s("term_taxonomy_id"), nine.clone()),
        term(9),
        "term_taxonomy_id"
    );
    assert_eq!(
        ask("nope_tax", stringable("term_taxonomy_id"), nine),
        PhpValue::Null,
        "Stringable term_taxonomy_id"
    );
}
