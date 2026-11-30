//! `WP_Query`'s run side against WordPress 7.2-RC2 and PHP 8.5: the query cache key replayed from compat/query-run
//! (`generate_cache_key()`'s `( $args, $sql )` as each step gave it, and the key it made), the PHP builtins
//! `get_posts()` needs against the static PHP's own answers (`tests/fixtures/*.json`, written by the checked-in
//! generators beside them), `wp_filter_object_list()` over the seed's registries, the salted query cache over the
//! object-cache double, the fail-closed `sanitize_title_for_query()` neutral, and the aliased query vars
//! `parse_search()` refreshes after `post_search_columns`.
//!
//! The full `get_posts()` replays come with the tasks that port it.

mod support;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};
use speedyspec_wp_hooks_contracts::{Callback, HookError, HookName, HookValue};
use speedyspec_wp_posts_contracts::{PostStatusName, PostStatusObject, PostType, PostTypeName};
use speedyspec_wp_query::php_builtins::{QueryCache, call, get_post_stati, get_post_types};
use speedyspec_wp_query::{VarsRef, sanitize_title_for_query_neutral};
use speedyspec_wp_query_contracts::{QueryError, QueryState};
use support::parse::{TestObject, arg, field, owner};
use support::run::{
    CacheCall, FrozenClock, Recorded, RecordingCache, RunWorld, run_baselines, run_scenarios,
};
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
