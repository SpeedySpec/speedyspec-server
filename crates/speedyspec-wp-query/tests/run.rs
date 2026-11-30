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
    CacheCall, FrozenClock, HookEntry, Recorded, RecordingCache, RunWorld, Seen, run_baselines,
    run_scenarios,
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
        (801, NO_KEY_STEPS, 1),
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

/// `mine` matches `recorded` where `mine` holds the tax query's markers (`TAX_JOIN`, `TAX_WHERE`) for the SQL the
/// taxonomy port owns: the literal bytes between the markers match in order, and each marker's span in the recording
/// is `WP_Tax_Query`'s, as [`matches_around`] checks one.
fn matches_with_markers(mine: &[u8], recorded: &[u8]) -> bool {
    let markers = [TAX_JOIN_MARKER.as_bytes(), TAX_WHERE_MARKER.as_bytes()];
    let next_marker = |from: usize| -> Option<(usize, usize)> {
        markers
            .iter()
            .enumerate()
            .filter_map(|(m, token)| {
                mine[from..]
                    .windows(token.len())
                    .position(|w| w == *token)
                    .map(|at| (from + at, m))
            })
            .min()
    };
    let Some((first, _)) = next_marker(0) else {
        return mine == recorded;
    };
    if !recorded.starts_with(&mine[..first]) {
        return false;
    }
    let (mut at_mine, mut at_recorded) = (first, first);
    while let Some((marker_at, m)) = next_marker(at_mine) {
        let after = marker_at + markers[m].len();
        let literal_end = next_marker(after).map_or(mine.len(), |(next, _)| next);
        let literal = &mine[after..literal_end];
        let rest = &recorded[at_recorded..];
        let last = literal_end == mine.len();
        let found = if last {
            rest.ends_with(literal).then(|| rest.len() - literal.len())
        } else {
            (0..=rest.len().saturating_sub(literal.len()))
                .find(|&i| rest[i..].starts_with(literal) && span_is(m, &rest[..i]))
        };
        let Some(span_end) = found else {
            return false;
        };
        if !span_is(m, &rest[..span_end]) {
            return false;
        }
        at_recorded += span_end + literal.len();
        at_mine = literal_end;
        if last {
            return at_recorded == recorded.len();
        }
    }
    unreachable!("the last literal ends the walk")
}

