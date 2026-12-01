//! `WP_Query`'s run side against WordPress 7.2-RC2 and PHP 8.5: the query cache key replayed from compat/query-run
//! (`generate_cache_key()`'s `( $args, $sql )` as each step gave it, and the key it made), the PHP builtins
//! `get_posts()` needs against the static PHP's own answers (`tests/fixtures/*.json`, written by the checked-in
//! generators beside them), `wp_filter_object_list()` over the seed's registries, the salted query cache over the
//! object-cache double, the fail-closed `sanitize_title_for_query()` neutral, and the aliased query vars
//! `parse_search()` refreshes after `post_search_columns`.
//!
//! `get_posts()` through `posts_request` is replayed from compat/query-run (`support::run_replay`): the snapshots at
//! the `WHERE`, the status matrix, the request bytes, the filter chain of the `hooks-*` steps, the comment feed and
//! the odd clause answers; and the paging `LIMIT` against PHP's own answers.

mod support;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};
use speedyspec_wp_hooks_contracts::{Callback, HookError, HookName, HookValue};
use speedyspec_wp_posts_contracts::{PostStatusName, PostStatusObject, PostType, PostTypeName};
use speedyspec_wp_query::php_builtins::{
    QueryCache, call, get_post_stati, get_post_types, get_posts_to_request, get_posts_to_where,
};
use speedyspec_wp_query::{VarsRef, sanitize_title_for_query_neutral};
use speedyspec_wp_query_contracts::{QueryError, QueryState};
use support::parse::{TestObject, arg, field, owner};
use support::run::{
    CacheCall, FrozenClock, HookEntry, Recorded, RecordingCache, RunWorld, Seen,
    matches_with_markers, run_baselines, run_scenarios,
};
use support::run_replay::{Ran, Replay, replay_corpus};
use support::site::SiteStrings;
use support::{assoc, list, php_key, s};

/// A checked-in fixture's cases.
fn fixture(name: &str) -> Vec<serde_json::Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(format!("{name}.json"));
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("the fixture")).unwrap();
    assert_eq!(
        json["php"].as_str().map(|v| &v[..3]),
        Some("8.5"),
        "{name}.json is PHP 8.5's"
    );
    json["cases"].as_array().unwrap().clone()
}

/// The recorded steps that generated no cache key (`cache_key_input` null or missing).
const NO_KEY_STEPS: usize = 71;

