//! query.php's old-slug redirect and random-content functions against WordPress 7.2-RC2's recording
//! (compat/query-functions) and PHP 8.5's CLI.

mod support;

use std::collections::BTreeMap;

use speedyspec_php_serialize::{PhpValue, to_hook_value};
use speedyspec_wp_query::php_builtins::call;
use speedyspec_wp_query_contracts::QueryState;
use support::fn_replay::{FnCheck, FnGroup, replay_functions};
use support::fn_site::FnWorld;
use support::run::CacheCall;
use support::site::SiteStrings;
use support::{assoc, s};

/// The replayed steps of `group`: each must match, and exactly `replayed` of them run (so a step that starts being
/// skipped fails the test); the skips are tallied by reason and printed.
fn assert_group(group: FnGroup, replayed: usize) {
    let checks: Vec<FnCheck> = replay_functions(group);
    let mut skips: BTreeMap<&str, usize> = BTreeMap::new();
    let mut failed = Vec::new();
    let (mut ran, mut statements) = (0, 0);
    for check in &checks {
        statements += check.statements;
        match &check.outcome {
            Err(reason) => *skips.entry(reason).or_default() += 1,
            Ok(differences) => {
                ran += 1;
                if !differences.is_empty() {
                    failed.push(format!(
                        "{}:\n  {}",
                        check.context,
                        differences.join("\n  ")
                    ));
                }
            }
        }
    }
    eprintln!(
        "{group:?}: {} steps, {ran} replayed, {} skipped, {statements} port statements passed over",
        checks.len(),
        checks.len() - ran
    );
    for (reason, n) in &skips {
        eprintln!("  skipped {n}: {reason}");
    }
    assert!(
        failed.is_empty(),
        "{} of {ran} steps differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
    assert_eq!(ran, replayed, "the {group:?} steps replayed");
}

// ---- Task 4: wp_old_slug_redirect() ----

#[test]
fn old_slug_matches_recording() {
    assert_group(FnGroup::OldSlug, 61);
}

/// `_find_post_by_old_slug()`'s cache key is `find_post_by_old_slug:` and the md5 of the prepared statement, byte
/// for byte as PHP's `md5()` makes it: the recording's key for `old-five`, and the key the Rust side reads for a
/// dated lookup equal to the md5 of the statement it ran.
#[test]
fn old_slug_cache_key_bytes() {
    let world = FnWorld::new();
    let query_vars = |pairs: Vec<(&str, PhpValue)>| QueryState {
        query_vars: Some(assoc(pairs)),
        ..QueryState::default()
    };
    let this = world.loop_api.native(to_hook_value(&s("q")));
    let cases = [
        (
            query_vars(vec![("name", s("old-five"))]),
            "SELECT post_id FROM wp_postmeta, wp_posts WHERE ID = post_id AND post_type = 'post' AND meta_key = '_wp_old_slug' AND meta_value = 'old-five'",
            Some("find_post_by_old_slug:55205873a0790c20c6005a73ffe5cbeb"),
        ),
        (
            query_vars(vec![
                ("name", s("foo-bar")),
                ("year", PhpValue::Int(2016)),
                ("monthnum", s("12")),
                ("day", PhpValue::Int(4)),
            ]),
            "SELECT post_id FROM wp_postmeta, wp_posts WHERE ID = post_id AND post_type = 'post' AND meta_key = '_wp_old_slug' AND meta_value = 'foo-bar' AND YEAR(post_date) = 2016 AND MONTH(post_date) = 12 AND DAYOFMONTH(post_date) = 4",
            Some("find_post_by_old_slug:1197e3ba1a2c249472ac099c337b998c"),
        ),
        (
            query_vars(vec![("name", s("it's \"quoted\""))]),
            "SELECT post_id FROM wp_postmeta, wp_posts WHERE ID = post_id AND post_type = 'post' AND meta_key = '_wp_old_slug' AND meta_value = 'it\\'s \\\"quoted\\\"'",
            None,
        ),
    ];
    for (mut state, sql, recorded) in cases {
        world.wpdb.expect(Vec::new());
        world.cache.take_calls();
        let id = world
            .redirect
            .find_post_by_old_slug(Some((&this, &mut state)), &s("post"))
            .unwrap();
        assert_eq!(id, 0);
        let ran = world.wpdb.ran.borrow().clone();
        assert_eq!(ran, vec![sql.as_bytes().to_vec()], "the statement's bytes");
        let md5 = call(&SiteStrings, "md5", &[PhpValue::Str(ran[0].clone())]).unwrap();
        let PhpValue::Str(md5) = md5 else {
            unreachable!()
        };
        let key = format!("find_post_by_old_slug:{}", String::from_utf8(md5).unwrap());
        if let Some(recorded) = recorded {
            assert_eq!(key, recorded, "PHP's md5 of the statement");
        }
        let read: Vec<String> = world
            .cache
            .take_calls()
            .into_iter()
            .filter_map(|c| match c {
                CacheCall::Get { group, key } if group == "post-queries" => Some(key),
                _ => None,
            })
            .collect();
        assert_eq!(read, vec![key.clone()], "the key read");
        let stored = world.cache.held("post-queries", &key).expect("stored");
        assert_eq!(
            support::parse::field(&stored, "data"),
            Some(&PhpValue::Int(0)),
            "the answer stored"
        );
    }
}

// ---- Task 5: random content ----

#[test]
fn random_content_matches_recording() {
    assert_group(FnGroup::Random, 299);
}

/// A checked-in fixture's cases, PHP 8.5's.
fn fixture(name: &str) -> Vec<serde_json::Value> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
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

/// `_wp_random_content_sample_clause()` against PHP 8.5 on 600 seeded lists of odd ids (`intval()` of each: floats
/// past the int range wrap, `NAN` and `INF` are 0, strings read their leading number, arrays are 0 or 1, objects 1),
/// and the typed parameter's `TypeError` for anything that is not an array.
#[test]
fn sample_clause_bytes() {
    let cases = fixture("sample_clause");
    assert!(cases.len() >= 500, "{} cases", cases.len());
    let world = FnWorld::new();
    let mut errors = 0;
    for case in &cases {
        let ids = support::parse::arg(&case["ids"]);
        let clause = world.random_content.sample_clause(&ids);
        match case.get("error") {
            Some(error) => {
                errors += 1;
                assert_eq!(error.as_str(), Some("TypeError"), "{case}");
                let message = case["message"].as_str().unwrap();
                assert!(
                    matches!(&clause, Err(speedyspec_wp_query_contracts::QueryError::Type(m)) if m == message),
                    "{case}: {clause:?}"
                );
            }
            None => assert_eq!(
                String::from_utf8(clause.unwrap()).unwrap(),
                case["clause"].as_str().unwrap(),
                "{case}"
            ),
        }
    }
    assert!(errors > 0 && errors < cases.len());
}

/// PHP 8.5's `shuffle()` over `mt_srand( $seed )`'s MT19937, as the pool shuffles its IDs: 520 seeded cases of two
/// shuffles in a row (lists of 0 to 1200 values), then `mt_rand()`, `mt_rand( 1, 7 )` and three wide `mt_rand()`s whose
/// draws the bias check rejects about a third of the time, each equal to the CLI's.
#[test]
fn shuffle_matches_php_cli() {
    use speedyspec_wp_query::php_builtins::Mt19937;
    let cases = fixture("shuffle");
    assert!(cases.len() >= 500, "{} cases", cases.len());
    let mut long = 0;
    for case in &cases {
        let mut mt = Mt19937::new(case["seed"].as_i64().unwrap());
        for shuffled in case["shuffled"].as_array().unwrap() {
            let want: Vec<i64> = shuffled
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap())
                .collect();
            let mut got: Vec<i64> = (1..=want.len() as i64).collect();
            mt.shuffle(&mut got);
            assert_eq!(got, want, "seed {}", case["seed"]);
            long += usize::from(want.len() >= 900);
        }
        let after = case["after"].as_array().unwrap();
        assert_eq!(
            mt.mt_rand(),
            after[0].as_i64().unwrap(),
            "seed {}",
            case["seed"]
        );
        assert_eq!(
            mt.range(1, 7),
            after[1].as_i64().unwrap(),
            "seed {}",
            case["seed"]
        );
        assert_eq!(after.len(), 5);
        for wide in &after[2..] {
            assert_eq!(
                mt.range(0, 3_000_000_000),
                wide.as_i64().unwrap(),
                "seed {}",
                case["seed"]
            );
        }
    }
    assert!(long > 0, "a list past 624 draws reloads the state");
}