/// Whether `span` is what `WP_Tax_Query` gives for marker `m` (0 the join, 1 the where).
fn span_is(m: usize, span: &[u8]) -> bool {
    if m == 1 {
        [b" AND ( \n".as_slice(), b" AND 0 = 1"]
            .iter()
            .any(|s| span.starts_with(s))
    } else {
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

/// The tax query's `join` marker (`support::run_site::TAX_JOIN`).
const TAX_JOIN_MARKER: &str = support::run_site::TAX_JOIN;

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
/// recorder in Rust, so a step that never fires one (`suppress_filters`, a throw) matches by its absence. Where
/// nothing after the request can change them (no filter, override or `then`), the flags and
/// `query_vars_changed`/`query_vars_hash` are compared with the step's final state.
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
        let opts = &ran.opts;
        let quiet = ["filters", "override", "then"]
            .iter()
            .all(|k| opts.get(*k).is_none());
        if quiet {
            let recorded = &ran.recorded;
            // The recorded flags are exactly what L3510-L3512 leave.
            let flipped = [
                ("is_page", false),
                ("is_single", true),
                ("is_attachment", true),
            ]
            .iter()
            .all(|(n, v)| recorded.prop(n) == Some(&PhpValue::Bool(*v)));
            for (name, value) in &support::parse::reported(&ran.state) {
                let compared = name.starts_with("is_")
                    || matches!(name.as_str(), "query_vars_changed" | "query_vars_hash");
                let later = (flipped
                    && matches!(name.as_str(), "is_page" | "is_single" | "is_attachment"))
                    || (name == "is_preview" && recorded.prop(name) == Some(&PhpValue::Bool(true)));
                if compared && !later && recorded.prop(name) != Some(value) {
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
        ("replayed", 780),
        ("state compared", 652),
        ("reuse", 37),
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

/// Every step's `$this->request` when `posts_pre_query` would fire (after `posts_request`), byte for byte against
/// the recorder's `snapshots.request_at_pre_query` (kept at `PHP_INT_MIN` on `posts_pre_query`; the final `request`
/// differs after a split), the tax query's SQL a checked wildcard; and every recorded comment-feed statement ran.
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
        match (&theirs, &ran.outcome) {
            (None, Err(_)) => {
                *tally.entry("threw before posts_pre_query").or_default() += 1;
            }
            (None, Ok(_)) => failed.push(format!(
                "{}: the recording never reached posts_pre_query, the port did",
                ran.context
            )),
            (Some(_), Err(e)) => failed.push(format!("{}: {e}", ran.context)),
            (Some(theirs), Ok(_)) => {
                let mine = ran.state.request.clone().unwrap_or(PhpValue::Null);
                let same = match (&mine, theirs) {
                    (PhpValue::Str(m), PhpValue::Str(t)) => matches_with_markers(m, t),
                    (m, t) => support::parse::plain(m) == *t,
                };
                if !same {
                    failed.push(format!(
                        "{} ({}):\n    mine     {}\n    recorded {}",
                        ran.context,
                        show(&ran.args),
                        show(&mine),
                        show(theirs)
                    ));
                } else if !ran.mismatched.is_empty() {
                    failed.push(format!(
                        "{}: comment statements differ: {:?}",
                        ran.context,
                        ran.mismatched
                            .iter()
                            .map(|(m, t)| format!(
                                "\n    mine     {}\n    recorded {:?}",
                                String::from_utf8_lossy(m),
                                t.as_ref().map(|t| String::from_utf8_lossy(t).into_owned())
                            ))
                            .collect::<Vec<_>>()
                    ));
                } else if ran.feed_before_request() && !ran.unrun.is_empty() {
                    failed.push(format!(
                        "{}: comment statements never run: {:?}",
                        ran.context,
                        ran.unrun
                            .iter()
                            .map(|s| String::from_utf8_lossy(s).into_owned())
                            .collect::<Vec<_>>()
                    ));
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
        ("replayed", 786),
        ("reuse", 37),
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

/// `compat_run_posts()` of the posts (or comments) a query holds: a list of `WP_Post`s as `"WP_Post:<ids>"` (of
/// `WP_Comment`s as `"WP_Comment:<ids>"`), else plain.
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
    support::parse::plain(value)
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

/// The hooks only Task 6 fires (`posts_pre_query` on).
const AFTER_REQUEST: [&str; 8] = [
    "posts_pre_query",
    "split_the_query",
    "posts_request_ids",
    "posts_results",
    "the_preview",
    "the_posts",
    "found_posts_query",
    "found_posts",
];

/// Whether the recording's first entry past ours is one Task 6 fires first after the request: a hook only it fires,
/// another query's (the stickies' nested `get_posts()`), a singular comment feed's `comment_feed_*` (L3555-L3577),
/// a `get_meta_sql` that is not the posts' meta query (the term meta Task 6 primes), or a `wp_cache_set_last_changed`
/// for `posts` or `terms` (the query cache's salt), or for `comment` in a singular comment feed.
fn fired_after_request(next: &PhpValue, ran: &Ran) -> bool {
    let text = |name: &str| field(next, name).and_then(support::run::text_of);
    let arg = |i: i64| {
        field(next, "args")
            .and_then(|a| match a {
                PhpValue::Array(items) => items
                    .iter()
                    .find(|(k, _)| *k == PhpKey::Int(i))
                    .map(|(_, v)| v),
                _ => None,
            })
            .and_then(support::run::text_of)
    };
    let flags = &ran.state.flags;
    let on = |f: &Option<PhpValue>| f.as_ref() == Some(&PhpValue::Bool(true));
    let singular_feed = on(&flags.is_comment_feed) && on(&flags.is_singular);
    if text("query") == Some("other") {
        return true;
    }
    let hook = text("hook").or_else(|| text("all")).unwrap_or("");
    match hook {
        _ if AFTER_REQUEST.contains(&hook) => true,
        "comment_feed_join"
        | "comment_feed_where"
        | "comment_feed_groupby"
        | "comment_feed_orderby"
        | "comment_feed_limits" => singular_feed,
        "get_meta_sql" => arg(2) != Some("post"),
        "wp_cache_set_last_changed" => arg(0) != Some("comment") || singular_feed,
        _ => false,
    }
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
/// `compat_global_mark()` reports, and `hooks-all`'s `all`), from the first through `posts_request`, against the same
/// recorders in Rust: each hook's name, order, arguments (the pieces, and `$this` as the object held it, field by
/// field) and answer, with `suppress_filters` false and true. The recording's entries after ours must start with a
/// hook Task 6 fires.
#[test]
fn filter_chain_matches_recording() {
    let mut tally = Tally::new();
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
        for (i, mine) in ran.hooks.iter().enumerate() {
            let Some(recorded) = theirs.get(i) else {
                differ = Some(format!("entry {i}: mine {mine:?}, none recorded"));
                break;
            };
            if let Err(e) = same_entry(baselines, recorded, mine, &mut previous) {
                differ = Some(format!("entry {i}: {e}"));
                break;
            }
        }
        if differ.is_none()
            && let Some(next) = theirs.get(ran.hooks.len())
            && (ran.outcome.is_err() || !fired_after_request(next, &ran))
        {
            differ = Some(format!(
                "entry {}: recorded {}, mine none",
                ran.hooks.len(),
                show(next)
            ));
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
                *tally.entry("entries compared").or_default() += ran.hooks.len();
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
        ("entries compared", 269),
    ]
    .into_iter()
    .collect();
    assert_eq!(tally, expected, "the hooks steps replayed");
}

/// The comment feed of a query that is not singular, in both shapes (the front's, and an archive's or a search's
/// with the posts' `JOIN` and `WHERE`): every recorded comment `SELECT` ran with its bytes (the wpdb double asserts
/// them), the `comment-queries` entry at `comment_feed:<md5>` holds the recorded IDs under the `comment:posts`
/// salt, and `$this->comments` and `comment_count` are the recorded ones.
#[test]
fn comment_feed_request_matches() {
    use support::run::{id_list, text_of};
    let mut tally = Tally::new();
    let mut failed: Vec<String> = Vec::new();
    replay_corpus(|_baselines, _scenario, world, replay| {
        let Replay::Ran(ran) = replay else {
            return;
        };
        if !ran.feed_before_request() || ran.outcome.is_err() {
            return;
        }
        let flags = &ran.state.flags;
        let on = |f: &Option<PhpValue>| f.as_ref().is_some_and(|v| *v == PhpValue::Bool(true));
        let shape = if on(&flags.is_archive) || on(&flags.is_search) {
            "archive or search"
        } else {
            "home"
        };
        let mut differ = Vec::new();
        if !ran.unrun.is_empty() || !ran.mismatched.is_empty() {
            differ.push(format!(
                "comment statements: never run {:?}, unscripted or different {:?}",
                ran.unrun.len(),
                ran.mismatched.len()
            ));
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
            let held = world.cache.held("comment-queries", key);
            let Some(held) = held else {
                // A singular feed's entry (salt `comment` alone), written by Task 6.
                if text_of(field(entry, "salt").unwrap()) != Some("comment") {
                    differ.push(format!("no comment-queries entry at {key}"));
                }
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
    let expected: Tally = [("home", 19), ("archive or search", 8)]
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
        let mine = ran.state.request.clone();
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