#[test]
fn cache_key_matches_recording() {
    let scenarios = run_scenarios();
    let baselines = run_baselines(&scenarios);
    let world = RunWorld::new();
    let seeded = world.registry.post_types.borrow().clone();
    let mut checked = 0;
    // Steps that generated no key (no `cache_key_input`), and steps whose override answered the key itself.
    let (mut no_key, mut answered) = (0, 0);
    let mut failed: Vec<String> = Vec::new();
    for scenario in &scenarios {
        for (i, step) in scenario.recorded.iter().enumerate() {
            // compat_query_run()'s `exclude_from_search` option sets every post type's flag for the step.
            let mut types = seeded.clone();
            if let Some(flag) = scenario.steps[i]["args"]
                .get(1)
                .and_then(|opts| opts.get("exclude_from_search"))
            {
                let flag =
                    PhpValue::Bool(!speedyspec_php_serialize::semantics::is_empty(&arg(flag)));
                for t in &mut types {
                    t.set("exclude_from_search", flag.clone());
                }
            }
            *world.registry.post_types.borrow_mut() = types;
            let report = support::parse::record(&step["returned"]);
            let recorded = Recorded::new(&baselines, report);
            let Some((args, sql)) = recorded.cache_key_input(&baselines) else {
                no_key += 1;
                continue;
            };
            let context = format!("{} step {i}", scenario.name);
            // An override that answers generate_cache_key() itself never runs WordPress's body.
            let opts = scenario.steps[i]["args"].get(1);
            if opts.and_then(|o| o["override"]["generate_cache_key"][0].as_str()) == Some("answer")
            {
                answered += 1;
                continue;
            }
            let sql = sql.unwrap_or_else(|| panic!("{context}: a request to key"));
            let expected = recorded
                .prop("query_cache_key")
                .cloned()
                .unwrap_or_else(|| panic!("{context}: a recorded query_cache_key"));
            let mut state = support::replay::state_from(&recorded.props);
            state.query_cache_key = Some(s(""));
            let key = world
                .runner
                .generate_cache_key_with(&world.runner.native(owner()), &mut state, &args, &sql)
                .unwrap_or_else(|e| panic!("{context}: {e}"));
            if PhpValue::Str(key.clone()) != expected {
                failed.push(format!(
                    "{context}: the key of {args:?} and {:?}",
                    String::from_utf8_lossy(&sql)
                ));
            }
            assert_eq!(state.query_cache_key, Some(PhpValue::Str(key)), "{context}");
            checked += 1;
        }
    }
    assert!(
        failed.is_empty(),
        "{} of {checked} keys differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
    // Pinned, so a scenario that drops out of the replay (or out of the recording) fails here.
    assert_eq!(
        (checked, no_key, answered),
        (803, NO_KEY_STEPS, 1),
        "the recorded keys checked, the steps without one, and the answering overrides"
    );
}

#[test]
fn ksort_matches_php_cli() {
    let cases = fixture("ksort");
    assert!(cases.len() >= 500);
    for (i, case) in cases.iter().enumerate() {
        let input = arg(&case["input"]);
        let expected: Vec<PhpKey> = case["sorted"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| match k {
                serde_json::Value::Number(n) => PhpKey::Int(n.as_i64().unwrap()),
                serde_json::Value::String(t) => PhpKey::Str(t.as_bytes().to_vec()),
                other => panic!("a key {other}"),
            })
            .collect();
        let PhpValue::Array(sorted) =
            call(&SiteStrings, "ksort", std::slice::from_ref(&input)).unwrap()
        else {
            panic!("ksort answers an array");
        };
        let keys: Vec<PhpKey> = sorted.iter().map(|(k, _)| k.clone()).collect();
        assert_eq!(keys, expected, "case {i}: ksort of {input:?}");
        // Each value stays with its key.
        let PhpValue::Array(given) = &input else {
            unreachable!()
        };
        for (k, v) in &sorted {
            assert_eq!(
                given.iter().find(|(g, _)| g == k).map(|(_, gv)| gv),
                Some(v),
                "case {i}"
            );
        }
    }
}

#[test]
fn array_builtins_match_php_cli() {
    let cases = fixture("arrays");
    let mut per_function = std::collections::BTreeMap::<String, usize>::new();
    for (i, case) in cases.iter().enumerate() {
        let function = case["fn"].as_str().unwrap();
        let args: Vec<PhpValue> = case["args"].as_array().unwrap().iter().map(arg).collect();
        let answer = &case["answer"];
        let got = call(&SiteStrings, function, &args);
        let context = format!("case {i}: {function}{args:?}");
        match (answer.get("result"), got) {
            (Some(result), Ok(value)) => assert_eq!(value, arg(result), "{context}"),
            (None, Err(error)) => {
                let message = answer["message"].as_str().unwrap();
                match (answer["error"].as_str().unwrap(), &error) {
                    ("TypeError", QueryError::Type(m)) => assert_eq!(m, message, "{context}"),
                    (
                        class,
                        QueryError::Thrown {
                            class: c,
                            message: m,
                        },
                    ) => {
                        assert_eq!((c.as_str(), m.as_str()), (class, message), "{context}")
                    }
                    (class, other) => panic!("{context}: PHP threw {class}, the port {other:?}"),
                }
            }
            (Some(result), Err(error)) => {
                panic!("{context}: PHP answered {result}, the port {error}")
            }
            (None, Ok(value)) => {
                panic!("{context}: PHP threw {answer}, the port answered {value:?}")
            }
        }
        *per_function.entry(function.to_owned()).or_default() += 1;
    }
    for function in [
        "array_diff",
        "array_intersect",
        "array_splice",
        "in_array_strict",
        "array_search_strict",
        "wp_parse_id_list",
        "sorted_unique_absints",
        "absint_map",
        "wp_slash",
        "ceil_div",
    ] {
        assert!(
            per_function.get(function).copied().unwrap_or(0) >= 500,
            "{function}: {per_function:?}"
        );
    }
}

/// The names of a `get_post_types()`/`get_post_stati()` answer, in order, checking each is keyed by its name.
fn names(answer: PhpValue) -> Vec<String> {
    let PhpValue::Array(items) = answer else {
        panic!("an array of names");
    };
    items
        .into_iter()
        .map(|(k, v)| {
            assert_eq!(
                k,
                PhpKey::Str(match &v {
                    PhpValue::Str(name) => name.clone(),
                    other => panic!("a name {other:?}"),
                })
            );
            support::run::text_of(&v).unwrap().to_owned()
        })
        .collect()
}

#[test]
fn filter_object_list_matches() {
    let world = RunWorld::new();
    let runner = &world.runner;
    let flag = |name: &str, value: bool| assoc(vec![(name, PhpValue::Bool(value))]);
    assert_eq!(
        names(get_post_types(runner, &flag("exclude_from_search", false)).unwrap()),
        ["post", "page", "attachment", "book"]
    );
    // The five argument sets get_posts() passes get_post_stati() (L2682, L2688, L2753, L2762, L2776).
    assert_eq!(
        names(get_post_stati(runner, &flag("exclude_from_search", true)).unwrap()),
        ["trash", "auto-draft"]
    );
    assert_eq!(
        names(get_post_stati(runner, &PhpValue::Array(Vec::new())).unwrap()),
        [
            "publish",
            "future",
            "draft",
            "pending",
            "private",
            "trash",
            "auto-draft",
            "inherit",
            "request-pending",
            "request-confirmed",
            "request-failed",
            "request-completed",
            "compat_protected",
            "compat_private",
        ]
    );
    assert_eq!(
        names(get_post_stati(runner, &flag("public", true)).unwrap()),
        ["publish"]
    );
    assert_eq!(
        names(
            get_post_stati(
                runner,
                &assoc(vec![
                    ("protected", PhpValue::Bool(true)),
                    ("show_in_admin_all_list", PhpValue::Bool(true)),
                ])
            )
            .unwrap()
        ),
        ["future", "draft", "pending", "compat_protected"]
    );
    assert_eq!(
        names(get_post_stati(runner, &flag("private", true)).unwrap()),
        ["private", "compat_private"]
    );

    // A flag of 0 or '' matches `false` loosely; null is not `isset()`, so it matches nothing; nor does a missing
    // property or a truthy one.
    let typed = |name: &str, flag: Option<PhpValue>| {
        let mut properties = vec![(php_key("name"), s(name))];
        if let Some(flag) = flag {
            properties.push((php_key("exclude_from_search"), flag));
        }
        PostType::new(PostTypeName::new(name), properties)
    };
    *world.registry.post_types.borrow_mut() = vec![
        typed("zero", Some(PhpValue::Int(0))),
        typed("blank", Some(s(""))),
        typed("nulled", Some(PhpValue::Null)),
        typed("absent", None),
        typed("one", Some(PhpValue::Int(1))),
        typed("text", Some(s("0"))),
        typed("off", Some(PhpValue::Bool(false))),
    ];
    assert_eq!(
        names(get_post_types(runner, &flag("exclude_from_search", false)).unwrap()),
        ["zero", "blank", "text", "off"]
    );
    *world.registry.statuses.borrow_mut() = vec![PostStatusObject::new(
        PostStatusName::new("odd"),
        vec![(php_key("name"), s("odd")), (php_key("public"), s("1"))],
    )];
    assert_eq!(
        names(get_post_stati(runner, &flag("public", true)).unwrap()),
        ["odd"]
    );
}

#[test]
fn salted_cache_round_trip() {
    let world = RunWorld::new();
    let hooks = &world.parse.hooks;
    let fired: Rc<RefCell<Vec<Vec<PhpValue>>>> = Rc::default();
    let log = fired.clone();
    hooks
        .add_filter(
            &HookName::from("wp_cache_set_last_changed"),
            Callback::rust("record_last_changed", move |args: &[HookValue]| {
                log.borrow_mut().push(
                    args.iter()
                        .map(|a| from_hook_value(a).expect("a PHP value"))
                        .collect(),
                );
                Ok::<HookValue, HookError>(HookValue::Null)
            }),
            &HookValue::Int(10),
            3,
        )
        .unwrap();
    let cache = RecordingCache::default();
    let clock = FrozenClock::default();
    let query_cache = QueryCache::new(&cache, &**hooks, &clock);

    // get_last_changed() on an empty cache stores microtime() and fires the action with ( group, time, false ).
    let time = query_cache.get_last_changed("posts").unwrap();
    assert_eq!(time, s("0.00000000 1767312000"));
    assert_eq!(cache.held("posts", "last_changed"), Some(time.clone()));
    assert_eq!(
        *fired.borrow(),
        vec![vec![s("posts"), time.clone(), PhpValue::Bool(false)]]
    );
    assert_eq!(
        cache.take_calls(),
        vec![
            CacheCall::Get {
                group: "posts".into(),
                key: "last_changed".into()
            },
            CacheCall::Get {
                group: "posts".into(),
                key: "last_changed".into()
            },
            CacheCall::Set {
                group: "posts".into(),
                key: "last_changed".into(),
                value: time.clone()
            },
        ]
    );
    // Once set, it is read back, and nothing fires.
    assert_eq!(query_cache.get_last_changed("posts").unwrap(), time);
    assert_eq!(fired.borrow().len(), 1);
    cache.take_calls();

    let data = assoc(vec![
        ("posts", list(vec![PhpValue::Int(3)])),
        ("found_posts", PhpValue::Int(1)),
    ]);
    query_cache
        .set_salted(b"wp_query:abc", data.clone(), "post-queries", &s("a"))
        .unwrap();
    assert_eq!(
        cache.held("post-queries", "wp_query:abc"),
        Some(assoc(vec![("data", data.clone()), ("salt", s("a"))]))
    );
    // A different salt misses; the same salt hits.
    assert_eq!(
        query_cache
            .get_salted(b"wp_query:abc", "post-queries", &s("b"))
            .unwrap(),
        None
    );
    assert_eq!(
        query_cache
            .get_salted(b"wp_query:abc", "post-queries", &s("a"))
            .unwrap(),
        Some(data.clone())
    );
    // An array salt is imploded with `:`.
    let salts = list(vec![s("0.1 2"), s("0.3 4")]);
    query_cache
        .set_salted(b"k2", data.clone(), "post-queries", &salts)
        .unwrap();
    assert_eq!(
        query_cache
            .get_salted(b"k2", "post-queries", &s("0.1 2:0.3 4"))
            .unwrap(),
        Some(data.clone())
    );
    assert_eq!(
        query_cache
            .get_salted(b"k2", "post-queries", &salts)
            .unwrap(),
        Some(data)
    );
    // An entry lacking `data` (or holding it as null), or one that is no array, misses.
    use speedyspec_php_serialize::to_hook_value;
    use speedyspec_wp_object_cache_contracts::ObjectCache;
    for entry in [
        assoc(vec![("salt", s("a"))]),
        assoc(vec![("data", PhpValue::Null), ("salt", s("a"))]),
        s("a"),
    ] {
        cache
            .set(
                &HookValue::Str("k3".into()),
                to_hook_value(&entry),
                &HookValue::Str("post-queries".into()),
                0,
            )
            .unwrap();
        assert_eq!(
            query_cache
                .get_salted(b"k3", "post-queries", &s("a"))
                .unwrap(),
            None,
            "{entry:?}"
        );
    }
    // get_multiple() answers `false` for a miss; add_multiple() adds.
    query_cache
        .add_multiple(
            vec![(PhpKey::Str(b"post_parent:5".to_vec()), PhpValue::Int(0))],
            "posts",
        )
        .unwrap();
    assert_eq!(
        query_cache
            .get_multiple(&[s("post_parent:5"), s("post_parent:6")], "posts")
            .unwrap(),
        vec![
            (PhpKey::Str(b"post_parent:5".to_vec()), PhpValue::Int(0)),
            (
                PhpKey::Str(b"post_parent:6".to_vec()),
                PhpValue::Bool(false)
            ),
        ]
    );
}

#[test]
fn sanitize_title_for_query_neutral_fails_closed() {
    let neutral = |text: &[u8]| sanitize_title_for_query_neutral(&PhpValue::Str(text.to_vec()));
    let a200 = vec![b'a'; 200];
    let a201 = vec![b'a'; 201];
    for kept in [
        &b"about"[..],
        b"a%2fb",
        &a200,
        b"post-1",
        b"a_b-c9",
        b"%e4%b8%ad",
    ] {
        assert_eq!(
            neutral(kept),
            PhpValue::Str(kept.to_vec()),
            "{:?}",
            String::from_utf8_lossy(kept)
        );
    }
    let blank = PhpValue::Str(Vec::new());
    for rewritten in [
        &a201[..],
        b"Hello World",
        b"x' OR 1=1 --",
        b"a--b",
        b"-a",
        b"a-",
        "ä".as_bytes(),
        b"",
        b"%2",
        b"%2G",
        b"A",
        b"a\\b",
    ] {
        assert_eq!(
            neutral(rewritten),
            blank,
            "{:?}",
            String::from_utf8_lossy(rewritten)
        );
    }
    for other in [
        PhpValue::Null,
        PhpValue::Int(5),
        PhpValue::Bool(true),
        list(vec![s("about")]),
    ] {
        assert_eq!(sanitize_title_for_query_neutral(&other), blank, "{other:?}");
    }
    // Nothing it answers holds a quote, a backslash or a space.
    for case in fixture("arrays") {
        for value in case["args"].as_array().unwrap().iter().map(arg) {
            if let PhpValue::Str(answer) = sanitize_title_for_query_neutral(&value) {
                assert!(
                    !answer
                        .iter()
                        .any(|b| matches!(b, b'\'' | b'\\' | b' ' | b'"')),
                    "{value:?}"
                );
            }
        }
    }
    // PlainFormatting answers it.
    use speedyspec_wp_query_contracts::Formatting;
    assert_eq!(
        speedyspec_wp_query::PlainFormatting
            .sanitize_title_for_query(&s("x' OR 1=1"))
            .unwrap(),
        blank
    );
}

#[test]
fn aliased_vars_refresh_after_hook() {
    let world = RunWorld::new();
    let object = Rc::new(TestObject::default());
    let seen = object.clone();
    // A post_search_columns callback that changes $q->query_vars: its search columns and its terms.
    world
        .parse
        .hooks
        .add_filter(
            &HookName::from("post_search_columns"),
            Callback::rust("change_query_vars", move |args: &[HookValue]| {
                let mut held = seen.state.borrow_mut();
                let state = held
                    .as_mut()
                    .expect("the state was written before the hook");
                let Some(PhpValue::Array(vars)) = state.query_vars.as_mut() else {
                    panic!("the query vars");
                };
                for (name, value) in [
                    ("search_columns", list(vec![s("post_excerpt")])),
                    ("search_terms", list(vec![s("baz")])),
                ] {
                    match vars.iter_mut().find(|(k, _)| *k == php_key(name)) {
                        Some(slot) => slot.1 = value,
                        None => vars.push((php_key(name), value)),
                    }
                }
                Ok::<HookValue, HookError>(args[0].clone())
            }),
            &HookValue::Int(10),
            3,
        )
        .unwrap();
    let this = world.runner.native(owner()).exposed(&*object);
    let vars = || {
        assoc(vec![
            ("s", s("foo bar")),
            ("search_columns", list(vec![s("post_title")])),
        ])
    };

    // The property itself (get_posts()'s `$query_vars = &$this->query_vars`): the rest of the body reads the
    // callback's terms, and the property keeps its columns.
    let mut state = QueryState {
        query_vars: Some(vars()),
        ..QueryState::default()
    };
    let sql = world
        .runner
        .parser()
        .parse_search_with(&this, &mut state, VarsRef::Property)
        .unwrap();
    let sql = String::from_utf8(sql).unwrap();
    assert!(sql.contains("baz") && !sql.contains("foo"), "{sql}");
    let held = state.query_vars.clone().unwrap();
    assert_eq!(
        field(&held, "search_columns"),
        Some(&list(vec![s("post_excerpt")]))
    );
    assert_eq!(field(&held, "search_terms"), Some(&list(vec![s("baz")])));
    assert_eq!(field(&held, "s"), Some(&s("foo bar")));

    // An unset property: RC2's reference creates it, and the body's writes make it an array.
    let mut state = QueryState {
        query_vars: None,
        ..QueryState::default()
    };
    world
        .runner
        .parser()
        .parse_search_with(&this, &mut state, VarsRef::Property)
        .unwrap();
    assert!(
        matches!(state.query_vars, Some(PhpValue::Array(_))),
        "{:?}",
        state.query_vars
    );

    // The same through QueryThis::parse_search, as get_posts() calls it.
    use speedyspec_wp_query::QueryThis;
    let mut state = QueryState {
        query_vars: Some(vars()),
        ..QueryState::default()
    };
    let through_this = this.parse_search(&mut state, VarsRef::Property).unwrap();
    assert_eq!(String::from_utf8(through_this).unwrap(), sql);

    // A caller's own array is not the property: the callback's change to $q->query_vars leaves it alone.
    let mut given = vars();
    let mut state = QueryState {
        query_vars: Some(assoc(vec![("s", s("other"))])),
        ..QueryState::default()
    };
    let sql = world
        .runner
        .parser()
        .parse_search_with(&this, &mut state, VarsRef::Given(&mut given))
        .unwrap();
    let sql = String::from_utf8(sql).unwrap();
    assert!(
        sql.contains("foo") && sql.contains("bar") && !sql.contains("baz"),
        "{sql}"
    );
    assert_eq!(
        field(&given, "search_columns"),
        Some(&list(vec![s("post_title")]))
    );
}

/// A fresh query given `args` the way compat_query_run()'s `get_posts` method gives them: `init()`, then
/// `$q->query = wp_parse_args( $args ); $q->query_vars = $q->query;` for an array.
fn given(world: &RunWorld, args: PhpValue) -> QueryState {
    let mut state = QueryState::default();
    speedyspec_wp_query_contracts::QueryParser::init(world.runner.parser(), &mut state);
    state.query = Some(args.clone());
    state.query_vars = Some(args);
    state
}

#[test]
fn post_name_in_uses_formatting() {
    let world = RunWorld::new();
    // After setup.php's sanitize_title_with_dashes (priority 10): each raw title sanitize_title() is given.
    let raw: Rc<RefCell<Vec<PhpValue>>> = Rc::default();
    let noted = raw.clone();
    world
        .parse
        .hooks
        .add_filter(
            &HookName::from("sanitize_title"),
            Callback::rust("note_raw_title", move |args: &[HookValue]| {
                noted.borrow_mut().push(from_hook_value(&args[1]).unwrap());
                Ok::<HookValue, HookError>(args[0].clone())
            }),
            &HookValue::Int(20),
            3,
        )
        .unwrap();
    let names = PhpValue::Array(vec![
        (PhpKey::Int(0), s("Foo Bar")),
        (php_key("second"), s("b")),
        (PhpKey::Int(7), s("Foo Bar")),
        (PhpKey::Int(8), s("a")),
    ]);
    let mut state = given(&world, assoc(vec![("post_name__in", names)]));
    let build = get_posts_to_where(&world.runner, &world.runner.native(owner()), &mut state)
        .unwrap_or_else(|e| panic!("{e}"));
    // sanitize_title_for_query() once per element, in order.
    assert_eq!(
        *raw.borrow(),
        vec![s("Foo Bar"), s("b"), s("Foo Bar"), s("a")]
    );
    // array_map() keeps the keys; the var keeps the order for `orderby=post_name__in`.
    let vars = state.query_vars.clone().unwrap();
    assert_eq!(
        field(&vars, "post_name__in"),
        Some(&PhpValue::Array(vec![
            (PhpKey::Int(0), s("foo-bar")),
            (php_key("second"), s("b")),
            (PhpKey::Int(7), s("foo-bar")),
            (PhpKey::Int(8), s("a")),
        ]))
    );
    // array_unique() then sort() for the WHERE.
    let where_ = String::from_utf8(build.where_.clone()).unwrap();
    assert!(
        where_.starts_with(" AND wp_posts.post_name IN ('a','b','foo-bar')"),
        "{where_}"
    );
}

#[test]
fn refill_after_pre_get_posts() {
    let world = RunWorld::new();
    world
        .parse
        .options
        .force("posts_per_page", HookValue::Str("5".into()));
    // What the object held when pre_get_posts ran: its hash, for the comparison after.
    let hashes: Rc<RefCell<Vec<Option<PhpValue>>>> = Rc::default();
    let unset_vars = Rc::new(std::cell::Cell::new(true));
    let (object, noted, unsetting) = (
        world.parse.object.clone(),
        hashes.clone(),
        unset_vars.clone(),
    );
    world
        .parse
        .hooks
        .add_filter(
            &HookName::from("pre_get_posts"),
            Callback::rust("unset_vars", move |_args: &[HookValue]| {
                let mut held = object.state.borrow_mut();
                let state = held
                    .as_mut()
                    .expect("the state was written before the hook");
                noted.borrow_mut().push(state.query_vars_hash.clone());
                if unsetting.get() {
                    let Some(PhpValue::Array(vars)) = state.query_vars.as_mut() else {
                        panic!("the query vars");
                    };
                    vars.retain(|(k, _)| *k != php_key("posts_per_page") && *k != php_key("title"));
                }
                Ok::<HookValue, HookError>(HookValue::Null)
            }),
            &HookValue::Int(10),
            1,
        )
        .unwrap();
    let this = world.runner.native(owner()).exposed(&*world.parse.object);

    // A callback that changes nothing: the hash holds, and `query_vars_changed` stays as parse_query() left it.
    unset_vars.set(false);
    let mut state = given(&world, assoc(vec![("posts_per_page", PhpValue::Int(2))]));
    get_posts_to_where(&world.runner, &this, &mut state).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(state.query_vars_changed, Some(PhpValue::Bool(false)));
    assert_eq!(state.query_vars_hash, hashes.borrow()[0]);
    let vars = state.query_vars.clone().unwrap();
    assert_eq!(field(&vars, "posts_per_page"), Some(&PhpValue::Int(2)));

    // A callback unsetting `posts_per_page` and `title`: fill_query_vars() refills `title` (appended, as `??=` adds
    // a missing key), the option refills `posts_per_page`, and the moved hash sets `query_vars_changed`.
    unset_vars.set(true);
    let mut state = given(&world, assoc(vec![("posts_per_page", PhpValue::Int(2))]));
    get_posts_to_where(&world.runner, &this, &mut state).unwrap_or_else(|e| panic!("{e}"));
    let vars = state.query_vars.clone().unwrap();
    assert_eq!(field(&vars, "posts_per_page"), Some(&PhpValue::Int(5)));
    assert_eq!(field(&vars, "title"), Some(&s("")));
    let PhpValue::Array(items) = &vars else {
        panic!("the query vars");
    };
    let at = |name: &str| items.iter().position(|(k, _)| *k == php_key(name)).unwrap();
    assert!(
        at("title") > at("embed"),
        "title is refilled after the other filled keys"
    );
    assert_eq!(state.query_vars_changed, Some(PhpValue::Bool(true)));
    let before = hashes.borrow()[1].clone();
    assert!(before.is_some() && state.query_vars_hash != before);
}

/// `mine` matches `recorded` where `marker`, if `mine` holds it, stands for the tax query's SQL (which the taxonomy
/// port owns): the bytes before and after it match the recording's ends, and the recording's span between them is
/// `WP_Tax_Query`'s: its `where` never empty, starting ` AND ( ` (or ` AND 0 = 1` for a query with no matching term);
/// its `join` empty (a `NOT IN`, `AND` or `EXISTS` clause is a subquery in the `where`) or starting as a join.
fn matches_around(marker: &str, mine: &[u8], recorded: &[u8]) -> bool {
    let token = marker.as_bytes();
    match mine.windows(token.len()).position(|w| w == token) {
        None => mine == recorded,
        Some(at) => {
            let (before, after) = (&mine[..at], &mine[at + token.len()..]);
            if recorded.len() < before.len() + after.len()
                || !recorded.starts_with(before)
                || !recorded.ends_with(after)
            {
                return false;
            }
            let span = &recorded[before.len()..recorded.len() - after.len()];
            if marker == TAX_WHERE_MARKER {
                [b" AND ( \n".as_slice(), b" AND 0 = 1"]
                    .iter()
                    .any(|s| span.starts_with(s))
            } else {
                // A `NOT IN`, `AND` or `EXISTS` clause is a subquery in the `where`, with no join.
                span.is_empty()
                    || [
                        b"\n\t\t\tLEFT JOIN ".as_slice(),
                        b" LEFT JOIN ",
                        b" INNER JOIN ",
                        b"\n\t\t\tINNER JOIN ",
                    ]
                    .iter()
                    .any(|s| span.starts_with(s))
            }
        }
    }
}

/// The tax query's `where` marker (`support::run_site::TAX_WHERE`).
const TAX_WHERE_MARKER: &str = support::run_site::TAX_WHERE;

/// The tax query's `join` marker (`support::run_site::TAX_JOIN`).
const TAX_JOIN_MARKER: &str = support::run_site::TAX_JOIN;

/// A value, compactly, for a failure message.
fn show(value: &PhpValue) -> String {
    match value {
        PhpValue::Str(bytes) => format!("{:?}", String::from_utf8_lossy(bytes)),
        PhpValue::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(|(k, v)| format!("{}=>{}", support::run::key_name(k), show(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => format!("{other:?}"),
    }
}

/// A tally of why steps were or were not compared.
type Tally = std::collections::BTreeMap<&'static str, usize>;

/// The snapshot comparison of one replayed step (`where_matches_recording`, `post_status_where_matrix`): the
/// differences, `None` where neither side reached `posts_where`.
fn where_differences(baselines: &support::parse::Baselines, ran: &Ran) -> Option<Vec<String>> {
    use support::parse::plain;
    use support::run::text_of;
    let recorded = &ran.recorded;
    let theirs_where = recorded.at("snapshots.where");
    let mine_where = ran.snapshot("where").map(plain);
    let mut differ = Vec::new();
    match (&theirs_where, &mine_where) {
        (None, None) => return None,
        (Some(PhpValue::Str(theirs)), Some(PhpValue::Str(mine))) => {
            if !matches_around(TAX_WHERE_MARKER, mine, theirs) {
                differ.push(format!(
                    "where\n    mine     {:?}\n    recorded {:?}",
                    String::from_utf8_lossy(mine),
                    String::from_utf8_lossy(theirs)
                ));
            }
        }
        (theirs, mine) => differ.push(format!(
            "where\n    mine     {mine:?}\n    recorded {theirs:?}"
        )),
    }
    let theirs_join = recorded.at("snapshots.join");
    let mine_join = ran.snapshot("join").map(plain);
    match (&theirs_join, &mine_join) {
        (Some(PhpValue::Str(theirs)), Some(PhpValue::Str(mine))) => {
            if !matches_around(TAX_JOIN_MARKER, mine, theirs) {
                differ.push(format!(
                    "join\n    mine     {:?}\n    recorded {:?}",
                    String::from_utf8_lossy(mine),
                    String::from_utf8_lossy(theirs)
                ));
            }
        }
        (theirs, mine) if theirs != mine => differ.push(format!(
            "join\n    mine     {mine:?}\n    recorded {theirs:?}"
        )),
        _ => {}
    }
    for name in ["search", "groupby", "orderby"] {
        let theirs = recorded.at(&format!("snapshots.{name}"));
        let mine = ran.snapshot(name).map(plain);
        if theirs != mine {
            differ.push(format!(
                "{name}\n    mine     {mine:?}\n    recorded {theirs:?}"
            ));
        }
    }
    let raw = field(
        field(&recorded.report, "snapshots").unwrap(),
        "query_vars_at_where",
    )
    .cloned()
    .unwrap();
    let theirs = match text_of(&raw) {
        Some(_) => recorded.resolve(&raw),
        None => baselines.query_vars(&support::run::expanded(&raw)),
    };
    let mine = plain(
        ran.snapshot("query_vars_at_where")
            .unwrap_or(&PhpValue::Null),
    );
    if theirs != mine {
        let only = |x: &PhpValue, y: &PhpValue| -> Vec<String> {
            match (x, y) {
                (PhpValue::Array(a), PhpValue::Array(b)) => a
                    .iter()
                    .filter(|e| !b.contains(e))
                    .map(|(k, v)| format!("{}={}", support::run::key_name(k), show(v)))
                    .collect(),
                _ => vec![show(x)],
            }
        };
        differ.push(format!(
            "query_vars at posts_where\n    mine only     {:?}\n    recorded only {:?}",
            only(&mine, &theirs),
            only(&theirs, &mine)
        ));
    }
    Some(differ)
}

/// Every compat/query-run step's `get_posts()` through `posts_request`, against what setup.php's always-hooked
/// snapshot recorder kept at `PHP_INT_MAX` (after every callback): `$search` at `posts_search`, `$where` and `$join`
/// at `posts_where` and `posts_join` (the tax query's own SQL a checked wildcard), `$groupby` and `$orderby` at
/// `posts_groupby` and `posts_orderby` (after the comment feed and the post-paging `posts_where_paged` and
/// `posts_join_paged`), and `query_vars` at `posts_where`, every key, value and position; each captured by the same
/// recorder in Rust, so a step that never fires one (`suppress_filters`, a throw) matches by its absence. Where no
/// filter or override runs, the flags and `query_vars_changed`/`query_vars_hash` are compared with the step's final
/// state. Every statement of `get_posts()`'s own ran, and no other.
#[test]
fn where_matches_recording() {
    let mut tally = Tally::new();
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|baselines, _scenario, _world, replay| {
        let ran = match replay {
            Replay::Skipped(reason) => {
                *tally.entry(reason).or_default() += 1;
                return;
            }
            Replay::Ran(ran) => ran,
        };
        let Some(mut differ) = where_differences(baselines, &ran) else {
            *tally.entry("never reached posts_where").or_default() += 1;
            return;
        };
        if let Some(e) = statements_differ(&ran) {
            differ.push(e);
        }
        let opts = &ran.opts;
        let quiet = ["filters", "override", "then"]
            .iter()
            .all(|k| opts.get(*k).is_none());
        if quiet {
            let recorded = &ran.recorded;
            for (name, value) in &support::parse::reported(&ran.state) {
                let compared = name.starts_with("is_")
                    || matches!(name.as_str(), "query_vars_changed" | "query_vars_hash");
                if compared && recorded.prop(name) != Some(value) {
                    differ.push(format!(
                        "{name}\n    mine     {}\n    recorded {:?}",
                        show(value),
                        recorded.prop(name).map(show)
                    ));
                }
            }
            *tally.entry("state compared").or_default() += 1;
        }
        if differ.is_empty() {
            *tally.entry("replayed").or_default() += 1;
        } else {
            failed.push(format!(
                "{} ({}):\n  {}",
                ran.context,
                show(&ran.args),
                differ.join("\n  ")
            ));
        }
    });
    assert!(
        failed.is_empty(),
        "{} steps differ ({tally:?}):\n{}",
        failed.len(),
        failed.join("\n")
    );
    // Pinned, so a step that drops out of the replay (or out of the recording) fails here.
    let expected: Tally = [
        ("replayed", 819),
        ("state compared", 689),
        ("override answering an early method", 7),
        ("never reached posts_where", 6),
        ("post_mime_type", 4),
        ("filter without a Rust twin", 1),
    ]
    .into_iter()
    .collect();
    assert_eq!(
        tally, expected,
        "the steps replayed, and why the others are not"
    );
}

/// The status scenarios' `posts_where` snapshots, byte for byte: `post_status` from a string or an array, `any`
/// with `exclude_from_search`, `perm` `readable` and `editable` per user, the `p2` join, the per-type public,
/// `show_in_admin_all_list` and private clauses with their `" \nOR "` bytes (L2778), and the singular statuses.
#[test]
fn post_status_where_matrix() {
    let mut replayed = 0;
    let mut with_or = 0;
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|baselines, scenario, _world, replay| {
        if !scenario.name.starts_with("postStatus-") {
            return;
        }
        let Replay::Ran(ran) = replay else {
            failed.push(format!("{}: not replayed", scenario.name));
            return;
        };
        match where_differences(baselines, &ran) {
            None => failed.push(format!("{}: never reached posts_where", ran.context)),
            Some(differ) if differ.is_empty() => {
                replayed += 1;
                if let Some(PhpValue::Str(where_)) = ran.snapshot("where")
                    && where_.windows(5).any(|w| w == b" \nOR ")
                {
                    with_or += 1;
                }
            }
            Some(differ) => failed.push(format!("{}:\n  {}", ran.context, differ.join("\n  "))),
        }
    });
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert_eq!(
        (replayed, with_or),
        (171, 8),
        "the status steps, and those with ` \\nOR `"
    );
}

/// Every step's `$this->request` when `posts_pre_query` fires (after `posts_request`), byte for byte against the
/// recorder's `snapshots.request_at_pre_query` (kept at `PHP_INT_MIN` on `posts_pre_query` by the same recorder in
/// Rust; the final `request` differs after a split), the tax query's SQL a checked wildcard; and every statement of
/// `get_posts()`'s own ran, and no other.
#[test]
fn request_bytes_match_recording() {
    let mut tally = Tally::new();
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|_baselines, _scenario, _world, replay| {
        let ran = match replay {
            Replay::Skipped(reason) => {
                *tally.entry(reason).or_default() += 1;
                return;
            }
            Replay::Ran(ran) => ran,
        };
        let theirs = ran.recorded.at("snapshots.request_at_pre_query");
        let mine = ran.snapshot("request_at_pre_query").cloned();
        match (&theirs, &mine) {
            (None, None) => {
                *tally.entry("threw before posts_pre_query").or_default() += 1;
            }
            (None, Some(_)) => failed.push(format!(
                "{}: the recording never reached posts_pre_query, the port did",
                ran.context
            )),
            (Some(_), None) => failed.push(format!(
                "{}: the port never reached posts_pre_query: {:?}",
                ran.context, ran.outcome
            )),
            (Some(theirs), Some(mine)) => {
                let same = match (&mine, theirs) {
                    (PhpValue::Str(m), PhpValue::Str(t)) => matches_with_markers(m, t),
                    (m, t) => support::parse::plain(m) == *t,
                };
                if !same {
                    failed.push(format!(
                        "{} ({}):\n    mine     {}\n    recorded {}",
                        ran.context,
                        show(&ran.args),
                        show(mine),
                        show(theirs)
                    ));
                } else if let Some(e) = statements_differ(&ran) {
                    failed.push(format!("{}: {e}", ran.context));
                } else {
                    *tally.entry("replayed").or_default() += 1;
                }
            }
        }
    });
    assert!(
        failed.is_empty(),
        "{} steps differ ({tally:?}):\n{}",
        failed.len(),
        failed.join("\n")
    );
    let expected: Tally = [
        ("replayed", 825),
        ("override answering an early method", 7),
        ("post_mime_type", 4),
        ("filter without a Rust twin", 1),
    ]
    .into_iter()
    .collect();
    assert_eq!(
        tally, expected,
        "the requests replayed, and why the others are not"
    );
}

/// The `is_*` flags `compat_query_flags()` reports, in WP_Query's order.
const FLAGS: [&str; 31] = [
    "is_single",
    "is_preview",
    "is_page",
    "is_archive",
    "is_date",
    "is_year",
    "is_month",
    "is_day",
    "is_time",
    "is_author",
    "is_category",
    "is_tag",
    "is_tax",
    "is_search",
    "is_feed",
    "is_comment_feed",
    "is_trackback",
    "is_home",
    "is_privacy_policy",
    "is_404",
    "is_embed",
    "is_paged",
    "is_admin",
    "is_attachment",
    "is_singular",
    "is_robots",
    "is_favicon",
    "is_sitemap",
    "is_random",
    "is_posts_page",
    "is_post_type_archive",
];

/// The fields of `compat_run_this()`, in its order.
const THIS_FIELDS: [&str; 6] = [
    "flags",
    "query_vars",
    "request",
    "posts",
    "found_posts",
    "max_num_pages",
];

/// What a hook given the query saw of it, field by field (`compat_run_this()` rebuilt in full).
type ThisView = Vec<(&'static str, PhpValue)>;

/// `{"unset": true}`, setup.php's mark of an unset property.
fn unset_mark() -> PhpValue {
    assoc(vec![("unset", PhpValue::Bool(true))])
}

/// `compat_plain()`: a `WP_Post` as `"WP_Post:<ID>"` and a `WP_Comment` as `"WP_Comment:<comment_ID>"`, anywhere in
/// the value; every other value as `support::parse::plain()` reports it.
fn run_plain(value: &PhpValue) -> PhpValue {
    match value {
        PhpValue::Array(items) => PhpValue::Array(
            items
                .iter()
                .map(|(k, v)| (k.clone(), run_plain(v)))
                .collect(),
        ),
        PhpValue::Object { class, properties } if class == "WP_Post" || class == "WP_Comment" => {
            let id = if class == "WP_Post" {
                "ID"
            } else {
                "comment_ID"
            };
            let id = properties
                .iter()
                .find(|(k, _)| *k == php_key(id))
                .map(|(_, v)| speedyspec_php_serialize::semantics::to_php_string(v))
                .unwrap_or_default();
            s(&format!("{class}:{}", String::from_utf8_lossy(&id)))
        }
        PhpValue::Object { class, properties } if class != "WP_Tax_Query" => PhpValue::Array(vec![
            (php_key("class"), s(class)),
            (
                php_key("props"),
                PhpValue::Array(
                    properties
                        .iter()
                        .map(|(k, v)| (k.clone(), run_plain(v)))
                        .collect(),
                ),
            ),
        ]),
        other => support::parse::plain(other),
    }
}

/// `compat_run_posts()` of the posts (or comments) a query holds, and `compat_run_argument()` of any other value: a
/// non-empty list of `WP_Post`s as `"WP_Post:<ids>"` (of `WP_Comment`s as `"WP_Comment:<ids>"`), else
/// [`run_plain`].
fn run_posts(value: &PhpValue) -> PhpValue {
    if let PhpValue::Array(items) = value
        && !items.is_empty()
        && items
            .iter()
            .enumerate()
            .all(|(i, (k, _))| *k == PhpKey::Int(i as i64))
    {
        for (class_name, id_name) in [("WP_Post", "ID"), ("WP_Comment", "comment_ID")] {
            let ids: Option<Vec<String>> = items
                .iter()
                .map(|(_, v)| match v {
                    PhpValue::Object { class, properties } if class == class_name => properties
                        .iter()
                        .find(|(k, _)| *k == php_key(id_name))
                        .map(|(_, id)| {
                            String::from_utf8_lossy(
                                &speedyspec_php_serialize::semantics::to_php_string(id),
                            )
                            .into_owned()
                        }),
                    _ => None,
                })
                .collect();
            if let Some(ids) = ids {
                return s(&format!("{class_name}:{}", ids.join(",")));
            }
        }
    }
    run_plain(value)
}

/// What our query held, as `compat_run_this()` reports it in full.
fn this_view(state: &QueryState) -> ThisView {
    let reported = support::parse::reported(state);
    let prop = |name: &str| {
        reported
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    };
    let flags = PhpValue::Array(
        FLAGS
            .iter()
            .map(|f| (php_key(f), prop(f).unwrap_or(PhpValue::Null)))
            .collect(),
    );
    vec![
        ("flags", flags),
        ("query_vars", prop("query_vars").unwrap_or(PhpValue::Null)),
        ("request", prop("request").unwrap_or_else(unset_mark)),
        (
            "posts",
            state.posts.as_ref().map_or_else(unset_mark, run_posts),
        ),
        ("found_posts", prop("found_posts").unwrap_or(PhpValue::Null)),
        (
            "max_num_pages",
            prop("max_num_pages").unwrap_or(PhpValue::Null),
        ),
    ]
}

/// A recorded report of the query (`compat_run_this()`, or `compat_run_hook_argument()`'s `"=this"` and `same`
/// against `previous`) rebuilt in full: the flags over a fresh query's, `query_vars` from its diff.
fn recorded_view(
    baselines: &support::parse::Baselines,
    report: &PhpValue,
    previous: &Option<ThisView>,
) -> ThisView {
    if support::run::text_of(report) == Some("=this") {
        return previous.clone().expect("a previous report of the query");
    }
    let same: Vec<String> = field(report, "same")
        .and_then(support::run::text_of)
        .map(|t| t.split(',').map(String::from).collect())
        .unwrap_or_default();
    THIS_FIELDS
        .iter()
        .map(|name| {
            if same.iter().any(|s| s == name) {
                let held = previous.as_ref().expect("a previous report of the query");
                return held.iter().find(|(n, _)| n == name).cloned().unwrap();
            }
            let value = field(report, name).cloned().unwrap_or(PhpValue::Null);
            let value = match *name {
                "flags" => PhpValue::Array(
                    FLAGS
                        .iter()
                        .map(|f| {
                            let fresh = baselines
                                .props
                                .iter()
                                .find(|(n, _)| n == f)
                                .map_or(PhpValue::Null, |(_, v)| v.clone());
                            (php_key(f), field(&value, f).cloned().unwrap_or(fresh))
                        })
                        .collect(),
                ),
                "query_vars" => baselines.query_vars(&support::run::expanded(&value)),
                _ => value,
            };
            (*name, value)
        })
        .collect()
}

/// A recorded hook argument (or answer) against what our recorder saw: the query field by field, anything else as
/// `compat_run_argument()` reports it.
fn same_seen(
    baselines: &support::parse::Baselines,
    recorded: &PhpValue,
    mine: &Seen,
    previous: &mut Option<ThisView>,
) -> Result<(), String> {
    let is_this = support::run::text_of(recorded) == Some("=this")
        || field(recorded, "query").and_then(support::run::text_of) == Some("this");
    match (is_this, mine) {
        (true, Seen::This(state)) => {
            let theirs = recorded_view(baselines, recorded, previous);
            let ours = this_view(state.as_ref().expect("the object held the state"));
            *previous = Some(theirs.clone());
            let differ: Vec<String> = theirs
                .iter()
                .zip(&ours)
                .filter(|(a, b)| a.1 != b.1)
                .map(|((n, t), (_, m))| {
                    format!("$this->{n}: mine {} / recorded {}", show(m), show(t))
                })
                .collect();
            if differ.is_empty() {
                Ok(())
            } else {
                Err(differ.join("; "))
            }
        }
        (false, Seen::Value(value)) => {
            let ours = run_posts(value);
            if ours == *recorded {
                Ok(())
            } else {
                Err(format!(
                    "mine {} / recorded {}",
                    show(&ours),
                    show(recorded)
                ))
            }
        }
        _ => Err(format!("mine {mine:?} / recorded {}", show(recorded))),
    }
}

/// What differs between the statements `get_posts()` ran and its own recorded ones: one the script lacked or whose
/// bytes differ, or one never run.
fn statements_differ(ran: &Ran) -> Option<String> {
    if !ran.mismatched.is_empty() {
        return Some(format!(
            "statements differ: {:?}",
            ran.mismatched
                .iter()
                .map(|(m, t)| format!(
                    "\n    mine     {}\n    recorded {:?}",
                    String::from_utf8_lossy(m),
                    t.as_ref().map(|t| String::from_utf8_lossy(t).into_owned())
                ))
                .collect::<Vec<_>>()
        ));
    }
    if !ran.unrun.is_empty() {
        return Some(format!(
            "statements never run: {:?}",
            ran.unrun
                .iter()
                .map(|s| String::from_utf8_lossy(s).into_owned())
                .collect::<Vec<_>>()
        ));
    }
    None
}

/// The name of a recorded entry the port call `port` fired inside itself, `None` for one it did not: a hook the
/// port's WordPress code fires ([`port_hooks`](support::run_site::port_hooks)), seen by `all` or by the hook recorders;
/// recorded with its arguments, a `get_meta_sql` only for the term query's (`term`) and a `wp_cache_set_last_changed`
/// only for its salt (`terms`). Never one of `get_posts()`'s own hooks that no port fires (`posts_results`,
/// `the_posts`, `the_preview`, `comment_feed_*`, …), so an own hook missing after a port call is not absorbed.
fn port_entry(port: &str, recorded: &PhpValue) -> Option<String> {
    let text = |name: &str| field(recorded, name).and_then(support::run::text_of);
    let declared = support::run_site::port_hooks(port);
    if let Some(hook) = text("all") {
        return declared.contains(&hook).then(|| format!("all:{hook}"));
    }
    let arg = |i: i64| {
        field(recorded, "args")
            .and_then(|a| match a {
                PhpValue::Array(items) => items
                    .iter()
                    .find(|(k, _)| *k == PhpKey::Int(i))
                    .map(|(_, v)| v),
                _ => None,
            })
            .and_then(support::run::text_of)
    };
    let hook = text("hook")?;
    let fired = match hook {
        "get_meta_sql" => arg(2) == Some("term"),
        "wp_cache_set_last_changed" => arg(0) == Some("terms"),
        _ => false,
    };
    (fired && declared.contains(&hook)).then(|| hook.to_owned())
}

/// One recorded `hooks` entry against ours.
fn same_entry(
    baselines: &support::parse::Baselines,
    recorded: &PhpValue,
    mine: &HookEntry,
    previous: &mut Option<ThisView>,
) -> Result<(), String> {
    let text = |name: &str| field(recorded, name).and_then(support::run::text_of);
    match mine {
        HookEntry::Port(port) => Err(format!("{port} is not a recorded entry")),
        HookEntry::Other(hook) => {
            if text("hook") == Some(hook.as_str()) && text("query") == Some("other") {
                Ok(())
            } else {
                Err(format!(
                    "other query's {hook} / recorded {}",
                    show(recorded)
                ))
            }
        }
        HookEntry::All(hook) => match text("all") {
            Some(theirs) if theirs == hook => Ok(()),
            _ => Err(format!("all {hook} / recorded {}", show(recorded))),
        },
        HookEntry::Global { hook, global } => {
            if text("hook") != Some(hook.as_str()) || field(recorded, "global").is_none() {
                return Err(format!("global {hook} / recorded {}", show(recorded)));
            }
            match (field(recorded, "global").unwrap(), global) {
                (PhpValue::Null, None) => Ok(()),
                (report, Some(state)) if !matches!(report, PhpValue::Null) => {
                    let theirs = recorded_view(baselines, report, &None);
                    if theirs == this_view(state) {
                        Ok(())
                    } else {
                        Err(format!("{hook}'s global differs"))
                    }
                }
                (report, _) => Err(format!("{hook}'s global: recorded {}", show(report))),
            }
        }
        HookEntry::Hook {
            hook,
            args,
            returned,
        } => {
            if text("hook") != Some(hook.as_str()) {
                return Err(format!("hook {hook} / recorded {}", show(recorded)));
            }
            let theirs_args = field(recorded, "args")
                .map(support::list_values)
                .unwrap_or_default();
            if theirs_args.len() != args.len() {
                return Err(format!(
                    "{hook}: {} arguments / recorded {}",
                    args.len(),
                    theirs_args.len()
                ));
            }
            for (i, (theirs, mine)) in theirs_args.iter().zip(args).enumerate() {
                same_seen(baselines, theirs, mine, previous)
                    .map_err(|e| format!("{hook} argument {i}: {e}"))?;
            }
            let theirs = field(recorded, "returned")
                .cloned()
                .unwrap_or(PhpValue::Null);
            let Some(mine) = returned else {
                return Err(format!("{hook}: no answer kept"));
            };
            if support::run::text_of(&theirs) == Some("=args.0") {
                let given = &args[0];
                let same = match (given, mine) {
                    (Seen::Value(a), Seen::Value(b)) => run_posts(a) == run_posts(b),
                    _ => false,
                };
                return if same {
                    Ok(())
                } else {
                    Err(format!(
                        "{hook}: answered {mine:?}, recorded the argument unchanged"
                    ))
                };
            }
            same_seen(baselines, &theirs, mine, previous).map_err(|e| format!("{hook} answer: {e}"))
        }
    }
}

/// Every `hooks-*` step's recorded `hooks` (the 39 `compat_hook_in()`/`compat_hook_out()` entries a step names, the
/// `compat_global_mark()` reports, and `hooks-all`'s `all`), every one of them, against the same recorders in Rust:
/// each hook's name, order, arguments (the pieces, and `$this` as the object held it, field by field) and answer,
/// with `suppress_filters` false and true; a hook given the stickies' nested query by its name. Every statement of
/// `get_posts()`'s own ran, and no other.
#[test]
fn filter_chain_matches_recording() {
    let mut tally = Tally::new();
    let mut absorbed: std::collections::BTreeMap<String, usize> = Default::default();
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|baselines, scenario, _world, replay| {
        if !scenario.name.starts_with("hooks-") {
            return;
        }
        let ran = match replay {
            Replay::Skipped(reason) => {
                *tally.entry(reason).or_default() += 1;
                return;
            }
            Replay::Ran(ran) => ran,
        };
        let theirs = field(&ran.recorded.report, "hooks")
            .map(support::list_values)
            .unwrap_or_default();
        let mut previous = None;
        let mut differ = None;
        let mut j = 0;
        let (mut compared, mut ported) = (0, 0);
        for (i, mine) in ran.hooks.iter().enumerate() {
            if let HookEntry::Port(port) = mine {
                // The port's own hooks, up to where ours go on.
                let next = ran.hooks[i + 1..]
                    .iter()
                    .find(|e| !matches!(e, HookEntry::Port(_)));
                while let Some(recorded) = theirs.get(j)
                    && let Some(name) = port_entry(port, recorded)
                    && next.is_none_or(|n| {
                        same_entry(baselines, recorded, n, &mut previous.clone()).is_err()
                    })
                {
                    j += 1;
                    ported += 1;
                    *absorbed.entry(format!("{port} {name}")).or_default() += 1;
                }
                continue;
            }
            let Some(recorded) = theirs.get(j) else {
                differ = Some(format!("entry {j}: mine {mine:?}, none recorded"));
                break;
            };
            if let Err(e) = same_entry(baselines, recorded, mine, &mut previous) {
                differ = Some(format!("entry {j}: {e}"));
                break;
            }
            j += 1;
            compared += 1;
        }
        if differ.is_none()
            && let Some(next) = theirs.get(j)
        {
            differ = Some(format!("entry {j}: recorded {}, mine none", show(next)));
        }
        if differ.is_none()
            && let Some(e) = statements_differ(&ran)
        {
            differ = Some(e);
        }
        match differ {
            Some(e) => failed.push(format!("{} ({}): {e}", ran.context, show(&ran.args))),
            None => {
                let suppressed = field(&ran.args, "suppress_filters")
                    .is_some_and(|v| !speedyspec_php_serialize::semantics::is_empty(v));
                *tally
                    .entry(if suppressed {
                        "replayed, suppress_filters true"
                    } else {
                        "replayed, suppress_filters false"
                    })
                    .or_default() += 1;
                *tally.entry("entries compared").or_default() += compared;
                *tally.entry("entries the ports fired").or_default() += ported;
            }
        }
    });
    assert!(
        failed.is_empty(),
        "{} steps differ ({tally:?}):\n{}",
        failed.len(),
        failed.join("\n")
    );
    let expected: Tally = [
        ("replayed, suppress_filters false", 48),
        ("replayed, suppress_filters true", 2),
        ("entries compared", 413),
        ("entries the ports fired", 66),
    ]
    .into_iter()
    .collect();
    assert_eq!(tally, expected, "the hooks steps replayed");
    // Every entry attributed to a port, by the port and the hook: a new absorption shows here.
    let absorbed: Vec<(&str, usize)> = absorbed.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    let expected: [(&str, usize); 26] = [
        ("_prime_post_caches all:get_category", 6),
        ("_prime_post_caches all:get_meta_sql", 2),
        ("_prime_post_caches all:get_object_terms", 2),
        ("_prime_post_caches all:get_post_tag", 1),
        ("_prime_post_caches all:get_term", 7),
        ("_prime_post_caches all:get_terms", 2),
        ("_prime_post_caches all:get_terms_args", 2),
        ("_prime_post_caches all:get_terms_defaults", 2),
        ("_prime_post_caches all:get_terms_fields", 2),
        ("_prime_post_caches all:get_terms_orderby", 2),
        ("_prime_post_caches all:list_terms_exclusions", 2),
        ("_prime_post_caches all:parse_term_query", 2),
        ("_prime_post_caches all:pre_get_terms", 2),
        ("_prime_post_caches all:sanitize_key", 5),
        ("_prime_post_caches all:terms_clauses", 2),
        ("_prime_post_caches all:terms_pre_query", 2),
        ("_prime_post_caches all:update_post_metadata_cache", 3),
        ("_prime_post_caches all:wp_cache_set_last_changed", 1),
        ("_prime_post_caches all:wp_get_object_terms", 2),
        ("_prime_post_caches all:wp_get_object_terms_args", 2),
        ("_prime_post_caches get_meta_sql", 6),
        ("_prime_post_caches wp_cache_set_last_changed", 3),
        ("update_post_caches all:sanitize_key", 1),
        ("update_post_caches all:update_post_metadata_cache", 1),
        ("update_post_caches get_meta_sql", 2),
        (
            "wp_queue_posts_for_term_meta_lazyload all:metadata_lazyloader_queued_objects",
            2,
        ),
    ];
    assert_eq!(absorbed, expected, "the ports' hooks");
}

/// The comment feeds, in their three shapes (the front's and an archive's or a search's with the posts' `JOIN` and
/// `WHERE`, before the request; a singular query's after its posts): every recorded comment `SELECT` ran with its
/// bytes, the `comment-queries` entry at `comment_feed:<md5>` holds the recorded IDs under the `comment:posts`
/// salt (a singular feed's under `comment` alone), and `$this->comments` and `comment_count` are the recorded ones.
#[test]
fn comment_feed_request_matches() {
    use support::run::{id_list, text_of};
    let mut tally = Tally::new();
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|_baselines, _scenario, world, replay| {
        let Replay::Ran(ran) = replay else {
            return;
        };
        if !(ran.feed_before_request() || ran.singular_feed()) || ran.outcome.is_err() {
            return;
        }
        let flags = &ran.state.flags;
        let on = |f: &Option<PhpValue>| f.as_ref().is_some_and(|v| *v == PhpValue::Bool(true));
        let shape = if ran.singular_feed() {
            if ran.state.comments.is_some() {
                "singular"
            } else {
                "singular without posts"
            }
        } else if on(&flags.is_archive) || on(&flags.is_search) {
            "archive or search"
        } else {
            "home"
        };
        let mut differ = Vec::new();
        if let Some(e) = statements_differ(&ran) {
            differ.push(e);
        }
        let cache = field(&ran.recorded.report, "cache").expect("the cache report");
        let entries = field(cache, "comment_queries")
            .map(support::list_values)
            .unwrap_or_default();
        let last = |group: &str| {
            world.cache.held(group, "last_changed").map(|v| {
                String::from_utf8_lossy(&speedyspec_php_serialize::semantics::to_php_string(&v))
                    .into_owned()
            })
        };
        for entry in &entries {
            let key = text_of(field(entry, "key").unwrap()).unwrap();
            let Some(held) = world.cache.held("comment-queries", key) else {
                differ.push(format!("no comment-queries entry at {key}"));
                continue;
            };
            let ids = field(entry, "ids").and_then(text_of).and_then(id_list);
            if field(&held, "data").cloned() != ids {
                differ.push(format!("{key}: {} / recorded {:?}", show(&held), ids));
            }
            let salt = match text_of(field(entry, "salt").unwrap()).unwrap() {
                "comment:posts" => {
                    format!("{}:{}", last("comment").unwrap(), last("posts").unwrap())
                }
                "comment" => last("comment").unwrap(),
                other => other.to_owned(),
            };
            if field(&held, "salt") != Some(&s(&salt)) {
                differ.push(format!("{key}: salt {:?} / {salt}", field(&held, "salt")));
            }
        }
        let comments = ran.state.comments.as_ref().map(run_posts);
        let theirs = ran.recorded.prop("comments").cloned();
        if comments != theirs {
            differ.push(format!("comments {comments:?} / recorded {theirs:?}"));
        }
        if ran.state.comment_count.as_ref() != ran.recorded.prop("comment_count") {
            differ.push("comment_count".to_owned());
        }
        if differ.is_empty() {
            *tally.entry(shape).or_default() += 1;
        } else {
            failed.push(format!("{} ({shape}): {}", ran.context, differ.join("; ")));
        }
    });
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    let expected: Tally = [("home", 19), ("archive or search", 8), ("singular", 11)]
        .into_iter()
        .collect();
    assert_eq!(tally, expected, "the comment feeds replayed, by shape");
}