/// The pool `wp_random_content_posts_pre_query()` keeps, in each state RC2 handles (L1689-L1783), on a random-content
/// main query for `post` whose sample is posts 3 and 5 (the request holds its clause once), with `max_post_id` 20 so
/// a resample is `range( 1, 20 )`:
/// - fresh with an eligible post: that post, no statement;
/// - fresh and empty: `array()`, no statement;
/// - stale, unlocked, the samples finding nothing: three lookups, then the new pool (the clause `1=1`, the password
///   clause removed, `ORDER BY RAND() LIMIT 1000`), kept for ten minutes, the lock released;
/// - stale and locked: three lookups, then the stale pool's post, no new pool;
/// - none, the new pool finding no eligible post and not full: `array()`, and the pool kept empty;
/// - a request without the sample's clause: one lookup and `array()`, no pool.
#[test]
fn pool_states() {
    use speedyspec_php_serialize::from_hook_value;
    use speedyspec_wp_hooks_contracts::HookValue;
    use speedyspec_wp_object_cache_contracts::ObjectCache;
    use support::list;

    const REQUEST: &str = "SELECT   wp_posts.ID FROM wp_posts WHERE 1=1  AND wp_posts.post_password = '' AND wp_posts.post_type = 'post' AND wp_posts.ID IN (3,5) ";
    let resample = REQUEST.replace(
        "IN (3,5)",
        &format!(
            "IN ({})",
            (1..=20)
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(",")
        ),
    );
    let pool_sql = format!(
        "{} ORDER BY RAND() LIMIT 1000",
        REQUEST
            .replace("wp_posts.ID IN (3,5)", "1=1")
            .replace(" AND wp_posts.post_password = ''", "")
    );
    let key = {
        let md5 = call(
            &SiteStrings,
            "md5",
            &[s(&REQUEST.replace("wp_posts.ID IN (3,5)", ""))],
        )
        .unwrap();
        let PhpValue::Str(md5) = md5 else {
            unreachable!()
        };
        format!("pool:{}", String::from_utf8(md5).unwrap())
    };
    let group = HookValue::Str("random-content".into());
    let ids = |v: &[i64]| list(v.iter().map(|i| PhpValue::Int(*i)).collect());
    let pool = |post_ids: &[i64], expires: i64| {
        assoc(vec![
            ("post_ids", ids(post_ids)),
            ("expires", PhpValue::Int(expires)),
        ])
    };
    let answered = |id: Option<i64>| id.map_or(list(vec![]), |id| s(&format!("WP_Post:{id}")));
    struct Case {
        name: &'static str,
        request: String,
        cached: Option<PhpValue>,
        locked: bool,
        answers: Vec<(String, Vec<i64>)>,
        ran: Vec<String>,
        answer: Option<i64>,
        pool_after: Option<PhpValue>,
        lock_after: bool,
        /// The keys the call sets or adds, with their expiries.
        writes: Vec<(String, i64)>,
    }
    let world = FnWorld::new();
    let now = world.clock.now.get();
    let cases = vec![
        Case {
            name: "fresh",
            request: REQUEST.into(),
            cached: Some(pool(&[5], now + 100)),
            locked: false,
            answers: vec![],
            ran: vec![],
            answer: Some(5),
            pool_after: Some(pool(&[5], now + 100)),
            lock_after: false,
            writes: vec![],
        },
        Case {
            name: "fresh and empty",
            request: REQUEST.into(),
            cached: Some(pool(&[], now + 100)),
            locked: false,
            answers: vec![],
            ran: vec![],
            answer: None,
            pool_after: Some(pool(&[], now + 100)),
            lock_after: false,
            writes: vec![],
        },
        Case {
            name: "stale",
            request: REQUEST.into(),
            cached: Some(pool(&[5], now - 1)),
            locked: false,
            answers: vec![(pool_sql.clone(), vec![94, 3])],
            ran: vec![
                REQUEST.into(),
                resample.clone(),
                resample.clone(),
                pool_sql.clone(),
            ],
            answer: Some(3),
            pool_after: Some(pool(&[94, 3], now + 600)),
            lock_after: false,
            writes: vec![(format!("{key}:lock"), 60), (key.clone(), 3600)],
        },
        Case {
            name: "stale and locked",
            request: REQUEST.into(),
            cached: Some(pool(&[5], now - 1)),
            locked: true,
            answers: vec![],
            ran: vec![REQUEST.into(), resample.clone(), resample.clone()],
            answer: Some(5),
            pool_after: Some(pool(&[5], now - 1)),
            lock_after: true,
            writes: vec![(format!("{key}:lock"), 60)],
        },
        Case {
            name: "none, nothing eligible",
            request: REQUEST.into(),
            cached: None,
            locked: false,
            answers: vec![(pool_sql.clone(), vec![94, 95])],
            ran: vec![
                REQUEST.into(),
                resample.clone(),
                resample.clone(),
                pool_sql.clone(),
            ],
            answer: None,
            pool_after: Some(pool(&[], now + 600)),
            lock_after: false,
            writes: vec![(format!("{key}:lock"), 60), (key.clone(), 3600)],
        },
        Case {
            name: "cannot resample",
            request: REQUEST.replace("wp_posts.ID IN (3,5)", "1=1"),
            cached: None,
            locked: false,
            answers: vec![],
            ran: vec![REQUEST.replace("wp_posts.ID IN (3,5)", "1=1")],
            answer: None,
            pool_after: None,
            lock_after: false,
            writes: vec![],
        },
    ];
    for case in cases {
        world.cache.flush();
        world
            .cache
            .set(
                &HookValue::Str("max_post_id".into()),
                HookValue::Int(20),
                &group,
                0,
            )
            .unwrap();
        if let Some(cached) = &case.cached {
            world
                .cache
                .set(
                    &HookValue::Str(key.clone()),
                    to_hook_value(cached),
                    &group,
                    0,
                )
                .unwrap();
        }
        if case.locked {
            world
                .cache
                .set(
                    &HookValue::Str(format!("{key}:lock")),
                    HookValue::Int(1),
                    &group,
                    0,
                )
                .unwrap();
        }
        world.wpdb.expect(
            case.answers
                .iter()
                .map(|(sql, ids)| support::run::Statement {
                    sql: sql.as_bytes().to_vec(),
                    answer: support::run::Answer::Ids(ids.clone()),
                    unstable: false,
                })
                .collect(),
        );
        world.cache.expiries.borrow_mut().clear();
        world.random.reset(20_261_201);
        *world.request.method.borrow_mut() = Some(b"GET".to_vec());
        *world.request.main.borrow_mut() = HookValue::Str("main".into());
        let this = world.loop_api.native(HookValue::Str("main".into()));
        let mut state = QueryState {
            query_vars: Some(assoc(vec![
                ("post_type", list(vec![s("post")])),
                ("random_sample_ids", ids(&[3, 5])),
            ])),
            request: Some(s(&case.request)),
            ..QueryState::default()
        };
        state.flags.is_random = Some(true);
        let answer = world
            .random_content
            .posts_pre_query(PhpValue::Null, &this, &mut state)
            .unwrap();
        assert_eq!(
            support::loop_replay::base_plain(&answer),
            answered(case.answer),
            "{}: the answer",
            case.name
        );
        let ran: Vec<String> = world
            .wpdb
            .ran
            .borrow()
            .iter()
            .map(|q| String::from_utf8_lossy(q).into_owned())
            .collect();
        assert_eq!(ran, case.ran, "{}: the statements", case.name);
        let held = world
            .cache
            .peek(&HookValue::Str(key.clone()), &group)
            .map(|v| from_hook_value(&v).unwrap());
        assert_eq!(held, case.pool_after, "{}: the pool", case.name);
        assert_eq!(
            world
                .cache
                .peek(&HookValue::Str(format!("{key}:lock")), &group)
                .is_some(),
            case.lock_after,
            "{}: the lock",
            case.name
        );
        let writes: Vec<(String, i64)> = world
            .cache
            .expiries
            .borrow()
            .iter()
            .map(|(_, k, e)| (k.clone(), *e))
            .collect();
        assert_eq!(
            writes, case.writes,
            "{}: the writes and their expiries",
            case.name
        );
    }
    // `max_post_id` is read from the table where it is not cached, and kept ten minutes.
    world.cache.flush();
    world.cache.expiries.borrow_mut().clear();
    world.wpdb.expect(vec![support::run::Statement {
        sql: b"SELECT MAX(ID) FROM wp_posts".to_vec(),
        answer: support::run::Answer::Ids(vec![7]),
        unstable: false,
    }]);
    assert_eq!(
        world.random_content.sample_ids().unwrap(),
        (1..=7).collect::<Vec<_>>()
    );
    assert_eq!(
        *world.cache.expiries.borrow(),
        vec![("random-content".to_owned(), "max_post_id".to_owned(), 600)]
    );
}