/// The answers `posts_clauses` and the piece filters may give that are not seven strings, as PHP takes them: a
/// string (`(array)` makes `[0 => 'x']`, every piece `''`), an object (cast to its properties), a partial array (a
/// missing piece `''`), an empty array, an array piece (`Array`), a `Stringable` piece (its text), each replayed from
/// odd-values; and a piece that is an object without `__toString()`, PHP's `Error`.
#[test]
fn odd_clause_answers() {
    let mut replayed = Vec::new();
    let mut failed = Vec::new();
    replay_corpus(|_baselines, scenario, _world, replay| {
        if scenario.name != "odd-values" {
            return;
        }
        let Replay::Ran(ran) = replay else {
            return;
        };
        let Some(helper) = ran
            .opts
            .get("filters")
            .and_then(|f| f.as_array())
            .and_then(|f| f.first())
            .and_then(|f| f[1].as_str())
            .filter(|h| {
                h.starts_with("compat_filter_clauses_") || *h == "compat_filter_where_array"
            })
        else {
            return;
        };
        let theirs = ran.recorded.at("snapshots.request_at_pre_query");
        let mine = ran.snapshot("request_at_pre_query").cloned();
        if theirs.is_some() && theirs == mine {
            replayed.push(helper.to_owned());
        } else {
            failed.push(format!("{helper}: mine {mine:?} / recorded {theirs:?}"));
        }
    });
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    replayed.sort();
    replayed.dedup();
    assert_eq!(
        replayed,
        [
            "compat_filter_clauses_array_where",
            "compat_filter_clauses_empty",
            "compat_filter_clauses_missing",
            "compat_filter_clauses_object",
            "compat_filter_clauses_string",
            "compat_filter_clauses_stringable_limits",
            "compat_filter_where_array",
        ]
    );

    // A piece that is an object without `__toString()`: the request's interpolation is PHP's `Error`.
    let world = RunWorld::seeded();
    world
        .parse
        .hooks
        .add_filter(
            &HookName::from("posts_where_request"),
            Callback::rust("object_where", |_args: &[HookValue]| {
                Ok::<HookValue, HookError>(speedyspec_php_serialize::to_hook_value(
                    &PhpValue::Object {
                        class: "stdClass".into(),
                        properties: Vec::new(),
                    },
                ))
            }),
            &HookValue::Int(10),
            1,
        )
        .unwrap();
    let mut state = given(&world, assoc(vec![]));
    let this = world.runner.native(owner()).exposed(&*world.parse.object);
    let error = get_posts_to_request(&world.runner, &this, &mut state).unwrap_err();
    assert!(
        matches!(
            &error,
            QueryError::Thrown { class, message }
                if class == "Error" && message == "Object of class stdClass could not be converted to string"
        ),
        "{error}"
    );
}

/// `'LIMIT ' . absint( ( $page - 1 ) * $ppp ) . ', ' . $ppp` (L2832-L2835) against PHP 8.5's own answers: PHP's `*`
/// of an int and any value (numeric, leading-numeric and non-numeric strings, floats, overflow, booleans, null,
/// arrays), `absint()` and interpolation (`tests/fixtures/paging.json`, from `paging.php`).
#[test]
fn paged_limits_match_php_cli() {
    let cases = fixture("paging");
    assert!(cases.len() >= 500, "{} cases", cases.len());
    let strings = SiteStrings;
    for case in &cases {
        let page = support::parse::arg(&case["page"]);
        let ppp = support::parse::arg(&case["ppp"]);
        let mine = call(&strings, "paged_limits", &[page.clone(), ppp.clone()]);
        match case.get("error") {
            Some(error) => {
                let message = case["message"].as_str().unwrap();
                assert_eq!(error.as_str(), Some("TypeError"), "{case}");
                assert!(
                    matches!(&mine, Err(QueryError::Type(m)) if m == message),
                    "{case}: {mine:?}"
                );
            }
            None => assert_eq!(
                mine.unwrap_or_else(|e| panic!("{case}: {e}")),
                support::parse::arg(&case["limits"]),
                "{case}"
            ),
        }
    }
}

// ---- get_posts() from posts_pre_query to its answer (Task 6) ----

/// The run properties `compat_run_state()` reports beside the flags, in its order.
const RUN_PROPS: [&str; 11] = [
    "posts",
    "post",
    "post_count",
    "found_posts",
    "max_num_pages",
    "comments",
    "comment_count",
    "request",
    "query_cache_key",
    "query_vars_changed",
    "query_vars_hash",
];

/// A reported id list's ids sorted, as setup.php reports an unseeded `RAND()` step's (`"WP_Post:<ids>"`, or a list).
fn sorted_ids(value: PhpValue) -> PhpValue {
    match &value {
        PhpValue::Str(_) => {
            let text = support::run::text_of(&value).unwrap_or_default().to_owned();
            match text.split_once(':') {
                Some((class, ids)) if !ids.is_empty() => {
                    let mut ids: Vec<i64> = ids.split(',').map(|i| i.parse().unwrap()).collect();
                    ids.sort();
                    let ids: Vec<String> = ids.iter().map(i64::to_string).collect();
                    s(&format!("{class}:{}", ids.join(",")))
                }
                _ => value,
            }
        }
        PhpValue::Array(items) => {
            let mut values: Vec<PhpValue> = items.iter().map(|(_, v)| v.clone()).collect();
            values.sort_by_key(speedyspec_php_serialize::semantics::to_php_int);
            list(values)
        }
        _ => value,
    }
}

/// The step's answer as setup.php reports it (`result`, or `threw` and `message`), against ours.
fn outcome_differs(ran: &Ran, unstable: bool) -> Option<String> {
    let report = &ran.recorded.report;
    let threw = field(report, "threw").and_then(support::run::text_of);
    match (&ran.outcome, threw) {
        (Err(e), Some(class)) => {
            let message = field(report, "message").and_then(support::run::text_of);
            let (mine_class, mine_message) = match e {
                QueryError::Type(m) => ("TypeError".to_owned(), m.clone()),
                QueryError::Thrown { class, message } => (class.clone(), message.clone()),
                other => ("?".to_owned(), other.to_string()),
            };
            (mine_class != class || Some(mine_message.as_str()) != message).then(|| {
                format!("threw {mine_class}: {mine_message} / recorded {class}: {message:?}")
            })
        }
        (Ok(answer), None) => {
            let theirs = ran.recorded.resolve(field(report, "result").unwrap());
            let mine = run_posts(answer);
            let (mine, theirs) = if unstable {
                (sorted_ids(mine), sorted_ids(theirs))
            } else {
                (mine, theirs)
            };
            (mine != theirs).then(|| format!("result {} / recorded {}", show(&mine), show(&theirs)))
        }
        (Err(e), None) => Some(format!("threw {e}, recorded an answer")),
        (Ok(answer), Some(class)) => Some(format!("answered {}, recorded {class}", show(answer))),
    }
}

/// What differs between the step's final state and the recorded one: every run property and flag, and
/// `query_vars`, as `compat_run_state()` reports them (an unset property by its absence); the request with the tax
/// query's SQL a checked wildcard, and a cache key made from such a request only by its form.
fn state_differs(ran: &Ran, unstable: bool) -> Vec<String> {
    let slots = support::parse::slots(&ran.state);
    let mine = |name: &str| {
        slots
            .iter()
            .find(|(n, _)| *n == name)
            .and_then(|(_, v)| v.clone())
    };
    let taxed = |v: &Option<PhpValue>| matches!(v, Some(PhpValue::Str(r)) if r.windows(3).any(|w| w == b"\x01TA"));
    let mut differ = Vec::new();
    let names = RUN_PROPS
        .iter()
        .copied()
        .chain(FLAGS.iter().copied())
        .chain(["query_vars"]);
    for name in names {
        if unstable && name == "post" {
            continue;
        }
        let theirs = ran.recorded.prop(name).map(|v| ran.recorded.resolve(v));
        let ours = mine(name).map(|v| match name {
            "posts" | "comments" => run_posts(&v),
            _ => run_plain(&v),
        });
        let (ours, theirs) = if unstable && name == "posts" {
            (ours.map(sorted_ids), theirs.map(sorted_ids))
        } else {
            (ours, theirs)
        };
        let same = match (name, &ours, &theirs) {
            ("request", Some(PhpValue::Str(m)), Some(PhpValue::Str(t))) => {
                matches_with_markers(m, t)
            }
            ("query_cache_key", Some(PhpValue::Str(m)), Some(PhpValue::Str(t)))
                if taxed(&ran.state.request)
                    || taxed(&ran.snapshot("request_at_pre_query").cloned()) =>
            {
                let form = |k: &[u8]| k.len() == 41 && k.starts_with(b"wp_query:");
                form(m) && form(t)
            }
            _ => ours == theirs,
        };
        if !same {
            differ.push(format!(
                "{name}: mine {} / recorded {}",
                ours.as_ref().map_or("unset".into(), show),
                theirs.as_ref().map_or("unset".into(), show)
            ));
        }
    }
    differ
}

/// Every compat/query-run step, whole: its answer (or what it threw), its final state (every run property, every
/// flag and `query_vars`), every statement of `get_posts()`'s own in order and byte for byte (no other ran), and
/// `num_queries`: the recorded count is the statements the port ran plus those the ports' doubles stand for.
#[test]
fn results_match_recording() {
    let mut tally = Tally::new();
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|_baselines, _scenario, _world, replay| {
        let ran = match replay {
            Replay::Skipped(reason) => {
                *tally.entry(reason).or_default() += 1;
                return;
            }
            Replay::Ran(ran) => ran,
        };
        let unstable = ran.truth("unstable");
        let mut differ = Vec::new();
        differ.extend(outcome_differs(&ran, unstable));
        differ.extend(state_differs(&ran, unstable));
        differ.extend(statements_differ(&ran));
        let num_queries = field(&ran.recorded.report, "num_queries").cloned();
        if num_queries != Some(PhpValue::Int((ran.ran + ran.ported) as i64)) {
            differ.push(format!(
                "num_queries {num_queries:?} / mine {} run and {} the ports'",
                ran.ran, ran.ported
            ));
        }
        if differ.is_empty() {
            *tally.entry("replayed").or_default() += 1;
            if ran.outcome.is_err() {
                *tally.entry("replayed, threw").or_default() += 1;
            }
            if unstable {
                *tally.entry("replayed, unstable order").or_default() += 1;
            }
            if ran.truth("reuse") {
                *tally
                    .entry("replayed, reusing the previous query")
                    .or_default() += 1;
            }
            *tally.entry("statements run").or_default() += ran.ran;
            *tally.entry("statements the ports ran").or_default() += ran.ported;
        } else {
            failed.push(format!(
                "{} ({}):\n  {}",
                ran.context,
                show(&ran.args),
                differ.join("\n  ")
            ));
        }
    });
    assert!(
        failed.is_empty(),
        "{} steps differ ({tally:?}):\n{}",
        failed.len(),
        failed.join("\n")
    );
    let expected: Tally = [
        ("replayed", 825),
        ("replayed, reusing the previous query", 37),
        ("replayed, threw", 3),
        ("replayed, unstable order", 5),
        ("statements run", 1052),
        ("statements the ports ran", 1407),
        ("override answering an early method", 7),
        ("post_mime_type", 4),
        ("filter without a Rust twin", 1),
    ]
    .into_iter()
    .collect();
    assert_eq!(tally, expected, "the steps replayed whole");
}

/// `compat_run_salt()`: the groups whose `last_changed` the salt is, joined as the salt is, else `stale`.
fn symbolic_salt(world: &RunWorld, salt: Option<&PhpValue>, candidates: &[&[&str]]) -> PhpValue {
    for groups in candidates {
        let parts: Option<Vec<Vec<u8>>> = groups
            .iter()
            .map(|g| {
                world
                    .cache
                    .held(g, "last_changed")
                    .map(|v| speedyspec_php_serialize::semantics::to_php_string(&v))
            })
            .collect();
        if let Some(parts) = parts
            && salt == Some(&PhpValue::Str(parts.join(b":".as_slice())))
        {
            return s(&groups.join(":"));
        }
    }
    s("stale")
}

/// `compat_run_id_list()`: `"int:<ids>"` or `"str:<ids>"` of a list of ints or of digit strings, else plain.
fn id_list_of(value: &PhpValue) -> PhpValue {
    if let PhpValue::Array(items) = value
        && items
            .iter()
            .enumerate()
            .all(|(i, (k, _))| *k == PhpKey::Int(i as i64))
    {
        let ints: Option<Vec<String>> = items
            .iter()
            .map(|(_, v)| match v {
                PhpValue::Int(i) => Some(i.to_string()),
                _ => None,
            })
            .collect();
        if let Some(ints) = ints {
            return s(&format!("int:{}", ints.join(",")));
        }
        let strs: Option<Vec<String>> = items
            .iter()
            .map(|(_, v)| match v {
                PhpValue::Str(b) if !b.is_empty() && b.iter().all(u8::is_ascii_digit) => {
                    Some(String::from_utf8_lossy(b).into_owned())
                }
                _ => None,
            })
            .collect();
        if let Some(strs) = strs {
            return s(&format!("str:{}", strs.join(",")));
        }
    }
    run_plain(value)
}

/// `compat_run_cache()` of the world after a step: the `post-queries` entry at the step's key (the query's
/// `query_cache_key`, or an answering override's key), the `comment-queries` entry of each comment statement the
/// scenario has run so far (`raw`, setup.php's `compat_raw_statements`, which no step resets),
/// the `post_parent:N` keys present, and the outcome (`skip` where no key was generated, `hit` where the key was seen
/// before, is held, and no posts `SELECT` ran, else `miss`).
fn cache_report(world: &RunWorld, ran: &Ran, seen: &[Vec<u8>], raw: &[Vec<u8>]) -> PhpValue {
    let key = ran.answered_key.clone().unwrap_or_else(|| {
        ran.state
            .query_cache_key
            .as_ref()
            .map(speedyspec_php_serialize::semantics::to_php_string)
            .unwrap_or_default()
    });
    let key_text = String::from_utf8_lossy(&key).into_owned();
    let post_queries = if key.is_empty() {
        PhpValue::Null
    } else {
        match world.cache.held("post-queries", &key_text) {
            Some(entry) => match field(&entry, "data") {
                Some(data @ PhpValue::Array(_)) => {
                    let mut posts = field(data, "posts").cloned().unwrap_or(PhpValue::Null);
                    if ran.truth("unstable") {
                        posts = sorted_ids(posts);
                    }
                    assoc(vec![
                        ("posts", id_list_of(&posts)),
                        (
                            "found_posts",
                            field(data, "found_posts")
                                .cloned()
                                .unwrap_or(PhpValue::Null),
                        ),
                        (
                            "max_num_pages",
                            field(data, "max_num_pages")
                                .cloned()
                                .unwrap_or(PhpValue::Null),
                        ),
                        (
                            "salt",
                            symbolic_salt(
                                world,
                                field(&entry, "salt"),
                                &[&["posts"], &["posts", "terms"]],
                            ),
                        ),
                    ])
                }
                _ => assoc(vec![("value", run_plain(&entry))]),
            },
            None => PhpValue::Null,
        }
    };
    let mut comment_queries = Vec::new();
    let mut unique: Vec<&Vec<u8>> = Vec::new();
    for sql in raw {
        if !unique.contains(&sql) {
            unique.push(sql);
        }
    }
    for sql in unique {
        if !sql.starts_with(b"SELECT ") || !sql.windows(16).any(|w| w == b"comment_ID FROM ") {
            continue;
        }
        let key = format!("comment_feed:{}", md5_hex(sql));
        let Some(entry) = world.cache.held("comment-queries", &key) else {
            continue;
        };
        comment_queries.push(assoc(vec![
            ("key", s(&key)),
            (
                "ids",
                id_list_of(field(&entry, "data").unwrap_or(&PhpValue::Null)),
            ),
            (
                "salt",
                symbolic_salt(
                    world,
                    field(&entry, "salt"),
                    &[&["comment", "posts"], &["comment"]],
                ),
            ),
        ]));
    }
    let mut parents = Vec::new();
    for post in support::site::run_posts() {
        if let Some(parent) = world
            .cache
            .held("posts", &format!("post_parent:{}", post.id))
        {
            let parent = match parent {
                PhpValue::Int(i) => i.to_string(),
                PhpValue::Str(t) => format!("'{}'", String::from_utf8_lossy(&t)),
                other => format!("{other:?}"),
            };
            parents.push(format!("{}:{parent}", post.id));
        }
    }
    let generated = ran.generated && !key.is_empty();
    let selected = ran.statements_ran.iter().any(|sql| {
        sql.windows(13).any(|w| w == b"FROM wp_posts") && sql.windows(9).any(|w| w == b"WHERE 1=1")
    });
    let existed = seen.contains(&key) && world.cache.held("post-queries", &key_text).is_some();
    let outcome = if !generated {
        "skip"
    } else if existed && !selected {
        "hit"
    } else {
        "miss"
    };
    assoc(vec![
        ("post_queries", post_queries),
        ("comment_queries", list(comment_queries)),
        ("post_parents", s(&parents.join(","))),
        ("outcome", s(outcome)),
    ])
}

/// `md5( $text )` as lowercase hex.
fn md5_hex(text: &[u8]) -> String {
    use md5::{Digest, Md5};
    Md5::digest(text)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Every step's query cache, across the two-run and mutation scenarios: the `post-queries` entry at its key (the IDs,
/// `found_posts`, `max_num_pages`, and the salt by the groups it is made of: `posts`, or `posts:terms` with a tax
/// query), the comment feeds' `comment-queries` entries (salted `comment:posts`, or `comment` for a singular feed),
/// the `post_parent:N` keys `id=>parent` primes, and whether the step skipped, missed or hit the cache.
#[test]
fn query_cache_matches_recording() {
    let mut tally = Tally::new();
    let mut failed: Vec<String> = Vec::new();
    let mut seen: Vec<Vec<u8>> = Vec::new();
    let mut raw: Vec<Vec<u8>> = Vec::new();
    let mut scenario_name = String::new();
    replay_corpus(|_baselines, scenario, world, replay| {
        if scenario.name != scenario_name {
            scenario_name = scenario.name.clone();
            seen.clear();
            raw.clear();
        }
        let Replay::Ran(ran) = replay else {
            return;
        };
        raw.extend(ran.statements_ran.iter().cloned());
        let theirs = field(&ran.recorded.report, "cache").cloned().unwrap();
        let mine = cache_report(world, &ran, &seen, &raw);
        let key = ran.answered_key.clone().or_else(|| {
            ran.state
                .query_cache_key
                .as_ref()
                .map(speedyspec_php_serialize::semantics::to_php_string)
        });
        if let Some(key) = key.filter(|k| !k.is_empty()) {
            seen.push(key);
        }
        let mut differ = Vec::new();
        for name in ["post_queries", "comment_queries", "post_parents", "outcome"] {
            let (m, t) = (field(&mine, name), field(&theirs, name));
            if m != t {
                differ.push(format!(
                    "{name}: mine {} / recorded {}",
                    m.map_or("none".into(), show),
                    t.map_or("none".into(), show)
                ));
            }
        }
        if differ.is_empty() {
            let outcome = support::run::text_of(field(&mine, "outcome").unwrap()).unwrap();
            *tally
                .entry(match outcome {
                    "hit" => "hit",
                    "miss" => "miss",
                    _ => "skip",
                })
                .or_default() += 1;
            if !matches!(field(&mine, "comment_queries"), Some(PhpValue::Array(c)) if c.is_empty())
            {
                *tally.entry("with comment-queries entries").or_default() += 1;
            }
            if field(&mine, "post_parents") != Some(&s("")) {
                *tally.entry("with post_parent keys").or_default() += 1;
            }
            if let Some(salt) = field(&mine, "post_queries").and_then(|p| field(p, "salt")) {
                let salt = support::run::text_of(salt).unwrap();
                *tally
                    .entry(match salt {
                        "posts" => "salt posts",
                        "posts:terms" => "salt posts:terms",
                        _ => "salt stale",
                    })
                    .or_default() += 1;
            }
        } else {
            failed.push(format!(
                "{} ({}):\n  {}",
                ran.context,
                show(&ran.args),
                differ.join("\n  ")
            ));
        }
    });
    assert!(
        failed.is_empty(),
        "{} steps differ ({tally:?}):\n{}",
        failed.len(),
        failed.join("\n")
    );
    let expected: Tally = [
        ("hit", 221),
        ("miss", 571),
        ("skip", 33),
        ("salt posts", 702),
        ("salt posts:terms", 90),
        ("with comment-queries entries", 39),
        ("with post_parent keys", 46),
    ]
    .into_iter()
    .collect();
    assert_eq!(tally, expected, "the query cache, step by step");
}

/// The split query (L3400-L3462): where `split_the_query` held, the final `$this->request` is the ID request
/// (`SELECT <found_rows> <distinct> wp_posts.ID`, the same lines as `$old_request`) as `posts_request_ids` left it,
/// byte for byte against the recorded `request` (the tax query's SQL a checked wildcard), and it is the statement
/// that ran; where it did not, the request is the one `posts_request` left. The `ext_object_cache` steps split through
/// `wp_using_ext_object_cache()`, and the `posts_request_ids` filter's answer is what ran.
#[test]
fn split_request_bytes() {
    let mut tally = Tally::new();
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|_baselines, _scenario, _world, replay| {
        let Replay::Ran(ran) = replay else {
            return;
        };
        let (Some(PhpValue::Str(before)), Some(PhpValue::Str(after))) = (
            ran.snapshot("request_at_pre_query"),
            ran.state.request.as_ref(),
        ) else {
            return;
        };
        if ran.outcome.is_err() {
            return;
        }
        let theirs = ran.recorded.at("request");
        let same = match &theirs {
            Some(PhpValue::Str(t)) => matches_with_markers(after, t),
            _ => false,
        };
        let split = before != after;
        // wpdb's `query` filter puts `%` back where the placeholder escape was before the statement runs.
        let sent = {
            use speedyspec_wp_query_contracts::SqlText;
            support::run::RecorderSqlText
                .remove_placeholder_escape(after)
                .unwrap()
        };
        let ran_last = ran.statements_ran.contains(&sent);
        if !same || (split && !ran_last) {
            failed.push(format!(
                "{}: request {} / recorded {:?}",
                ran.context,
                String::from_utf8_lossy(after),
                theirs.map(|t| show(&t))
            ));
            return;
        }
        if !split {
            *tally.entry("single request").or_default() += 1;
            return;
        }
        *tally.entry("split").or_default() += 1;
        if ran.truth("ext_object_cache") {
            *tally.entry("split, ext object cache").or_default() += 1;
        }
        if ran
            .opts
            .get("filters")
            .is_some_and(|f| f.to_string().contains("posts_request_ids"))
        {
            assert!(after.ends_with(b" "), "{}: the filter's space", ran.context);
            *tally
                .entry("split, posts_request_ids filtered")
                .or_default() += 1;
        }
    });
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    let expected: Tally = [
        ("single request", 525),
        ("split", 297),
        ("split, ext object cache", 1),
        ("split, posts_request_ids filtered", 1),
    ]
    .into_iter()
    .collect();
    assert_eq!(tally, expected, "the split and single requests");
}

/// The sticky posts (L3602-L3649), on every step whose home query has them: the posts in the recorded order (the
/// page's stickies moved to the front in order, then the ones fetched), and each nested `get_posts()` given RC2's
/// nine arguments in order, `posts_per_page` the count of the stickies left.
#[test]
fn stickies_match_recording() {
    let mut tally = Tally::new();
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|_baselines, scenario, _world, replay| {
        let Replay::Ran(ran) = replay else {
            return;
        };
        let sticky = scenario.name.contains("tick") || !ran.nested.is_empty();
        if !sticky {
            return;
        }
        let mut differ: Vec<String> = Vec::new();
        differ.extend(outcome_differs(&ran, ran.truth("unstable")));
        let posts = ran.state.posts.as_ref().map(run_posts);
        if posts.as_ref()
            != ran
                .recorded
                .prop("posts")
                .map(|v| ran.recorded.resolve(v))
                .as_ref()
        {
            differ.push(format!("posts {:?}", posts.map(|p| show(&p))));
        }
        for args in &ran.nested {
            let keys: Vec<String> = match args {
                PhpValue::Array(items) => items
                    .iter()
                    .map(|(k, _)| support::run::key_name(k))
                    .collect(),
                _ => Vec::new(),
            };
            let expected = [
                "post__in",
                "post_type",
                "post_status",
                "posts_per_page",
                "suppress_filters",
                "cache_results",
                "update_post_meta_cache",
                "update_post_term_cache",
                "lazy_load_term_meta",
            ];
            let count = field(args, "post__in")
                .map(support::list_values)
                .map(|v| v.len() as i64);
            if keys != expected
                || field(args, "post_status") != Some(&s("publish"))
                || count.map(PhpValue::Int).as_ref() != field(args, "posts_per_page")
            {
                differ.push(format!("nested get_posts( {} )", show(args)));
            }
        }
        if differ.is_empty() {
            *tally.entry("replayed").or_default() += 1;
            *tally.entry("nested get_posts()").or_default() += ran.nested.len();
        } else {
            failed.push(format!("{}: {}", ran.context, differ.join("; ")));
        }
    });
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    let expected: Tally = [("replayed", 86), ("nested get_posts()", 78)]
        .into_iter()
        .collect();
    assert_eq!(tally, expected, "the sticky posts");
}

/// The singular status checks (L3505-L3553) over the status matrix's singular steps: per user and status, whether
/// the post stays (a public status, or one asked for), is dropped (logged out, no `edit_post`/`read_post`), or
/// becomes a preview (a protected status the user can edit: `is_preview`, and `post_date` now unless it is `future`,
/// `preview_date_is_now`); and the unattached attachment's flags.
#[test]
fn singular_status_checks() {
    let mut tally = Tally::new();
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|_baselines, scenario, world, replay| {
        if !scenario.name.starts_with("postStatus-") {
            return;
        }
        let Replay::Ran(ran) = replay else {
            return;
        };
        if ran.recorded.prop("is_singular") != Some(&PhpValue::Bool(true)) {
            return;
        }
        let mut differ = Vec::new();
        for name in ["is_preview", "is_single", "is_page", "is_attachment"] {
            let mine = support::parse::slots(&ran.state)
                .into_iter()
                .find(|(n, _)| *n == name)
                .and_then(|(_, v)| v);
            if mine.as_ref() != ran.recorded.prop(name) {
                differ.push(format!("{name} {mine:?}"));
            }
        }
        let posts = ran.state.posts.as_ref().map(run_posts);
        let theirs = ran.recorded.prop("posts").map(|v| ran.recorded.resolve(v));
        if posts != theirs {
            differ.push(format!("posts {posts:?} / recorded {theirs:?}"));
        }
        if let Some(recorded) = field(&ran.recorded.report, "preview_date_is_now") {
            let now = support::site::gmdate(world.clock.now.get());
            let first = match &ran.state.posts {
                Some(PhpValue::Array(items)) => items.first().map(|(_, p)| p.clone()),
                _ => None,
            };
            let mine = match first {
                Some(PhpValue::Object { properties, .. }) => PhpValue::Bool(
                    properties
                        .iter()
                        .any(|(k, v)| *k == php_key("post_date") && *v == s(&now)),
                ),
                _ => PhpValue::Null,
            };
            if mine != *recorded {
                differ.push(format!(
                    "preview_date_is_now {mine:?} / recorded {recorded:?}"
                ));
            }
            if mine == PhpValue::Bool(true) {
                *tally.entry("dated now").or_default() += 1;
            }
        }
        if differ.is_empty() {
            let shown = matches!(&ran.state.posts, Some(PhpValue::Array(p)) if !p.is_empty());
            let preview = ran.state.flags.is_preview == Some(PhpValue::Bool(true));
            *tally
                .entry(match (shown, preview) {
                    (true, true) => "shown as a preview",
                    (true, false) => "shown",
                    (false, _) => "dropped",
                })
                .or_default() += 1;
        } else {
            failed.push(format!("{}: {}", ran.context, differ.join("; ")));
        }
    });
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    let expected: Tally = [
        ("shown", 21),
        ("shown as a preview", 42),
        ("dated now", 18),
        ("dropped", 59),
    ]
    .into_iter()
    .collect();
    assert_eq!(tally, expected, "the singular status steps");
}

/// The `posts_pre_query` answers that are not null (L3255, L3352-L3360, L3473-L3477, L3713-L3765): an empty array
/// (`set_found_posts()` returns early), ids (made `WP_Post`s), objects, live rows, a scalar (`array_map()`'s
/// `TypeError`), and a callback setting `found_posts` and `max_num_pages` on the query, through `found_posts`,
/// `post_count`, `max_num_pages` and the answer.
#[test]
fn odd_posts_pre_query_answers() {
    let mut tally = Tally::new();
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|_baselines, _scenario, _world, replay| {
        let Replay::Ran(ran) = replay else {
            return;
        };
        let Some(helper) = ran
            .opts
            .get("filters")
            .and_then(|f| f.as_array())
            .into_iter()
            .flatten()
            .find(|f| f[0] == "posts_pre_query")
            .and_then(|f| f[1].as_str())
        else {
            return;
        };
        let mut differ: Vec<String> = Vec::new();
        differ.extend(outcome_differs(&ran, false));
        for name in ["found_posts", "post_count", "max_num_pages", "posts"] {
            let mine = support::parse::slots(&ran.state)
                .into_iter()
                .find(|(n, _)| *n == name)
                .and_then(|(_, v)| v)
                .map(|v| {
                    if name == "posts" {
                        run_posts(&v)
                    } else {
                        run_plain(&v)
                    }
                });
            let theirs = ran.recorded.prop(name).map(|v| ran.recorded.resolve(v));
            if mine != theirs {
                differ.push(format!("{name} {mine:?} / recorded {theirs:?}"));
            }
        }
        if differ.is_empty() {
            let name = match helper
                .strip_prefix("compat_filter_pre_query_")
                .unwrap_or(helper)
            {
                "null" => "null",
                "empty" => "empty",
                "ids" => "ids",
                "objects" => "objects",
                "rows" => "rows",
                "x" => "x",
                "found" => "found",
                "missing" => "missing",
                _ => "other",
            };
            *tally.entry(name).or_default() += 1;
        } else {
            failed.push(format!("{} ({helper}): {}", ran.context, differ.join("; ")));
        }
    });
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    let expected: Tally = [
        ("null", 2),
        ("empty", 1),
        ("ids", 4),
        ("objects", 1),
        ("rows", 2),
        ("x", 2),
        ("found", 2),
        ("missing", 2),
    ]
    .into_iter()
    .collect();
    assert_eq!(tally, expected, "the posts_pre_query answers");
}

/// `wp_list_pluck( $this->posts, 'ID' )` over the nulls `get_post()` gives for ids no post has (L3482, L3679):
/// `WP_List_Util::pluck()`'s `_doing_it_wrong()` for each (class-wp-list-util.php L174-L178), its message through
/// `__()`'s `gettext` filter, and that filter's reader of `$GLOBALS['wp_query']` seeing the state as it stood, as
/// `cacheResults-posts_pre_query_missing_ids` recorded both.
#[test]
fn list_pluck_notice_is_translated_and_lent() {
    let mut steps = 0;
    replay_corpus(|baselines, scenario, world, replay| {
        if scenario.name != "cacheResults-posts_pre_query_missing_ids" {
            return;
        }
        let Replay::Ran(ran) = replay else {
            panic!("{}: not replayed", scenario.name);
        };
        let notices = support::list_values(field(&ran.recorded.report, "notices").unwrap());
        let raised = world.notices.raised.borrow().clone();
        assert_eq!(raised.len(), notices.len(), "{}", ran.context);
        assert_eq!(
            raised.len(),
            4,
            "{}: two at the cache write, two before the priming",
            ran.context
        );
        for (mine, theirs) in raised.iter().zip(&notices) {
            assert_eq!(mine.0, "doing_it_wrong");
            assert_eq!(Some(&s(&mine.1)), field(theirs, "function"));
            assert_eq!(
                Some(&PhpValue::Str(mine.2.clone())),
                field(theirs, "message")
            );
            assert_eq!(Some(&s(&mine.3)), field(theirs, "version"));
        }
        let hooks = support::list_values(field(&ran.recorded.report, "hooks").unwrap());
        // Where a port call began is ours alone: the recording has no such entry.
        let mine: Vec<&HookEntry> = ran
            .hooks
            .iter()
            .filter(|e| !matches!(e, HookEntry::Port(_)))
            .collect();
        assert_eq!(mine.len(), hooks.len(), "{}", ran.context);
        let mut previous = None;
        for (mine, theirs) in mine.into_iter().zip(&hooks) {
            same_entry(baselines, theirs, mine, &mut previous)
                .unwrap_or_else(|e| panic!("{}: {e}", ran.context));
        }
        steps += 1;
    });
    assert_eq!(steps, 2, "both runs of the query");
}

/// `wp_queue_posts_for_term_meta_lazyload( $this->posts )` (L3695-L3697): where the step records `lazy`, the posts
/// the lazy loader was last given are those IDs (the step's own call comes after the stickies' nested one); where it
/// records null (`lazy_load_term_meta` off, `fields` `ids` or `id=>parent`, or a throw), it was never called.
#[test]
fn lazy_load_matches_recording() {
    let mut tally = Tally::new();
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|_baselines, _scenario, _world, replay| {
        let Replay::Ran(ran) = replay else {
            return;
        };
        let recorded = field(&ran.recorded.report, "lazy")
            .cloned()
            .unwrap_or(PhpValue::Null);
        let calls: Vec<&PhpValue> = ran
            .calls
            .iter()
            .filter_map(|(_, c)| match c {
                support::run_site::PortCall::Lazy(posts) => Some(posts),
                _ => None,
            })
            .collect();
        match (&recorded, calls.last()) {
            (PhpValue::Null, None) => *tally.entry("not called").or_default() += 1,
            (PhpValue::Null, Some(_)) => failed.push(format!("{}: called", ran.context)),
            (_, None) => failed.push(format!("{}: never called", ran.context)),
            (theirs, Some(posts)) => {
                let ids: Vec<PhpValue> = support::list_values(posts)
                    .into_iter()
                    .map(|p| match &p {
                        PhpValue::Object { properties, .. } => properties
                            .iter()
                            .find(|(k, _)| *k == php_key("ID"))
                            .map_or(PhpValue::Null, |(_, v)| v.clone()),
                        _ => p,
                    })
                    .collect();
                let mut mine = id_list_of(&list(ids));
                let mut theirs = theirs.clone();
                if ran.truth("unstable") {
                    mine = sorted_ids(mine);
                    theirs = sorted_ids(theirs);
                }
                if mine == theirs {
                    *tally.entry("given the posts").or_default() += 1;
                } else {
                    failed.push(format!(
                        "{}: {} / recorded {}",
                        ran.context,
                        show(&mine),
                        show(&theirs)
                    ));
                }
            }
        }
    });
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    let expected: Tally = [("given the posts", 549), ("not called", 276)]
        .into_iter()
        .collect();
    assert_eq!(tally, expected, "the term meta lazy loader");
}

/// `lazyload_term_meta( $check, $term_id )` and `lazyload_comment_meta( $check, $comment_id )` (L5172, L5187):
/// `_deprecated_function( __METHOD__, '4.5.0' )`, then `check` untouched, as the recording's
/// `compat_query_deprecated` steps answered and noticed.
#[test]
fn deprecated_methods_notice() {
    use speedyspec_wp_query_contracts::QueryRunner;
    let mut replayed = 0;
    for scenario in run_scenarios() {
        for (i, step) in scenario.steps.iter().enumerate() {
            if step["call"] != "compat_query_deprecated" {
                continue;
            }
            let world = RunWorld::seeded();
            let method = step["args"][0].as_str().unwrap();
            let args = support::run::run_arg(&step["args"][1]);
            let check = support::list_values(&args)
                .first()
                .cloned()
                .unwrap_or(PhpValue::Null);
            let id = support::list_values(&args)
                .get(1)
                .cloned()
                .unwrap_or(PhpValue::Null);
            let answer = match method {
                "lazyload_term_meta" => world.runner.lazyload_term_meta(check.clone(), &id),
                "lazyload_comment_meta" => world.runner.lazyload_comment_meta(check.clone(), &id),
                other => panic!("no {other}"),
            }
            .unwrap();
            let report = support::parse::record(&scenario.recorded[i]["returned"]);
            assert_eq!(Some(&answer), field(&report, "returned"), "{method}");
            let notices = support::list_values(field(&report, "notices").unwrap());
            let raised = world.notices.raised.borrow().clone();
            assert_eq!(raised.len(), notices.len(), "{method}");
            for (mine, theirs) in raised.iter().zip(&notices) {
                assert_eq!(mine.0, "deprecated_function");
                assert_eq!(Some(&s(&mine.1)), field(theirs, "deprecated"));
                assert_eq!(
                    Some(&PhpValue::Str(mine.2.clone())),
                    field(theirs, "replacement")
                );
                assert_eq!(Some(&s(&mine.3)), field(theirs, "version"));
            }
            replayed += 1;
        }
    }
    assert_eq!(replayed, 2, "both deprecated methods");
}

/// The contracts' `query_runner_suite` (WordPress 7.2-RC2's statements and answers over the neutral ports and a
/// scripted `wpdb`), against [`QueryRunnerApi`](speedyspec_wp_query::QueryRunnerApi).
#[test]
fn runner_conformance() {
    speedyspec_wp_query_contracts::conformance::query_runner_suite(&support::run::neutral_runner);
}

/// `$is_unfiltered_query && $unfiltered_posts === $this->posts` choosing `update_post_caches()` over
/// `_prime_post_caches()` (L3675-L3682), told from the recording alone: a request `posts_request` left as built,
/// selecting `wp_posts.*`, whose final posts are the request's own (or the cache's), in order and as the same objects
/// (no sticky moved or fetched, no `posts_results`/`the_posts` change, no `the_preview` answer), ends with
/// `update_post_caches()` of those posts; every other step with posts and `cache_results` ends with
/// `_prime_post_caches()` of their IDs. Only the last priming call's kind and posts are checked here: every call's
/// flags, `update_post_caches()`'s post type and the earlier primes are [`port_calls_match_recording`]'s.
#[test]
fn post_caches_by_identity() {
    use support::run::{Answer, own_statement, statements, text_of};
    use support::run_site::PortCall;
    let mut tally = Tally::new();
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|_baselines, _scenario, _world, replay| {
        let Replay::Ran(ran) = replay else {
            return;
        };
        let posts = ran.recorded.prop("posts").map(|v| ran.recorded.resolve(v));
        let Some(final_ids) = posts
            .as_ref()
            .and_then(text_of)
            .and_then(support::run::objects_of)
        else {
            return;
        };
        let cache_results = field(ran.state.query_vars.as_ref().unwrap(), "cache_results")
            .is_some_and(|v| !speedyspec_php_serialize::semantics::is_empty(v));
        if ran.outcome.is_err() || !cache_results || final_ids.1.is_empty() {
            return;
        }
        let filters = ran
            .opts
            .get("filters")
            .map(|f| f.to_string())
            .unwrap_or_default();
        let request_filtered = ["\"posts_request\"", "the_preview\",\"compat"]
            .iter()
            .any(|h| filters.contains(h));
        let selects_all = matches!(
            ran.snapshot("request_at_pre_query"),
            Some(PhpValue::Str(r)) if r.windows(12).any(|w| w == b" wp_posts.*\n")
        );
        // The main request's IDs: what the query cache holds for its key after the step (written by it, or the hit
        // it was answered from); else, uncached, its first posts statement (the stickies' nested one comes after).
        let cache = field(&ran.recorded.report, "cache");
        let cached_ids = || -> Option<Vec<i64>> {
            let ids = text_of(field(field(cache?, "post_queries")?, "posts")?)?;
            Some(
                ids.split_once(':')?
                    .1
                    .split(',')
                    .filter(|i| !i.is_empty())
                    .map(|i| i.parse().unwrap())
                    .collect(),
            )
        };
        let requested: Option<Vec<i64>> = if let Some(ids) = cached_ids() {
            Some(ids)
        } else {
            statements(&ran.recorded.report)
                .into_iter()
                .find(|st| own_statement(&st.sql) && st.sql.windows(9).any(|w| w == b"WHERE 1=1"))
                .and_then(|st| match st.answer {
                    Answer::Ids(ids) | Answer::Posts(ids) => Some(ids),
                    Answer::Digest { count: 0, .. } => Some(Vec::new()),
                    _ => None,
                })
        };
        let expect_update =
            !request_filtered && selects_all && requested.as_ref() == Some(&final_ids.1);
        let last = ran
            .calls
            .iter()
            .rev()
            .map(|(_, c)| c)
            .find(|c| matches!(c, PortCall::Update(..) | PortCall::Prime(..)));
        let ok = match (expect_update, last) {
            (true, Some(PortCall::Update(posts, _, _, _))) => {
                run_posts(posts)
                    == s(&format!(
                        "WP_Post:{}",
                        final_ids
                            .1
                            .iter()
                            .map(i64::to_string)
                            .collect::<Vec<_>>()
                            .join(",")
                    ))
            }
            (false, Some(PortCall::Prime(ids, _, _))) => {
                ids.iter()
                    .map(speedyspec_php_serialize::semantics::to_php_int)
                    .collect::<Vec<_>>()
                    == final_ids.1
            }
            _ => false,
        };
        if ok {
            *tally
                .entry(if expect_update {
                    "update_post_caches"
                } else {
                    "_prime_post_caches"
                })
                .or_default() += 1;
        } else {
            failed.push(format!(
                "{}: expected {}, last call {last:?}",
                ran.context,
                if expect_update {
                    "update_post_caches"
                } else {
                    "_prime_post_caches"
                }
            ));
        }
    });
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    let expected: Tally = [("update_post_caches", 353), ("_prime_post_caches", 94)]
        .into_iter()
        .collect();
    assert_eq!(tally, expected, "the post caches primed");
}

/// The ids of a statement's `IN (…)` after `marker` (`ID IN (`, `post_id IN (`, `tr.object_id IN (`).
fn in_ids(sql: &[u8], marker: &[u8]) -> Option<Vec<i64>> {
    let at = sql.windows(marker.len()).position(|w| w == marker)? + marker.len();
    let end = sql[at..].iter().position(|b| *b == b')')? + at;
    Some(
        String::from_utf8_lossy(&sql[at..end])
            .split(',')
            .map(|i| i.trim().parse().unwrap())
            .collect(),
    )
}

/// The taxonomies `tt.taxonomy IN ('a', 'b')` of a term relationships statement.
fn in_taxonomies(sql: &[u8]) -> Vec<String> {
    let marker = b"tt.taxonomy IN (";
    let Some(at) = sql.windows(marker.len()).position(|w| w == marker) else {
        return Vec::new();
    };
    let at = at + marker.len();
    let end = sql[at..].iter().position(|b| *b == b')').unwrap() + at;
    String::from_utf8_lossy(&sql[at..end])
        .split(", ")
        .map(|t| t.trim_matches('\'').to_owned())
        .collect()
}

/// `get_object_taxonomies( $types )` over the run seed's taxonomies, in registration order.
fn object_taxonomies(types: &[String]) -> Vec<String> {
    let registered: [(&str, &[&str]); 7] = [
        ("category", &["post"]),
        ("post_tag", &["post"]),
        ("nav_menu", &["nav_menu_item"]),
        ("post_format", &["post"]),
        ("testtax", &["post", "attachment"]),
        ("wptests_tax", &["post", "book"]),
        ("noqv", &["post"]),
    ];
    registered
        .iter()
        .filter(|(_, on)| on.iter().any(|t| types.iter().any(|x| x == t)))
        .map(|(t, _)| (*t).to_owned())
        .collect()
}

/// Whether `part` is `whole`'s entries in order (as a set, for an unseeded `RAND()` step's sorted ids).
fn sub_list(part: &[i64], whole: &[i64], unstable: bool) -> bool {
    if unstable {
        return part.iter().all(|i| whole.contains(i));
    }
    let mut it = whole.iter();
    part.iter().all(|p| it.any(|w| w == p))
}

/// Every cache-priming call `get_posts()` made (its own and the stickies' nested one), against RC2 and the
/// recording:
/// - each `_prime_post_caches()` and `update_post_caches()` was given `update_post_term_cache` and
///   `update_post_meta_cache` as the query holds them;
/// - each recorded priming statement among the ports' (`SELECT wp_posts.* … WHERE ID IN`, the `wp_postmeta` and the
///   term relationships `SELECT`s) ran inside a call made at that point of the step, in the order the call primes
///   (`_prime_post_caches()`: posts, meta, terms; `update_post_caches()`: terms, meta): its ids are the call's (in
///   order), the meta and term statements need the call's flag on, and the term statement's taxonomies are those of
///   the call's post types (for `update_post_caches()`, its `$post_type`, or the posts' own types for `any`; for
///   `_prime_post_caches()`, the types of its ids);
/// - a split ID request with ids is followed by `_prime_post_caches()` of exactly those ids, and a query answered by
///   the query cache primes the cached ids before any posts statement runs (after only the comment feed's);
/// - each meta capability the singular checks ask is `edit_post` or `read_post` of the first post.
#[test]
fn port_calls_match_recording() {
    use support::run::{Answer, own_statement, statements, text_of};
    use support::run_site::PortCall;
    let mut tally = Tally::new();
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|_baselines, _scenario, world, replay| {
        let Replay::Ran(ran) = replay else {
            return;
        };
        let unstable = ran.truth("unstable");
        let vars = ran.state.query_vars.clone().unwrap_or(PhpValue::Null);
        let truth = |name: &str| {
            field(&vars, name).is_some_and(|v| !speedyspec_php_serialize::semantics::is_empty(v))
        };
        let flags = (
            truth("update_post_term_cache"),
            truth("update_post_meta_cache"),
        );
        let mut differ: Vec<String> = Vec::new();
        let ints = |values: &[PhpValue]| -> Vec<i64> {
            values
                .iter()
                .map(speedyspec_php_serialize::semantics::to_php_int)
                .collect()
        };
        let post_type_of = |id: i64| {
            support::site::run_posts()
                .into_iter()
                .find(|p| p.id == id)
                .map(|p| p.post_type.to_owned())
        };
        // The calls that prime, with their ids, flags and the post types whose taxonomies they read.
        struct Priming {
            at: usize,
            prime: bool,
            ids: Vec<i64>,
            flags: (bool, bool),
            types: Vec<String>,
        }
        let mut primings: Vec<Priming> = Vec::new();
        for (at, call) in &ran.calls {
            match call {
                PortCall::Prime(ids, terms, meta) => {
                    let ids = ints(ids);
                    let mut types: Vec<String> = Vec::new();
                    for t in ids.iter().filter_map(|i| post_type_of(*i)) {
                        if !types.contains(&t) {
                            types.push(t);
                        }
                    }
                    primings.push(Priming {
                        at: *at,
                        prime: true,
                        ids,
                        flags: (*terms, *meta),
                        types,
                    });
                }
                PortCall::Update(posts, post_type, terms, meta) => {
                    let objects = support::list_values(posts);
                    let prop = |p: &PhpValue, n: &str| match p {
                        PhpValue::Object { properties, .. } => properties
                            .iter()
                            .find(|(k, _)| *k == php_key(n))
                            .map(|(_, v)| v.clone()),
                        _ => None,
                    };
                    let ids: Vec<i64> = objects
                        .iter()
                        .map(|p| {
                            speedyspec_php_serialize::semantics::to_php_int(
                                &prop(p, "ID").unwrap_or(PhpValue::Null),
                            )
                        })
                        .collect();
                    let types = match post_type {
                        PhpValue::Array(items) => items
                            .iter()
                            .map(|(_, v)| {
                                String::from_utf8_lossy(
                                    &speedyspec_php_serialize::semantics::to_php_string(v),
                                )
                                .into_owned()
                            })
                            .collect(),
                        v if speedyspec_php_serialize::semantics::is_empty(v) || *v == s("any") => {
                            let mut types: Vec<String> = Vec::new();
                            for p in &objects {
                                let t = text_of(&prop(p, "post_type").unwrap_or(PhpValue::Null))
                                    .unwrap_or("")
                                    .to_owned();
                                if !types.contains(&t) {
                                    types.push(t);
                                }
                            }
                            types
                        }
                        v => vec![
                            String::from_utf8_lossy(
                                &speedyspec_php_serialize::semantics::to_php_string(v),
                            )
                            .into_owned(),
                        ],
                    };
                    primings.push(Priming {
                        at: *at,
                        prime: false,
                        ids,
                        flags: (*terms, *meta),
                        types,
                    });
                }
                _ => {}
            }
        }
        for p in &primings {
            if p.flags != flags {
                differ.push(format!(
                    "{} given flags {:?}, the query holds {flags:?}",
                    if p.prime {
                        "_prime_post_caches"
                    } else {
                        "update_post_caches"
                    },
                    p.flags
                ));
            }
        }
        // The recorded statements, each with the number of own statements before it.
        let recorded = statements(&ran.recorded.report);
        let mut own_before = 0;
        let mut evidence = 0;
        let mut cursor: Vec<usize> = vec![0; primings.len()];
        for st in &recorded {
            if own_statement(&st.sql) {
                own_before += 1;
                continue;
            }
            let sql = &st.sql;
            let (form, ids) = if sql.starts_with(b"SELECT wp_posts.* FROM wp_posts WHERE ID IN (") {
                (0, in_ids(sql, b"ID IN ("))
            } else if sql.starts_with(
                b"SELECT post_id, meta_key, meta_value FROM wp_postmeta WHERE post_id IN (",
            ) {
                (1, in_ids(sql, b"post_id IN ("))
            } else if sql.starts_with(b"SELECT DISTINCT t.term_id, tr.object_id") {
                (2, in_ids(sql, b"tr.object_id IN ("))
            } else {
                continue;
            };
            let ids = ids.unwrap();
            evidence += 1;
            // The calls at this point of the step, in order; the statement is the first that can hold it, past the
            // forms each already holds (a call primes posts, then meta, then terms).
            // The rank of the form in the call's order.
            let rank = |p: &Priming| match (p.prime, form) {
                (true, f) => f,
                (false, 2) => 0,
                (false, _) => 1,
            };
            let owner = primings.iter().enumerate().find(|(c, p)| {
                p.at == own_before
                    && cursor[*c] <= rank(p)
                    && (form != 0 || p.prime)
                    && sub_list(&ids, &p.ids, unstable)
                    && (form != 1 || p.flags.1)
                    && (form != 2 || p.flags.0)
            });
            match owner {
                Some((c, p)) => {
                    if form == 2 && in_taxonomies(sql) != object_taxonomies(&p.types) {
                        differ.push(format!(
                            "term statement's taxonomies {:?} / the call's types {:?}",
                            in_taxonomies(sql),
                            p.types
                        ));
                    }
                    // Earlier calls at this point are done.
                    for earlier in cursor.iter_mut().take(c) {
                        *earlier = usize::MAX;
                    }
                    cursor[c] = rank(p) + 1;
                }
                None => differ.push(format!(
                    "no priming call holds {}",
                    String::from_utf8_lossy(sql)
                )),
            }
        }
        // The split ID requests with ids, and a cache hit, prime their ids.
        let pre = ran.snapshot("request_at_pre_query").cloned();
        let mut at = 0;
        for st in &recorded {
            if !own_statement(&st.sql) {
                continue;
            }
            at += 1;
            let has = |needle: &[u8]| st.sql.windows(needle.len()).any(|w| w == needle);
            let id_request = has(b"wp_posts.ID\n\t\t\t\t\t FROM") && !has(b"post_parent");
            let main_ids_mode = matches!(&pre, Some(PhpValue::Str(p)) if {
                use speedyspec_wp_query_contracts::SqlText;
                let sent = support::run::RecorderSqlText.remove_placeholder_escape(p).unwrap();
                sent == st.sql || matches_with_markers(&sent, &st.sql)
            });
            if let (true, false, Answer::Ids(ids)) = (id_request, main_ids_mode, &st.answer)
                && !ids.is_empty()
            {
                let primed = primings.iter().any(|p| {
                    p.prime
                        && (p.at == at || p.at == at + 1)
                        && (p.ids == *ids || (unstable && sub_list(ids, &p.ids, true)))
                });
                if primed {
                    *tally.entry("split prime").or_default() += 1;
                } else {
                    differ.push(format!("no _prime_post_caches( {ids:?} ) after the split"));
                }
            }
        }
        let filters = ran
            .opts
            .get("filters")
            .map(|f| f.to_string())
            .unwrap_or_default();
        let fields = field(&vars, "fields").and_then(text_of).unwrap_or("");
        let cached = field(&ran.recorded.report, "cache")
            .and_then(|c| field(c, "post_queries"))
            .and_then(|p| field(p, "posts"))
            .and_then(text_of)
            .and_then(|t| t.split_once(':').map(|(_, ids)| ids.to_owned()));
        let sent = |v: &Option<PhpValue>| match v {
            Some(PhpValue::Str(r)) => {
                use speedyspec_wp_query_contracts::SqlText;
                Some(
                    support::run::RecorderSqlText
                        .remove_placeholder_escape(r)
                        .unwrap(),
                )
            }
            _ => None,
        };
        let (pre_sent, final_sent) = (sent(&pre), sent(&ran.state.request));
        let main_ran = recorded.iter().any(|st| {
            own_statement(&st.sql)
                && [&pre_sent, &final_sent].iter().any(|r| {
                    r.as_ref()
                        .is_some_and(|r| *r == st.sql || matches_with_markers(r, &st.sql))
                })
        });
        if let Some(ids) = cached
            && !ids.is_empty()
            && !main_ran
            && !matches!(fields, "ids" | "id=>parent")
            && !filters.contains("posts_pre_query")
            && ran.outcome.is_ok()
        {
            let ids: Vec<i64> = ids.split(',').map(|i| i.parse().unwrap()).collect();
            // Only a comment feed's statements run before the cache read (a singular feed's run after it).
            let before = recorded
                .iter()
                .filter(|st| own_statement(&st.sql))
                .take_while(|st| st.sql.windows(16).any(|w| w == b"comment_ID FROM "))
                .count();
            if primings
                .iter()
                .any(|p| p.prime && p.at <= before && p.ids == ids)
            {
                *tally.entry("cache hit prime").or_default() += 1;
            } else {
                differ.push(format!("no _prime_post_caches( {ids:?} ) of the cache hit"));
            }
        }
        // The singular checks' meta capabilities, of the first post the request gave (`the_preview` may replace it
        // after them).
        let requested_first = recorded
            .iter()
            .find(|st| own_statement(&st.sql) && st.sql.windows(9).any(|w| w == b"WHERE 1=1"))
            .and_then(|st| match &st.answer {
                Answer::Ids(ids) | Answer::Posts(ids) => ids.first().copied(),
                _ => None,
            });
        let _ = world;
        for (cap, args) in &ran.checks {
            let id_ok = args.len() == 1
                && requested_first.is_none_or(|id| {
                    speedyspec_php_serialize::semantics::to_php_int(&args[0]) == id
                });
            if !matches!(cap.as_str(), "edit_post" | "read_post") || !id_ok {
                differ.push(format!("current_user_can( {cap}, {args:?} )"));
            }
        }
        if differ.is_empty() {
            *tally.entry("steps").or_default() += 1;
            *tally.entry("priming calls").or_default() += primings.len();
            *tally
                .entry("priming statements tied to a call")
                .or_default() += evidence;
            *tally.entry("capability checks").or_default() += ran.checks.len();
        } else {
            failed.push(format!("{}: {}", ran.context, differ.join("; ")));
        }
    });
    assert!(
        failed.is_empty(),
        "{} steps differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
    let expected: Tally = [
        ("steps", 825),
        ("priming calls", 1022),
        ("priming statements tied to a call", 760),
        ("split prime", 290),
        ("cache hit prime", 166),
        ("capability checks", 113),
    ]
    .into_iter()
    .collect();
    assert_eq!(tally, expected, "the ports' calls");
}

/// A `posts_request` filter that empties the request: `wpdb::get_results( '' )` answers null without running it, so
/// `set_found_posts()` goes on past its empty-array return and fires `found_posts` for `fields` `''`, and
/// `id=>parent`'s `count( $this->posts )` is `count( null )`'s `TypeError`.
#[test]
fn empty_request_results_are_null() {
    let world = RunWorld::new();
    let hooks = &world.parse.hooks;
    hooks
        .add_filter(
            &HookName::from("posts_request"),
            Callback::rust("empty_request", |_args: &[HookValue]| {
                Ok::<HookValue, HookError>(HookValue::Str(String::new()))
            }),
            &HookValue::Int(10),
            1,
        )
        .unwrap();
    let found: Rc<RefCell<Vec<PhpValue>>> = Rc::default();
    let noted = found.clone();
    hooks
        .add_filter(
            &HookName::from("found_posts"),
            Callback::rust("note_found_posts", move |args: &[HookValue]| {
                noted.borrow_mut().push(from_hook_value(&args[0]).unwrap());
                Ok::<HookValue, HookError>(args[0].clone())
            }),
            &HookValue::Int(10),
            1,
        )
        .unwrap();
    let this = world.runner.native(owner()).exposed(&*world.parse.object);

    let mut state = given(&world, assoc(vec![("posts_per_page", PhpValue::Int(-1))]));
    world
        .runner
        .get_posts_with(&this, &mut state)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        *found.borrow(),
        vec![PhpValue::Int(0)],
        "found_posts fires once, with the count of null"
    );

    let mut state = given(
        &world,
        assoc(vec![
            ("posts_per_page", PhpValue::Int(-1)),
            ("fields", s("id=>parent")),
            // `generate_cache_key()` drops `fields`: the first run's entry would answer this one.
            ("cache_results", PhpValue::Bool(false)),
        ]),
    );
    let error = world.runner.get_posts_with(&this, &mut state).unwrap_err();
    assert!(
        matches!(
            &error,
            QueryError::Type(m)
                if m == "count(): Argument #1 ($value) must be of type Countable|array, null given"
        ),
        "{error}"
    );
}
